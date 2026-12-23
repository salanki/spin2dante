# Changelog

## sha-3b84157 — 2026-12-23

- Apply bridge volume and mute at transmission for Dante and AES67. The
  20 ms ramp now reaches audio already in the buffer. The default
  `server_buffer_ms` remains 500 ms.

## sha-4a7d7d9 — 2026-12-18

- Add optional per-bridge AES67 output with manual SDP, stereo L24 at
  48 kHz and 1 ms packets. Existing configurations keep Dante-only output.

## sha-250c454 — 2026-12-18

### Fixed
- Running bridges now reconnect automatically after a Statime socket
  replacement. After ten seconds without a valid calibration the bridge
  warns and retries registration. The log also confirms the first clock
  update and recovery. Existing settings and player identities are preserved.

## sha-9924688 — 2026-09-08

### Added
- **Startup logs now show which network interface the bridge bound to.** The
  `starting DANTE device:` line carries `dante_ip=`, whether it came from
  `dante_bind`/`INFERNO_BIND_IP` or auto-detection, and the derived
  `device_id=`. Binding a link-local (`169.254.x.x`) or loopback address now
  logs a warning: every DANTE socket and the mDNS A record use that address, so
  picking the wrong one makes the bridge silently invisible in Dante Controller
  with nothing in the log to explain it.

### Changed
- `dante_bind: auto` now resolves to the default-route interface — the same
  heuristic the statime add-on uses for `ptp_interface`, so both land on the
  same NIC — instead of falling through to inferno's own auto-detection, which
  can pick an interface outside the DANTE network. Set `dante_bind` and statime's
  `ptp_interface` explicitly when DANTE uses a secondary NIC or VLAN.

## sha-ea871b1 — 2026-07-28

### Added
- **Attributed sync diagnostics.** Every periodic `[sync]` record now identifies its source and its position on the shared timeline: `bridge_id`, `bridge_name`, `client_id`, a process-local `session` counter, and `stream_start_us` (the first Sendspin audio timestamp of that session). Alongside them are `playout_offset_frames`/`_us`, `prebuffer_frames`, `drift_since_anchor_frames`/`_us`, `raw_drift_since_anchor_frames`, and `anchor_correction_frames` — the signed correction applied to the current scheduler anchor, which resets with the anchor rather than accumulating for the process lifetime. Drift-correction schedule records carry the same attribution.
- **`playout_offset_frames` — the number to compare between zones.** It is the signed position of the audio at the DANTE read head on the shared Sendspin timeline, and a healthy bridge sits at roughly `-prebuffer_frames`. Subtract simultaneous records from two bridges on the same stream to get their electronic playout skew, whatever each one's `buffer_ms` is set to. `drift_since_anchor_frames` is the correction loop's own input and is held near zero; because chunk targets carry no prebuffer term while its prediction does, two zones at `buffer_ms: 5` and `buffer_ms: 55` both report drift near zero while genuinely playing 50 ms apart. Only the offset shows that.
- `sync_log_interval_seconds` (default `120`, range `5`–`3600`): seconds between INFO-level per-bridge sync summaries.
- **Offline sync-log analyzer.** `test/common/sync_log_analyzer.py` reports maximum/median/p95 pairwise skew from `playout_offset_frames`, the bridge pair at the maximum, per-stream growing/stable/reconverging trend, fault-counter maxima, and `bridges_never_compared`. It only compares records sharing a nonzero `stream_start_us`, rejects records more than 10 seconds apart rather than treating them as simultaneous, and reports `null` rather than `0` when there is nothing comparable. It requires a checkout of the repository — it is not shipped in the App image.

### Changed
- **INFO sync/buffer summaries now default to every 120 seconds instead of every 5.** On a multi-bridge install the old cadence rotated the App's log history in minutes. Summaries are emitted on shared wall-clock slots so records from different bridge processes land close enough together to compare, and the cadence survives track changes and rebuffers. Five-second detail remains available at log level `debug`; `waiting for DANTE subscriber` is rate-limited the same way. Correction start/stop transitions stay immediate at INFO, cadence-only adjustments drop to DEBUG, and warnings and errors are never rate-limited.

## sha-41619e9 — 2026-07-27

### Changed
- **Volume taper reworked — existing volumes/presets need converting.** Bridge-side volume (`volume_control: bridge`) now uses a linear-in-dB (audio) taper — 0.4 dB per 1% step, 100% = full level (still bit-perfect), 50% ≈ −20 dB, smooth fade to true silence below 10% — replacing the old `(volume/100)^1.5` curve that crammed the entire audible range into 0–50% and left 50–100% nearly flat. **A given volume % is now quieter than before** (e.g. 50% went from −9 dB to −20 dB). To keep the same loudness, convert any stored volume — Home Assistant automations, scenes, scripts, MA presets, and the per-bridge saved volume restored at startup — using `new = 100 − 75 × log10(100 / old)` for old ≥ 7, or `new = 631 × (old / 100)^1.5` for old < 7 (below the taper's 10% knee the fade-to-silence region needs the second formula; both agree at old ≈ 6.3 → new = 10; round to nearest):

  | Old | New | Old | New |
  |----:|----:|----:|----:|
  | 100 | 100 | 40 | 70 |
  | 90 | 97 | 30 | 61 |
  | 80 | 93 | 25 | 55 |
  | 75 | 91 | 20 | 48 |
  | 70 | 88 | 15 | 38 |
  | 60 | 83 | 10 | 25 |
  | 50 | 77 | 5 | 7 |

  Mute behavior, the 20 ms anti-click ramp, bit-perfect passthrough at 100% (steady state), and `volume_control: none` mode are unchanged.

## sha-fc118da — 2026-07-27

### Added
- **Gradual clock-drift correction.** The bridge now uses the sendspin-rs correction planner to schedule isolated complete stereo-frame repeats (slow source clock) or drops (fast source clock) instead of shifting the scheduler anchor in place. Each event is a single frame (20.8 µs at 48 kHz) and the planner spreads events over time. This removes the up-to-12-frame zero gap (~0.25 ms waveform discontinuity, a plausible audible pop) that the old anchor shift could expose during correction. Drift measurements pass through a three-sample median filter; ring-scale anomalies and planner reanchor requests still fall back to a full rebuffer for safety.
- Cumulative correction counters (`drift_inserted_frames` / `drift_dropped_frames`) in the periodic `[sync]` log line, with terminal totals logged on stream end — every applied correction is accounted for in the logs.

### Changed
- `max_correction_samples_per_tick` now caps the **average single-frame repeat/drop cadence** per drift-check interval rather than the maximum anchor shift. Set to `0` to disable drift correction entirely (the option schema now allows `0`). `drift_threshold_ms` is unchanged in meaning: correction begins once filtered drift exceeds it. Option descriptions and translations updated to match.
- PCM transport remains bit-exact except for the logged single-frame timing corrections above (and software gain when bridge-side volume is enabled below 100%).
- Lowered the default `server_buffer_ms` from 2000 ms to **500 ms**. `buffer_capacity` also bounds volume/mute control latency — Music Assistant delivers control commands over the same Sendspin connection, *behind* the buffered audio, so worst-case control lag ≈ `server_buffer_ms`. Validated on a live 21-zone deployment: 2000 ms produced ~2.2 s mute/volume lag while 500 ms feels instant, with **zero** late-binary skips at either value (deepest send-ahead observed ~360 ms). 500 ms balances ~2.5× the old 200 ms skip headroom against snappy controls. Raise for more skip tolerance (slower volume); lower for the opposite. (The gain is applied bridge-side at drain, after the pending queue, so the buffer never pre-attenuates audio — the lag is purely the control message queued behind audio in MA.)

## sha-9b05ab9 — 2026-06-22

### Added
- New `server_buffer_ms` option (global, with optional per-bridge override) that sets the Sendspin `buffer_capacity` advertised in the player handshake — the server-side send-ahead credit, i.e. how far ahead Music Assistant may queue audio before it throttles. Default **2000 ms**.

### Changed
- The advertised `buffer_capacity` default is now **2 s**, up from a fixed ~200 ms in code (the design doc had said ~500 ms). spin2dante's previous 200 ms was far thinner than every other real Sendspin client (aiosendspin test client ~694 ms, benchmark client ~1.82 s, sendspin-rs default effectively unbounded), which left it uniquely prone to MA `Late binary … skipping` drops during MA event-loop / writer stalls > 200 ms. `buffer_capacity` is a send-ahead credit, **not** a prebuffer — raising it does not delay playback start or add steady-state latency.
- The pending queue is now bounded by duration (`max_pending_frames`, derived from `server_buffer_ms`) instead of a fixed chunk count, so the larger send-ahead credit cannot overflow it regardless of chunk size. `MAX_PENDING_CHUNKS` remains only as an absolute backstop.
- **The Dante ring buffer is now sized per-bridge from `buffer_ms` + `server_buffer_ms`** (≈ 2× their sum, rounded up to a power of 2, floored at the previous 16384 samples / ~341 ms). The scheduler write horizon and the write/read realignment guard are both keyed off the ring size, so the server's send-ahead lead must fit within one ring; with the old fixed ring a 2 s credit exceeded it and put the bridge into a snap/anchor thrash loop, breaking cross-bridge sync (a fixed ~100 ms inter-bridge offset). Sizing the ring from the credit fixes this. No latency impact (playout stays timestamp-driven); ring RAM scales with the credit (~2 MB/bridge at the 2 s default).

## sha-e1383bf — 2026-06-20

### Changed
- Bridge processes now cap their Tokio runtime to 2 worker threads by default (previously sized to the host CPU count). With one process per bridge this removes heavy thread oversubscription on the audio-bridge node (e.g. 19 bridges × 8 → ~152 worker threads on 8 cores), the overload root cause behind systemic multi-zone `flows_tx` "media clock jumped" dropouts. The timing-critical DANTE TX runs on inferno's own real-time thread, not the Tokio pool, so a small pool is sufficient. Overridable via the `SPIN2DANTE_WORKER_THREADS` environment variable.

## sha-c341162 — 2026-05-17

### Fixed
- Bridge-side volume and mute state now persists across add-on restarts. Previously the bridge always started at 100% unmuted, losing any volume the user had set. State is saved to `/data/volume_state_<id>.json` and restored on startup.

## sha-a03c65e — 2026-05-11

### Added
- Home Assistant add-on option `dante_bind` to bind DANTE and mDNS traffic to a specific interface name or IPv4 address. Use `auto` to keep Inferno's default local-address selection.

## sha-cd19e61 — 2026-05-11

### Added
- Configurable DANTE transmit latency (`--dante-latency` / `dante_latency`). Supported values: 0.5, 1, 2, 5, 10, 20 ms. Default: 10ms. Lower values reduce end-to-end audio delay; the value is advertised to Dante receivers as their minimum playout buffer.

### Fixed
- Bridge now reports current volume and mute state back to Sendspin on connect and after each volume/mute change. Previously the server had no visibility into bridge-side gain state, so Music Assistant could show stale values after a reconnect.

## sha-aa6fc63 — 2026-04-27

### Added
- Optional bridge-side software volume control (`volume_control: bridge`). When enabled, the bridge advertises volume/mute support to Music Assistant and applies click-free 20ms-ramped gain to decoded PCM before writing to the DANTE ring. 100% volume is a true no-op (bit-perfect).
- Optional DANTE subscriber state reporting (`report_dante_subscriber: true`). When enabled and no DANTE receiver is subscribed, the bridge reports `ExternalSource` to Music Assistant so it gracefully removes the player from its group (other members keep playing). Once a receiver subscribes, the player can rejoin.

### Changed
- Upgraded sendspin dependency from 0.1.2 to 0.2.0 for GainControl support.

## sha-c5899ed — 2026-04-20

### Changed
- DANTE TX channels now advertise as "Left" and "Right" instead of generic "TX 1" / "TX 2". Manual renames via Dante Controller still persist and take precedence.

## sha-904a789 — 2026-04-19

### Added
- Periodic clock-drift detection and in-place anchor correction. Once per `drift_check_interval_ms` (default 1000ms), the bridge compares DANTE read position against the Sendspin server clock; when the offset exceeds `drift_threshold_ms` (default 5ms), it shifts the scheduler anchor in place rather than forcing a full rebuffer. Single-tick corrections are capped at `max_correction_samples_per_tick` (default 48 samples / 1ms at 48kHz).
- Lifetime counters in the `[sync]` metrics log line: `drift_corrections`, `rebuffers`, `drift_checks_skipped`. Use these to track how often each bridge self-corrects.
- New add-on options: `drift_threshold_ms`, `drift_check_interval_ms`, `max_correction_samples_per_tick`.
- Warning on add-on start when bridges are configured with mixed `buffer_ms` values, since `buffer_ms` is real playout latency and mismatched values prevent sample alignment between bridges.

### Changed
- `buffer_ms` documented as real playout delay, not just jitter tolerance. Bridges that should stay in sync must share the same `buffer_ms`.
- Default Sendspin WebSocket URL changed to `ws://127.0.0.1:8927/sendspin` for the common same-host Music Assistant setup.

### Fixed
- Docs no longer reference the old 50ms prebuffer default.

## 2026-04-08

### Added
- DANTE routing state now persists across add-on restarts — subscribers no longer need to be re-assigned after an update.

### Changed
- Default prebuffer reduced from 50ms to 5ms for same-host deployments.
