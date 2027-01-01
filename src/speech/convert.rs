//! Turns captured audio into what speech-to-text takes: 16 kHz mono 16-bit.

use crate::debug::debug_name_only;
use std::f64::consts::{PI, TAU};

const OUTPUT_RATE: u32 = 16_000;
/// 50 ms of output.
const CHUNK: usize = 800;
/// The filter passes this share of the lower sample rate: just under its Nyquist limit.
const PASSBAND: f64 = 0.45;
/// How many zero crossings of the sinc the filter spans on each side.
const ZERO_CROSSINGS: f64 = 16.0;

/// Converts one recording, however it is split into pieces.
pub struct Converter {
    input_rate: u64,
    channels: usize,
    /// The samples of a frame that is not complete yet.
    frame: Vec<f32>,
    /// Mono input still needed, starting at input position `start`.
    mono: Vec<f32>,
    start: u64,
    /// The number of the next output sample.
    next: u64,
    /// Converted samples that don't fill a chunk yet.
    out: Vec<i16>,
    /// The low-pass cutoff, as a share of the input's Nyquist frequency.
    cutoff: f64,
    /// How many input samples the filter reaches on each side.
    reach: u64,
}

debug_name_only!(Converter);

impl Converter {
    /// Converts audio captured at `input_rate` with `channels` interleaved channels.
    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a few hundred samples at most, and positive"
    )]
    pub fn new(input_rate: u32, channels: u16) -> Converter {
        let input_rate = input_rate.max(1);
        let lower_rate = input_rate.min(OUTPUT_RATE);
        let cutoff = 2.0 * PASSBAND * f64::from(lower_rate) / f64::from(input_rate);
        Converter {
            input_rate: u64::from(input_rate),
            channels: usize::from(channels.max(1)),
            frame: Vec::new(),
            mono: Vec::new(),
            start: 0,
            next: 0,
            out: Vec::new(),
            cutoff,
            reach: (ZERO_CROSSINGS / cutoff).ceil() as u64,
        }
    }

    /// Takes in the next samples and returns the chunks they complete.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Vec<i16>> {
        self.mix(samples);
        // An output sample can be made once all the input the filter reaches has arrived.
        let ready = self.end().saturating_sub(self.reach + 1);
        self.resample(ready);
        let mut chunks = Vec::new();
        while self.out.len() >= CHUNK {
            let rest = self.out.split_off(CHUNK);
            chunks.push(std::mem::replace(&mut self.out, rest));
        }
        chunks
    }

    /// Returns what is left, if anything.
    #[must_use]
    pub fn finish(mut self) -> Option<Vec<i16>> {
        self.resample(self.end());
        (!self.out.is_empty()).then_some(self.out)
    }

    /// The input position after the last mono sample.
    fn end(&self) -> u64 {
        self.start + self.mono.len() as u64
    }

    /// Averages the channels of each complete frame.
    #[expect(clippy::cast_precision_loss, reason = "a handful of channels")]
    fn mix(&mut self, samples: &[f32]) {
        for &sample in samples {
            self.frame.push(sample);
            if self.frame.len() == self.channels {
                let sum: f32 = self.frame.iter().sum();
                self.mono.push(sum / self.channels as f32);
                self.frame.clear();
            }
        }
    }

    /// Makes every output sample that falls before input position `limit`.
    fn resample(&mut self, limit: u64) {
        let output_rate = u64::from(OUTPUT_RATE);
        // Whole numbers keep the position exact, so splitting the input changes nothing.
        while self.next * self.input_rate < limit * output_rate {
            let position = self.next * self.input_rate;
            let sample = self.filtered(position / output_rate, position % output_rate);
            self.out.push(sample);
            self.next += 1;
        }
        // Forget the input that no later output sample reaches.
        let needed = (self.next * self.input_rate / output_rate).saturating_sub(self.reach);
        let unused = usize::try_from(needed.saturating_sub(self.start))
            .map_or(self.mono.len(), |unused| unused.min(self.mono.len()));
        self.mono.drain(..unused);
        self.start += unused as u64;
    }

    /// The low-passed signal at input position `whole + fraction / OUTPUT_RATE`,
    /// by a Blackman-windowed sinc. Input before the start or after the end is silence.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "offsets are small, and the result is clamped to the i16 range"
    )]
    fn filtered(&self, whole: u64, fraction: u64) -> i16 {
        let fraction = fraction as f64 / f64::from(OUTPUT_RATE);
        let half_width = self.reach as f64 + 1.0;
        let first = whole.cast_signed() - self.reach.cast_signed();
        let last = (whole + self.reach).cast_signed() + 1;
        let (mut sum, mut weights) = (0.0, 0.0);
        for index in first..=last {
            let distance = (index - whole.cast_signed()) as f64 - fraction;
            if distance.abs() >= half_width {
                continue;
            }
            let angle = PI * self.cutoff * distance;
            let sinc = if angle == 0.0 {
                1.0
            } else {
                angle.sin() / angle
            };
            let turn = distance / half_width;
            let window = 0.42 + 0.5 * (PI * turn).cos() + 0.08 * (TAU * turn).cos();
            let weight = sinc * window;
            weights += weight;
            let sample = u64::try_from(index)
                .ok()
                .and_then(|index| index.checked_sub(self.start))
                .and_then(|offset| self.mono.get(usize::try_from(offset).ok()?));
            sum += weight * f64::from(sample.copied().unwrap_or(0.0));
        }
        // Dividing by the weights keeps a steady signal at its level.
        ((sum / weights).clamp(-1.0, 1.0) * f64::from(i16::MAX)).round() as i16
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[expect(clippy::cast_possible_truncation, reason = "test audio")]
    fn tone(rate: u32, frequency: f64, frames: u32) -> Vec<f32> {
        (0..frames)
            .map(|n| (0.5 * (TAU * frequency * f64::from(n) / f64::from(rate)).sin()) as f32)
            .collect()
    }

    fn convert(rate: u32, channels: u16, pieces: &[&[f32]]) -> Vec<i16> {
        let mut converter = Converter::new(rate, channels);
        let mut out = Vec::new();
        for piece in pieces {
            for chunk in converter.push(piece) {
                assert_eq!(chunk.len(), 800);
                out.extend(chunk);
            }
        }
        out.extend(converter.finish().into_iter().flatten());
        out
    }

    #[test]
    fn one_second_of_any_input_gives_one_second_of_output() {
        for (rate, channels) in [
            (48_000, 2),
            (44_100, 1),
            (24_000, 1),
            (16_000, 1),
            (8_000, 1),
        ] {
            let input = vec![0.25; rate as usize * usize::from(channels)];

            let out = convert(rate, channels, &[&input]);

            assert!(out.len().abs_diff(16_000) <= 1, "{rate}: {}", out.len());
        }
    }

    #[test]
    fn splitting_the_input_anywhere_gives_identical_output() {
        let input = tone(44_100, 440.0, 4_000);
        let whole = convert(44_100, 2, &[&input]);

        for split in [0, 1, 2, 3, 101, 1_999, 3_999, 4_000] {
            let (first, second) = input.split_at(split);
            assert_eq!(convert(44_100, 2, &[first, second]), whole, "{split}");
        }
        let singles: Vec<&[f32]> = input.chunks(1).collect();
        assert_eq!(convert(44_100, 2, &singles), whole);
    }

    #[test]
    fn channels_are_averaged() {
        let input: Vec<f32> = [0.5, -0.5].repeat(16_000);

        let out = convert(16_000, 2, &[&input]);

        assert!(out.iter().all(|&sample| sample == 0));
    }

    #[test]
    fn a_tone_keeps_its_frequency() {
        for rate in [48_000, 44_100, 24_000] {
            let out = convert(rate, 1, &[&tone(rate, 440.0, rate)]);

            let rising = out.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();

            assert!((436..=444).contains(&rising), "{rate}: {rising}");
        }
    }

    /// The root mean square, away from the edges, as a share of full scale.
    fn level(samples: &[i16]) -> f64 {
        let middle = &samples[1_000..samples.len() - 1_000];
        let sum: f64 = middle.iter().map(|&s| f64::from(s).powi(2)).sum();
        (sum / f64::from(u32::try_from(middle.len()).unwrap())).sqrt() / 32_767.0
    }

    #[test]
    fn a_tone_too_high_for_the_output_is_removed() {
        let input = tone(48_000, 10_000.0, 48_000);
        let input_level = 0.5 / 2.0_f64.sqrt();

        let gain = level(&convert(48_000, 1, &[&input])) / input_level;

        assert!(20.0 * gain.log10() <= -30.0, "{}", 20.0 * gain.log10());
    }

    #[test]
    fn a_speech_tone_keeps_its_level() {
        let out = convert(48_000, 1, &[&tone(48_000, 1_000.0, 48_000)]);

        let gain = level(&out) / (0.5 / 2.0_f64.sqrt());

        assert!((0.97..1.03).contains(&gain), "{gain}");
    }

    #[test]
    fn values_beyond_full_scale_clamp() {
        for (value, expected) in [(3.0, i16::MAX), (-3.0, -i16::MAX)] {
            let out = convert(16_000, 1, &[&vec![value; 1_600]]);

            assert_eq!(out[800], expected);
        }
    }
}
