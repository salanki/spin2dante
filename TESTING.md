# Testing Guide

All testing runs in Docker containers — no local Rust toolchain, ALSA, or PTP daemon required.

## Prerequisites

- Docker with BuildKit (Docker Desktop or `docker buildx`)
- The [inferno](https://github.com/salanki/inferno) repo cloned alongside this repo with submodules initialized:
  ```
  your-workspace/
  ├── inferno/          # git clone + git submodule update --init --recursive
  └── spin2dante/       # this repo
  ```
  Override the inferno location with `INFERNO_DIR` if it's elsewhere:
  ```sh
  make test INFERNO_DIR=/path/to/inferno
  ```

## Music Assistant Test Server

For manual bridge testing against a real Music Assistant instance, a standalone
Docker setup is provided in `test/music_assistant/`.

Why this setup:
- Runs entirely in Docker, with no host package installs
- Uses `network_mode: host`, which is the simplest option for player discovery
- Keeps persistent MA state in `test/music_assistant/data/`
- Optionally mounts `test/music_assistant/media/` read-only at `/media`

Start it:
```sh
make ma-up
```

Stop it:
```sh
make ma-down
```

Tail logs:
```sh
make ma-logs
```

Then open Music Assistant at:
```text
http://localhost:8095
```

Notes:
- The first start may take a bit while the image is pulled and the server initializes.
- If you want MA to see local test files, place them under `test/music_assistant/media/`
  and add that folder as a local filesystem provider from the MA UI.
- By default, the compose file uses the official published image
  `ghcr.io/music-assistant/server:latest`.
- The helper scripts intentionally use a clean temporary Docker config at
  `/tmp/music-assistant-docker-config`. This avoids stale `ghcr.io` credentials
  in `~/.docker/config.json` causing GHCR pulls to fail.

## Quick Start

```sh
# Fast offline analyzer tests (no Docker required)
make test-analyzer

# Deterministic clock-drift correction through real PTP and DANTE capture
make test-drift

# Single-stream E2E test (1 bridge, 1 receiver)
make test

# Multi-stream E2E test (4 bridges in one Sendspin group, 4 receivers)
make test-multi

# Sync verification (2 bridges → 1 shared receiver, 4 channels)
make test-sync-verify

# Volume control E2E test (verify gain at 50% reduces amplitude)
make test-volume

# Interactive Music Assistant test (2 bridges, manual playback)
make test-ma-interactive

# Override inferno location if needed
make test INFERNO_DIR=/path/to/inferno
```

The Makefile handles building the bridge image, the inferno2pipe image (with submodule init), the Music Assistant helper workflow, and the docker-compose based test runs.

## Native AES67

Run `make test-aes67 INFERNO_DIR=../inferno-aes67` with the local
Inferno checkout containing the pinned commit. Once the commit is
available remotely, `make test-aes67` fetches it directly. The Docker
runner compiles first, then runs the tests with networking disabled
except for loopback. Cargo downloads and build products are cached under
`$XDG_CACHE_HOME/spin2dante-aes67` (default `~/.cache/spin2dante-aes67`).

`cargo test` checks CLI validation, SDP, stable SSRC, sequence and timestamp
wrap, clock jumps, sample bytes and failed UDP sends. Run
`bash tests/addon-aes67.sh` with Bash and jq to exercise the app launcher
with stub processes. The Inferno fork also has a mixed-output test in
`cargo test -p inferno_aoip --lib` that compares 32-frame Dante datagrams
with the 48-frame callback, including missing samples and clock steps.

For a local unpublished Inferno revision, use a sibling Git checkout at
the pinned commit. This scopes Git's URL substitution to a single build.

```bash
CARGO_NET_GIT_FETCH_WITH_CLI=true GIT_CONFIG_COUNT=1 \
  GIT_CONFIG_KEY_0="url.file://$(realpath ../inferno-aes67).insteadOf" \
  GIT_CONFIG_VALUE_0=https://github.com/salanki/inferno.git cargo test
cargo tree --offline -i usrvclock
```

Run `cargo test --offline --test aes67_loopback -- --ignored` inside an
isolated Linux network namespace with loopback enabled and UDP 5004 free.
The test starts the real binary, including Dante discovery and control
listeners. CI runs it separately with network isolation. A synthetic
usrvclock server and a Sendspin WebSocket peer exercise scheduled playback
without a Dante subscription. The test checks 500 consecutive RTP packets,
all 4,800 signed stereo frames in order and silence on both sides. A second
run enables bridge volume with 2,000 ms of send-ahead and queues one second
of PCM. It sends volume, mute, unmute and restore commands without sending
further audio. Each target must appear on both channels within 100 one-ms
packets, including the 20 ms ramp and local scheduling jitter. Hardware
clock lock, speaker output and multi-room sync require separate live tests.

## Audio Artifact Analyzer (`make test-analyzer`)

`test/common/audio_artifact_analyzer.py` compares an interleaved signed-i32
capture with the deterministic reference and reports local discontinuities
instead of reducing the whole capture to pass/fail after the first differing
sample. It classifies:

- `zero_gap`: zero frames inserted into the capture
- `duplicate`: one or more repetitions of the preceding capture frame
- `insertion`: other extra capture frames
- `drop`: reference frames absent from the capture
- `mutation`: samples that differ without a nearby timing re-alignment
- `desync`: a larger mixed disturbance followed by successful re-acquisition

The analyzer searches up to 64 frames for a re-alignment and requires eight
following frames to match, avoiding false classification from a single
coincidental sample. If that local search fails, it performs one sparse,
long-range re-acquisition instead of scanning a permanently shifted tail one
frame at a time. Its JSON result includes event locations and durations, frame
totals by kind, the largest correction, and the largest boundary discontinuity
normalized to signed-i32 full scale.

The default quality gate permits a one-frame duplicate or drop, representing
the smallest possible discrete correction. It rejects zero-fill, arbitrary
sample mutation, and any timing correction longer than one frame. Override the
size threshold with `--allowed-event-frames`.

```sh
python3 test/common/audio_artifact_analyzer.py \
  --reference test-shared/reference_capture.raw \
  --capture test-shared/capture.raw \
  --json
```

The command exits nonzero when the capture violates the quality gate, so it can
be added to an E2E validator. The unit suite includes a regression fixture for
the former anchor-shift behavior: inserting 12 zero frames is classified as a
0.25 ms `zero_gap` and rejected. This makes that audible-risk behavior
measurable without listening.

References must contain complete interleaved frames. A partial trailing capture
frame is ignored because live `inferno2pipe` snapshots can occur between sample
writes and that incomplete frame contains no analyzable audio.

Like the existing bit-perfect comparator, analysis starts at the first exact
alignment window. An artifact before that window or in an unmatched trailing
suffix is outside the analyzed interval.

The bit-perfect comparator reports both the overall frame match ratio and the
longest contiguous exact run. Its gate passes when that longest run meets
`--min-run-seconds` and the overall match ratio meets
`--min-match-ratio` (default `0.99`). A short capture-path mutation is still
reported, but no longer erases evidence of the valid audio before or after it;
a badly degraded capture cannot pass on one clean window alone.

The single-stream and multi-stream E2E validators also run the artifact
analyzer as a diagnostic and preserve its JSON output. The comparator remains
the primary gate; analyzer output attributes any mismatch to classified
single-frame timing corrections or to unsafe/unclassified transport artifacts.
Analyzer or diagnostic-summary failures are reported but cannot override the
comparator's exit status.

The same target also tests `test/common/sync_log_analyzer.py`. This separate
log analyzer consumes attributed `[sync]` records, groups only bridges with the
same nonzero `stream_start_us`, and compares their current
`playout_offset_frames` values in stream-relative 120-second windows by
default. Comparisons use the largest subset whose records span no more than 10
seconds; stragglers are excluded and reported rather than invalidating the
whole window. Its JSON output includes:

- the maximum pairwise skew and affected bridge IDs/names;
- median and p95 skew in frames and milliseconds;
- per-stream growing/stable/reconverging classification using first/last-third
  medians and a 1 ms threshold;
- maximum queue/drop/trim/rebuffer/skipped-check counters.
- total, valid, and skipped sync-record counts, fully rejected windows, partial
  windows, paired excluded bridge identities/counts, and every valid bridge
  that never participated in a comparison.

Run it against a saved log with:

```bash
python3 test/common/sync_log_analyzer.py spin2dante.log
```

If no two records can be compared, skew values are `null`; zero means
comparable bridges had an equal key.

## Deterministic Drift Correction (`make test-drift`)

This test exercises the production bridge and DANTE transmit/receive path,
rather than calling the correction helper in isolation:

- A custom Sendspin server responds to the normal clock-sync exchange but runs
  its advertised clock at `-250 ppm`.
- The server emits deterministic 24-bit stereo PCM and a matching signed-i32
  reference.
- The real bridge is clocked by the test PTPv2 follower and sends through
  Inferno/DANTE to `inferno2pipe`.
- After discovery and subscription, the validator signals the source to start
  a deterministic 35-second capture window, parses the bridge's cumulative
  correction metrics, and runs the artifact analyzer.

The bridge uses sendspin-rs `CorrectionPlanner` for its deadband, hysteresis,
reanchor decision, and correction cadence. It applies that plan to complete
stereo frames in the pending audio: a slow source timeline repeats the
preceding frame, while a fast source timeline drops a frame. Each applied
correction moves the scheduler anchor by the same single-frame amount, so
future chunks remain contiguous instead of exposing unwritten ring-buffer
samples as silence.

Drift measurements use a three-sample median before reaching the planner. This
rejects a one-tick PTP/read-position outlier without hiding sustained drift.
Planner cadence changes in the same direction preserve the correction
counter's progress.

The periodic `[sync]` log reports cumulative frame counts:
`drift_corrections` is the total number of corrected frames,
`drift_inserted_frames` counts repeated frames, and
`drift_dropped_frames` counts removed frames. These are process-lifetime
counters, not correction-check counts.

The deterministic test settings are:

| Setting | Value |
|---|---:|
| Sendspin clock skew | `-250 ppm` |
| `--buffer-ms` | `5` |
| `--server-buffer-ms` | `2000` |
| `--drift-threshold-ms` | `1` |
| `--drift-check-interval-ms` | `250` |
| `--max-correction-samples-per-tick` | `12` |
| Capture interval | `35 s` |

The drift test enables bridge volume at unity. Its source waits for scheduled
PCM to play before sending `stream/end`, which clears the ring. The validator
excludes trailing idle silence recorded while waiting for final counters.
Every gap inside the signal remains in the analysis.

The correction-specific gate requires observed single-frame duplicates, no
wrong-direction corrections, no multi-frame duplicate/drop/insertion event,
and no 12-frame zero gap associated with the old anchor shift. The analyzer
also reports the stricter full-capture quality result. On an overloaded Docker
host, Inferno may log `tx lag ... dropout occurs!` and create unrelated,
usually isolated capture gaps; these remain visible in the JSON report but do
not masquerade as bridge correction failures.

Detailed results are written to `/shared/drift_analysis.json` in the Compose
`shared` volume. Preserve a failed run for inspection by avoiding
`make clean`; `make test-drift` removes containers but not the volume.
Compose is instructed to return the validator container's exit code explicitly,
and the finite test source closes its listener but remains alive until teardown.
This prevents a dependency exit from masking or interrupting validation.

A passing run observes isolated one-frame duplicates for the deliberately slow
clock, no wrong-direction drops, and no batched zero gap. Exact event counts
depend on startup timing and host scheduling; inspect
`/shared/drift_analysis.json` for the measurements from the current run.

The netaudio-based validators use `python:3.13-slim`. Netaudio publishes a
compatible manylinux wheel, but no musllinux wheel for Python 3.13; Alpine
therefore attempts a source build and requires a Rust toolchain. A newer Alpine
base does not remove that packaging distinction.

## Interactive Music Assistant Test (`make test-ma-interactive`)

For manual testing against a real Music Assistant instance. Two bridges appear as players in MA; you control playback from the MA UI.

### Prerequisites

Music Assistant must be running on the host (`make ma-up`).

### What it runs

- 2 bridges (Bridge1, Bridge2) connected to MA via host gateway
- 3 DANTE receivers:
  - **rx1** — captures Bridge1's stereo output → `output/bridge1.raw`
  - **rx2** — captures Bridge2's stereo output → `output/bridge2.raw`
  - **rxsync** — captures BOTH bridges into one 4-channel file → `output/sync.raw` (Bridge1 on ch 01-02, Bridge2 on ch 03-04)
- A monitor that subscribes all receivers and reports:
  - Live ASCII waveform for each bridge
  - Bit-perfect sync comparison from the shared 4-channel capture (compares ch 01 vs ch 03)

### Usage

1. `make ma-up` — start Music Assistant
2. `make test-ma-interactive` — start bridges and receivers
3. Open MA at `http://localhost:8095`, select Bridge1 and Bridge2 as players, group them
4. Play music — the monitor shows live waveforms and sync status
5. Ctrl-C to stop and see final waveform analysis

### Output files

Convert captures to WAV for listening:
```sh
sox --no-dither -t raw -e signed-integer -b 32 -c 2 -r 48000 output/bridge1.raw -b 24 output/bridge1.wav
sox --no-dither -t raw -e signed-integer -b 32 -c 2 -r 48000 output/bridge2.raw -b 24 output/bridge2.wav
```

## Test Architecture

Seven Docker containers on a shared bridge network (single-stream test):

```
┌──────────────┐  ┌──────────────┐  ┌──────────────────┐  ┌───────────────┐
│ ptp-master   │  │ ptp-follower │  │ sendspin_source   │  │ control_and_  │
│ (PTPv2 ref)  │→ │ usrvclock     │  │ deterministic     │  │ test          │
│              │  │ exporter      │  │ 16-bit reference  │  │ (netaudio +   │
└──────────────┘  └──────┬───────┘  │ WAV via WS        │  │ overlap check)│
                         │          └────────┬─────────┘  └───────┬───────┘
                         │                   │ WebSocket           │ netaudio
                         │    ┌──────────────▼───────────┐         │ subscription
                         ├───→│     bridge               │         │
                         │    │  (spin2dante)            │◄────────┘
                         │    │  DANTE TX: "SSBridge"    │
                         │    └──────────────┬───────────┘
                         │                   │ DANTE multicast UDP
                         │    ┌──────────────▼───────────┐
                         └───→│     i2pipe               │
                              │  (inferno2pipe)          │
                              │  captures to .raw file   │
                              └──────────────────────────┘
```

### Container Details

| Container | Image | Role |
|-----------|-------|------|
| `init` | `alpine:3` | Clears the shared volume before each run |
| `ptp-master` | Built from `statime/` | PTPv2 clock master (reference clock) |
| `ptp-follower` | Built from `statime/` | PTPv2 clock follower — syncs to master, exports usrvclock |
| `sendspin_source` | `python:3.13-alpine` + `pip install sendspin` | Generates a deterministic 30s 16-bit stereo reference WAV and matching capture-domain raw reference, serves the WAV via `sendspin serve` on port 8927 |
| `bridge` | Built from this repo's `Dockerfile` | The bridge under test. Connects to sendspin_source, transmits as DANTE device "SSBridge" |
| `i2pipe` | `inferno_aoip:alpine-i2pipe` (pre-built) | DANTE receiver. Captures audio to `/shared/capture.raw` |
| `control_and_test` | `python:3.13-alpine` + `netaudio` | Orchestrator: discovers DANTE devices, creates subscriptions, validates captured audio |

## Critical: The usrvclock TMPDIR Gotcha

The Statime PTP follower exports clock overlays via Unix datagram sockets (usrvclock protocol). The server creates a socket at `/shared/usrvclock`. Each client (bridge, i2pipe) creates a response socket in `$TMPDIR`. The server sends clock overlays back to these client sockets.

**The client TMPDIR must be on the shared Docker volume.** If TMPDIR is `/tmp` (container-local), the PTP follower container can't reach the client sockets and you get:

```
ptp-follower  | sendto failed: No such file or directory
bridge        | clock unavailable, can't transmit. is the PTP daemon running?
```

Fix: set `TMPDIR=/shared/tmp_<container>` and `mkdir -p` it before starting the process. Each container needs a unique TMPDIR subdirectory to avoid socket name collisions.

```yaml
# docker-compose.yml
bridge:
  environment:
    TMPDIR: /shared/tmp_bridge
  entrypoint: ["/bin/sh", "-c"]
  command: ["mkdir -p /shared/tmp_bridge && exec spin2dante ..."]
```

## Critical: inferno2pipe Image Must Be Pre-Built

The `i2pipe` service uses `image: inferno_aoip:alpine-i2pipe` (not `build:`). This is because the inferno Dockerfile expects the full inferno repo as build context with submodules initialized, which docker-compose can't reliably do with a cross-repo context path.

Build it manually before running tests:
```sh
cd ../inferno
git submodule update --init --recursive
docker build -f Dockerfile.alpine-i2pipe -t inferno_aoip:alpine-i2pipe .
```

If you see this error, you forgot submodules:
```
failed to read `/build/searchfire/Cargo.toml`: No such file or directory
```

## Startup Timing

The containers start in dependency order, but some take time to initialize:

1. **sendspin_source** (~5-10s): generates the deterministic reference WAV + `/shared/reference_capture.raw`, then starts sendspin server (pip install happens at image build time)
2. **bridge** retries connection every 2s until sendspin_source is ready
3. **i2pipe** sleeps 5s before starting (gives bridge time to register as DANTE device)
4. **FlowsTransmitter** may log "clock unavailable" for ~10-20s until it receives its first PTP overlay
5. **control_and_test** waits up to 90s for both DANTE devices to appear via mDNS

Total time from `docker compose up` to audio flowing: ~30-40s.

## DANTE Device Discovery and Subscriptions

The `control_and_test` container uses [netaudio](https://pypi.org/project/netaudio/) to discover and connect DANTE devices.

The bridge's DANTE device name includes a random suffix based on its MAC/IP (e.g., "SSBridge ac150004"). The test script extracts this dynamically:

```sh
bridge_name=$(netaudio device list | grep "SSBridge" | awk '{print $1, $2}')
netaudio subscription add --tx "01@${bridge_name}" --rx "01@i2pipe"
```

The `netaudio subscription add` syntax is `--tx "channel@device" --rx "channel@device"`. Channel names are "01", "02" (factory names from inferno).

## Inspecting Test Results

### During a run
```sh
# All logs interleaved
docker compose logs -f

# Just the bridge
docker compose logs -f bridge

# Just control output
docker compose logs control_and_test
```

### Key log lines to look for

**Success indicators:**
```
bridge  | connected to Sendspin server
bridge  | stream start: codec=pcm rate=48000 ch=2 bits=24
bridge  | starting FlowsTransmitter (start_time=0)
bridge  | prebuffer complete (240 samples written), fill=..., now transmitting
bridge  | [buffer] fill=... target=240 ...

control_and_test | [capture.raw] bit-perfect overlap found
control_and_test | Capture file size OK
```

**Failure indicators:**
```
bridge  | clock unavailable, can't transmit     # Normal at startup, bad if persistent
bridge  | rejecting stream: ...                  # Format mismatch
ptp-follower | sendto failed                     # TMPDIR not on shared volume
control_and_test | TIMEOUT: devices not found    # Network or startup issue
control_and_test | no exact alignment window found  # audio missing or corrupted
```

### Capture file format

`/shared/capture.raw` is written by inferno2pipe:
- Format: signed 32-bit integer, native endian (little-endian on x86)
- Layout: interleaved stereo (L0 R0 L1 R1 ...)
- Sample rate: 48000 Hz
- Inferno's internal format: 24-bit value in **upper 24 bits** of i32

Convert to WAV for listening:
```sh
docker run --rm -v $(pwd)/../test-shared:/shared alpine:3 sh -c "
  apk add sox &&
  sox --no-dither -t raw -e signed-integer -b 32 -c 2 -r 48000 \
    /shared/capture.raw /shared/capture.wav
"
```

## Running Tests Manually (Step by Step)

Useful for debugging when `docker compose up` doesn't give you enough control:

```sh
cd test

# 1. Start infrastructure
docker compose up -d init ptp-master ptp-follower sendspin_source

# 2. Wait for sendspin to be ready (~20s)
sleep 20
docker compose logs sendspin_source | tail -5

# 3. Start the bridge
docker compose up -d bridge

# 4. Wait for bridge to connect and start DANTE device (~15s)
sleep 15
docker compose logs bridge | tail -20

# 5. Start i2pipe
docker compose up -d i2pipe

# 6. Start test orchestrator
docker compose up control_and_test

# 7. Check bridge metrics while running
docker compose logs bridge | grep "\[buffer\]"

# 8. Clean up
docker compose down --remove-orphans
```

## Rebuilding After Code Changes

```sh
# Rebuild just the bridge image (uses Docker cache for dependencies)
cd ..
docker build -t spin2dante .

# Then re-run tests
cd test
docker compose down --remove-orphans
docker compose up --build
```

The `--build` flag rebuilds changed images. The bridge Dockerfile doesn't cache Cargo dependencies between builds (no separate dep-fetch layer), so a full rebuild takes ~2 minutes.

## Multi-Stream Test (`make test-multi`)

Tests 4 bridge instances all connected to the same Sendspin server, simulating a real multi-room deployment where all zones play the same stream in sync. Bridges start at staggered times to validate sync across different join times:

- SS01, SS02: start immediately
- SS03: starts after 1 second
- SS04: starts after 7 seconds

### What it does

- 1 Sendspin server serving the deterministic reference signal
- 4 bridge containers (SS01–SS04), each a separate DANTE TX device, staggered startup
- 4 i2pipe containers (rx01–rx04), each capturing one bridge's output
- 1 control container that creates all 8 subscriptions and analyzes results

### What it measures

1. **Bit-perfect overlap**: Each capture is aligned against the shared reference signal and must contain one continuous exact match region
2. **Anchor sync (sync_key)**: Each bridge writes a `sync_key` file at anchor time. The sync_key is `anchor_ring_pos - anchor_server_us * SAMPLE_RATE / 1M` — a value that should be identical across all bridges if their PTP and ClockSync are consistent. The test reads these files and checks that the spread is < 48 samples (< 1ms). This is the **primary** sync metric.
3. **Capture end-alignment** (informational): Compares alignment offsets across captures. This metric includes subscription timing differences and is **not** used for pass/fail.

```
Sync-key spread: 3 samples (0.06ms)
ANCHOR SYNC: GOOD (< 1ms)
```

Sync pass/fail:
- **PASS**: sync_key spread < 48 samples (< 1ms)
- **FAIL**: spread >= 48 samples or insufficient data

### Resource requirements

13 containers total (4 bridges + 4 receivers + init + ptp-master + ptp-follower + source + control). Each inferno DeviceServer uses a real-time thread. Expect:
- ~1-2GB RAM
- Significant CPU during startup (all containers building/initializing in parallel)
- ~3-4 minutes total runtime (builds + discovery timeout + 20s recording)

### Container naming

The test harness uses explicit `INFERNO_DEVICE_ID` values (not `PROCESS_ID`/`ALT_PORT`) because all containers are on a Docker bridge network with unique IPs, unlike production where all bridges share the host IP. This is a harness-specific shortcut.
- Bridge IDs: `0000000000000101` through `0000000000000104`
- Receiver IDs: `0000000000000201` through `0000000000000204`

## Sync Verification Test (`docker-compose.sync-verify.yml`)

The test routes two bridges to one four-channel i2pipe receiver. The first
uses bridge volume at 100% and feeds channels 1–2. The second starts five
seconds later in passthrough mode and feeds channels 3–4. The test source
pins Sendspin CLI 7.5.0 for the `client/hello` handshake used by sendspin-rs
0.2. Rejecting silent captures prevents a failed handshake from passing the
sample comparison.

### What it measures

Searches for a bit-perfect match between Bridge1's left channel and Bridge2's left channel at various sample offsets. If a perfect match is found, reports the offset magnitude. This is a **timing test** — it verifies that both bridges output the same audio at the same PTP instant. It does not test stereo channel integrity separately.

### Pass criteria

Offset magnitude < 48 samples (< 1ms), with 100% bit-perfect match at the verified offset.

### Typical result

```
Best shift: -5 samples (-0.10ms), 10000/10000 matches
Full verification: 239995/239995 (100.0000%)
SYNC: PASS — 5 samples (0.10ms) offset, bit-perfect
```

### Why this test exists

Earlier measurements using separate capture files per bridge showed 14-38ms apparent offsets, which turned out to be measurement artifacts from different subscription timing and file-growth races. The single-receiver method was created to eliminate these artifacts and measure the true DANTE output alignment.

## PTP Clock Architecture (all tests)

All tests use real PTPv2 clock synchronization via two Statime instances:

```
┌────────────────────┐
│  Statime PTPv2     │ ← PTP master (clock reference)
│  MASTER            │    Does NOT export usrvclock
└────────┬───────────┘
         │ PTP sync messages (multicast)
         ▼
┌────────────────────┐
│  Statime PTPv2     │ ← PTP follower (syncs to master)
│  FOLLOWER          │    EXPORTS usrvclock overlays
└────────┬───────────┘
         │ usrvclock (Unix datagram socket)
         ▼
┌────────────────────┐     ┌──────────────────┐
│  spin2dante bridge │ ──→ │ inferno2pipe     │
│  (DANTE TX)        │     │ (DANTE RX)       │
└────────────────────┘     └──────────────────┘
         ↑                          ↑
         └──── both read from ──────┘
               /shared/usrvclock
```

### Why master + follower

Only PTP **followers** export usrvclock overlays. A master doesn't adjust its clock, so the overlay export callback never fires. The follower syncs to the master and exports overlays that inferno reads.

### Auto-realignment

The bridge starts writing at local-domain position 0. When the PTP clock warms up and the FlowsTransmitter starts reading at PTP-domain positions (~140 billion), the bridge detects the misalignment (write_pos and read_pos more than ring buffer size apart) and calls `snap_to_live()` to realign write_pos to the PTP domain.

### Config files

- `statime/statime-ptpv2-master.toml` — PTPv2 master, no usrvclock export
- `statime/statime-ptpv2-follower.toml` — PTPv2 follower, exports usrvclock

### Timing notes

The follower needs ~10-15s to sync with the master and start exporting overlays. The bridge auto-realigns once the clock becomes available — no manual timing coordination needed.

## Volume Control Test (`make test-volume`)

After both Dante channels are subscribed, the test sends an eight-second
1 kHz stereo tone, scheduled 400 ms ahead. Four seconds into sending, the
server requests 50% volume. The validator locates the tone in inferno2pipe's
interleaved native i32 capture and aligns it with the command time recorded
by the server.

The bridge must log the command and both channels must fall by 20 ±1 dB.
The validator compares the 100–200 ms windows before and after the command.
The second window falls after the 20 ms ramp while the original full-volume
audio is still buffered. Applying gain at ring write time would fail here.

### Note on the single-stream test

The single-stream E2E test (`make test`) also runs with `--volume-control=bridge` at the default 100% volume. This verifies that enabling bridge volume control at unity gain remains bit-perfect.

## Edge Case Behavior

Tested and validated via `make test-resilience`:

| Scenario | Bridge behavior |
|----------|----------------|
| **Sendspin server disconnects** | Bridge detects disconnect, logs "session ended with error", zeros ring, enters Idle, waits 2s, auto-reconnects. DANTE device stays on network. |
| **Stream seek (StreamClear)** | Stale buffered audio is zeroed from current read position. Bridge enters rebuffer mode, refills jitter buffer with fresh data, then resumes. |
| **Stream ends (StreamEnd)** | Ring zeroed, bridge enters Idle. DANTE device stays on network. |
| **New stream with same format (StreamStart, already Running)** | Stale audio cleared, rebuffer mode, no device restart. |
| **New stream with different format** | Format validated; if supported (PCM 16/24-bit), stream_format updated and enters WaitingForSubscriber. Unsupported formats rejected. Device is NOT restarted. |
| **PTP master disappears** | Statime stops exporting clock overlays. FlowsTransmitter reports "clock unavailable" until PTP master returns. Audio stops but bridge stays alive. |
| **Multiple StreamStart without StreamEnd** | If already Running with same format: clear + rebuffer. Otherwise: enter WaitingForSubscriber. |

## Known Limitations

- **Bit-perfect over overlap, not full-boundary perfection**: The automated check allows an unknown dropped prefix/suffix. It proves the received overlap matches exactly, but it does not require sample 0 of the source to be present.
- **Artifact analysis begins at exact alignment**: The offline artifact analyzer can localize corrections after its first exact 64-frame alignment window. It cannot classify an artifact hidden in an unmatched startup prefix or trailing suffix.
- **Sendspin source is 16-bit**: The `sendspin serve` CLI hardcodes its audio decoder to `s16` (16-bit signed) via PyAV, regardless of the input file's bit depth. A 24-bit WAV is truncated to 16-bit before being sent as "24-bit PCM." The test reference signal is generated at 16-bit to match this reality. True 24-bit end-to-end testing requires a Sendspin server that preserves 24-bit samples.
- **PTP clock warmup**: 10-15s of "clock unavailable" is normal while the Statime follower syncs to the master. The bridge auto-realigns once the clock becomes available.
- **Single-run test audio**: The 30s deterministic reference loops only if sendspin loops it. After 30s, the stream may end.
- **FLAC not testable**: sendspin-rs only has a PCM decoder. FLAC testing requires a custom decoder.
