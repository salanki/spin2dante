#!/usr/bin/env python3
"""Check both Dante channels before and shortly after the volume command."""

import array
import json
import math
from pathlib import Path

SAMPLE_RATE = 48_000


def rms(samples):
    return math.sqrt(sum(s * s for s in samples) / len(samples))


def main():
    meta = json.loads(Path("/shared/volume.json").read_text())
    # inferno2pipe writes native-endian interleaved i32, including idle silence.
    samples = array.array("i", Path("/shared/capture.raw").read_bytes())
    first = next((i // 2 for i, sample in enumerate(samples) if sample), None)
    if first is None:
        raise SystemExit("FAIL: no audio captured")
    command = first + round(meta["command_us"] * SAMPLE_RATE / 1_000_000)
    # The tone has 400 ms of lead. Test after the ramp but inside that lead
    # so gain applied at ring write time cannot pass the amplitude check.
    window = SAMPLE_RATE // 10
    if len(samples) < 2 * (command + 2 * window):
        raise SystemExit("FAIL: capture ended before the measurement window")
    expected_db = 40 * (1 - meta["volume"] / 100)
    for ch in range(2):
        def level(start):
            return rms(samples[2 * start + ch:2 * (start + window) + ch:2])

        before = level(command - 2 * window)
        after = level(command + window)
        if min(before, after) < 1:
            raise SystemExit(f"FAIL: missing tone on channel {ch + 1}")
        reduction = 20 * math.log10(before / after)
        print(f"Channel {ch + 1} reduction: {reduction:.2f} dB")
        if abs(reduction - expected_db) > 1:
            raise SystemExit(f"FAIL: expected {expected_db:.1f} ±1 dB")
    print("PASS: both channels reached the expected gain inside the buffered interval")


if __name__ == "__main__":
    main()
