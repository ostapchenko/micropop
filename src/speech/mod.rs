//! Speech input, shared by every workflow that uses the microphone.

pub mod convert;
pub mod core;
pub mod microphone;
pub mod transcript;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;

use tokio::runtime::Handle;
use tokio::sync::mpsc::error::TrySendError;

use crate::audio::{AudioService, Input, Running};
use crate::debug::debug_name_only;
use crate::level::Level;
use crate::microphones::Device;
use crate::secrets::ApiKey;
use crate::services::{Failure, FailureKind};
use crate::settings::OptionValues;
use crate::speech::convert::Converter;
use crate::speech::core::{SpeechCore, SpeechEvent};
use crate::speech::microphone::{Captured, Feed, MacMicrophone, Microphone, Source};

/// The microphone, a speech-to-text session and the live text, run as one.
///
/// Whatever ends the session, the microphone is stopped and the session cancelled before
/// [`SpeechEvent::Finished`] or [`SpeechEvent::Failed`] is reported. Dropping does the same
/// without reporting anything.
pub struct SpeechInput {
    shared: Arc<Shared>,
}

debug_name_only!(SpeechInput);

/// Behind one lock, so that events are reported one at a time and in order.
struct Shared {
    /// `None` once the session is over, after which nothing more is reported.
    active: Mutex<Option<Active>>,
    on_event: Box<dyn Fn(SpeechEvent) + Send + Sync>,
    /// Told how loud the audio is.
    level: Level,
}

struct Active {
    core: SpeechCore,
    /// `None` only while the first session is being started.
    session: Option<Running>,
    /// Counts the sessions, so that a replaced one is no longer heard.
    sessions: u64,
    /// `None` once finishing has stopped the microphone.
    microphone: Option<Recorder>,
}

/// The microphone while it is on.
struct Recorder {
    /// Dropping this stops the microphone.
    stop: Box<dyn Send>,
    feed: Feed,
}

impl SpeechInput {
    /// Starts recording and a session of `service` together, with this microphone or, if there
    /// is none or it is not connected, the system default.
    ///
    /// `level` is told how loud the audio is.
    ///
    /// `on_event` is called one event at a time, from `tick` or from a background thread,
    /// while an internal lock is held. It must only hand the event on: calling or dropping
    /// this `SpeechInput` from inside it would deadlock.
    ///
    /// # Errors
    ///
    /// If the microphone can't record.
    pub fn start(
        service: &dyn AudioService,
        rt: &Handle,
        key: ApiKey,
        options: &OptionValues,
        device: Option<Device>,
        level: Level,
        on_event: impl Fn(SpeechEvent) + Send + Sync + 'static,
    ) -> Result<SpeechInput, Failure> {
        let microphone = MacMicrophone::Preferred(device);
        Self::with_microphone(&microphone, service, rt, key, options, level, on_event)
    }

    fn with_microphone(
        microphone: &dyn Microphone,
        service: &dyn AudioService,
        rt: &Handle,
        key: ApiKey,
        options: &OptionValues,
        level: Level,
        on_event: impl Fn(SpeechEvent) + Send + Sync + 'static,
    ) -> Result<SpeechInput, Failure> {
        // The microphone first, so that the first words are recorded while connecting,
        // and so that no session is opened if there is nothing to record with.
        let (recorder, source) = record(microphone)?;
        let speech = SpeechInput {
            shared: Arc::new(Shared {
                active: Mutex::new(Some(Active {
                    core: SpeechCore::new(service.name()),
                    session: None,
                    sessions: 0,
                    microphone: Some(recorder),
                })),
                on_event: Box::new(on_event),
                level,
            }),
        };

        if let Some(active) = speech.shared.lock().as_mut() {
            speech.shared.connect(active, service, rt, key, options);
        }

        let shared = Arc::clone(&speech.shared);
        std::thread::Builder::new()
            .name("micropop-audio".into())
            .spawn(move || forward(source, &shared))
            .map_err(|_| Failure {
                kind: FailureKind::NoMicrophone,
                message: "Micropop could not start listening.".into(),
            })?;
        Ok(speech)
    }

    /// Goes on with a new session of `service`, such as in another language, while the
    /// microphone stays on. The text so far stays; the previous session adds nothing more. Does
    /// nothing once the microphone is off.
    pub fn restart(
        &self,
        service: &dyn AudioService,
        rt: &Handle,
        key: ApiKey,
        options: &OptionValues,
    ) {
        if let Some(active) = self.shared.lock().as_mut()
            && active.microphone.is_some()
        {
            active.core.restart();
            self.shared.connect(active, service, rt, key, options);
        }
    }

    /// What changes the microphone, from another thread as that can take seconds.
    #[must_use]
    pub fn microphone_switch(&self) -> MicrophoneSwitch {
        MicrophoneSwitch(Arc::downgrade(&self.shared))
    }

    /// Stops the microphone, then sends what is held and waits for the last words.
    pub fn finish(&mut self) {
        let recorder = self.shared.lock().as_mut().and_then(|active| {
            active.core.finish(Instant::now());
            active.microphone.take()
        });
        // Outside the lock, which the audio thread may need while this waits for room.
        if let Some(Recorder { stop, feed }) = recorder {
            drop(stop);
            feed.end();
        }
    }

    /// Applies the time limits. Call it every 250 ms.
    pub fn tick(&mut self) {
        self.tick_at(Instant::now());
    }

    fn tick_at(&mut self, now: Instant) {
        self.shared.report(|active| active.core.tick(now));
    }
}

impl Drop for SpeechInput {
    fn drop(&mut self) {
        *self.shared.lock() = None;
    }
}

/// Changes the microphone of a [`SpeechInput`], without keeping it alive.
pub struct MicrophoneSwitch(Weak<Shared>);

debug_name_only!(MicrophoneSwitch);

impl MicrophoneSwitch {
    /// Goes on recording with this microphone, or the system default. Does nothing once the
    /// microphone is off.
    ///
    /// # Errors
    ///
    /// If it can't record. The previous one then goes on.
    pub fn switch_to(&self, device: Option<Device>) -> Result<(), Failure> {
        self.switch(&MacMicrophone::Exactly(device))
    }

    fn switch(&self, microphone: &dyn Microphone) -> Result<(), Failure> {
        let Some(shared) = self.0.upgrade() else {
            return Ok(());
        };
        let is_on = |active: &Option<Active>| {
            active
                .as_ref()
                .is_some_and(|active| active.microphone.is_some())
        };
        if !is_on(&shared.lock()) {
            return Ok(());
        }
        // The previous one records until this one does, so that no words are lost.
        let (recorder, source) = record(microphone)?;
        let previous = shared
            .lock()
            .as_mut()
            .and_then(|active| active.microphone.as_mut())
            .map(|current| std::mem::replace(current, recorder));
        // Without a previous one, recording ended meanwhile, and the new one is off again.
        // Outside the lock, which the audio thread may need while this waits for room.
        if let Some(Recorder { stop, feed }) = previous {
            drop(stop);
            feed.go_on_with(source);
        }
        Ok(())
    }
}

/// Starts recording: what stops it, and where the audio comes out.
fn record(microphone: &dyn Microphone) -> Result<(Recorder, Source), Failure> {
    let (feed, captured, overflowed) = Feed::channel();
    let recording = microphone.start(feed.clone())?;
    let recorder = Recorder {
        stop: recording.stop,
        feed,
    };
    let source = Source {
        captured,
        overflowed,
        converter: Converter::new(recording.rate, recording.channels),
    };
    Ok((recorder, source))
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Option<Active>> {
        // A panic while it was held must not leave the microphone on.
        self.active.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a session in place of any before, which is cancelled.
    ///
    /// The lock is held, so nothing is reported and no audio is sent in between: a service
    /// reports only from a task of its own.
    fn connect(
        self: &Arc<Self>,
        active: &mut Active,
        service: &dyn AudioService,
        rt: &Handle,
        key: ApiKey,
        options: &OptionValues,
    ) {
        active.sessions += 1;
        let (shared, session) = (Arc::clone(self), active.sessions);
        let on_event = move |event| {
            shared.report(|active| {
                if active.sessions == session {
                    active.core.audio(event, Instant::now())
                } else {
                    None
                }
            });
        };
        active.session = Some(service.start(rt, key, options, Box::new(on_event)));
    }

    /// Reports what `next` makes of the session, first stopping everything if that ends it.
    fn report(&self, next: impl FnOnce(&mut Active) -> Option<SpeechEvent>) {
        let mut active = self.lock();
        let Some(event) = active.as_mut().and_then(next) else {
            return;
        };
        match event {
            SpeechEvent::Finished | SpeechEvent::Failed(_) => *active = None,
            SpeechEvent::Text(_) | SpeechEvent::Idle => {}
        }
        (self.on_event)(event);
    }

    fn fail(&self, message: &str) {
        self.report(|_| {
            Some(SpeechEvent::Failed(Failure {
                kind: FailureKind::Connection,
                message: message.into(),
            }))
        });
    }
}

/// The audio thread: converts what is captured and sends it to the session.
fn forward(mut source: Source, shared: &Shared) {
    // Ends when the recording is over or dropped.
    while let Ok(captured) = source.captured.recv() {
        // A refused piece leaves a full queue behind, so this is always reached.
        if source.overflowed.load(Ordering::Acquire) {
            shared.fail("Micropop could not keep up with the microphone.");
            return;
        }
        match captured {
            Captured::Audio(samples) => {
                let samples = samples.into_f32();
                shared.level.hear(&samples);
                for chunk in source.converter.push(&samples) {
                    if !send(Input::Audio(chunk), shared) {
                        return;
                    }
                }
            }
            Captured::Failed(failure) => {
                shared.report(|_| Some(SpeechEvent::Failed(failure)));
                return;
            }
            Captured::Next(next) => {
                let rest = std::mem::replace(&mut source, next).converter.finish();
                if !rest.is_none_or(|rest| send(Input::Audio(rest), shared)) {
                    return;
                }
            }
            Captured::End => {
                let rest = source.converter.finish();
                if rest.is_none_or(|rest| send(Input::Audio(rest), shared)) {
                    send(Input::Finish, shared);
                }
                return;
            }
        }
    }
}

/// Queues `message` for the current session; `false` if it takes no more.
fn send(message: Input, shared: &Shared) -> bool {
    let sent = {
        let active = shared.lock();
        let session = active.as_ref().and_then(|active| active.session.as_ref());
        // Without one everything is over, and the reason has been reported.
        let Some(session) = session else { return false };
        session.input.try_send(message)
    };
    match sent {
        Ok(()) => true,
        Err(TrySendError::Full(_)) => {
            shared.fail("The connection could not keep up with the audio.");
            false
        }
        // The session has ended and reports why itself; a reason given here would hide it.
        Err(TrySendError::Closed(_)) => false,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc as std_mpsc;
    use std::time::Duration;

    use futures_util::future::{BoxFuture, FutureExt};
    use tokio::sync::{mpsc, oneshot};

    use super::*;
    use crate::audio::AudioEvent;
    use crate::services::OptionSpec;
    use crate::speech::microphone::{Recording, Samples};

    const WAIT: Duration = Duration::from_secs(1);

    /// A microphone the test feeds by hand.
    #[derive(Default)]
    struct FakeMicrophone {
        broken: Option<Failure>,
        /// Sent as soon as recording starts, before anything can take it.
        flood: usize,
        feed: Arc<Mutex<Option<Feed>>>,
        stopped: Arc<AtomicBool>,
        level: Level,
    }

    /// Stops the fake microphone when dropped.
    struct FakeStream {
        feed: Arc<Mutex<Option<Feed>>>,
        stopped: Arc<AtomicBool>,
    }

    impl Drop for FakeStream {
        fn drop(&mut self) {
            self.feed.lock().unwrap().take();
            self.stopped.store(true, Ordering::SeqCst);
        }
    }

    impl Microphone for FakeMicrophone {
        fn start(&self, feed: Feed) -> Result<Recording, Failure> {
            if let Some(failure) = &self.broken {
                return Err(failure.clone());
            }
            for _ in 0..self.flood {
                feed.send(Captured::Audio(Samples::Float(vec![0.0])));
            }
            *self.feed.lock().unwrap() = Some(feed);
            Ok(Recording {
                rate: 48_000,
                channels: 2,
                stop: Box::new(FakeStream {
                    feed: Arc::clone(&self.feed),
                    stopped: Arc::clone(&self.stopped),
                }),
            })
        }
    }

    type OnStt = Arc<Mutex<Box<dyn Fn(AudioEvent) + Send>>>;

    /// What the fake service was given when it started.
    struct Session {
        input: mpsc::Receiver<Input>,
        cancel: oneshot::Receiver<()>,
        on_event: OnStt,
    }

    struct FakeService {
        capacity: usize,
        session: Mutex<Option<Session>>,
    }

    impl AudioService for FakeService {
        fn id(&self) -> &'static str {
            "fake"
        }

        fn name(&self) -> &'static str {
            "Fake"
        }

        fn options(&self) -> &'static [OptionSpec] {
            &[]
        }

        fn listening_for(&self, options: &OptionValues, _: &[String]) -> OptionValues {
            options.clone()
        }

        fn check_key(&self, _key: ApiKey) -> BoxFuture<'static, Result<(), Failure>> {
            async { Ok(()) }.boxed()
        }

        fn start(
            &self,
            _rt: &Handle,
            _key: ApiKey,
            _options: &OptionValues,
            on_event: Box<dyn Fn(AudioEvent) + Send>,
        ) -> Running {
            let (input, queued) = mpsc::channel(self.capacity);
            let (cancel, cancelled) = oneshot::channel();
            *self.session.lock().unwrap() = Some(Session {
                input: queued,
                cancel: cancelled,
                on_event: Arc::new(Mutex::new(on_event)),
            });
            Running::new(input, cancel)
        }
    }

    /// A speech input running on fakes.
    struct Rig {
        speech: Option<SpeechInput>,
        events: std_mpsc::Receiver<SpeechEvent>,
        session: Session,
        microphone: FakeMicrophone,
        rt: tokio::runtime::Runtime,
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
    }

    fn start(
        microphone: &FakeMicrophone,
        service: &FakeService,
        rt: &tokio::runtime::Runtime,
    ) -> Result<(SpeechInput, std_mpsc::Receiver<SpeechEvent>), Failure> {
        let (report, events) = std_mpsc::channel();
        let speech = SpeechInput::with_microphone(
            microphone,
            service,
            rt.handle(),
            ApiKey::new("key"),
            &OptionValues::new(),
            microphone.level.clone(),
            move |event| report.send(event).unwrap(),
        )?;
        Ok((speech, events))
    }

    fn rig_with(microphone: FakeMicrophone, capacity: usize) -> Rig {
        let service = FakeService {
            capacity,
            session: Mutex::new(None),
        };
        let rt = runtime();
        let (speech, events) = start(&microphone, &service, &rt).unwrap();
        let session = service.session.lock().unwrap().take().unwrap();
        Rig {
            speech: Some(speech),
            events,
            session,
            microphone,
            rt,
        }
    }

    fn rig() -> Rig {
        rig_with(FakeMicrophone::default(), 200)
    }

    impl Rig {
        fn speech(&mut self) -> &mut SpeechInput {
            self.speech.as_mut().unwrap()
        }

        fn capture(&self, captured: Captured) {
            let feed = self.microphone.feed.lock().unwrap().clone().unwrap();
            feed.send(captured);
        }

        /// Records `frames` stereo frames at 48 kHz.
        fn record(&self, frames: usize) {
            self.capture(Captured::Audio(Samples::Float(vec![0.25; frames * 2])));
        }

        /// The next message to the session; `None` once nothing can send any more.
        fn next_input(&mut self) -> Option<Input> {
            let input = &mut self.session.input;
            self.rt
                .block_on(async { tokio::time::timeout(WAIT, input.recv()).await })
                .expect("nothing was sent")
        }

        fn sent(&mut self) -> Input {
            self.next_input().expect("the session was dropped")
        }

        fn sent_samples(&mut self) -> usize {
            match self.sent() {
                Input::Audio(samples) => samples.len(),
                Input::Finish => panic!("expected audio"),
            }
        }

        fn audio(&self, event: AudioEvent) {
            (self.session.on_event.lock().unwrap())(event);
        }

        fn event(&self) -> SpeechEvent {
            self.events.recv_timeout(WAIT).expect("no event")
        }

        fn silent(&self) -> bool {
            self.events.try_recv().is_err()
        }

        fn mic_stopped(&self) -> bool {
            self.microphone.stopped.load(Ordering::SeqCst)
        }

        fn cancelled(&mut self) -> bool {
            self.session.cancel.try_recv() == Err(oneshot::error::TryRecvError::Closed)
        }

        /// The one event of a session that ended, after checking that everything stopped.
        fn ended(&mut self) -> SpeechEvent {
            let event = self.event();
            assert!(self.mic_stopped(), "the microphone is still on");
            assert!(self.cancelled(), "the session is still running");
            event
        }

        fn failed_with(&mut self) -> FailureKind {
            match self.ended() {
                SpeechEvent::Failed(failure) => failure.kind,
                other => panic!("expected a failure, got {other:?}"),
            }
        }
    }

    fn failure(kind: FailureKind) -> Failure {
        Failure {
            kind,
            message: "It broke.".into(),
        }
    }

    #[test]
    fn words_are_recorded_and_sent_before_the_service_is_ready() {
        let mut rig = rig();

        rig.record(4_800);

        // 100 ms gives one full 50 ms chunk and part of a second.
        assert_eq!(rig.sent_samples(), 800);
        assert!(!rig.mic_stopped());
    }

    #[test]
    fn the_level_follows_what_is_recorded() {
        let mut rig = rig();
        assert!(rig.microphone.level.take() <= 0.0);
        rig.record(4_800);
        rig.sent_samples();
        assert!(rig.microphone.level.take() > 0.5);
    }

    #[test]
    fn integer_samples_are_converted_too() {
        let mut rig = rig();

        rig.capture(Captured::Audio(Samples::Int(vec![16_384; 9_600])));

        let Input::Audio(samples) = rig.sent() else {
            panic!("expected audio");
        };
        assert!(samples[400].abs_diff(16_384) <= 1, "{}", samples[400]);
    }

    #[test]
    fn finishing_sends_the_remainder_before_finish() {
        let mut rig = rig();
        rig.record(3_000);

        rig.speech().finish();

        assert_eq!(rig.sent_samples(), 800);
        assert_eq!(rig.sent_samples(), 200);
        assert_eq!(rig.sent(), Input::Finish);
    }

    #[test]
    fn finishing_stops_the_microphone_at_once_and_keeps_the_session() {
        let mut rig = rig();

        rig.speech().finish();

        assert!(rig.mic_stopped());
        assert!(!rig.cancelled());
    }

    /// The remainder of the first recording, then a chunk and a remainder of the second.
    #[test]
    fn switching_goes_on_with_the_new_microphone_in_the_same_session() {
        let mut rig = rig();
        rig.record(300);
        let first_stopped = Arc::clone(&rig.microphone.stopped);
        let second = FakeMicrophone::default();

        rig.speech().microphone_switch().switch(&second).unwrap();
        rig.microphone = second;

        assert!(first_stopped.load(Ordering::SeqCst));
        assert!(!rig.mic_stopped());
        assert!(!rig.cancelled());
        rig.record(3_000);
        rig.speech().finish();
        assert_eq!(rig.sent_samples(), 100);
        assert_eq!(rig.sent_samples(), 800);
        assert_eq!(rig.sent_samples(), 200);
        assert_eq!(rig.sent(), Input::Finish);
        assert!(rig.mic_stopped());
        assert!(rig.silent());
    }

    #[test]
    fn a_microphone_that_cannot_start_leaves_the_previous_one_on() {
        let mut rig = rig();
        let broken = FakeMicrophone {
            broken: Some(failure(FailureKind::NoMicrophone)),
            ..FakeMicrophone::default()
        };

        let switched = rig.speech().microphone_switch().switch(&broken);

        assert_eq!(switched, Err(failure(FailureKind::NoMicrophone)));
        assert!(!rig.mic_stopped());
        rig.record(3_000);
        assert_eq!(rig.sent_samples(), 800);
    }

    #[test]
    fn switching_after_the_end_turns_no_microphone_on() {
        let mut rig = rig();
        let switch = rig.speech().microphone_switch();
        let second = FakeMicrophone::default();

        rig.speech().finish();
        assert_eq!(switch.switch(&second), Ok(()));
        rig.speech = None;
        assert_eq!(switch.switch(&second), Ok(()));

        assert!(second.feed.lock().unwrap().is_none());
        assert!(!second.stopped.load(Ordering::SeqCst));
    }

    /// Ends the recording while it starts, as Enter can while a device opens.
    struct SlowMicrophone<'a>(&'a FakeMicrophone, Mutex<Option<SpeechInput>>);

    impl Microphone for SlowMicrophone<'_> {
        fn start(&self, feed: Feed) -> Result<Recording, Failure> {
            let recording = self.0.start(feed);
            if let Some(speech) = self.1.lock().unwrap().as_mut() {
                speech.finish();
            }
            recording
        }
    }

    #[test]
    fn a_microphone_that_starts_after_the_end_is_turned_off_again() {
        let mut rig = rig();
        let switch = rig.speech().microphone_switch();
        let second = FakeMicrophone::default();
        let slow = SlowMicrophone(&second, Mutex::new(rig.speech.take()));

        assert_eq!(switch.switch(&slow), Ok(()));

        assert!(second.stopped.load(Ordering::SeqCst));
        assert!(rig.mic_stopped());
        assert_eq!(rig.sent(), Input::Finish);
    }

    #[test]
    fn another_session_goes_on_with_the_same_recording_and_text() {
        let mut rig = rig();
        rig.audio(AudioEvent::Ready);
        rig.audio(AudioEvent::Final("one".into()));
        rig.audio(AudioEvent::Interim("two".into()));
        assert_eq!(rig.event(), SpeechEvent::Text("one".into()));
        assert_eq!(rig.event(), SpeechEvent::Text("one two".into()));

        let service = FakeService {
            capacity: 200,
            session: Mutex::new(None),
        };
        let runtime = rig.rt.handle().clone();
        let options = OptionValues::new();
        rig.speech()
            .restart(&service, &runtime, ApiKey::new("key"), &options);
        assert!(rig.cancelled() && !rig.mic_stopped());
        rig.audio(AudioEvent::Final("late".into()));
        rig.audio(AudioEvent::Failed(failure(FailureKind::Connection)));
        assert!(rig.silent(), "the previous one is not heard any more");

        rig.session = service.session.lock().unwrap().take().unwrap();
        rig.record(3_000);
        assert_eq!(rig.sent_samples(), 800);
        rig.audio(AudioEvent::Ready);
        rig.audio(AudioEvent::Final("three".into()));
        assert_eq!(rig.event(), SpeechEvent::Text("one two three".into()));

        rig.speech().finish();
        assert_eq!(rig.sent_samples(), 200);
        assert_eq!(rig.sent(), Input::Finish);
        rig.speech()
            .restart(&service, &runtime, ApiKey::new("key"), &options);
        assert!(service.session.lock().unwrap().is_none(), "it is over");
    }

    #[test]
    fn finishing_twice_sends_one_finish() {
        let mut rig = rig();

        rig.speech().finish();
        rig.speech().finish();

        assert_eq!(rig.sent(), Input::Finish);
        rig.speech = None;
        // Every sender goes once the session and the audio thread are done.
        assert_eq!(rig.next_input(), None);
    }

    #[test]
    fn the_live_text_is_passed_on() {
        let rig = rig();

        rig.audio(AudioEvent::Ready);
        rig.audio(AudioEvent::Interim("hello".into()));

        assert_eq!(rig.event(), SpeechEvent::Text("hello".into()));
    }

    #[test]
    fn dropping_stops_the_microphone_and_cancels() {
        let mut rig = rig();

        rig.speech = None;

        assert!(rig.mic_stopped());
        assert!(rig.cancelled());
    }

    #[test]
    fn nothing_is_reported_after_dropping() {
        let mut rig = rig();

        rig.speech = None;
        rig.audio(AudioEvent::Interim("late".into()));
        rig.audio(AudioEvent::Failed(failure(FailureKind::Service)));

        assert!(rig.silent());
    }

    #[test]
    fn the_service_ending_on_its_own_stops_everything() {
        let mut rig = rig();
        rig.audio(AudioEvent::Ready);

        rig.audio(AudioEvent::Finished);

        assert_eq!(rig.ended(), SpeechEvent::Finished);
    }

    #[test]
    fn a_service_failure_stops_everything_and_is_the_last_event() {
        let mut rig = rig();

        rig.audio(AudioEvent::Failed(failure(FailureKind::KeyRejected)));
        rig.audio(AudioEvent::Interim("late".into()));
        rig.audio(AudioEvent::Finished);

        assert_eq!(rig.failed_with(), FailureKind::KeyRejected);
        assert!(rig.silent());
    }

    #[test]
    fn a_microphone_failure_stops_everything() {
        let mut rig = rig();

        rig.capture(Captured::Failed(failure(FailureKind::NoMicrophone)));

        assert_eq!(rig.failed_with(), FailureKind::NoMicrophone);
        rig.audio(AudioEvent::Finished);
        assert!(rig.silent());
    }

    #[test]
    fn the_last_words_limit_stops_everything() {
        let mut rig = rig();
        rig.audio(AudioEvent::Ready);
        rig.speech().finish();
        assert_eq!(rig.sent(), Input::Finish);

        rig.speech()
            .tick_at(Instant::now() + Duration::from_secs(2));

        let SpeechEvent::Failed(failure) = rig.ended() else {
            panic!("expected a failure");
        };
        assert_eq!(failure.message, "Fake did not answer in time.");
    }

    #[test]
    fn being_idle_stops_nothing() {
        let mut rig = rig();
        rig.audio(AudioEvent::Ready);

        rig.speech()
            .tick_at(Instant::now() + Duration::from_secs(120));

        assert_eq!(rig.event(), SpeechEvent::Idle);
        assert!(!rig.mic_stopped());
        assert!(!rig.cancelled());
    }

    #[test]
    fn a_tick_before_any_limit_reports_nothing() {
        let mut rig = rig();
        rig.audio(AudioEvent::Ready);

        rig.speech().tick();

        assert!(rig.silent());
    }

    #[test]
    fn a_full_session_channel_is_a_connection_failure() {
        let mut rig = rig_with(FakeMicrophone::default(), 1);

        rig.record(9_600);

        assert_eq!(rig.failed_with(), FailureKind::Connection);
    }

    #[test]
    fn a_session_too_full_for_the_remainder_is_a_connection_failure() {
        let mut rig = rig_with(FakeMicrophone::default(), 1);
        // One chunk fills the channel, leaving no room for the remainder.
        rig.record(2_700);

        rig.speech().finish();

        assert_eq!(rig.failed_with(), FailureKind::Connection);
    }

    #[test]
    fn a_full_session_channel_refusing_only_finish_is_a_connection_failure() {
        let mut rig = rig_with(FakeMicrophone::default(), 1);
        // Exactly one chunk, held back until finishing, so only `Finish` is refused.
        rig.record(2_400);

        rig.speech().finish();

        assert_eq!(rig.failed_with(), FailureKind::Connection);
    }

    #[test]
    fn audio_refused_by_the_microphone_channel_is_a_connection_failure() {
        let flooding = FakeMicrophone {
            flood: 10_000,
            ..FakeMicrophone::default()
        };
        let mut rig = rig_with(flooding, 200);

        assert_eq!(rig.failed_with(), FailureKind::Connection);
    }

    #[test]
    fn a_session_that_stops_listening_leaves_the_ending_to_its_report() {
        let mut rig = rig();
        rig.session.input.close();
        rig.record(4_800);
        rig.speech().finish();
        // Time for the audio thread to find the session gone; it must report nothing.
        rig.events
            .recv_timeout(Duration::from_millis(100))
            .unwrap_err();

        rig.audio(AudioEvent::Failed(failure(FailureKind::KeyRejected)));

        assert_eq!(rig.failed_with(), FailureKind::KeyRejected);
    }

    #[test]
    fn a_microphone_that_cannot_start_starts_no_session() {
        let microphone = FakeMicrophone {
            broken: Some(failure(FailureKind::NoMicrophone)),
            ..FakeMicrophone::default()
        };
        let service = FakeService {
            capacity: 200,
            session: Mutex::new(None),
        };

        let result = start(&microphone, &service, &runtime());

        assert_eq!(result.err(), Some(failure(FailureKind::NoMicrophone)));
        assert!(service.session.lock().unwrap().is_none());
    }
}
