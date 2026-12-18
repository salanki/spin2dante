use clap::Parser;
use log::info;
use std::env;

mod aes67;
mod bridge;
mod gain;
mod metrics;
mod state;

#[derive(Clone, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum VolumeControlMode {
    #[default]
    None,
    Bridge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum DanteLatency {
    #[value(name = "0.5")]
    Ms0_5,
    #[value(name = "1")]
    Ms1,
    #[value(name = "2")]
    Ms2,
    #[value(name = "5")]
    Ms5,
    #[value(name = "10")]
    Ms10,
    #[value(name = "20")]
    Ms20,
}

impl DanteLatency {
    pub fn as_ns(self) -> u32 {
        match self {
            Self::Ms0_5 => 500_000,
            Self::Ms1 => 1_000_000,
            Self::Ms2 => 2_000_000,
            Self::Ms5 => 5_000_000,
            Self::Ms10 => 10_000_000,
            Self::Ms20 => 20_000_000,
        }
    }
}

impl std::fmt::Display for DanteLatency {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ms0_5 => write!(f, "0.5ms"),
            Self::Ms1 => write!(f, "1ms"),
            Self::Ms2 => write!(f, "2ms"),
            Self::Ms5 => write!(f, "5ms"),
            Self::Ms10 => write!(f, "10ms"),
            Self::Ms20 => write!(f, "20ms"),
        }
    }
}

const ABOUT: &str = "spin2dante
Copyright (C) 2025

Bridges Sendspin audio streams (e.g., from Music Assistant) to DANTE
network audio using inferno_aoip. Stereo (2-channel) only.

Receives audio via WebSocket from a Sendspin server and transmits it
as a DANTE device on the local network. Bit-perfect for PCM (16/24-bit).

This program is free software: you can redistribute it and/or modify
it under the terms of the GNU General Public License (v3+) or the
GNU Affero General Public License (v3+).
";

#[derive(Parser, Debug)]
#[command(author, version, about = ABOUT, long_about = None)]
struct Args {
    /// Sendspin server WebSocket URL (e.g., ws://192.168.1.100:8927)
    #[arg(long, short)]
    url: String,

    /// DANTE device name visible on the network
    #[arg(long, short, default_value = "Sendspin Bridge")]
    name: String,

    /// Stable bridge identifier included in diagnostic log records.
    ///
    /// Home Assistant Apps should pass the bridge object's `id`. When omitted,
    /// the Sendspin client ID is used so every record remains attributable.
    #[arg(long)]
    bridge_id: Option<String>,

    /// Playout buffer / latency in milliseconds.
    ///
    /// Larger values improve jitter tolerance, but they also delay audio by
    /// that amount. Bridges that should remain in sync should use the same
    /// buffer_ms value.
    #[arg(long, default_value_t = 5)]
    buffer_ms: u32,

    /// Sendspin server-side send-ahead buffer in milliseconds, advertised as
    /// `buffer_capacity` in the player handshake.
    ///
    /// This is a flow-control ceiling: how far ahead the Sendspin server (e.g.
    /// Music Assistant) may queue audio before it throttles. A larger value lets
    /// the server run further ahead and absorb its own event-loop / writer stalls
    /// before it drops chunks ("Late binary … skipping"). It is NOT a prebuffer
    /// or start delay — that is `--buffer-ms`. Default 500 ms.
    ///
    /// Trade-off: this also bounds volume/mute control latency. Music Assistant
    /// delivers control commands over the same connection, behind the buffered
    /// audio, so the worst-case control lag is roughly this value. 500 ms keeps
    /// controls feeling instant while still giving ~2.5x the old 200 ms of stall
    /// headroom. Raise it for more skip tolerance (at the cost of slower volume
    /// response); lower it for snappier control (at the cost of less headroom).
    #[arg(long, default_value_t = 500, value_parser = clap::value_parser!(u32).range(50..=20000))]
    server_buffer_ms: u32,

    /// Trigger in-place drift correction once offset exceeds this many ms.
    #[arg(long, default_value_t = 5)]
    drift_threshold_ms: u32,

    /// How often to sample clock drift and evaluate correction.
    #[arg(long, default_value_t = 1000)]
    drift_check_interval_ms: u64,

    /// Maximum single-frame insert/drop corrections per drift-check interval; 0 disables correction.
    #[arg(long, default_value_t = 48)]
    max_correction_samples_per_tick: usize,

    /// Period between INFO-level sync summaries. Five-second detail remains
    /// available at DEBUG level.
    #[arg(long, default_value_t = 120, value_parser = clap::value_parser!(u64).range(5..=3600))]
    sync_log_interval_seconds: u64,

    /// Stable Sendspin client ID. If omitted, derived from name (+ INFERNO_PROCESS_ID if set).
    #[arg(long)]
    client_id: Option<String>,

    /// Volume control mode: "none" (default, no volume capability) or
    /// "bridge" (software gain applied inside the bridge).
    #[arg(long, value_enum, default_value_t = VolumeControlMode::None)]
    volume_control: VolumeControlMode,

    /// Path to persist volume/mute state across restarts.
    /// Only used when --volume-control=bridge.
    #[arg(long)]
    state_file: Option<String>,

    /// DANTE transmit latency in milliseconds. Advertised to receivers and
    /// determines their minimum playout buffer. Standard Dante values only.
    #[arg(long, value_enum, default_value = "10")]
    dante_latency: DanteLatency,

    /// Report DANTE receiver subscription state to the Sendspin server.
    ///
    /// When enabled, the bridge sends ExternalSource while no DANTE receiver
    /// is subscribed, causing Music Assistant to remove the player from its
    /// group. Once a receiver subscribes, it sends Synchronized so the player
    /// can rejoin. Disabled by default.
    #[arg(long, default_value_t = false)]
    report_dante_subscriber: bool,

    #[command(flatten)]
    aes67: aes67::Options,
}

fn main() {
    // Tokio defaults the multi-thread runtime to num_cpus worker threads (8 on the
    // audio-bridge VM). With one spin2dante process per bridge that is heavy
    // oversubscription (e.g. 19 bridges x 8 = ~152 worker threads on 8 cores). The
    // timing-critical DANTE TX runs on inferno's own SCHED_FIFO thread, not the tokio
    // pool, so a small pool is plenty. Configurable via SPIN2DANTE_WORKER_THREADS
    // (default 2).
    //
    // Why 2 and not 1: this binary spawns no tasks of its own (bridge::run is a single
    // select! loop), but the sendspin transport runs its own background task that drives
    // the WebSocket and feeds the message/audio channels. With a single worker that task
    // shares a thread with the bridge loop, so an inline audio chunk decode+ring-write
    // would stall the socket drain and back up the kernel receive buffer. Two workers let
    // the transport keep draining while a chunk is processed. More than 2 just sits idle.
    let worker_threads = env::var("SPIN2DANTE_WORKER_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(2);
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(worker_threads)
        .enable_all()
        .build()
        .expect("failed to build tokio runtime")
        .block_on(async_main());
}

async fn async_main() {
    let logenv = env_logger::Env::default().default_filter_or("info");
    env_logger::init_from_env(logenv);

    let args = Args::parse();

    if args.aes67.print_sdp {
        let settings = inferno_aoip::device_server::Settings::new(
            &args.name,
            &args.name.chars().take(14).collect::<String>(),
            None,
            &Default::default(),
        );
        print!("{}", args.aes67.sdp(&args.name, settings.self_info.ip_address));
        return;
    }

    let state_file = if args.volume_control == VolumeControlMode::Bridge {
        args.state_file.map(std::path::PathBuf::from)
    } else {
        if args.state_file.is_some() {
            log::warn!("--state-file is ignored when --volume-control is not 'bridge'");
        }
        None
    };

    let client_id = args
        .client_id
        .unwrap_or_else(|| derive_client_id(&args.name));
    let bridge_id = args.bridge_id.unwrap_or_else(|| client_id.clone());
    info!(
        "spin2dante starting: bridge_id={} url={} name={} buffer={}ms server_buffer={}ms dante_latency={} drift_threshold={}ms drift_check_interval={}ms max_correction={}samples sync_log_interval={}s volume_control={:?} state_file={:?} report_dante_subscriber={}",
        bridge_id,
        args.url,
        args.name,
        args.buffer_ms,
        args.server_buffer_ms,
        args.dante_latency,
        args.drift_threshold_ms,
        args.drift_check_interval_ms,
        args.max_correction_samples_per_tick,
        args.sync_log_interval_seconds,
        args.volume_control,
        state_file,
        args.report_dante_subscriber,
    );
    info!("using Sendspin client_id={}", client_id);

    let mut bridge = bridge::SendspinBridge::new(
        args.url,
        args.name,
        bridge_id,
        args.buffer_ms,
        args.server_buffer_ms,
        args.dante_latency.as_ns(),
        args.drift_threshold_ms,
        args.drift_check_interval_ms,
        args.max_correction_samples_per_tick,
        args.sync_log_interval_seconds,
        client_id,
        args.volume_control,
        state_file,
        args.report_dante_subscriber,
    );

    if let Err(e) = bridge.run(&args.aes67).await {
        log::error!("bridge error: {e}");
        std::process::exit(1);
    }
}

fn derive_client_id(name: &str) -> String {
    let mut material = format!("spin2dante:{}", name);
    if let Ok(process_id) = env::var("INFERNO_PROCESS_ID") {
        material.push(':');
        material.push_str(&process_id);
    }

    let hash = fnv1a64(material.as_bytes());
    format!("spin2dante-{hash:016x}")
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}
