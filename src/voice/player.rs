//! Plays speech while the rest of it is still on its way.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use cpal::SampleFormat;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::services::{Failure, FailureKind};

/// How often the player looks whether everything has been heard.
const CHECK: Duration = Duration::from_millis(50);
/// What the device still has to play once it has taken everything.
const LAST_SOUNDS: Duration = Duration::from_millis(200);
/// How long the device may take to start.
const DEVICE_LIMIT: Duration = Duration::from_secs(2);

/// What the player is given, in order.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Piece {
    /// Mono audio.
    Samples(Vec<i16>),
    /// There is no more; play the rest.
    End,
    /// Be quiet at once.
    Stop,
}

/// Plays audio with this many samples per second. Returns once everything has been heard, or
/// `None` if it was stopped.
pub(super) fn play(pieces: &Receiver<Piece>, rate: u32) -> Option<Result<(), Failure>> {
    let waiting = Arc::new(Mutex::new(VecDeque::new()));
    // The device is left alone until there is something to play.
    let mut stream = None;
    loop {
        match pieces.recv() {
            Ok(Piece::Samples(samples)) => {
                lock(&waiting).extend(samples);
                if stream.is_none() {
                    match start(&waiting, rate) {
                        Ok(started) => stream = Some(started),
                        Err(failure) => return Some(Err(failure)),
                    }
                }
            }
            Ok(Piece::End) => break,
            Ok(Piece::Stop) | Err(_) => return None,
        }
    }
    while !lock(&waiting).is_empty() {
        if stopped(pieces, CHECK) {
            return None;
        }
    }
    (!stopped(pieces, LAST_SOUNDS)).then_some(Ok(()))
}

/// Waits this long. Returns whether the player was stopped meanwhile.
fn stopped(pieces: &Receiver<Piece>, time: Duration) -> bool {
    pieces.recv_timeout(time) != Err(RecvTimeoutError::Timeout)
}

fn lock(waiting: &Mutex<VecDeque<i16>>) -> std::sync::MutexGuard<'_, VecDeque<i16>> {
    // Samples are whole even if another thread panicked.
    waiting.lock().unwrap_or_else(PoisonError::into_inner)
}

fn start(waiting: &Arc<Mutex<VecDeque<i16>>>, rate: u32) -> Result<cpal::Stream, Failure> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(no_sound)?;
    let supported = device.default_output_config().map_err(|_| no_sound())?;
    if supported.sample_format() != SampleFormat::F32 {
        return Err(no_sound());
    }
    let config = supported.config();
    let channels = usize::from(config.channels);
    let mut stretch = Stretch::new(rate, config.sample_rate);
    let waiting = Arc::clone(waiting);
    let stream = device
        .build_output_stream(
            config,
            move |data: &mut [f32], _| {
                let mut waiting = lock(&waiting);
                for frame in data.chunks_mut(channels.max(1)) {
                    frame.fill(stretch.next(|| waiting.pop_front()));
                }
            },
            // A glitch is heard, and a device that is gone stays quiet until the owner stops.
            |_| {},
            Some(DEVICE_LIMIT),
        )
        .map_err(|_| no_sound())?;
    stream.play().map_err(|_| no_sound())?;
    Ok(stream)
}

fn no_sound() -> Failure {
    Failure {
        kind: FailureKind::Service,
        message: "The sound could not be played. Check the output in System Settings > Sound."
            .into(),
    }
}

/// Turns samples at one rate into samples at another, on a straight line between two.
struct Stretch {
    /// How far to go in the input for each sample of the output.
    step: f32,
    /// How far the output is between `before` and `after`.
    place: f32,
    before: f32,
    after: f32,
}

impl Stretch {
    fn new(from: u32, to: u32) -> Self {
        #[expect(
            clippy::cast_precision_loss,
            reason = "sample rates are far below where f32 loses whole numbers"
        )]
        let step = from as f32 / to.max(1) as f32;
        Self {
            step,
            place: 0.0,
            before: 0.0,
            after: 0.0,
        }
    }

    /// The next sample of the output; silence once `input` has run out.
    fn next(&mut self, mut input: impl FnMut() -> Option<i16>) -> f32 {
        self.place += self.step;
        while self.place >= 1.0 {
            self.place -= 1.0;
            self.before = self.after;
            self.after = input().map_or(0.0, |sample| f32::from(sample) / 32_768.0);
        }
        self.before + (self.after - self.before) * self.place
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn stretched(from: u32, to: u32, input: &[i16], count: usize) -> Vec<f32> {
        let mut input = input.iter().copied();
        let mut stretch = Stretch::new(from, to);
        (0..count).map(|_| stretch.next(|| input.next())).collect()
    }

    #[test]
    fn a_higher_rate_fills_in_between_the_samples() {
        let half = 16_384;
        let heard = stretched(24_000, 48_000, &[half, half, 0], 8);
        assert_eq!(heard, [0.0, 0.0, 0.25, 0.5, 0.5, 0.5, 0.25, 0.0]);
    }

    #[test]
    fn the_same_rate_changes_nothing_and_silence_follows() {
        let heard = stretched(48_000, 48_000, &[16_384, -16_384], 4);
        assert_eq!(heard, [0.0, 0.5, -0.5, 0.0]);
    }

    #[test]
    fn stopping_before_anything_arrived_reports_nothing() {
        let (sender, pieces) = channel();
        sender.send(Piece::Stop).unwrap();
        assert_eq!(play(&pieces, 24_000), None);
    }

    #[test]
    fn nothing_to_say_is_over_at_once() {
        let (sender, pieces) = channel();
        sender.send(Piece::End).unwrap();
        assert_eq!(play(&pieces, 24_000), Some(Ok(())));
    }
}
