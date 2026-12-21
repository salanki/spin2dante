use std::sync::{atomic::Ordering, Arc};

use atomic::Atomic;
use inferno_aoip::device_server::{Sample, TxSampleProcessor};

use crate::bridge::SAMPLE_RATE;
use crate::state::VolumeState;

const RAMP_DURATION_MS: u32 = 20;

/// dB attenuation at the knee-anchored end of the linear-in-dB taper (see
/// `volume_to_gain`). Not a true floor: below the knee the fade continues
/// past this value down to exact zero.
const TAPER_ANCHOR_DB: f32 = -40.0;
/// Below this fraction of full volume, gain fades linearly to true zero
/// instead of following the dB line (which never reaches silence).
const TAPER_KNEE: f32 = 0.1;

/// Map a 0-100 volume + mute state to a linear gain factor.
///
/// Uses a linear-in-dB (audio) taper so each volume step changes perceived
/// loudness by a constant amount: `dB = 40 * (volume/100 - 1)`, i.e. 0.4 dB
/// per 1% step, unity (exactly 1.0, bit-perfect) at 100%, -20 dB at 50%.
/// Below the 10% knee the gain fades linearly to exact zero at 0%, avoiding
/// an audible cliff between 1% and mute.
///
/// This intentionally replaces `GainControl::gain()`'s `(volume/100)^1.5`
/// perceptual curve, which compressed the audible range into 0-50% and left
/// 50-100% spanning only ~9 dB.
fn volume_to_gain(volume: u8, muted: bool) -> f32 {
    if muted {
        return 0.0;
    }
    let vol = f32::from(volume.min(100)) / 100.0;
    if vol <= 0.0 {
        0.0
    } else if vol < TAPER_KNEE {
        // Linear fade from zero up to the dB line's value at the knee.
        (vol / TAPER_KNEE) * 10f32.powf(TAPER_ANCHOR_DB / 20.0 * (1.0 - TAPER_KNEE))
    } else {
        10f32.powf(TAPER_ANCHOR_DB / 20.0 * (1.0 - vol))
    }
}

/// The control task owns player state, persistence and the dB conversion.
/// Publish a single effective gain so TX never has to combine two updates.
pub(crate) struct BridgeVolume {
    state: VolumeState,
    target: Arc<Atomic<f32>>,
}

impl BridgeVolume {
    pub(crate) fn new(state: VolumeState) -> Self {
        let gain = volume_to_gain(state.volume, state.muted);
        Self {
            state,
            target: Arc::new(Atomic::new(gain)),
        }
    }

    pub(crate) fn state(&self) -> &VolumeState {
        &self.state
    }

    pub(crate) fn set(&mut self, volume: u8, muted: bool) {
        self.state = VolumeState {
            volume: volume.min(100),
            muted,
        };
        self.target
            .store(volume_to_gain(volume, muted), Ordering::Relaxed);
    }

    pub(crate) fn processor(&self) -> TxSampleProcessor {
        let target = self.target.clone();
        let mut gain = TxGain::new(target.load(Ordering::Relaxed));
        Box::new(move |start, _channel, samples| {
            gain.apply(start, samples, target.load(Ordering::Relaxed));
        })
    }
}

const RAMP_FRAMES: usize = (SAMPLE_RATE * RAMP_DURATION_MS / 1000) as usize;
// A flow may trail the current tick by up to 20 ms (960 frames), while
// another has already packed up to 256 frames ahead. Retain both ranges.
const HISTORY: usize = 2048;

/// All channels and subscribers share one gain per absolute sample position.
/// Only the first reader of a new position advances the ramp. Subsequent
/// readers can overlap a packet, read it again, or use another packet size.
struct TxGain {
    history: [f32; HISTORY],
    next: Option<usize>,
    current: f32,
    target: f32,
    step: f32,
    remaining: usize,
}

impl TxGain {
    fn new(gain: f32) -> Self {
        Self {
            history: [gain; HISTORY],
            next: None,
            current: gain,
            target: gain,
            step: 0.0,
            remaining: 0,
        }
    }

    fn apply(&mut self, start: usize, samples: &mut [Sample], target: f32) {
        let next = self.next.unwrap_or(start);
        let end = start.wrapping_add(samples.len());
        let ahead = end.wrapping_sub(next) as isize;
        let behind = next.wrapping_sub(start) as isize;
        if self.next.is_none() || ahead > HISTORY as isize || behind > HISTORY as isize {
            // The first subscriber or a clock discontinuity starts at the
            // latest level. Never leak old unmuted audio after an idle gap.
            *self = Self::new(target);
            self.next = Some(end);
        } else if ahead > 0 {
            self.extend(next, ahead as usize, target);
            self.next = Some(end);
        }

        for (i, sample) in samples.iter_mut().enumerate() {
            let gain = self.history[start.wrapping_add(i) % HISTORY];
            if gain != 1.0 {
                *sample = (f64::from(*sample) * f64::from(gain)) as Sample;
            }
        }
    }

    fn extend(&mut self, start: usize, frames: usize, target: f32) {
        if target != self.target {
            self.target = target;
            self.step = (target - self.current) / RAMP_FRAMES as f32;
            self.remaining = RAMP_FRAMES;
        }
        for offset in 0..frames {
            if self.remaining > 0 {
                self.remaining -= 1;
                self.current = if self.remaining == 0 {
                    self.target
                } else {
                    self.current + self.step
                };
            }
            self.history[start.wrapping_add(offset) % HISTORY] = self.current;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_volume_and_mute_apply_from_the_first_sample() {
        let mut volume = BridgeVolume::new(VolumeState {
            volume: 50,
            muted: false,
        });
        let mut process = volume.processor();
        let mut samples = [10_000, -10_000];
        process(0, 0, &mut samples);
        assert_eq!(samples, [1000, -1000]);
        let mut waiting = volume.processor();
        volume.set(100, true);
        waiting(0, 0, &mut samples);
        assert_eq!(samples, [0; 2]);
    }

    #[test]
    fn full_volume_preserves_every_bit_even_after_a_ramp() {
        let input = [i32::MIN, i32::MAX, -1, 0, 1, 0x7fff_ff01];
        let mut samples = input;
        let mut gain = TxGain::new(1.0);
        gain.apply(0, &mut samples, 1.0);
        assert_eq!(samples, input);
        gain.apply(samples.len(), &mut [1; RAMP_FRAMES], 0.0);
        gain.apply(samples.len() + RAMP_FRAMES, &mut [1; RAMP_FRAMES], 1.0);
        gain.apply(samples.len() + RAMP_FRAMES * 2, &mut samples, 1.0);
        assert_eq!(samples, input);
    }

    #[test]
    fn mute_and_unmute_reach_exact_endpoints_in_twenty_ms() {
        let mut volume = BridgeVolume::new(VolumeState::default());
        let mut process = volume.processor();
        process(usize::MAX, 0, &mut [1]);
        let mut down = [1_000_000; 960];
        volume.set(100, true);
        process(0, 0, &mut down);
        assert!(down[0] < 1_000_000);
        assert!(down.windows(2).all(|pair| pair[0] > pair[1]));
        assert_eq!(down[959], 0);
        volume.set(50, true);
        let mut silent = [i32::MAX; 48];
        process(960, 0, &mut silent);
        assert_eq!(silent, [0; 48]);
        volume.set(50, false);
        let mut up = [1_000_000; 960];
        process(1008, 0, &mut up);
        assert!(up.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(up[959], 100_000);
    }

    #[test]
    fn retarget_mid_ramp_keeps_the_current_level() {
        let mut gain = TxGain::new(1.0);
        gain.apply(usize::MAX, &mut [1], 1.0);
        let mut down = [1_000_000; 480];
        gain.apply(0, &mut down, 0.0);
        let mut up = [1_000_000; 960];
        gain.apply(480, &mut up, 1.0);
        assert!((down[479] - 500_000).abs() < 100);
        assert!((1..600).contains(&(up[0] - down[479])));
        assert_eq!(up[959], 1_000_000);
    }

    #[test]
    fn overlapping_flows_share_gain_even_across_clock_wrap_and_mid_packet_commands() {
        let mut volume = BridgeVolume::new(VolumeState::default());
        let mut process = volume.processor();
        let start = usize::MAX - 23;
        process(start - 1, 0, &mut [1]);
        volume.set(100, true);
        let mut aes = [1_000_000; 96];
        let mut dante = aes;
        let mut right = aes;
        process(start, 0, &mut aes[..48]);
        volume.set(100, false);
        process(start, 1, &mut right[..48]);
        process(start, 0, &mut dante[..32]);
        process(start.wrapping_add(32), 0, &mut dante[32..64]);
        process(start.wrapping_add(48), 0, &mut aes[48..]);
        process(start.wrapping_add(48), 1, &mut right[48..]);
        process(start.wrapping_add(64), 0, &mut dante[64..]);
        assert_eq!(aes, right);
        assert_eq!(aes, dante);
        assert!(aes[47] < aes[46] && aes[47] < aes[48]);
        // A later subscriber can still read the same ramp after TX has advanced.
        process(start.wrapping_add(960), 0, &mut [1; 256]);
        let mut late = [1_000_000; 96];
        process(start, 0, &mut late);
        assert_eq!(late, aes);
    }

    #[test]
    fn discontinuities_discard_stale_gain_and_bound_the_work() {
        let mut gain = TxGain::new(1.0);
        let mut samples = [1; 48];
        gain.apply(0, &mut samples, 1.0);
        gain.apply(1_000_000_000, &mut samples, 0.0);
        assert_eq!(samples, [0; 48]);
        samples.fill(1);
        gain.apply(0, &mut samples, 0.0);
        assert_eq!(samples, [0; 48]);
    }

    // ─── volume_to_gain taper ───────────────────────────────────────

    #[test]
    fn taper_full_volume_is_exact_unity() {
        // Must be exactly 1.0 so the bit-perfect fast path engages.
        assert_eq!(volume_to_gain(100, false).to_bits(), 1.0f32.to_bits());
    }

    #[test]
    fn taper_mute_is_exact_zero() {
        for v in [0, 1, 10, 50, 100] {
            assert_eq!(volume_to_gain(v, true), 0.0);
        }
    }

    #[test]
    fn taper_zero_volume_is_exact_zero() {
        assert_eq!(volume_to_gain(0, false), 0.0);
    }

    #[test]
    fn taper_follows_db_line_above_knee() {
        // dB = 40 * (vol/100 - 1): 50% -> -20 dB, 75% -> -10 dB, 25% -> -30 dB
        let db = |v: u8| 20.0 * volume_to_gain(v, false).log10();
        assert!((db(50) - -20.0).abs() < 0.01, "50% = {} dB", db(50));
        assert!((db(75) - -10.0).abs() < 0.01, "75% = {} dB", db(75));
        assert!((db(25) - -30.0).abs() < 0.01, "25% = {} dB", db(25));
    }

    #[test]
    fn taper_knee_is_continuous() {
        // The fade branch at vol just below the knee must approach the dB
        // line's value at the knee (no discontinuity at 10%).
        let at_knee = volume_to_gain(10, false);
        let expected = 10f32.powf(TAPER_ANCHOR_DB / 20.0 * (1.0 - TAPER_KNEE));
        assert!((at_knee - expected).abs() < 1e-6);
        // 9% is on the fade branch: 0.9 * knee value.
        let below = volume_to_gain(9, false);
        assert!((below - 0.9 * expected).abs() < 1e-6);
    }

    #[test]
    fn taper_is_strictly_monotonic() {
        let mut prev = volume_to_gain(0, false);
        for v in 1..=100u8 {
            let g = volume_to_gain(v, false);
            assert!(g > prev, "not increasing at {v}%: {g} <= {prev}");
            prev = g;
        }
    }
}
