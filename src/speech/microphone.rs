//! Finding the microphones, recording from one, and the permission to do so.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::time::Duration;

use block2::RcBlock;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, SampleFormat, SizedSample};
use objc2::runtime::Bool;
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaType, AVMediaTypeAudio};

use crate::microphones::{Device, Devices};
use crate::services::{Failure, FailureKind};
use crate::speech::convert::Converter;

/// How many pieces of audio can wait to be converted: a few seconds' worth.
const CAPACITY: usize = 500;
/// How long the device may take to change its sample rate.
const DEVICE_LIMIT: Duration = Duration::from_secs(2);

/// Whether Micropop may use the microphone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicAccess {
    /// The owner has allowed it.
    Allowed,
    /// The owner or a device policy has refused it.
    Blocked,
    /// The owner has not been asked yet.
    NotAsked,
}

/// Whether Micropop may use the microphone, without asking the owner.
#[must_use]
pub fn access() -> MicAccess {
    let Some(audio) = audio_media_type() else {
        return MicAccess::Blocked;
    };
    // SAFETY: the media type is audio, one of the two this method accepts.
    mic_access(unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) })
}

/// Asks the owner to allow the microphone, unless already decided. `done` is told the
/// answer, on a thread of the system's choosing.
pub fn request_access(done: impl Fn(bool) + Send + 'static) {
    let Some(audio) = audio_media_type() else {
        return done(false);
    };
    let handler = RcBlock::new(move |granted: Bool| done(granted.as_bool()));
    // SAFETY: the media type is audio. The system copies the block and may call it on
    // any thread, which is sound because `done` is `Send` and owns what it uses.
    unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &handler) };
}

/// `None` only if `AVFoundation` lacks its own constant, which no macOS does.
fn audio_media_type() -> Option<&'static AVMediaType> {
    // SAFETY: a constant that AVFoundation sets and nothing changes.
    unsafe { AVMediaTypeAudio }
}

fn mic_access(status: AVAuthorizationStatus) -> MicAccess {
    match status {
        AVAuthorizationStatus::Authorized => MicAccess::Allowed,
        AVAuthorizationStatus::NotDetermined => MicAccess::NotAsked,
        _ => MicAccess::Blocked,
    }
}

/// A piece of audio in the format the device delivers.
pub(crate) enum Samples {
    Float(Vec<f32>),
    Int(Vec<i16>),
}

impl Samples {
    /// The samples as numbers between -1 and 1.
    pub(crate) fn into_f32(self) -> Vec<f32> {
        match self {
            Samples::Float(samples) => samples,
            Samples::Int(samples) => samples
                .into_iter()
                .map(|sample| f32::from(sample) / 32_768.0)
                .collect(),
        }
    }
}

/// What a recording delivers, in order.
pub(crate) enum Captured {
    Audio(Samples),
    /// The microphone stopped working.
    Failed(Failure),
    /// Recording goes on with another microphone; nothing follows here.
    Next(Source),
    /// Recording was stopped on purpose; nothing follows.
    End,
}

/// Where the audio thread takes a recording from.
pub(crate) struct Source {
    pub(crate) captured: Receiver<Captured>,
    pub(crate) overflowed: Arc<AtomicBool>,
    pub(crate) converter: Converter,
}

/// The sending end of a recording's bounded channel.
#[derive(Clone)]
pub(crate) struct Feed {
    queue: SyncSender<Captured>,
    overflowed: Arc<AtomicBool>,
}

impl Feed {
    /// A new channel: where audio goes in, where it comes out, and whether any was refused.
    pub(crate) fn channel() -> (Feed, Receiver<Captured>, Arc<AtomicBool>) {
        let (queue, captured) = sync_channel(CAPACITY);
        let overflowed = Arc::new(AtomicBool::new(false));
        let feed = Feed {
            queue,
            overflowed: Arc::clone(&overflowed),
        };
        (feed, captured, overflowed)
    }

    /// Passes on without ever waiting, so it is safe in the audio callback.
    pub(crate) fn send(&self, captured: Captured) {
        // A closed channel means nobody wants the recording any more.
        if let Err(TrySendError::Full(_)) = self.queue.try_send(captured) {
            self.overflowed.store(true, Ordering::Release);
        }
    }

    /// Points to the recording that follows, waiting for room if need be. Call only after the
    /// microphone stopped.
    pub(crate) fn go_on_with(&self, next: Source) {
        // As in `end`.
        let _ = self.queue.send(Captured::Next(next));
    }

    /// Marks the end, waiting for room if need be. Call only after the microphone stopped.
    pub(crate) fn end(&self) {
        // Fails only if the receiver is gone, and then nobody is waiting for the end.
        let _ = self.queue.send(Captured::End);
    }
}

/// A microphone that has started recording.
pub(crate) struct Recording {
    /// Samples per second in each channel.
    pub(crate) rate: u32,
    /// Channels, interleaved.
    pub(crate) channels: u16,
    /// Dropping this stops the microphone; no audio is sent once the drop has returned.
    pub(crate) stop: Box<dyn Send>,
}

/// Something that records.
pub(crate) trait Microphone {
    /// Starts recording into `feed`.
    fn start(&self, feed: Feed) -> Result<Recording, Failure>;
}

/// The microphones that are connected. Takes about a tenth of a second.
#[must_use]
pub fn devices() -> Devices {
    let host = cpal::default_host();
    let name = |device: &cpal::Device| {
        let description = device.description().ok()?;
        Some(description.name().to_owned())
    };
    Devices {
        // One that cannot say what it is could not be chosen again either.
        all: host
            .input_devices()
            .into_iter()
            .flatten()
            .filter_map(|device| {
                Some(Device {
                    id: device.id().ok()?.to_string(),
                    name: name(&device)?,
                })
            })
            .collect(),
        default: host.default_input_device().as_ref().and_then(name),
    }
}

/// An input device of this Mac.
pub(crate) enum MacMicrophone {
    /// This one, or the system default if it is not connected or none is given.
    Preferred(Option<Device>),
    /// This one or none; without one, the system default.
    Exactly(Option<Device>),
}

impl MacMicrophone {
    fn find(&self) -> Result<cpal::Device, Failure> {
        let host = cpal::default_host();
        let (Self::Preferred(wanted) | Self::Exactly(wanted)) = self;
        if let Some(wanted) = wanted {
            let found = wanted.id.parse().ok().and_then(|id| host.device_by_id(&id));
            match (found, self) {
                (Some(device), _) => return Ok(device),
                (None, Self::Exactly(_)) => {
                    return Err(no_microphone(&format!("{} is not connected.", wanted.name)));
                }
                (None, Self::Preferred(_)) => {}
            }
        }
        host.default_input_device()
            .ok_or_else(|| no_microphone("No microphone was found."))
    }
}

impl Microphone for MacMicrophone {
    fn start(&self, feed: Feed) -> Result<Recording, Failure> {
        let device = self.find()?;
        let supported = device
            .default_input_config()
            .map_err(|e| start_failure(&e))?;
        let config = supported.config();
        let stream = match supported.sample_format() {
            SampleFormat::F32 => input_stream(&device, config, feed, Samples::Float),
            SampleFormat::I16 => input_stream(&device, config, feed, Samples::Int),
            _ => return Err(unsupported_format()),
        }
        .map_err(|e| start_failure(&e))?;
        let stream = Stream(stream);
        stream.0.play().map_err(|e| start_failure(&e))?;
        Ok(Recording {
            rate: config.sample_rate,
            channels: config.channels,
            stop: Box::new(stream),
        })
    }
}

/// A stream whose callbacks only copy what arrives into `feed`.
fn input_stream<T: SizedSample + Send + 'static>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    feed: Feed,
    samples: fn(Vec<T>) -> Samples,
) -> Result<cpal::Stream, cpal::Error> {
    let errors = feed.clone();
    device.build_input_stream(
        config,
        move |data: &[T], _| feed.send(Captured::Audio(samples(data.to_vec()))),
        move |error| {
            if let Some(failure) = capture_failure(error.kind()) {
                errors.send(Captured::Failed(failure));
            }
        },
        Some(DEVICE_LIMIT),
    )
}

struct Stream(cpal::Stream);

impl Drop for Stream {
    fn drop(&mut self) {
        // Stop at once: cpal's own threads can keep the stream alive a moment longer.
        // Should pausing fail, the drop that follows still disposes of the audio unit.
        let _ = self.0.pause();
    }
}

/// What an error of the audio system means; `None` if recording carries on.
fn capture_failure(kind: ErrorKind) -> Option<Failure> {
    match kind {
        // The stream carries on; a glitch loses nothing that could be recovered.
        ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied => None,
        ErrorKind::PermissionDenied => Some(Failure {
            kind: FailureKind::MicBlocked,
            message: "Micropop is not allowed to use the microphone.".into(),
        }),
        ErrorKind::DeviceNotAvailable => Some(no_microphone("The microphone is not available.")),
        ErrorKind::UnsupportedConfig => Some(unsupported_format()),
        _ => Some(stopped_working()),
    }
}

/// An error before recording began, when even a harmless kind means it did not begin.
fn start_failure(error: &cpal::Error) -> Failure {
    capture_failure(error.kind()).unwrap_or_else(stopped_working)
}

fn no_microphone(message: &str) -> Failure {
    Failure {
        kind: FailureKind::NoMicrophone,
        message: message.into(),
    }
}

fn unsupported_format() -> Failure {
    no_microphone("The microphone's audio format is not supported.")
}

fn stopped_working() -> Failure {
    no_microphone("The microphone stopped working.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::FailureKind;

    fn kind_of(error: ErrorKind) -> Option<FailureKind> {
        capture_failure(error).map(|failure| failure.kind)
    }

    #[test]
    fn refused_permission_means_the_microphone_is_blocked() {
        assert_eq!(
            kind_of(ErrorKind::PermissionDenied),
            Some(FailureKind::MicBlocked)
        );
    }

    #[test]
    fn a_missing_device_means_there_is_no_microphone() {
        assert_eq!(
            kind_of(ErrorKind::DeviceNotAvailable),
            Some(FailureKind::NoMicrophone)
        );
    }

    #[test]
    fn a_changed_device_or_a_glitch_is_not_a_failure() {
        for kind in [
            ErrorKind::DeviceChanged,
            ErrorKind::Xrun,
            ErrorKind::RealtimeDenied,
        ] {
            assert_eq!(kind_of(kind), None, "{kind:?}");
        }
    }

    #[test]
    fn any_other_error_ends_the_recording_without_raw_system_text() {
        for kind in [
            ErrorKind::StreamInvalidated,
            ErrorKind::UnsupportedConfig,
            ErrorKind::BackendError,
            ErrorKind::Other,
        ] {
            let failure = capture_failure(kind).unwrap();

            assert_eq!(failure.kind, FailureKind::NoMicrophone, "{kind:?}");
            assert_ne!(failure.message, cpal::Error::new(kind).to_string());
        }
    }

    #[test]
    fn only_an_authorized_app_is_allowed_and_only_an_undecided_one_asks() {
        for (status, access) in [
            (AVAuthorizationStatus::Authorized, MicAccess::Allowed),
            (AVAuthorizationStatus::NotDetermined, MicAccess::NotAsked),
            (AVAuthorizationStatus::Denied, MicAccess::Blocked),
            (AVAuthorizationStatus::Restricted, MicAccess::Blocked),
        ] {
            assert_eq!(mic_access(status), access, "{status:?}");
        }
    }
}
