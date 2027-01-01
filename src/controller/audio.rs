//! Turns speech into text with the chosen provider, for whatever feature listens.

use std::mem;
use std::sync::Arc;
use std::time::Instant;

use crate::audio::AudioService;
use crate::draft::Voice;
use crate::microphones::Device;
use crate::notice::NoticeAction;
use crate::secrets::{ApiKey, SecretError};
use crate::services::{Failure, FailureKind, in_use};
use crate::settings::{OptionValues, Settings, audio_account};
use crate::speech::core::SpeechEvent;
use crate::speech::microphone::MicAccess;
use crate::ui::prompting_popup::Listening;

use super::platform::Speech;
use super::{Controller, Open, Platform, Session, Sound, TICK, Timer, Work, failure_notice};

/// What a dictation needs to start recording, as chosen when it was opened.
#[derive(Clone)]
pub(super) struct Plan {
    pub(super) service: Arc<dyn AudioService>,
    /// The name the service's key and options are saved under.
    pub(super) account: String,
    pub(super) options: OptionValues,
}

pub(super) enum Microphone<S> {
    /// Waiting for the key; nothing has been recorded.
    NotOpened(Plan),
    /// Waiting for the owner's permission; nothing has been recorded.
    Asking(Plan),
    /// Being opened in the background, and perhaps recording already.
    Opening,
    /// Recording, or collecting the last words.
    On(S),
    /// Over, or never to be opened.
    Off,
}

/// One recording, from the key to the last word.
pub(super) struct Recording<S> {
    /// Tells its callbacks from those of an earlier one.
    pub(super) session: Session,
    pub(super) microphone: Microphone<S>,
    /// The microphone last asked for that did start.
    pub(super) device: Option<Device>,
    /// What the provider was last asked to listen with.
    pub(super) options: OptionValues,
    /// What needs saying about the microphone.
    pub(super) notice: Option<String>,
}

impl<S> Recording<S> {
    /// One that has not begun.
    pub(super) fn new(session: Session) -> Self {
        Self {
            session,
            microphone: Microphone::Off,
            device: None,
            options: OptionValues::new(),
            notice: None,
        }
    }
}

impl<P: Platform> Controller<P> {
    /// Starts a recording for the open pop-up with the provider chosen now.
    pub(super) fn start_listening(&mut self, now: Instant) {
        // The microphone would hear the voice.
        self.stop_reading();
        let plan = self.wanted_plan();
        let session = self.next_session();
        let Some(open) = &mut self.open else { return };
        open.recording = Recording::new(session);
        open.notice = None;
        match plan {
            Some(plan) => {
                let (service, account) = (Arc::clone(&plan.service), plan.account.clone());
                open.recording.microphone = Microphone::NotOpened(plan);
                self.platform.after(TICK, session, Timer::Tick);
                self.platform.load_microphones();
                self.ask_audio_key(session, &*service, account, now);
            }
            None => self.speech_event(session, SpeechEvent::Failed(no_service()), now),
        }
    }

    /// How to record with what is chosen now.
    pub(super) fn wanted_plan(&self) -> Option<Plan> {
        let plan = plan(self.settings.current()?, &self.audio_services)?;
        Some(match self.open.as_ref().map(|open| &open.work) {
            Some(Work::Translation(desk)) => Plan {
                options: plan.service.listening_for(&plan.options, &desk.spoken()),
                ..plan
            },
            Some(Work::Dictation { .. } | Work::Prompting(_)) | None => plan,
        })
    }

    /// Reads the key for a recording, or goes on at once if the provider needs none.
    pub(super) fn ask_audio_key(
        &mut self,
        session: Session,
        service: &dyn AudioService,
        account: String,
        now: Instant,
    ) {
        if service.needs_key() {
            self.platform.read_key(session, account);
        } else {
            self.audio_key_read(session, Ok(Some(ApiKey::new(""))), now);
        }
    }

    /// Goes on with the key that a recording waits for.
    pub(super) fn audio_key_read(
        &mut self,
        session: Session,
        key: Result<Option<ApiKey>, SecretError>,
        now: Instant,
    ) {
        let now_wanted = self.wanted_plan();
        let device = self.chosen_microphone();
        let Some(open) = recording(&mut self.open, session) else {
            return;
        };
        let plan = match (&open.recording.microphone, now_wanted) {
            (Microphone::NotOpened(plan), _) => plan.clone(),
            (Microphone::On(_), Some(wanted))
                if open.work.is_listening() && open.recording.options != wanted.options =>
            {
                wanted
            }
            _ => return,
        };
        let failure = match key {
            Ok(Some(key)) if let Microphone::On(speech) = &open.recording.microphone => {
                open.recording.options.clone_from(&plan.options);
                self.platform
                    .change_language(speech, plan.service, key, plan.options);
                return;
            }
            Ok(Some(key)) => match self.platform.microphone_access() {
                MicAccess::Allowed => {
                    let Plan {
                        service, options, ..
                    } = plan;
                    open.recording.options.clone_from(&options);
                    open.recording.microphone = Microphone::Opening;
                    open.recording.device.clone_from(&device);
                    self.platform
                        .start_speech(session, service, key, options, device);
                    return;
                }
                MicAccess::NotAsked => {
                    open.recording.microphone = Microphone::Asking(plan);
                    self.platform.request_microphone(session);
                    self.render();
                    return;
                }
                MicAccess::Blocked => microphone_blocked(),
            },
            Ok(None) => Failure {
                kind: FailureKind::NoKey,
                message: format!("No API key is saved for {}.", plan.service.name()),
            },
            Err(error) => Failure {
                kind: FailureKind::NoKey,
                message: format!("{error}."),
            },
        };
        self.speech_event(session, SpeechEvent::Failed(failure), now);
    }

    /// Goes on after the owner has decided about the microphone.
    pub(crate) fn microphone_answered(&mut self, session: Session, granted: bool, now: Instant) {
        if self.settings.is_open() {
            self.find_permissions();
        }
        let Some(open) = recording(&mut self.open, session) else {
            return;
        };
        let Microphone::Asking(plan) = &open.recording.microphone else {
            return;
        };
        let (plan, account) = (plan.clone(), plan.account.clone());
        let service = Arc::clone(&plan.service);
        // The question had the keyboard.
        self.platform.focus(open.work.popup());
        if granted {
            open.recording.microphone = Microphone::NotOpened(plan);
            self.render();
            // Read again rather than kept while the question was on screen.
            self.ask_audio_key(session, &*service, account, now);
        } else {
            self.speech_event(session, SpeechEvent::Failed(microphone_blocked()), now);
        }
    }

    /// Takes over a speech session, or stops it at once if it is no longer wanted.
    pub(crate) fn speech_started(
        &mut self,
        session: Session,
        started: Result<P::Speech, Failure>,
        now: Instant,
    ) {
        let mut speech = match started {
            Ok(speech) => speech,
            Err(failure) => {
                return self.speech_event(session, SpeechEvent::Failed(failure), now);
            }
        };
        // Returning drops the session, which stops the microphone.
        let Some(open) = recording(&mut self.open, session) else {
            return;
        };
        let Microphone::Opening = open.recording.microphone else {
            return;
        };
        if open.work.is_finishing() {
            speech.finish();
        }
        open.recording.microphone = Microphone::On(speech);
        let device = open.recording.device.clone();
        self.render();
        // Another one may have been chosen meanwhile.
        if self.chosen_microphone() != device {
            self.switch_microphone();
        }
        self.switch_language(now);
    }

    /// Takes in what a speech session reports.
    pub(crate) fn speech_event(&mut self, session: Session, event: SpeechEvent, now: Instant) {
        let Some(open) = recording(&mut self.open, session) else {
            return;
        };
        match &event {
            SpeechEvent::Finished => {
                open.recording.microphone = Microphone::Off;
                // Without words a dictation closes.
                let wordless = open
                    .dictation()
                    .is_some_and(|dictation| dictation.text().is_empty());
                if wordless && self.platform.enter_is_down() {
                    return self.wait_for_enter();
                }
            }
            // The session is then canceled by what comes of the event.
            SpeechEvent::Failed(failure) if open.work.is_live() => {
                open.notice = Some(failure_notice(failure, NoticeAction::OpenAudioSettings));
            }
            SpeechEvent::Text(_) | SpeechEvent::Idle | SpeechEvent::Failed(_) => {}
        }
        self.pass_on(event, now);
    }

    /// Finishing before anything was recorded leaves no last words to wait for.
    pub(super) fn finish_unopened(&mut self, now: Instant) {
        let Some(open) = &self.open else { return };
        if let Microphone::NotOpened(_) | Microphone::Asking(_) = &open.recording.microphone
            && open.work.is_finishing()
        {
            self.speech_event(open.recording.session, SpeechEvent::Finished, now);
        }
    }

    pub(super) fn finish_speech(&mut self) {
        if let Some(open) = &mut self.open
            && let Microphone::On(speech) = &mut open.recording.microphone
        {
            speech.finish();
        }
        self.sound();
    }

    pub(super) fn cancel_speech(&mut self) {
        if let Some(open) = &mut self.open {
            open.recording.microphone = Microphone::Off;
        }
        self.sound();
    }

    /// Lets the owner hear that listening has started or stopped, if so and if wanted.
    pub(super) fn sound(&mut self) {
        let listening = self.open.as_ref().is_some_and(|open| {
            matches!(open.recording.microphone, Microphone::On(_)) && open.work.is_listening()
        });
        if mem::replace(&mut self.was_listening, listening) == listening {
            return;
        }
        if self
            .settings
            .current()
            .is_some_and(|settings| settings.sounds)
        {
            self.platform.play(if listening {
                Sound::Listening
            } else {
                Sound::Stopped
            });
        }
    }
}

/// What a text box shows of the microphone that writes into it.
pub(super) fn listening<S>(voice: Voice, microphone: &Microphone<S>) -> Listening {
    match (voice, microphone) {
        (Voice::Off, _) => Listening::Off,
        (Voice::Listening, Microphone::Asking(_)) => Listening::WaitingForPermission,
        (Voice::Listening, Microphone::On(_)) => Listening::On,
        (Voice::Listening, _) => Listening::Starting,
        (Voice::Finishing, _) => Listening::Finishing,
    }
}

/// The open pop-up, if this recording belongs to it.
pub(super) fn recording<S>(open: &mut Option<Open<S>>, session: Session) -> Option<&mut Open<S>> {
    open.as_mut()
        .filter(|open| open.recording.session == session)
}

/// How to record with the chosen service; `None` if there is no such service.
fn plan(settings: &Settings, services: &[Arc<dyn AudioService>]) -> Option<Plan> {
    let service = services
        .iter()
        .find(|service| service.id() == settings.audio)?;
    let account = audio_account(service.id());
    let saved = settings.options.get(&account).cloned().unwrap_or_default();
    let options = in_use(service.options(), &saved);
    Some(Plan {
        service: Arc::clone(service),
        account,
        options,
    })
}

fn no_service() -> Failure {
    Failure {
        kind: FailureKind::Service,
        message: "The chosen audio provider is not available.".into(),
    }
}

fn microphone_blocked() -> Failure {
    Failure {
        kind: FailureKind::MicBlocked,
        message: "Micropop is not allowed to use the microphone.".into(),
    }
}
