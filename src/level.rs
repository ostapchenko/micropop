//! How loud the microphone is right now, for showing that it hears something.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// Quieter than this counts as silence, in decibels below the loudest possible.
const SILENCE: f32 = -52.0;
/// Speech this loud fills the display.
const LOUD: f32 = -14.0;

/// The loudest sound since it was last taken, from 0 for silence to 1. Clones share it.
#[derive(Debug, Clone, Default)]
pub struct Level(Arc<AtomicU32>);

impl Level {
    /// Takes in a piece of audio, as numbers between -1 and 1. Never waits.
    pub fn hear(&self, samples: &[f32]) {
        // Between 0 and 1 the bits of numbers are in the same order as the numbers.
        self.0
            .fetch_max(loudness(samples).to_bits(), Ordering::Relaxed);
    }

    /// The loudest since the last call, which starts afresh.
    #[must_use]
    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Ordering::Relaxed))
    }
}

/// How loud these samples sound. The ear, like decibels, hears ratios.
#[expect(clippy::cast_precision_loss, reason = "a few thousand samples at most")]
fn loudness(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let power = samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32;
    let decibels = 10.0 * power.log10();
    let share = (decibels - SILENCE) / (LOUD - SILENCE);
    // A broken device could deliver this.
    if share.is_nan() {
        return 0.0;
    }
    share.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_zero_and_loud_speech_is_one() {
        for quiet in [&[][..], &[0.0; 100], &[0.001; 100], &[f32::NAN; 3]] {
            assert!(loudness(quiet) <= 0.0, "{quiet:?}");
        }
        assert!(loudness(&[0.5; 100]) >= 1.0);
        let speech = loudness(&[0.03; 100]);
        assert!((0.3..0.8).contains(&speech), "{speech}");
    }

    #[test]
    fn the_loudest_since_the_last_time_is_taken_once() {
        let level = Level::default();
        let microphone = level.clone();
        microphone.hear(&[0.5; 10]);
        microphone.hear(&[0.0; 10]);
        assert!(level.take() >= 1.0);
        assert!(level.take() <= 0.0);
    }
}
