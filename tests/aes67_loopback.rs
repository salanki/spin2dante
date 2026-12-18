//! Run in an isolated Linux network namespace. Starts the real bridge,
//! including its Dante discovery and control listeners, with a test clock.
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::net::Ipv4Addr;
use std::time::Duration;
use tokio::net::{TcpListener, UdpSocket};
use tokio::process::Command;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::{accept_async, tungstenite::Message};
use usrvclock::{ClockOverlay, Server};

#[tokio::test]
#[ignore = "requires an isolated network namespace with loopback and free UDP 5004"]
async fn real_bridge_sends_stereo_without_a_dante_subscriber() {
    timeout(Duration::from_secs(10), exercise()).await.unwrap();
}

async fn exercise() {
    let group = Ipv4Addr::new(239, 69, 1, 42);
    let rx = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 5004))
        .await
        .unwrap();
    rx.join_multicast_v4(group, Ipv4Addr::LOCALHOST).unwrap();
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let home = std::env::temp_dir().join(format!("spin-aes67-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let path = home.join("clock");
    let mut clock = Server::new(path.clone()).unwrap();
    let mut bridge = Command::new(env!("CARGO_BIN_EXE_spin2dante"))
        .env("HOME", &home)
        .env("TMPDIR", &home)
        .env("INFERNO_CLOCK_PATH", &path)
        .env("INFERNO_BIND_IP", "127.0.0.1")
        .args([
            "--url",
            &format!("ws://{}", server.local_addr().unwrap()),
            "--name",
            "Loopback",
            "--aes67-group",
            &group.to_string(),
            "--aes67-gmid",
            "01-23-45-67-89-AB-CD-EF",
        ])
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let ticker = tokio::spawn(async move {
        loop {
            clock.send(ClockOverlay {
                clock_id: 1,
                last_sync: 0,
                shift: 0,
                freq_scale: 0.0,
            });
            sleep(Duration::from_millis(50)).await;
        }
    });

    let stream = server.accept().await.unwrap().0;
    stream.set_nodelay(true).unwrap();
    let mut ws = accept_async(stream).await.unwrap();
    let hello = ws.next().await.unwrap().unwrap();
    assert!(hello.to_text().unwrap().contains("client/hello"));
    ws.send(Message::Text(
        json!({"type":"server/hello","payload":{
            "server_id":"test","name":"test","version":1,"active_roles":["player@v1"],
            "connection_reason":"playback"
        }})
        .to_string(),
    ))
    .await
    .unwrap();
    // Complete Sendspin time sync to exercise scheduled playout using
    // real read-position snapshots instead of the sequential fallback.
    let epoch = std::time::Instant::now();
    let now = || 10_000_000 + epoch.elapsed().as_micros() as i64;
    let mut replies = 0;
    // The client's two bootstrap probes can arrive in one TCP segment.
    // Include two subsequent one-second probes to stabilize the slope.
    while replies < 4 {
        let msg = ws.next().await.unwrap().unwrap();
        let msg: serde_json::Value = serde_json::from_str(msg.to_text().unwrap()).unwrap();
        if msg["type"] == "client/time" {
            ws.send(Message::Text(
                json!({"type":"server/time","payload":{
                    "client_transmitted":msg["payload"]["client_transmitted"],
                    "server_received":now(),"server_transmitted":now()
                }})
                .to_string(),
            ))
            .await
            .unwrap();
            replies += 1;
        }
    }
    // First verify idle silence, then send 100 ms of distinct signed
    // little-endian PCM. No hardware, MA instance or external clock needed.
    let mut packet = [0; 512];
    // Discard the idle backlog accumulated while synchronizing the clocks.
    rx.recv_from(&mut packet).await.unwrap();
    while rx.try_recv_from(&mut packet).is_ok() {}
    let (n, source) = rx.recv_from(&mut packet).await.unwrap();
    assert!(source.ip().is_loopback());
    assert_eq!(n, 300);
    assert_eq!(&packet[12..n], &[0; 288]);
    let mut previous = packet;
    ws.send(Message::Text(
        json!({"type":"stream/start","payload":{
            "player":{"codec":"pcm","sample_rate":48000,"channels":2,"bit_depth":24}
        }})
        .to_string(),
    ))
    .await
    .unwrap();
    sleep(Duration::from_millis(20)).await;
    let start = now() + 100_000;
    for i in 0..10i64 {
        let mut chunk = vec![4];
        chunk.extend_from_slice(&(start + i * 10_000).to_be_bytes());
        for j in 0..480 {
            let sample = (i as i32 * 480 + j) * 997 + 1;
            chunk.extend_from_slice(&sample.to_le_bytes()[..3]);
            chunk.extend_from_slice(&(-sample).to_le_bytes()[..3]);
        }
        ws.send(Message::Binary(chunk)).await.unwrap();
    }
    let mut active: i32 = 0;
    let mut silent_after = 0;
    for _ in 0..500 {
        let (len, addr) = rx.recv_from(&mut packet).await.unwrap();
        assert_eq!((len, addr), (300, source));
        assert_eq!(&packet[..2], &[128, 96]);
        let seq = |p: &[u8]| u16::from_be_bytes(p[2..4].try_into().unwrap());
        let tick = |p: &[u8]| u32::from_be_bytes(p[4..8].try_into().unwrap());
        assert_eq!(seq(&packet), seq(&previous).wrapping_add(1));
        assert_eq!(tick(&packet), tick(&previous).wrapping_add(48));
        assert_eq!(&packet[8..12], &previous[8..12]);
        for frame in packet[12..len].chunks_exact(6) {
            if frame != [0; 6] {
                assert_eq!(silent_after, 0, "gap in PCM");
                let sample = active * 997 + 1;
                assert_eq!(&frame[..3], &sample.to_be_bytes()[1..]);
                assert_eq!(&frame[3..], &(-sample).to_be_bytes()[1..]);
                active += 1;
            } else if active > 0 {
                silent_after += 1;
            }
        }
        previous = packet;
    }
    assert_eq!(active, 4800);
    assert!(silent_after >= 480);
    bridge.kill().await.unwrap();
    ticker.abort();
    let _ = ticker.await;
    std::fs::remove_dir_all(home).unwrap();
}
