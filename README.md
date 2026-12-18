# spin2dante

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/spin2dante-logo-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/spin2dante-logo-light.png">
  <img alt="spin2dante logo" src="docs/assets/spin2dante-logo-light.png">
</picture>

> **Note**
> This project is experimental. It has been validated with real DANTE hardware
> running as a Home Assistant add-on, and with Music Assistant grouped playback
> across Sonos and DANTE players — the tested setup remained audibly synchronized.
> Use at your own risk.

Bridge [Sendspin](https://www.sendspin-audio.com/) audio streams to [DANTE](https://www.getdante.com/) network audio receivers.

The primary use case is connecting DANTE-compatible audio devices (amplifiers, receivers, DSPs) to music streamers — in particular [Music Assistant](https://www.music-assistant.io/). Each bridge instance appears as a Sendspin player in Music Assistant and as a DANTE transmitter on the network. You subscribe your DANTE receivers to the bridge's output channels using Dante Controller or `netaudio`. This gives you synchronized multi-room group playback across DANTE zones, controlled from Music Assistant.

spin2dante is a pure protocol bridge. Audio flows directly from the Sendspin WebSocket stream into DANTE network packets — it does **not** pass through the host's audio subsystem (no ALSA, PulseAudio, or PipeWire involved). PCM samples are transported losslessly in userspace except for logged single-frame repeats or drops when measured Sendspin/PTP clock drift requires correction.

```
Music Assistant
      │ Sendspin (WebSocket)
      ▼
┌──────────┐
│spin2dante│ ← one instance per zone
│  bridge  │
└────┬─────┘
     │ DANTE (unicast/multicast UDP)
     ▼
DANTE Receivers (amplifiers, receivers, etc.)
```

### Key capabilities

- **Unlimited zones** — run one bridge per zone, each appears as a separate DANTE transmitter and Music Assistant player. Tested with up to 16 simultaneous stereo pairs.
- **Tight cross-bridge sync** — controlled tests measured the initial anchor-mapping spread at 1-16 samples (0.02-0.33ms). During long-running playback, independent drift-correction schedules can temporarily increase pairwise skew; the operational target is under 2ms.
- **Cross-ecosystem sync with Sonos** — validated with Music Assistant grouped playback spanning Sonos and DANTE players simultaneously; the tested setup remained audibly synchronized.
- **Measured PCM integrity** — the E2E harness captures DANTE output, aligns it against a deterministic reference, verifies sample-level exact runs and match ratio, and attributes any declared single-frame timing corrections separately from corruption.

### Reference production deployment

spin2dante is used continuously in a residential whole-house audio system with
approximately 20 independent stereo zones. Music Assistant, Statime, and
spin2dante run as Home Assistant apps inside a Home Assistant OS virtual
machine, with one spin2dante bridge process per DANTE zone.

The deployment uses UniFi network infrastructure and feeds DANTE-capable
amplifiers and receivers from Blaze Audio, Origin Acoustics, and Wisdom Audio.
All bridges share the same Sendspin timeline and DANTE PTP clock. Grouped
playback is used across multiple DANTE zones and has also been tested in mixed
Sonos/DANTE groups.

```text
Home Assistant OS VM
┌─────────────────────────────────────────────────┐
│ Music Assistant                                 │
│       │ Sendspin                                 │
│       ▼                                          │
│ spin2dante — one bridge process per DANTE zone  │
│       │ DANTE + PTP via PCI-passthrough NIC      │
└───────┼─────────────────────────────────────────┘
        ▼
Main-rack UniFi switch
├── Wisdom amplifier — elected PTP grandmaster
├── DANTE receivers on the main rack
└── UniFi inter-switch trunks
    ├── Downstream UniFi switch ── DANTE receivers
    ├── Downstream UniFi switch ── DANTE receivers
    └── Downstream UniFi switch ── additional zones
```

DANTE audio and PTP remain on one Layer-2 DANTE network across the inter-switch
trunks. This validates operation with receivers behind multiple switches, but
does not imply that arbitrary multicast, QoS, VLAN, or switch configurations
will work without appropriate setup.

The Home Assistant OS VM runs on Proxmox with vCPUs pinned 1:1 to isolated host
CPUs and scheduled with `SCHED_FIFO`. It receives a dedicated Broadcom DANTE
NIC through PCI passthrough, reducing host-scheduler and virtualized-network
variability. These are characteristics of the validated deployment, not strict
requirements for spin2dante.

The Wisdom amplifier supplies the hardware PTP grandmaster. The Home Assistant
VM follows it through Statime. Although the NIC is passed through directly, it
exposes no PTP hardware clock, so timestamping and transmit timing remain
software-based. Every bridge in this deployment uses `dante_latency=10ms`,
providing reasonable packet-jitter and scheduling headroom for the VM-based
transmitter. This adds a common latency floor; it is not a 10ms cross-zone
synchronization error.

This deployment provides real-hardware operational validation, not a universal
performance guarantee. Controlled tests measured the initial anchor-mapping
spread at 1-16 samples; long-running monitoring uses an operational pairwise
skew target below 2ms.

## Deployment Options

spin2dante supports two deployment models:

1. **Docker Compose on Linux** — run `statime` and one or more `spin2dante`
   containers on any Linux host that can run Docker.
2. **Home Assistant add-on** — install the companion `statime` and
   `spin2dante` add-ons from this repository.

Both options require:

- **DANTE audio devices** on the network (see [clock master](#clock-master-ptp) below)
- **A Sendspin source** — typically [Music Assistant](https://www.music-assistant.io/) with the Sendspin provider enabled

### Option 1: Install in Home Assistant

This repository includes Home Assistant add-ons for both `statime` and
`spin2dante`.

### Add the repository

Open the add add-on repository dialog in your Home Assistant instance:

[![Open your Home Assistant instance and add this add-on repository.](https://my.home-assistant.io/badges/supervisor_add_addon_repository.svg)](https://my.home-assistant.io/redirect/supervisor_add_addon_repository/?repository_url=https%3A%2F%2Fgithub.com%2Fsalanki%2Fspin2dante)

If the button does not work, add the repository manually:

1. Open Home Assistant.
2. Go to **Settings > Add-ons**.
3. Open the add-on store.
4. Open the menu in the top right and choose **Repositories**.
5. Add `https://github.com/salanki/spin2dante`.

### Install the add-ons

1. Install `statime`.
2. Configure its network and PTP settings for your environment.
3. Start `statime` and confirm it creates the shared clock socket.
4. Install `spin2dante`.
5. Configure one or more bridge entries.
6. Start `spin2dante`.
7. Check the logs for both add-ons.

### Recommended order

- Start `statime` first.
- Start `spin2dante` after the clock is available.
- Then subscribe your DANTE receivers to the `spin2dante` transmitters using Dante Controller or `netaudio`.

### Clock Master (PTP)

DANTE uses PTP (Precision Time Protocol) to synchronize audio clocks across all devices on the network. One device must act as the **PTP clock master** (leader).

**PTPv1 (default — standard DANTE):** Statime runs as a PTPv1 **follower only**. An existing DANTE device on the network must be the clock master. This is the typical setup when you have DANTE amplifiers, receivers, or other hardware on the LAN — they provide the master clock.

**PTPv2 (AES67 networks or no DANTE hardware):** If you have no standard DANTE hardware, you can use PTPv2 mode with two Statime instances: one as **master** (clock reference) and one as **follower** (exports usrvclock for inferno). Only PTP followers export clock overlays — masters don't adjust their clock and never trigger the export callback. See `statime/statime-ptpv2-master.toml` and `statime/statime-ptpv2-follower.toml` for configs. Note that PTPv2 interoperability with DANTE devices requires those devices to have AES67 enabled.

See the [Inferno clocking documentation](https://gitlab.com/lumifaza/inferno#clocking-options) for details.

### Option 2: Run with Docker Compose

For Docker Compose deployment you need:

- **Linux host** with a network interface on the same LAN as the DANTE devices
- **Docker** with Docker Compose

## Quick Start

```sh
# 1. Clone this repo
git clone <repo-url> spin2dante && cd spin2dante

# 2. Configure: set your network interface and edit bridge services
export PTP_INTERFACE=enp1s0  # your DANTE-facing NIC

# 3. Edit docker-compose.yml — uncomment and configure bridge services
#    Each bridge needs a unique PROCESS_ID and ALT_PORT

# 4. Build and start
docker compose up -d

# 5. Verify DANTE devices appeared on the network
pip install netaudio  # or use Dante Controller
netaudio device list
```

## Configuration

Each bridge instance is configured via CLI arguments and environment variables.

### CLI Arguments

| Argument | Default | Description |
|----------|---------|-------------|
| `--url` / `-u` | (required) | Sendspin server WebSocket URL |
| `--name` / `-n` | "Sendspin Bridge" | DANTE device name visible on the network |
| `--buffer-ms` | 5 | Playout buffer / latency in milliseconds. Larger values improve jitter tolerance, but they also add the same amount of audio delay. |
| `--drift-threshold-ms` | 5 | Drift threshold in milliseconds before gradual single-frame correction begins. |
| `--drift-check-interval-ms` | 1000 | How often to sample drift between the Sendspin and PTP timelines. |
| `--max-correction-samples-per-tick` | 48 | Maximum single-frame repeat/drop budget per drift-check interval. `0` disables drift correction. |
| `--client-id` | Derived from name | Stable Sendspin/Music Assistant player identity |
| `--dante-latency` | 10 | DANTE transmit latency in milliseconds, advertised to receivers as their minimum playout buffer. Allowed values: `0.5`, `1`, `2`, `5`, `10`, `20`. |
| `--volume-control` | none | Volume control mode: `none` (default, passthrough) or `bridge` (software gain applied inside the bridge). See [Volume Control](#volume-control) below. |
| `--report-dante-subscriber` | false | Report DANTE receiver subscription state to the Sendspin server. When enabled, the bridge sends ExternalSource while no receiver is subscribed, causing Music Assistant to remove the player from its group. Once a receiver subscribes, it sends Synchronized so the player can rejoin. |
| `--aes67-group` | off | Send a second output to a unique 239.x.x.x multicast group on UDP 5004. Requires `--aes67-gmid`. |
| `--aes67-gmid` | unset | PTPv2 domain 0 grandmaster identity in the manual SDP. Requires `--aes67-group`. |
| `--print-aes67-sdp` | false | Print the session description and exit before starting the device. |

Bridges that should stay sample-aligned with each other should use the same
`--buffer-ms` value.

Bridges that share the same Sendspin timeline and PTP clock will stay tightly
synced even at higher buffer values such as `100ms`, as long as they all use
the same `--buffer-ms` setting. Increasing `--buffer-ms` raises latency for the
whole sync group, but does not by itself create an offset within that group.

For same-host deployments where Sendspin and `spin2dante` run on the same
machine, values as low as `1ms` can work well because the bridge sees very
little upstream jitter. For general deployments, especially when Sendspin is
remote, `5ms` remains the recommended default.

### Optional AES67 output

Use a PTPv2 domain 0 clock shared with the receiver. Choose an unused
multicast group and replace the example grandmaster ID with the active one.
Generate the SDP on the bridge host with the same interface and arguments
you plan to use for playback.

```bash
INFERNO_BIND_IP=eth1 spin2dante --url ws://127.0.0.1:8927/sendspin \
  --name Studio --aes67-group 239.69.1.42 \
  --aes67-gmid 01-23-45-67-89-AB-CD-EF --print-aes67-sdp > studio.sdp
```

Import the SDP manually on the receiver. Start the bridge with the same
arguments, omitting `--print-aes67-sdp` and the redirection. It sends
stereo L24 at 48 kHz (48 frames per 1 ms packet, RTP payload type 96,
TTL 1, DSCP 34) from the Dante interface, including silence while idle.
The receiver controls playout delay. Start with 10 ms. There is no SAP
announcement or automatic grandmaster discovery. If the grandmaster changes,
update the ID, restart the bridge and refresh the receiver SDP.

Inferno reads the same ring after gain and drift correction for both
outputs. The 48-frame output drives the read-position snapshot even with
no Dante subscribers. Each RTP timestamp is the low 32 bits of the
corresponding Dante wire sample time, including Inferno's clock offset.
The SSRC stays stable for each group. UDP send failures are counted and
reported outside the real-time loop. Disable `--report-dante-subscriber`
on these bridges because a moving read position cannot identify a listener.
Omit both AES67 settings to restore ordinary Dante operation.

### Clock Drift Correction

Once a bridge is running, it periodically samples the DANTE read position and
the Sendspin server clock. If drift grows beyond `--drift-threshold-ms`, the
bridge uses the sendspin-rs correction planner to schedule isolated complete
stereo-frame repeats (slow source clock) or drops (fast source clock). The
`--max-correction-samples-per-tick` setting caps their average cadence. Every
applied correction advances the scheduler anchor by the same one-frame amount,
so queued chunks stay contiguous instead of exposing unwritten ring space.

By default, drift is checked every second and corrected once it exceeds `5ms`.
The default budget permits at most 48 one-frame events per interval; each event
is 20.8 microseconds at 48kHz and is spread over the interval by the planner.
Set the budget to `0` to disable drift correction. Ring-scale anomalies and
planner reanchor requests still fall back to a full rebuffer for safety.

The uncorrected frames remain bit-exact. During sustained clock drift, the
output is therefore bit-perfect modulo the logged single-frame repeats/drops
needed to keep the Sendspin and PTP timelines aligned.

### Volume Control

By default, spin2dante applies no gain processing — it advertises no volume or mute capability, and Music Assistant hides the volume slider. PCM remains bit-exact except for any logged clock-drift timing corrections described above.

When `--volume-control=bridge` is enabled:
- The bridge advertises volume and mute support to Music Assistant
- MA shows the normal volume slider and mute toggle
- Volume/mute commands are applied as software gain to the decoded audio stream before writing into the DANTE TX ring

**100% volume is bit-perfect.** At full volume with mute off, the gain path is a true no-op — no float math, no sample modification, no rounding. The bridge preserves identical output to `--volume-control=none`. (The guarantee applies at steady state: during the 20 ms ramp after a volume/mute transition, samples are scaled; once the ramp settles at 100% the no-op path re-engages.)

Volume changes use a 20ms per-frame ramp to prevent audible clicks.

**Volume taper.** The 0–100 volume maps to gain with a linear-in-dB (audio) taper: `dB = 40 × (volume/100 − 1)`, i.e. a constant 0.4 dB per 1% step, anchored at −40 dB, with unity (0 dBFS) at 100%. So 75% ≈ −10 dB, 50% ≈ −20 dB, 25% ≈ −30 dB. Below 10% the gain fades linearly to true silence at 0% (dropping past −40 dB, ≈−56 dB at 1%), avoiding an audible cliff between 1% and mute. This gives each step of the slider a roughly equal loudness change across the whole travel — unlike a linear-amplitude mapping, where everything audible happens below 50%.

### Environment Variables

These are passed through to [inferno_aoip](https://gitlab.com/lumifaza/inferno):

| Variable | Required | Description |
|----------|----------|-------------|
| `INFERNO_CLOCK_PATH` | Yes | Path to usrvclock socket (e.g., `/shared/usrvclock`) |
| `INFERNO_PROCESS_ID` | For multiple bridges | Unique ID (0-65535) per bridge on the same host |
| `INFERNO_ALT_PORT` | For multiple bridges | Base UDP port, spaced 10 apart per bridge |
| `INFERNO_SAMPLE_RATE` | No (default: 48000) | Sample rate in Hz |
| `INFERNO_BIND_IP` | Recommended | DANTE-facing interface name or IPv4 address. Without it, inferno auto-detects and may pick a docker bridge or link-local address, leaving the device invisible to Dante Controller. Use the same interface as `PTP_INTERFACE`. |
| `TMPDIR` | Yes | Must be on a shared volume (see deployment section) |

## Deployment

### Architecture

A production deployment consists of:

1. **Statime** — PTP clock daemon, syncs with the DANTE network's PTP master and exports a synchronized clock via the [usrvclock](https://gitlab.com/lumifaza/usrvclock) protocol
2. **One bridge per zone** — each connects to a Sendspin source and transmits as a DANTE device

All containers run with host networking. Statime needs host networking for accurate PTP timestamps on the real NIC. Bridges need it for DANTE multicast and mDNS device discovery.

### Prerequisites

- At least one DANTE device on the network acting as **PTP clock master** (leader). Statime runs as a PTPv1 follower — it does not act as clock master. Without an existing DANTE PTP leader on the network, clocking will not work.
- The host must be on the same LAN as the DANTE devices (multicast must reach them).
- Identify your DANTE-facing network interface (e.g., `enp1s0`).

### docker-compose.yml

The included `docker-compose.yml` is a production-ready template. Uncomment and duplicate the bridge service examples for your zones:

```yaml
bridge-kitchen:
  <<: *bridge
  command: ["--url", "ws://music-assistant.local:8927/sendspin", "--name", "Kitchen"]
  environment:
    <<: *bridge-env
    TMPDIR: /shared/tmp_kitchen
    INFERNO_PROCESS_ID: "1"
    INFERNO_ALT_PORT: "14000"
```

Each bridge needs:
- **Unique `--name`** — the DANTE device name visible on the network and in Dante Controller
- **Unique `TMPDIR` subdirectory** — for usrvclock client socket isolation (see below)
- **Unique `INFERNO_PROCESS_ID`** — identifies the instance (device ID is auto-derived from host IP + process ID)
- **Unique `INFERNO_ALT_PORT`** — base UDP port for DANTE protocol (space 10 apart: 14000, 14010, 14020, ...)

For Music Assistant / Sendspin player identity:
- **Stable `--client-id`** keeps the same player across restarts
- If omitted, spin2dante derives a stable ID from `--name` and `INFERNO_PROCESS_ID` when present
- Changing `--name` or `INFERNO_PROCESS_ID` changes the derived player identity

### Why TMPDIR must be unique and on a shared volume

Inferno communicates with Statime via [usrvclock](https://gitlab.com/lumifaza/usrvclock), a protocol that uses Unix datagram sockets. Each bridge creates a client socket in `$TMPDIR` (e.g., `/shared/tmp_kitchen/usrvclock-client.1.0`). Statime sends clock overlays back to these socket paths.

Since Docker containers have isolated filesystems (even with host networking), the socket files must be on a **shared volume** visible to all containers. And each bridge needs its **own subdirectory** because all containers typically run their main process as PID 1, which would cause socket name collisions in a shared directory.

### Verifying the Deployment

**Check each bridge bound to the right interface.** Every DANTE-facing socket
and the mDNS A record use this
address, and it is baked into the device ID:
```sh
docker compose logs | grep "starting DANTE device"
# Expected: starting DANTE device: Kitchen dante_ip=10.0.1.20 (INFERNO_BIND_IP=enp1s0) device_id=00000a0001140001 ...
```
If `dante_ip` is outside your DANTE network (for example, a loopback or
docker-bridge address), Dante Controller may not discover or reach the device.
Link-local (`169.254.x.x`) addresses are valid when your DANTE devices and
controller use that link. Otherwise, set `INFERNO_BIND_IP` to your DANTE-facing
interface name or IPv4 address, and configure `PTP_INTERFACE` for the same NIC.

**Check Statime is synced** (look for "Slave" state — means it found the DANTE PTP master):
```sh
docker compose logs statime | grep "new state"
# Expected: "new state for port 1: Listening -> Slave"
```

**Check DANTE devices are visible:**
```sh
netaudio device list
# Should show your bridge names (Kitchen, Bedroom, etc.) with TX channels
```

### Routing Audio to DANTE Receivers

Once bridges are running and visible, you need to subscribe your DANTE receivers to the bridge's output channels. You can use [Dante Controller](https://www.getdante.com/products/dante-controller/) (GUI) or [netaudio](https://pypi.org/project/netaudio/) (CLI).

**Install netaudio:**
```sh
pip install netaudio
```

**List all devices on the network:**
```sh
netaudio device list
```

**Subscribe a receiver to a bridge (stereo — both channels):**
```sh
netaudio subscription add --tx "01@Kitchen" --rx "01@MyAmplifier"
netaudio subscription add --tx "02@Kitchen" --rx "02@MyAmplifier"
```

Each bridge outputs stereo (channels `01` and `02`). You need to subscribe both channels to get stereo audio on the receiver. The `--tx` argument is `channel@device` for the transmitter (your bridge), and `--rx` is `channel@device` for the receiver (your DANTE amplifier/receiver).

**List active subscriptions:**
```sh
netaudio subscription list
```

**Remove a subscription:**
```sh
netaudio subscription remove --tx "01@Kitchen" --rx "01@MyAmplifier"
```

Subscriptions persist on the DANTE devices — they survive bridge restarts.

**Check audio is flowing** (after subscribing receivers):
```sh
docker compose logs bridge-kitchen | grep "\[buffer\]"
# Healthy: [buffer] fill=2412 target=2400 drift=+1.2ppm ...
# No subscriber: [buffer] no active DANTE subscriber; audio buffered but not being consumed
```

**Check bridge connected to Sendspin:**
```sh
docker compose logs bridge-kitchen | grep "connected\|stream start"
# Expected: "connected to Sendspin server" then "stream start: codec=pcm ..."
```

### Adding or Removing Bridges

Add a new bridge service to `docker-compose.yml` and run:
```sh
docker compose up -d bridge-new-zone
```

Remove a bridge:
```sh
docker compose stop bridge-old-zone
docker compose rm bridge-old-zone
```

Other bridges and Statime are not affected.

### Monitoring

The bridge emits attributed INFO-level sync and buffer summaries every 120
seconds by default. Set `--sync-log-interval-seconds` to tune that retention
trade-off. INFO summaries use shared wall-clock slots across processes and
preserve cadence across track changes/rebuffers. Five-second detail remains
available with `RUST_LOG=debug`; warnings, errors, and correction start/stop
events are immediate.

**Sync status** (scheduler and queue health):
```
[sync] bridge_id=kitchen bridge_name="Kitchen" client_id=... session=1 \
stream_start_us=1842000000 mode=scheduled drift_valid=1 \
playout_offset_frames=-312 playout_offset_us=-6500 prebuffer_frames=240 \
drift_since_anchor_frames=-72 \
drift_since_anchor_us=-1500 raw_drift_since_anchor_frames=-65 \
anchor_correction_frames=174 pending=0 stale_drops=0 trims=0/0 high_water=1 ...
```

| Metric | Meaning |
|--------|---------|
| `bridge_id` / `bridge_name` | Stable attribution for the bridge/zone |
| `session` | Process-local accepted `stream/start` sequence |
| `stream_start_us` | First Sendspin audio timestamp; compare only equal nonzero values |
| `mode` | `scheduled` (anchor-based targeting active) or `sequential` (fallback) |
| `drift_valid` | `1` once the three-sample drift filter has a current result |
| `playout_offset_frames` / `_us` | Signed position of the audio at the read head on the shared Sendspin timeline (`drift_since_anchor` minus `prebuffer_frames`); ≈ `-prebuffer_frames` when healthy. **Subtract simultaneous records from two bridges for pairwise playout skew.** |
| `prebuffer_frames` | This bridge's `buffer_ms` in frames |
| `drift_since_anchor_frames` | Filtered scheduler-output error, the correction loop's input; held near zero. Blind to `buffer_ms` differences, so do not use it for cross-bridge skew |
| `drift_since_anchor_us` | The same per-anchor drift in microseconds |
| `raw_drift_since_anchor_frames` | Latest unfiltered per-anchor drift |
| `anchor_correction_frames` | Signed frame corrections applied to the current scheduler anchor |
| `pending` | Chunks in the pending queue waiting to enter the ring |
| `stale_drops` | Chunks dropped because their target was behind `read_pos` |
| `trims` | Chunks/frames trimmed (partial overlap with `read_pos`) |
| `high_water` | Peak pending queue depth since stream start |

At 48 kHz, 48 frames = 1 ms. Use
`test/common/sync_log_analyzer.py <log-file>` to calculate maximum, median,
and p95 pairwise skew, identify the affected bridge pair, and distinguish a
growing gap from reconvergence. The analyzer will not compare different
`stream_start_us` values and reports `null`, not zero, when there is no
comparable data. Records more than 10 seconds apart are rejected rather than
treated as simultaneous. If one bridge is a straggler, the analyzer keeps the
largest coherent subset and reports excluded bridges as paired ID/name objects
instead of discarding every other zone. `bridges_never_compared` makes a
persistently late zone—or a reconnected zone on a different stream
timestamp—visible even when the retained subset has low skew.

**Buffer status** (ring buffer fill level):
```
[buffer] fill=2412 target=2400 drift=+1.2ppm write_pos=142880523456 read_pos=142880521056
```

| Metric | Meaning |
|--------|---------|
| `fill` | Samples buffered (write position - read position) |
| `target` | Configured playout delay target (`--buffer-ms` converted to samples) |
| `drift` | Estimated clock drift between Sendspin and PTP in ppm |

During PTP clock warmup, the buffer line shows:
```
[buffer] writing at N samples (read_pos not yet available)
```

## Troubleshooting

| Symptom | Cause | Fix |
|---------|-------|-----|
| `clock unavailable, can't transmit` | Statime not running, not synced, or no PTP master on network | Check `docker compose logs statime`. Ensure DANTE hardware is on the network as PTP master. |
| `no active DANTE subscriber` | No DANTE receiver subscribed to this bridge | Use Dante Controller or `netaudio subscription add` to route channels |
| `rejecting stream: codec 'flac'` | Sendspin source sending FLAC (not yet supported) | Configure source to send PCM. Bridge supports PCM 16/24-bit only. |
| `rejecting stream: sample rate` | Source not at 48kHz | Configure source for 48kHz output |
| `connection failed ... retrying` | Sendspin server not reachable | Check URL, ensure Music Assistant is running |
| `session ended with error ... reconnecting` | Sendspin server restarted or network glitch | Normal — bridge auto-reconnects in 2 seconds |
| Bridge not appearing in Dante Controller or `netaudio`, and startup logs an address outside your DANTE network | Auto-detection may have picked the wrong interface — mDNS is only answered on that interface and advertises its address | Set `INFERNO_BIND_IP` to your DANTE-facing interface name or IPv4 address (add-on: `dante_bind`), with PTP on the same NIC; link-local addresses are valid on link-local DANTE networks |
| Bridge devices not appearing in `netaudio` | mDNS not reaching the network | Ensure host networking mode, check firewall for UDP 5353 |
| Bridge not appearing, but another DANTE device has the same name | mDNS hostname collision — the bridge name becomes the DANTE hostname | Give the bridge a unique `--name` |
| `interface 'x' does not exist in this container` from statime | `PTP_INTERFACE` points at a NIC the container cannot see | Set `PTP_INTERFACE` to a listed interface and confirm host networking |
| Multiple bridges failing at startup | TMPDIR collision or missing PROCESS_ID/ALT_PORT | Ensure each bridge has unique TMPDIR subdir, PROCESS_ID, and ALT_PORT |

## Further Documentation

- **[DESIGN.md](DESIGN.md)** — architecture deep-dive, clock model, state machine, sample format details, lessons learned
- **[TESTING.md](TESTING.md)** — E2E test infrastructure, Docker test environments, running tests

## Credits

This project builds on the work of several open source projects:

- **[Inferno](https://gitlab.com/lumifaza/inferno)** by Teodor Woźniak — unofficial implementation of the DANTE protocol in Rust. spin2dante uses inferno_aoip as its DANTE engine.
- **[sendspin-rs](https://github.com/Sendspin/sendspin-rs)** — Rust implementation of the Sendspin protocol, used for receiving audio streams.
- **[Sendspin](https://www.sendspin-audio.com/)** by the [Open Home Foundation](https://www.openhomefoundation.org/) — the synchronized audio streaming protocol.
- **[Music Assistant](https://www.music-assistant.io/)** — the music streaming platform this project primarily integrates with.
- **[Statime](https://github.com/pendulum-project/statime)** by [Trifecta Tech Foundation](https://trifectatech.org/) / Pendulum Project — PTP (Precision Time Protocol) clock synchronization daemon.

## Legal

Dante uses technology patented by [Audinate](https://www.audinate.com/). This source code may use these patents too. Consult a lawyer if you want to make money from it or distribute binaries in a region where software patents apply.

This project makes no claim to be either authorized or approved by Audinate. The DANTE protocol implementation is provided by [Inferno](https://gitlab.com/lumifaza/inferno), an unofficial and independent implementation.

Dante is a trademark of Audinate Pty Ltd.

## License

Dual licensed under [GPLv3-or-later](https://www.gnu.org/licenses/gpl-3.0.html) and [AGPLv3-or-later](https://www.gnu.org/licenses/agpl-3.0.html). This matches the license of [inferno_aoip](https://gitlab.com/lumifaza/inferno), which spin2dante depends on as a library.
