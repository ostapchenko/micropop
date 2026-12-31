//! Decides what each command, key press, callback and timer leads to.

mod history;
mod microphones;
mod settings;

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use std::vec;

use global_hotkey::hotkey::HotKey;

use crate::clipboard::CopyError;
use crate::dictation::{Dictation, Effect, Event, State, Status};
use crate::history_model::{Deletion, HistoryModel, Load, View};
use crate::microphones::{Device, Devices};
use crate::notice::{Notice, NoticeAction};
use crate::secrets::{ApiKey, SecretError};
use crate::services::{Failure, FailureKind};
use crate::settings::{OptionValues, Settings, stt_account};
use crate::settings_model::{ServiceInfo, SettingsModel, Test, TestedKey};
use crate::shortcuts::{self, DICTATION, ShortcutError};
use crate::speech::core::SpeechEvent;
use crate::speech::microphone::MicAccess;
use crate::store::{DictationEntry, StoreError};
use crate::stt::SttService;
use crate::typing::{self, Readiness, RunningApp, TypingError};
use crate::ui::dictation_popup::Stage;

/// How often time limits are checked and live text is saved.
const TICK: Duration = Duration::from_millis(250);
/// How long the previous app gets to take the keyboard back before the typing.
const FOCUS_DELAY: Duration = Duration::from_millis(50);
/// How long Micropop waits for macOS to make the previous app active again.
const SWITCH_LIMIT: Duration = Duration::from_secs(1);
/// How long each typed character gets before the next, so that a remote computer keeps up.
const TYPE_DELAY: Duration = Duration::from_millis(10);
/// How often a held Enter is checked.
const ENTER_CHECK: Duration = Duration::from_millis(10);

/// Identifies one dictation, so that callbacks of an earlier one can be told apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Session(u64);

/// What a delay was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Timer {
    /// The regular check while a dictation is live.
    Tick,
    /// Enter may have been let go.
    Enter,
    /// The previous app should have the keyboard by now.
    Insert,
    /// The next character can be typed.
    Type,
}

/// A speech session in progress. Dropping it stops the microphone and discards the rest.
pub(crate) trait Speech {
    /// Stops the microphone and collects the last words.
    fn finish(&mut self);

    /// Applies the time limits.
    fn tick(&mut self);
}

/// The parts of the app and of macOS that the controller uses.
///
/// Only [`flush`](Self::flush) waits. What takes time answers later, through the controller
/// method named.
pub(crate) trait Platform {
    /// A speech session.
    type Speech: Speech;

    /// Opens the pop-up and gives it the keyboard.
    fn show(&mut self);
    /// Opens the pop-up again for the same dictation, where it was.
    fn bring_back(&mut self);
    /// Gives the open pop-up the keyboard again.
    fn focus(&mut self);
    /// Closes the pop-up. The keyboard returns to the active app.
    fn hide(&mut self);
    /// Hides all of Micropop, which makes the previous app active again.
    fn hide_app(&mut self);
    /// Shows a dictation in the pop-up.
    fn render(&mut self, stage: &Stage, text: &str, notice: Option<&Notice>);
    /// Gives the keyboard to the Micropop window that had it last, pop-ups aside.
    fn focus_window(&mut self);
    /// Whether Micropop is the active app, which would receive the typing itself.
    fn is_active(&mut self) -> bool;
    /// Whether an Enter key is physically down.
    fn enter_is_down(&mut self) -> bool;
    /// Whether Command, Control, Option or Shift is physically down.
    fn modifier_is_down(&mut self) -> bool;

    /// Reads the API key saved under `account`. Answers with [`Controller::key_read`].
    fn read_key(&mut self, session: Session, account: String);
    /// Whether the microphone may be used.
    fn microphone_access(&mut self) -> MicAccess;
    /// Asks the owner to allow the microphone. Answers with [`Controller::microphone_answered`].
    fn request_microphone(&mut self, session: Session);
    /// Starts recording. Answers with [`Controller::speech_started`], and reports to
    /// [`Controller::speech_event`], possibly before that answer.
    fn start_speech(
        &mut self,
        session: Session,
        service: Arc<dyn SttService>,
        key: ApiKey,
        options: OptionValues,
        device: Option<Device>,
    );
    /// Goes on listening with this microphone, or the system default. Answers with
    /// [`Controller::microphone_switched`].
    fn switch_microphone(
        &mut self,
        session: Session,
        speech: &Self::Speech,
        device: Option<Device>,
    );
    /// Looks up the connected microphones. Answers with [`Controller::microphones_loaded`].
    fn load_microphones(&mut self);
    /// Offers these microphones in the pop-up and shows the chosen one.
    fn show_microphones(&mut self, devices: &Devices, chosen: Option<&Device>);

    /// Replaces the clipboard with this text.
    fn copy(&mut self, text: &str) -> Result<(), CopyError>;
    /// Whether typing would reach the previous app.
    fn typing_readiness(&mut self) -> Readiness;
    /// Has macOS ask the owner to allow pasting.
    fn request_typing_access(&mut self);
    /// The app that gets what is typed.
    fn front_app(&mut self) -> Option<RunningApp>;
    /// Types one character into the active app.
    fn type_character(&mut self, character: char) -> Result<(), TypingError>;

    /// Loads the settings. Answers with [`Controller::settings_loaded`].
    fn load_settings(&mut self);
    /// Writes the settings. Answers with [`Answer::Stored`](crate::settings_model::Answer).
    fn store_settings(&mut self, settings: Settings);
    /// Opens the Settings window or brings it to the front, showing this.
    fn show_settings(&mut self, settings: &SettingsModel);
    /// Updates the Settings window.
    fn render_settings(&mut self, settings: &SettingsModel);
    /// Lets go of the Settings window once it is closed.
    fn close_settings(&mut self);
    /// Looks for a key. Answers with [`Answer::KeyFound`](crate::settings_model::Answer).
    fn find_key(&mut self, account: String);
    /// Saves a key. Answers with [`Answer::KeySaved`](crate::settings_model::Answer).
    fn save_key(&mut self, account: String, key: ApiKey);
    /// Tries a key. Answers with [`Answer::KeyTested`](crate::settings_model::Answer).
    fn test_key(
        &mut self,
        test: Test,
        service: Arc<dyn SttService>,
        account: String,
        key: TestedKey,
    );

    /// Releases the global shortcuts.
    fn pause_shortcuts(&mut self) -> Result<(), ShortcutError>;
    /// Listens for the global shortcuts again.
    fn resume_shortcuts(&mut self) -> Result<(), ShortcutError>;
    /// Gives a global shortcut its combination.
    fn set_shortcut(&mut self, name: &str, key: HotKey) -> Result<(), ShortcutError>;
    /// Writes a dictation to History. Failures go to [`Controller::history_failed`].
    fn save(&mut self, entry: &DictationEntry, text: String, status: Status);
    /// Removes a dictation from History. Failures go to [`Controller::history_failed`].
    fn discard(&mut self, entry: &DictationEntry);
    /// Notes, in order with the other changes to History, that the owner edited a dictation.
    fn note_edit(&mut self, entry: &DictationEntry);
    /// Deletes from History. Failures go to [`Controller::deletion_failed`].
    fn delete(&mut self, deletion: Deletion);
    /// Reads a page of History. Answers with [`Controller::history_loaded`].
    fn load_history(&mut self, load: Load);
    /// Opens the History window or brings it to the front, showing this.
    fn show_history(&mut self, view: &View);
    /// Updates the History window.
    fn render_history(&mut self, view: &View);
    /// Lets go of the History window once it is closed.
    fn close_history(&mut self);
    /// Opens the About window or brings it to the front.
    fn show_about(&mut self);
    /// Lets go of the About window once it is closed.
    fn close_about(&mut self);
    /// Waits until everything has been written.
    fn flush(&mut self);

    /// Calls [`Controller::timer`] once, after `delay`.
    fn after(&mut self, delay: Duration, session: Session, timer: Timer);
}

/// What a dictation needs to start recording, as chosen when it was opened.
#[derive(Clone)]
struct Plan {
    service: Arc<dyn SttService>,
    /// The name the service's key and options are saved under.
    account: String,
    options: OptionValues,
}

enum Microphone<S> {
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

/// How far the pop-up is with leaving the screen to the previous app.
enum Leaving {
    /// It stays.
    No,
    /// It goes once Enter is up: a held Enter would repeat in the previous app, and could
    /// send a message there.
    WhenEnterIsUp,
    /// It is hidden, and the typing starts once the previous app is active.
    Hidden { since: Instant },
    /// It is hidden while the text is typed, and this is what is left.
    Typing {
        rest: vec::IntoIter<char>,
        into: Option<RunningApp>,
    },
}

/// The dictation in the pop-up.
struct Open<S> {
    session: Session,
    dictation: Dictation,
    microphone: Microphone<S>,
    entry: DictationEntry,
    notice: Option<Notice>,
    /// Warnings that have been shown, and stay until the pop-up closes.
    warnings: Vec<String>,
    /// What needs saying about the microphone.
    microphone_notice: Option<String>,
    /// The microphone last asked for that did start.
    device: Option<Device>,
    leaving: Leaving,
}

/// Runs dictations on a [`Platform`].
pub(crate) struct Controller<P: Platform> {
    platform: P,
    services: Vec<Arc<dyn SttService>>,
    settings: SettingsModel,
    history: HistoryModel,
    /// Whether the About window is open.
    about: bool,
    /// `None` until they are looked up.
    devices: Option<Devices>,
    open: Option<Open<P::Speech>>,
    sessions: u64,
    /// Warnings not shown yet.
    warnings: Vec<String>,
    typing_access_requested: bool,
}

impl<P: Platform> Controller<P> {
    /// A controller that waits for [`launch`](Self::launch).
    pub(crate) fn new(platform: P, services: Vec<Arc<dyn SttService>>) -> Self {
        let infos = services
            .iter()
            .map(|service| ServiceInfo::from(&**service))
            .collect();
        Self {
            platform,
            services,
            settings: SettingsModel::new(infos),
            history: HistoryModel::default(),
            about: false,
            devices: None,
            open: None,
            sessions: 0,
            warnings: Vec::new(),
            typing_access_requested: false,
        }
    }

    /// Prepares the app. The first dictation opens once the settings are there.
    pub(crate) fn launch(&mut self) {
        // The first use of the database also marks what a crash left behind as failed.
        self.platform.load_settings();
    }

    /// Sets up the shortcut and opens the first dictation.
    pub(crate) fn settings_loaded(&mut self, loaded: Result<Settings, StoreError>, now: Instant) {
        if let Err(error) = &loaded {
            self.warn(format!("Using the default settings: {error}."));
        }
        let effects = self.settings.loaded(loaded);
        self.set_saved_shortcut();
        self.carry_out_settings(effects);
        self.start_dictation(now);
    }

    fn set_saved_shortcut(&mut self) {
        let saved = self.settings.current();
        if let Some(combination) = saved.and_then(|settings| settings.shortcuts.get(DICTATION)) {
            let set = shortcuts::parse(combination)
                .and_then(|key| self.platform.set_shortcut(DICTATION, key));
            if let Err(error) = set {
                self.settings.shortcut_not_set(&error);
                self.warn(format!(
                    "The dictation shortcut does not work, but Dictate in the menu bar does. {error}."
                ));
            }
        }
    }

    /// The shortcut opens a dictation, or finishes and inserts the open one. One that failed or
    /// has no text is only brought forward.
    pub(crate) fn shortcut_pressed(&mut self, now: Instant) {
        let submits = self.open.as_ref().is_some_and(|open| {
            let complete =
                *open.dictation.state() == State::Finished && !open.dictation.text().is_empty();
            matches!(open.leaving, Leaving::No) && (open.dictation.is_live() || complete)
        });
        if submits {
            self.handle(Event::Submit, now);
        } else {
            self.start_dictation(now);
        }
    }

    /// Opens a dictation, or returns to the open one.
    pub(crate) fn start_dictation(&mut self, now: Instant) {
        if let Some(open) = &self.open {
            match open.leaving {
                Leaving::No | Leaving::WhenEnterIsUp => self.platform.focus(),
                // Showing the pop-up now would make it the target of its own typing.
                Leaving::Hidden { .. } | Leaving::Typing { .. } => {}
            }
            return;
        }
        // Until the settings are loaded there is nothing to do: loading them opens a dictation.
        let Some(settings) = self.settings.current() else {
            return;
        };
        let plan = plan(settings, &self.services);

        self.sessions += 1;
        let session = Session(self.sessions);
        let account = plan.as_ref().map(|plan| plan.account.clone());
        self.open = Some(Open {
            session,
            dictation: Dictation::new(now),
            microphone: plan.map_or(Microphone::Off, Microphone::NotOpened),
            entry: DictationEntry::new(SystemTime::now()),
            notice: None,
            warnings: Vec::new(),
            microphone_notice: None,
            device: None,
            leaving: Leaving::No,
        });
        self.render();
        self.platform.show();
        self.platform.after(TICK, session, Timer::Tick);
        self.platform.load_microphones();
        match account {
            Some(account) => self.platform.read_key(session, account),
            None => self.speech_event(session, SpeechEvent::Failed(no_service()), now),
        }
    }

    /// Takes in what the owner did in the pop-up.
    pub(crate) fn popup_event(&mut self, event: Event, now: Instant) {
        let Some(open) = &self.open else { return };
        let wanted = match open.leaving {
            Leaving::No => true,
            // Another Enter must not insert twice, and an edit would not be inserted.
            Leaving::WhenEnterIsUp => matches!(event, Event::Escape | Event::Copy { .. }),
            Leaving::Hidden { .. } | Leaving::Typing { .. } => false,
        };
        if wanted {
            if let Event::Edited(_) = event {
                self.platform.note_edit(&open.entry);
            }
            self.handle(event, now);
        }
    }

    /// Goes on with the key that was asked for, which is kept only to be passed on.
    pub(crate) fn key_read(
        &mut self,
        session: Session,
        key: Result<Option<ApiKey>, SecretError>,
        now: Instant,
    ) {
        let device = self.chosen_microphone();
        let Some(open) = current(&mut self.open, session) else {
            return;
        };
        let Microphone::NotOpened(plan) = &open.microphone else {
            return;
        };
        let failure = match key {
            Ok(Some(key)) => match self.platform.microphone_access() {
                MicAccess::Allowed => {
                    let (service, options) = (Arc::clone(&plan.service), plan.options.clone());
                    open.microphone = Microphone::Opening;
                    open.device.clone_from(&device);
                    self.platform
                        .start_speech(session, service, key, options, device);
                    return;
                }
                MicAccess::NotAsked => {
                    open.microphone = Microphone::Asking(plan.clone());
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
        let Some(open) = current(&mut self.open, session) else {
            return;
        };
        let Microphone::Asking(plan) = &open.microphone else {
            return;
        };
        let (plan, account) = (plan.clone(), plan.account.clone());
        // The question had the keyboard.
        self.platform.focus();
        if granted {
            open.microphone = Microphone::NotOpened(plan);
            self.render();
            // Read again rather than kept while the question was on screen.
            self.platform.read_key(session, account);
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
        let Some(open) = current(&mut self.open, session) else {
            return;
        };
        let Microphone::Opening = open.microphone else {
            return;
        };
        if matches!(open.dictation.state(), State::Finishing { .. }) {
            speech.finish();
        }
        open.microphone = Microphone::On(speech);
        let device = open.device.clone();
        self.render();
        // Another one may have been chosen meanwhile.
        if self.chosen_microphone() != device {
            self.switch_microphone();
        }
    }

    /// Takes in what a speech session reports.
    pub(crate) fn speech_event(&mut self, session: Session, event: SpeechEvent, now: Instant) {
        let Some(open) = current(&mut self.open, session) else {
            return;
        };
        match &event {
            SpeechEvent::Finished => {
                open.microphone = Microphone::Off;
                // Without words the pop-up closes.
                if open.dictation.text().is_empty() && self.platform.enter_is_down() {
                    return self.wait_for_enter();
                }
            }
            // The dictation then cancels the session itself.
            SpeechEvent::Failed(failure) if open.dictation.is_live() => {
                open.notice = Some(failure_notice(failure));
            }
            SpeechEvent::Text(_) | SpeechEvent::Idle | SpeechEvent::Failed(_) => {}
        }
        self.handle(Event::Speech(event), now);
    }

    /// Takes in that a delay is over.
    pub(crate) fn timer(&mut self, session: Session, timer: Timer, now: Instant) {
        let Some(open) = current(&mut self.open, session) else {
            return;
        };
        match timer {
            // Once the text is complete, nothing is left to check.
            Timer::Tick if !open.dictation.is_live() => {}
            Timer::Tick => {
                self.platform.after(TICK, session, Timer::Tick);
                if let Microphone::On(speech) = &mut open.microphone {
                    speech.tick();
                }
                self.handle(Event::Tick, now);
            }
            Timer::Enter if self.platform.enter_is_down() => self.wait_for_enter(),
            Timer::Enter => {
                open.leaving = Leaving::No;
                if open.dictation.is_live() {
                    self.handle(Event::Speech(SpeechEvent::Finished), now);
                } else {
                    self.leave_for_typing(now);
                }
            }
            Timer::Insert => self.start_typing(now),
            Timer::Type => self.type_next(now),
        }
    }

    /// Tells the owner that History misses something.
    pub(crate) fn history_failed(&mut self, error: &StoreError) {
        self.warn(format!("History could not be updated: {error}."));
    }

    /// Shows a warning in the open pop-up, or else in the next one.
    pub(crate) fn warn(&mut self, warning: String) {
        self.warnings.push(warning);
        self.render();
    }

    /// Finishes a live dictation without inserting it, as nobody is there to see that the
    /// microphone is on.
    pub(crate) fn away(&mut self, now: Instant) {
        self.handle(Event::Away, now);
    }

    /// Ends the open dictation and waits until it is saved.
    pub(crate) fn quit(&mut self, now: Instant) {
        self.handle(Event::Quit, now);
        self.platform.flush();
    }

    fn handle(&mut self, event: Event, now: Instant) {
        let Some(open) = &mut self.open else { return };
        for effect in open.dictation.handle(event, now) {
            self.carry_out(effect, now);
        }
        let Some(open) = &self.open else { return };
        // Finishing before anything was recorded leaves no last words to wait for.
        if let (Microphone::NotOpened(_) | Microphone::Asking(_), State::Finishing { .. }) =
            (&open.microphone, open.dictation.state())
        {
            self.speech_event(open.session, SpeechEvent::Finished, now);
        }
    }

    fn carry_out(&mut self, effect: Effect, now: Instant) {
        let Some(open) = &mut self.open else { return };
        match effect {
            Effect::Render => self.render(),
            Effect::FinishSpeech => {
                if let Microphone::On(speech) = &mut open.microphone {
                    speech.finish();
                }
            }
            Effect::CancelSpeech => open.microphone = Microphone::Off,
            Effect::Save { text, status } => self.platform.save(&open.entry, text, status),
            Effect::Discard => self.platform.discard(&open.entry),
            Effect::CopyText(text) => {
                if let Err(error) = self.platform.copy(&text) {
                    // The pop-up is closing, so this is for the next one.
                    self.warnings
                        .push(format!("{error}. The last dictation is in History."));
                }
            }
            // The text is the one that is open.
            Effect::Insert(_) => self.insert(now),
            Effect::Close => {
                self.open = None;
                self.hide_popup();
                self.refresh_history();
            }
        }
    }

    fn insert(&mut self, now: Instant) {
        let trouble = self.typing_trouble();
        let Some(open) = &mut self.open else { return };
        open.notice = trouble;
        if open.notice.is_some() {
            self.render();
        } else if self.platform.enter_is_down() {
            self.wait_for_enter();
        } else {
            self.leave_for_typing(now);
        }
    }

    fn wait_for_enter(&mut self) {
        let Some(open) = &mut self.open else { return };
        open.leaving = Leaving::WhenEnterIsUp;
        self.platform.after(ENTER_CHECK, open.session, Timer::Enter);
    }

    fn leave_for_typing(&mut self, now: Instant) {
        let Some(open) = &mut self.open else { return };
        open.leaving = Leaving::Hidden { since: now };
        let session = open.session;
        self.hide_popup();
        self.platform.after(FOCUS_DELAY, session, Timer::Insert);
    }

    /// Closes the pop-up and returns the keyboard to where the owner was.
    fn hide_popup(&mut self) {
        self.platform.hide();
        self.return_keyboard();
    }

    /// Returns the keyboard after a window has closed. An open pop-up still needs the app, and
    /// returns the keyboard itself when it closes.
    fn window_closed(&mut self) {
        if self.open.is_none() {
            self.return_keyboard();
        }
    }

    fn return_keyboard(&mut self) {
        // Opening Micropop from Raycast or the Finder makes it the active app.
        if self.platform.is_active() {
            if self.has_window() {
                self.platform.focus_window();
            } else {
                self.platform.hide_app();
            }
        }
    }

    /// Opens the About window, or brings it to the front.
    pub(crate) fn open_about(&mut self, now: Instant) {
        self.about = true;
        self.close_wordless_popup(now);
        self.platform.show_about();
    }

    /// Takes in that the About window was closed.
    pub(crate) fn about_closed(&mut self) {
        self.about = false;
        self.platform.close_about();
        self.window_closed();
    }

    /// Whether a window other than the pop-up is open.
    fn has_window(&self) -> bool {
        self.settings.is_open() || self.history.is_open() || self.about
    }

    /// A pop-up that has ended without words has nothing to lose, and would cover a window.
    fn close_wordless_popup(&mut self, now: Instant) {
        let wordless = self
            .open
            .as_ref()
            .is_some_and(|open| !open.dictation.is_live() && open.dictation.text().is_empty());
        if wordless {
            self.popup_event(Event::Escape, now);
        }
    }

    fn start_typing(&mut self, now: Instant) {
        let Some(open) = &self.open else { return };
        let Leaving::Hidden { since } = open.leaving else {
            return;
        };
        if self.platform.is_active() {
            if now.duration_since(since) < SWITCH_LIMIT {
                self.platform
                    .after(FOCUS_DELAY, open.session, Timer::Insert);
                return;
            }
            let trouble = Notice::Warning(
                "The previous app did not come back. Copy the text and paste it yourself.".into(),
            );
            return self.inserted(Some(trouble), now);
        }
        let into = self.platform.front_app();
        let Some(open) = &mut self.open else { return };
        let text: Vec<char> = typing::single_line(open.dictation.text()).chars().collect();
        open.leaving = Leaving::Typing {
            rest: text.into_iter(),
            into,
        };
        self.type_next(now);
    }

    /// Closes the pop-up after an insert, or brings it back to say what went wrong.
    fn inserted(&mut self, trouble: Option<Notice>, now: Instant) {
        let Some(open) = &mut self.open else { return };
        open.leaving = Leaving::No;
        open.notice = trouble;
        if open.notice.is_some() {
            self.render();
            self.platform.bring_back();
        } else {
            self.handle(Event::Inserted, now);
        }
    }

    /// Types one character, and comes back for the next.
    fn type_next(&mut self, now: Instant) {
        let Some(Open {
            leaving: Leaving::Typing { into, .. },
            ..
        }) = &self.open
        else {
            return;
        };
        // Checked each time: the rest must not end up in another app.
        let trouble = if self.platform.front_app() == *into {
            self.typing_trouble()
        } else {
            Some(Notice::Warning(
                "Typing stopped because another app came to the front. The whole text is still here."
                    .into(),
            ))
        };
        if trouble.is_some() {
            return self.inserted(trouble, now);
        }
        // A key the owner holds would turn the characters into shortcuts.
        let wait = self.platform.modifier_is_down();
        let Some(open) = &mut self.open else { return };
        let Leaving::Typing { rest, .. } = &mut open.leaving else {
            return;
        };
        if !wait {
            let Some(character) = rest.next() else {
                return self.inserted(None, now);
            };
            if let Err(error) = self.platform.type_character(character) {
                let trouble = Notice::Error {
                    text: format!("{error}. It is still here, so you can copy it."),
                    action: None,
                };
                return self.inserted(Some(trouble), now);
            }
        }
        self.platform.after(TYPE_DELAY, open.session, Timer::Type);
    }

    /// Why typing would not arrive, if so. Asks for the permission the first time it is missing.
    fn typing_trouble(&mut self) -> Option<Notice> {
        // Micropop does not know which app came before its own window.
        if self.has_window() && self.platform.is_active() {
            return Some(Notice::Warning(
                "Micropop is in front, so it cannot tell where to insert the text. Copy it and \
                 paste it yourself."
                    .into(),
            ));
        }
        match self.platform.typing_readiness() {
            Readiness::Ready => None,
            Readiness::NeedsPermission => {
                if !self.typing_access_requested {
                    self.typing_access_requested = true;
                    self.platform.request_typing_access();
                }
                Some(Notice::Error {
                    text: "To insert text, Micropop needs to be allowed under Accessibility in \
                           System Settings. Until then, copy it and paste it yourself."
                        .into(),
                    action: Some(NoticeAction::OpenAccessibilitySettings),
                })
            }
            Readiness::SecureInput => Some(Notice::Warning(
                "macOS blocks inserting while a password field is in use. Copy the text and paste \
                 it yourself."
                    .into(),
            )),
        }
    }

    fn render(&mut self) {
        // While hidden for the insert, warnings are kept for when they can be seen.
        let Some(open) = &mut self.open else { return };
        if let Leaving::Hidden { .. } | Leaving::Typing { .. } = open.leaving {
            return;
        }
        for warning in self.warnings.drain(..) {
            if !open.warnings.contains(&warning) {
                open.warnings.push(warning);
            }
        }
        let warnings: Vec<_> = open
            .warnings
            .iter()
            .chain(&open.microphone_notice)
            .cloned()
            .collect();
        let notice = with_warnings(open.notice.as_ref(), &warnings);
        let stage = stage(&open.microphone, open.dictation.state());
        self.platform
            .render(&stage, open.dictation.text(), notice.as_ref());
    }
}

/// The open dictation, if it is the one meant.
fn current<S>(open: &mut Option<Open<S>>, session: Session) -> Option<&mut Open<S>> {
    open.as_mut().filter(|open| open.session == session)
}

/// What the pop-up says is going on. Only it needs to know whether listening has begun.
fn stage<S>(microphone: &Microphone<S>, state: &State) -> Stage {
    match (state, microphone) {
        (State::Listening, Microphone::Asking(_)) => Stage::WaitingForPermission,
        (State::Listening, Microphone::NotOpened(_) | Microphone::Opening | Microphone::Off) => {
            Stage::Starting
        }
        (State::Listening, Microphone::On(_))
        | (State::Finishing { .. } | State::Finished | State::Failed(_) | State::Closed, _) => {
            Stage::Running(state.clone())
        }
    }
}

/// How to record with the chosen service; `None` if there is no such service.
fn plan(settings: &Settings, services: &[Arc<dyn SttService>]) -> Option<Plan> {
    let service = services
        .iter()
        .find(|service| service.id() == settings.stt)?;
    let account = stt_account(service.id());
    let options = settings.options.get(&account).cloned().unwrap_or_default();
    Some(Plan {
        service: Arc::clone(service),
        account,
        options,
    })
}

fn no_service() -> Failure {
    Failure {
        kind: FailureKind::Service,
        message: "The chosen speech service is not available.".into(),
    }
}

fn microphone_blocked() -> Failure {
    Failure {
        kind: FailureKind::MicBlocked,
        message: "Micropop is not allowed to use the microphone.".into(),
    }
}

fn failure_notice(failure: &Failure) -> Notice {
    let action = match failure.kind {
        FailureKind::NoKey | FailureKind::KeyRejected => Some(NoticeAction::OpenSettings),
        FailureKind::MicBlocked => Some(NoticeAction::OpenMicrophoneSettings),
        FailureKind::NoMicrophone | FailureKind::Connection | FailureKind::Service => None,
    };
    Notice::Error {
        text: failure.message.clone(),
        action,
    }
}

/// One notice that says everything, as the pop-up has room for one.
fn with_warnings(notice: Option<&Notice>, warnings: &[String]) -> Option<Notice> {
    if warnings.is_empty() {
        return notice.cloned();
    }
    let warnings = warnings.join("\n");
    Some(match notice {
        Some(Notice::Error { text, action }) => Notice::Error {
            text: format!("{text}\n{warnings}"),
            action: *action,
        },
        Some(Notice::Warning(text) | Notice::Info(text)) => {
            Notice::Warning(format!("{text}\n{warnings}"))
        }
        None => Notice::Warning(warnings),
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::mem;
    use std::rc::Rc;

    use tempfile::TempDir;

    use super::*;
    use crate::dictation::Next;
    use crate::store::Store;
    use crate::stt;

    const ENTER: Event = Event::Enter { repeat: false };
    const KEY: &str = "secret-key";

    /// What the controller had done, in order.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) enum Call {
        Show,
        BringBack,
        Focus,
        Hide,
        HideApp,
        FocusWindow,
        LoadHistory(usize),
        ShowHistory,
        RenderHistory,
        CloseHistory,
        ShowAbout,
        CloseAbout,
        ShowSettings,
        RenderSettings,
        CloseSettings,
        StoreSettings(Settings),
        FindKey(String),
        SaveKey(String, ApiKey),
        TestKey(Test, String, TestedKey),
        PauseShortcuts,
        ResumeShortcuts,
        Render,
        ReadKey(String),
        RequestMicrophone,
        StartSpeech(OptionValues),
        SwitchMicrophone(Option<Device>),
        FinishSpeech,
        TickSpeech,
        StopSpeech,
        Copy(String),
        RequestTypingAccess,
        Type(char),
        LoadSettings,
        SetShortcut(String, HotKey),
        Save(String, Status),
        Discard,
        Flush,
        After(Duration, Timer),
    }

    type Log = Rc<RefCell<Vec<Call>>>;

    pub(super) struct FakeSpeech(Log);

    impl Speech for FakeSpeech {
        fn finish(&mut self) {
            self.0.borrow_mut().push(Call::FinishSpeech);
        }

        fn tick(&mut self) {
            self.0.borrow_mut().push(Call::TickSpeech);
        }
    }

    impl Drop for FakeSpeech {
        fn drop(&mut self) {
            self.0.borrow_mut().push(Call::StopSpeech);
        }
    }

    /// Records every call. History is a real database in a temporary folder.
    #[allow(
        clippy::struct_excessive_bools,
        reason = "each is a separate fact about the Mac that a test sets"
    )]
    pub(super) struct FakePlatform {
        log: Log,
        pub(super) store: Store,
        /// Pages of History asked for and not answered yet.
        pub(super) loads: Vec<Load>,
        _folder: TempDir,
        access: MicAccess,
        readiness: Readiness,
        pub(super) copy_result: Result<(), CopyError>,
        typing_result: Result<(), TypingError>,
        pub(super) shortcut_result: Result<(), ShortcutError>,
        shown: Option<(Stage, String, Option<Notice>)>,
        pub(super) active: bool,
        enter_down: bool,
        modifier_down: bool,
        /// The microphones speech sessions were started with.
        pub(super) started_with: Vec<Option<Device>>,
        pub(super) microphone_loads: usize,
        front_app: Option<RunningApp>,
    }

    impl FakePlatform {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            Self {
                log: Log::default(),
                store: Store::open(&folder.path().join("history.sqlite")).unwrap(),
                loads: Vec::new(),
                _folder: folder,
                access: MicAccess::Allowed,
                readiness: Readiness::Ready,
                copy_result: Ok(()),
                typing_result: Ok(()),
                shortcut_result: Ok(()),
                shown: None,
                active: false,
                enter_down: false,
                modifier_down: false,
                started_with: Vec::new(),
                microphone_loads: 0,
                front_app: Some(RunningApp(1)),
            }
        }

        fn log(&self, call: Call) {
            self.log.borrow_mut().push(call);
        }
    }

    impl Platform for FakePlatform {
        type Speech = FakeSpeech;

        fn show(&mut self) {
            self.log(Call::Show);
        }

        fn bring_back(&mut self) {
            self.log(Call::BringBack);
        }

        fn focus(&mut self) {
            self.log(Call::Focus);
        }

        fn hide(&mut self) {
            self.log(Call::Hide);
        }

        fn hide_app(&mut self) {
            self.log(Call::HideApp);
        }

        fn focus_window(&mut self) {
            self.log(Call::FocusWindow);
        }

        fn note_edit(&mut self, entry: &DictationEntry) {
            entry.edited(&self.store).unwrap();
        }

        fn delete(&mut self, deletion: Deletion) {
            match deletion {
                Deletion::Entry(id) => self.store.delete_dictation(id).unwrap(),
                Deletion::All => self.store.clear_dictations().unwrap(),
            }
        }

        fn load_history(&mut self, load: Load) {
            self.loads.push(load);
            self.log(Call::LoadHistory(load.page));
        }

        fn show_history(&mut self, _view: &View) {
            self.log(Call::ShowHistory);
        }

        fn render_history(&mut self, _view: &View) {
            self.log(Call::RenderHistory);
        }

        fn show_about(&mut self) {
            self.log(Call::ShowAbout);
        }

        fn close_about(&mut self) {
            self.log(Call::CloseAbout);
        }

        fn close_history(&mut self) {
            self.log(Call::CloseHistory);
        }

        fn store_settings(&mut self, settings: Settings) {
            self.log(Call::StoreSettings(settings));
        }

        fn show_settings(&mut self, _settings: &SettingsModel) {
            self.log(Call::ShowSettings);
        }

        fn render_settings(&mut self, _settings: &SettingsModel) {
            self.log(Call::RenderSettings);
        }

        fn close_settings(&mut self) {
            self.log(Call::CloseSettings);
        }

        fn find_key(&mut self, account: String) {
            self.log(Call::FindKey(account));
        }

        fn save_key(&mut self, account: String, key: ApiKey) {
            self.log(Call::SaveKey(account, key));
        }

        fn test_key(
            &mut self,
            test: Test,
            _service: Arc<dyn SttService>,
            account: String,
            key: TestedKey,
        ) {
            self.log(Call::TestKey(test, account, key));
        }

        fn pause_shortcuts(&mut self) -> Result<(), ShortcutError> {
            self.log(Call::PauseShortcuts);
            Ok(())
        }

        fn resume_shortcuts(&mut self) -> Result<(), ShortcutError> {
            self.log(Call::ResumeShortcuts);
            Ok(())
        }

        fn render(&mut self, stage: &Stage, text: &str, notice: Option<&Notice>) {
            self.shown = Some((stage.clone(), text.into(), notice.cloned()));
            self.log(Call::Render);
        }

        fn is_active(&mut self) -> bool {
            self.active
        }

        fn enter_is_down(&mut self) -> bool {
            self.enter_down
        }

        fn modifier_is_down(&mut self) -> bool {
            self.modifier_down
        }

        fn read_key(&mut self, _session: Session, account: String) {
            self.log(Call::ReadKey(account));
        }

        fn microphone_access(&mut self) -> MicAccess {
            self.access
        }

        fn request_microphone(&mut self, _session: Session) {
            self.log(Call::RequestMicrophone);
        }

        fn start_speech(
            &mut self,
            _session: Session,
            service: Arc<dyn SttService>,
            key: ApiKey,
            options: OptionValues,
            device: Option<Device>,
        ) {
            self.started_with.push(device);
            assert_eq!((service.id(), key.as_str()), ("deepgram", KEY));
            self.log(Call::StartSpeech(options));
        }

        fn switch_microphone(
            &mut self,
            _session: Session,
            _speech: &FakeSpeech,
            device: Option<Device>,
        ) {
            self.log(Call::SwitchMicrophone(device));
        }

        fn load_microphones(&mut self) {
            self.microphone_loads += 1;
        }

        fn show_microphones(&mut self, _devices: &Devices, _chosen: Option<&Device>) {}

        fn copy(&mut self, text: &str) -> Result<(), CopyError> {
            self.log(Call::Copy(text.into()));
            self.copy_result
        }

        fn typing_readiness(&mut self) -> Readiness {
            self.readiness
        }

        fn request_typing_access(&mut self) {
            self.log(Call::RequestTypingAccess);
        }

        fn front_app(&mut self) -> Option<RunningApp> {
            self.front_app
        }

        fn type_character(&mut self, character: char) -> Result<(), TypingError> {
            self.log(Call::Type(character));
            self.typing_result
        }

        fn load_settings(&mut self) {
            self.log(Call::LoadSettings);
        }

        fn set_shortcut(&mut self, name: &str, key: HotKey) -> Result<(), ShortcutError> {
            self.log(Call::SetShortcut(name.into(), key));
            self.shortcut_result.clone()
        }

        fn save(&mut self, entry: &DictationEntry, text: String, status: Status) {
            entry.save(&mut self.store, &text, status).unwrap();
            self.log(Call::Save(text, status));
        }

        fn discard(&mut self, entry: &DictationEntry) {
            entry.discard(&mut self.store).unwrap();
            self.log(Call::Discard);
        }

        fn flush(&mut self) {
            self.log(Call::Flush);
        }

        fn after(&mut self, delay: Duration, _session: Session, timer: Timer) {
            self.log(Call::After(delay, timer));
        }
    }

    /// A controller on a fake platform, with a clock the test moves by hand.
    pub(super) struct Rig {
        pub(super) controller: Controller<FakePlatform>,
        pub(super) now: Instant,
    }

    impl Rig {
        /// Launched, but without its settings yet.
        pub(super) fn launched() -> Self {
            let mut controller = Controller::new(FakePlatform::new(), stt::all());
            controller.launch();
            Self {
                controller,
                now: Instant::now(),
            }
        }

        /// Running with the first pop-up closed and nothing recorded in the log.
        pub(super) fn idle() -> Self {
            let mut rig = Self::launched();
            rig.load(Settings::default());
            rig.popup(Event::Escape);
            rig.calls();
            rig
        }

        /// Listening, with nothing recorded in the log.
        pub(super) fn listening() -> Self {
            let mut rig = Self::idle();
            rig.open();
            rig.key();
            rig.started();
            rig.calls();
            rig
        }

        /// Finished with this text, and nothing recorded in the log.
        pub(super) fn finished(text: &str) -> Self {
            let mut rig = Self::listening();
            rig.finish_with(text);
            rig.calls();
            rig
        }

        fn load(&mut self, settings: Settings) {
            self.controller.settings_loaded(Ok(settings), self.now);
        }

        pub(super) fn open(&mut self) {
            self.controller.start_dictation(self.now);
        }

        /// The dictation opened last.
        fn session(&self) -> Session {
            Session(self.controller.sessions)
        }

        pub(super) fn key(&mut self) {
            self.key_result(Ok(Some(ApiKey::new(KEY))));
        }

        pub(super) fn key_result(&mut self, key: Result<Option<ApiKey>, SecretError>) {
            self.controller.key_read(self.session(), key, self.now);
        }

        fn answer(&mut self, granted: bool) {
            self.controller
                .microphone_answered(self.session(), granted, self.now);
        }

        pub(super) fn started(&mut self) {
            self.started_for(self.session());
        }

        fn started_for(&mut self, session: Session) {
            let speech = FakeSpeech(Rc::clone(&self.controller.platform.log));
            self.controller
                .speech_started(session, Ok(speech), self.now);
        }

        fn speech(&mut self, event: SpeechEvent) {
            self.controller
                .speech_event(self.session(), event, self.now);
        }

        pub(super) fn say(&mut self, text: &str) {
            self.speech(SpeechEvent::Text(text.into()));
        }

        pub(super) fn finish_with(&mut self, text: &str) {
            self.say(text);
            self.popup(ENTER);
            self.speech(SpeechEvent::Finished);
        }

        pub(super) fn popup(&mut self, event: Event) {
            self.controller.popup_event(event, self.now);
        }

        /// Lets the typing start and run to its end.
        pub(super) fn insert(&mut self) {
            self.timer(Timer::Insert);
            while self
                .controller
                .open
                .as_ref()
                .is_some_and(|open| matches!(open.leaving, Leaving::Typing { .. }))
            {
                self.timer(Timer::Type);
            }
        }

        fn away(&mut self) {
            self.controller.away(self.now);
        }

        pub(super) fn timer(&mut self, timer: Timer) {
            self.controller.timer(self.session(), timer, self.now);
        }

        pub(super) fn pass(&mut self, time: Duration) {
            self.now += time;
        }

        /// The calls since the last time this was asked.
        pub(super) fn calls(&mut self) -> Vec<Call> {
            mem::take(&mut *self.controller.platform.log.borrow_mut())
        }

        pub(super) fn is_open(&self) -> bool {
            self.controller.open.is_some()
        }

        fn stage(&self) -> Stage {
            self.controller.platform.shown.clone().unwrap().0
        }

        fn shown_state(&self) -> State {
            match self.stage() {
                Stage::Running(state) => state,
                Stage::Starting | Stage::WaitingForPermission => panic!("still starting"),
            }
        }

        fn shown_text(&self) -> String {
            self.controller.platform.shown.clone().unwrap().1
        }

        fn notice(&self) -> Option<Notice> {
            self.controller.platform.shown.clone().unwrap().2
        }

        /// The words of the notice.
        pub(super) fn notice_text(&self) -> String {
            match self.notice() {
                Some(Notice::Error { text, .. } | Notice::Warning(text) | Notice::Info(text)) => {
                    text
                }
                None => String::new(),
            }
        }

        fn notice_action(&self) -> Option<NoticeAction> {
            match self.notice() {
                Some(Notice::Error { action, .. }) => action,
                Some(Notice::Warning(_) | Notice::Info(_)) | None => None,
            }
        }

        /// History, oldest first.
        fn history(&self) -> Vec<(String, Status)> {
            let page = self.controller.platform.store.dictations(0).unwrap();
            page.entries
                .into_iter()
                .rev()
                .map(|entry| (entry.text, entry.status))
                .collect()
        }
    }

    fn failure(kind: FailureKind) -> Failure {
        Failure {
            kind,
            message: "It broke.".into(),
        }
    }

    fn saved(text: &str, status: Status) -> Call {
        Call::Save(text.into(), status)
    }

    /// What was typed.
    pub(super) fn typed(calls: &[Call]) -> String {
        calls
            .iter()
            .filter_map(|call| match call {
                Call::Type(character) => Some(*character),
                _ => None,
            })
            .collect()
    }

    fn tick() -> Call {
        Call::After(TICK, Timer::Tick)
    }

    fn starts_speech(calls: &[Call]) -> bool {
        calls
            .iter()
            .any(|call| matches!(call, Call::StartSpeech(_)))
    }

    // Launch

    #[test]
    fn launch_loads_the_settings_before_anything_else() {
        let mut rig = Rig::launched();

        rig.open();

        assert_eq!(rig.calls(), [Call::LoadSettings]);
        assert!(!rig.is_open());
    }

    #[test]
    fn loaded_settings_set_the_shortcut_and_open_the_first_dictation() {
        let mut rig = Rig::launched();
        rig.calls();

        rig.load(Settings::default());

        assert_eq!(
            rig.calls(),
            [
                Call::SetShortcut(
                    "dictation".into(),
                    shortcuts::parse("ctrl+shift+KeyM").unwrap()
                ),
                Call::Render,
                Call::Show,
                tick(),
                Call::ReadKey("stt.deepgram".into()),
            ]
        );
        assert_eq!(rig.notice(), None);
    }

    #[test]
    fn unreadable_settings_give_the_defaults_and_a_warning() {
        let mut rig = Rig::launched();
        rig.calls();

        rig.controller
            .settings_loaded(Err(StoreError::Settings), rig.now);

        assert!(rig.notice_text().contains("default settings"));
        let calls = rig.calls();
        assert!(matches!(&calls[0], Call::SetShortcut(name, _) if name == "dictation"));
        assert_eq!(calls.last(), Some(&Call::ReadKey("stt.deepgram".into())));
    }

    #[test]
    fn a_warning_is_shown_in_one_pop_up_only() {
        let mut rig = Rig::launched();
        rig.controller
            .settings_loaded(Err(StoreError::Settings), rig.now);

        rig.popup(Event::Escape);
        rig.open();

        assert_eq!(rig.notice(), None);
    }

    #[test]
    fn a_failure_does_not_hide_a_warning() {
        let mut rig = Rig::launched();
        rig.controller
            .settings_loaded(Err(StoreError::Settings), rig.now);

        rig.key_result(Ok(None));

        assert!(rig.notice_text().contains("default settings"));
        assert!(rig.notice_text().contains("No API key"));
        assert_eq!(rig.notice_action(), Some(NoticeAction::OpenSettings));
    }

    #[test]
    fn a_refused_shortcut_is_reported_and_dictation_opens_all_the_same() {
        let mut rig = Rig::launched();
        rig.controller.platform.shortcut_result = Err(ShortcutError::Refused("taken".into()));

        rig.load(Settings::default());

        assert!(rig.is_open());
        assert!(rig.notice_text().contains("Dictate in the menu bar"));
        assert!(rig.notice_text().contains("taken"));
    }

    #[test]
    fn an_unusable_saved_shortcut_is_reported() {
        let mut rig = Rig::launched();
        let mut settings = Settings::default();
        settings.shortcuts.insert("dictation".into(), "KeyM".into());

        rig.load(settings);

        assert!(rig.notice_text().contains("shortcut does not work"));
    }

    // Starting

    #[test]
    fn the_pop_up_is_visible_before_the_microphone_is_opened() {
        let mut rig = Rig::idle();

        rig.open();
        rig.key();

        assert_eq!(
            rig.calls(),
            [
                Call::Render,
                Call::Show,
                tick(),
                Call::ReadKey("stt.deepgram".into()),
                Call::StartSpeech(OptionValues::new()),
            ]
        );
    }

    #[test]
    fn the_options_of_the_service_are_passed_on() {
        let options = OptionValues::from([("languages".into(), vec!["uk".into()])]);
        let mut settings = Settings::default();
        settings
            .options
            .insert("stt.deepgram".into(), options.clone());
        let mut rig = Rig::launched();
        rig.load(settings);

        rig.key();

        assert_eq!(rig.calls().last(), Some(&Call::StartSpeech(options)));
    }

    #[test]
    fn without_a_key_the_microphone_never_starts() {
        let mut rig = Rig::idle();
        rig.controller.platform.access = MicAccess::NotAsked;

        rig.open();
        rig.key_result(Ok(None));

        assert!(matches!(
            rig.shown_state(),
            State::Failed(Failure {
                kind: FailureKind::NoKey,
                ..
            })
        ));
        assert_eq!(rig.notice_text(), "No API key is saved for Deepgram.");
        assert_eq!(rig.notice_action(), Some(NoticeAction::OpenSettings));
        let calls = rig.calls();
        assert!(!starts_speech(&calls));
        assert!(!calls.contains(&Call::RequestMicrophone));
    }

    #[test]
    fn a_keychain_error_is_explained() {
        let mut rig = Rig::idle();

        rig.open();
        rig.key_result(Err(SecretError::Unreadable));

        assert_eq!(rig.notice_text(), "The saved key could not be read.");
        assert_eq!(rig.notice_action(), Some(NoticeAction::OpenSettings));
        assert!(!starts_speech(&rig.calls()));
    }

    #[test]
    fn an_unknown_service_is_explained() {
        let mut rig = Rig::launched();
        rig.calls();

        rig.load(Settings {
            stt: "gone".into(),
            ..Settings::default()
        });

        assert_eq!(
            rig.notice_text(),
            "The chosen speech service is not available."
        );
        assert!(
            !rig.calls()
                .iter()
                .any(|call| matches!(call, Call::ReadKey(_)))
        );
    }

    #[test]
    fn listening_starts_whenever_permission_is_given() {
        let mut rig = Rig::idle();
        rig.controller.platform.access = MicAccess::NotAsked;
        rig.open();
        rig.key();
        assert_eq!(rig.stage(), Stage::WaitingForPermission);
        let calls = rig.calls();
        assert_eq!(
            calls[calls.len() - 2..],
            [Call::RequestMicrophone, Call::Render]
        );

        for _ in 0..240 {
            rig.pass(TICK);
            rig.timer(Timer::Tick);
        }
        assert_eq!(rig.stage(), Stage::WaitingForPermission);
        assert!(!starts_speech(&rig.calls()));

        rig.controller.platform.access = MicAccess::Allowed;
        rig.answer(true);
        rig.key();
        rig.started();
        assert_eq!(
            rig.calls(),
            [
                Call::Focus,
                Call::Render,
                Call::ReadKey("stt.deepgram".into()),
                Call::StartSpeech(OptionValues::new()),
                Call::Render,
            ]
        );
        assert_eq!(rig.shown_state(), State::Listening);
        rig.say("hello");
        assert_eq!(rig.shown_text(), "hello");
    }

    #[test]
    fn a_refused_microphone_is_explained() {
        let mut rig = Rig::idle();
        rig.controller.platform.access = MicAccess::NotAsked;
        rig.open();
        rig.key();

        rig.answer(false);

        assert!(matches!(
            rig.shown_state(),
            State::Failed(Failure {
                kind: FailureKind::MicBlocked,
                ..
            })
        ));
        assert_eq!(
            rig.notice_action(),
            Some(NoticeAction::OpenMicrophoneSettings)
        );
        assert!(!starts_speech(&rig.calls()));
    }

    #[test]
    fn a_blocked_microphone_is_not_asked_for() {
        let mut rig = Rig::idle();
        rig.controller.platform.access = MicAccess::Blocked;

        rig.open();
        rig.key();

        assert_eq!(
            rig.notice_action(),
            Some(NoticeAction::OpenMicrophoneSettings)
        );
        let calls = rig.calls();
        assert!(!starts_speech(&calls));
        assert!(!calls.contains(&Call::RequestMicrophone));
    }

    #[test]
    fn a_microphone_that_does_not_open_is_explained() {
        let mut rig = Rig::idle();
        rig.open();
        rig.key();

        rig.controller.speech_started(
            rig.session(),
            Err(failure(FailureKind::NoMicrophone)),
            rig.now,
        );

        assert_eq!(
            rig.shown_state(),
            State::Failed(failure(FailureKind::NoMicrophone))
        );
        assert_eq!(rig.notice_text(), "It broke.");
        assert_eq!(rig.notice_action(), None);
    }

    #[test]
    fn listening_is_shown_only_once_the_microphone_is_on() {
        let mut rig = Rig::idle();
        rig.controller.platform.access = MicAccess::NotAsked;

        rig.open();
        assert_eq!(rig.stage(), Stage::Starting);
        rig.key();
        assert_eq!(rig.stage(), Stage::WaitingForPermission);
        rig.controller.platform.access = MicAccess::Allowed;
        rig.answer(true);
        assert_eq!(rig.stage(), Stage::Starting);
        rig.key();
        rig.timer(Timer::Tick);
        assert_eq!(rig.stage(), Stage::Starting);

        rig.started();
        assert_eq!(rig.stage(), Stage::Running(State::Listening));
        rig.popup(ENTER);
        assert_eq!(
            rig.stage(),
            Stage::Running(State::Finishing { next: Next::Review })
        );
    }

    #[test]
    fn dictate_in_the_menu_only_focuses_an_open_pop_up() {
        let mut rig = Rig::listening();
        rig.open();
        assert_eq!(rig.calls(), [Call::Focus]);

        let mut rig = Rig::finished("hello");
        rig.open();
        assert_eq!(rig.calls(), [Call::Focus]);
    }

    // Ending early

    #[test]
    fn escape_while_the_microphone_opens_stops_it_as_soon_as_it_is_open() {
        let mut rig = Rig::idle();
        rig.open();
        rig.key();

        rig.popup(Event::Escape);
        assert!(!rig.is_open());
        rig.calls();
        rig.started();

        assert_eq!(rig.calls(), [Call::StopSpeech]);
    }

    #[test]
    fn enter_while_the_microphone_opens_finishes_once_it_is_open() {
        let mut rig = Rig::idle();
        rig.open();
        rig.key();
        rig.popup(ENTER);
        assert_eq!(rig.shown_state(), State::Finishing { next: Next::Review });
        rig.calls();

        rig.started();
        assert_eq!(rig.calls(), [Call::FinishSpeech, Call::Render]);

        rig.say("yes");
        rig.speech(SpeechEvent::Finished);
        assert_eq!(rig.shown_state(), State::Finished);
        assert_eq!(rig.shown_text(), "yes");
    }

    #[test]
    fn enter_before_the_microphone_is_opened_closes_without_opening_it() {
        let mut rig = Rig::idle();
        rig.open();

        rig.popup(ENTER);
        assert!(!rig.is_open());
        rig.key();

        assert!(!starts_speech(&rig.calls()));
        assert_eq!(rig.history(), []);
    }

    #[test]
    fn a_session_that_fails_before_it_is_handed_over_is_stopped() {
        let mut rig = Rig::idle();
        rig.open();
        rig.key();
        rig.speech(SpeechEvent::Failed(failure(FailureKind::KeyRejected)));
        assert_eq!(rig.notice_action(), Some(NoticeAction::OpenSettings));
        rig.calls();

        rig.started();

        assert_eq!(rig.calls(), [Call::StopSpeech]);
        assert_eq!(rig.notice_text(), "It broke.");
    }

    #[test]
    fn words_that_arrive_before_the_session_is_handed_over_are_shown() {
        let mut rig = Rig::idle();
        rig.open();
        rig.key();

        rig.say("hello");
        rig.started();

        assert_eq!(rig.shown_text(), "hello");
        assert_eq!(rig.shown_state(), State::Listening);
    }

    #[test]
    fn callbacks_of_an_earlier_dictation_are_ignored() {
        let mut rig = Rig::listening();
        let old = rig.session();
        rig.popup(Event::Escape);
        rig.open();
        rig.calls();

        let now = rig.now;
        rig.controller.key_read(old, Ok(None), now);
        rig.controller.microphone_answered(old, false, now);
        rig.controller
            .speech_event(old, SpeechEvent::Text("old".into()), now);
        rig.controller
            .speech_event(old, SpeechEvent::Failed(failure(FailureKind::Service)), now);
        rig.controller.timer(old, Timer::Tick, now);
        rig.controller.timer(old, Timer::Insert, now);
        assert_eq!(rig.calls(), []);

        rig.started_for(old);
        assert_eq!(rig.calls(), [Call::StopSpeech]);
        assert_eq!(rig.shown_text(), "");
        rig.key();
        assert!(starts_speech(&rig.calls()));
    }

    // While open

    #[test]
    fn the_timer_runs_only_while_the_dictation_is_live() {
        let mut rig = Rig::listening();
        rig.timer(Timer::Tick);
        assert_eq!(rig.calls(), [tick(), Call::TickSpeech]);
        rig.popup(ENTER);
        rig.calls();
        rig.timer(Timer::Tick);
        assert_eq!(rig.calls(), [tick(), Call::TickSpeech]);

        let mut failed = Rig::listening();
        failed.speech(SpeechEvent::Failed(failure(FailureKind::Connection)));
        let mut closed = Rig::listening();
        closed.popup(Event::Escape);
        for mut rig in [Rig::finished("hello"), failed, closed] {
            rig.calls();
            rig.timer(Timer::Tick);
            assert_eq!(rig.calls(), []);
        }
    }

    // Leaving the Mac

    #[test]
    fn leaving_while_listening_turns_the_microphone_off_and_keeps_the_text() {
        let mut rig = Rig::listening();
        rig.say("hello");
        rig.calls();

        rig.away();
        assert_eq!(rig.calls(), [Call::FinishSpeech, Call::Render]);
        rig.speech(SpeechEvent::Finished);

        assert_eq!(rig.shown_state(), State::Finished);
        assert_eq!(rig.shown_text(), "hello");
        assert_eq!(rig.history(), [("hello".into(), Status::Completed)]);
        assert!(!rig.calls().contains(&Call::Copy("hello".into())));
    }

    #[test]
    fn leaving_after_a_double_enter_inserts_nothing() {
        let mut rig = Rig::listening();
        rig.say("hello");
        rig.popup(ENTER);
        rig.popup(ENTER);

        rig.away();
        rig.speech(SpeechEvent::Finished);

        assert_eq!(rig.shown_state(), State::Finished);
        assert!(!rig.calls().contains(&Call::Copy("hello".into())));
    }

    #[test]
    fn leaving_before_the_key_is_read_never_opens_the_microphone() {
        let mut rig = Rig::idle();
        rig.open();

        rig.away();
        rig.key();

        assert!(!rig.is_open());
        assert!(!starts_speech(&rig.calls()));
    }

    #[test]
    fn leaving_while_permission_is_asked_for_never_opens_the_microphone() {
        let mut rig = Rig::idle();
        rig.controller.platform.access = MicAccess::NotAsked;
        rig.open();
        rig.key();

        rig.away();
        rig.controller.platform.access = MicAccess::Allowed;
        rig.answer(true);
        rig.key();

        assert!(!rig.is_open());
        assert!(!starts_speech(&rig.calls()));
    }

    #[test]
    fn leaving_while_the_microphone_opens_turns_it_off_as_soon_as_it_is_open() {
        let mut rig = Rig::idle();
        rig.open();
        rig.key();

        rig.away();
        rig.calls();
        rig.started();

        assert_eq!(rig.calls(), [Call::FinishSpeech, Call::Render]);
        assert_eq!(rig.shown_state(), State::Finishing { next: Next::Review });
    }

    #[test]
    fn leaving_changes_nothing_unless_a_dictation_is_live() {
        for mut rig in [Rig::idle(), Rig::finished("hello")] {
            rig.away();
            assert_eq!(rig.calls(), []);
        }
    }

    #[test]
    fn live_text_is_saved_by_the_timer() {
        let mut rig = Rig::listening();
        rig.say("hel");
        rig.say("hello");
        rig.pass(Duration::from_secs(1));

        rig.timer(Timer::Tick);

        assert_eq!(
            rig.calls().last(),
            Some(&saved("hello", Status::InProgress))
        );
    }

    #[test]
    fn effects_are_carried_out_in_order() {
        let mut rig = Rig::listening();
        rig.say("hel");
        rig.say("hello");
        rig.calls();

        rig.popup(ENTER);
        assert_eq!(
            rig.calls(),
            [
                Call::FinishSpeech,
                saved("hello", Status::InProgress),
                Call::Render,
            ]
        );
        rig.speech(SpeechEvent::Finished);
        assert_eq!(
            rig.calls(),
            [
                Call::StopSpeech,
                saved("hello", Status::Completed),
                Call::Render,
            ]
        );
        rig.popup(Event::Copy { selection: None });
        assert_eq!(
            rig.calls(),
            [
                Call::Copy("hello".into()),
                saved("hello", Status::Completed),
                Call::Hide,
            ]
        );
    }

    #[test]
    fn a_lost_connection_stops_the_microphone_and_keeps_the_text() {
        let mut rig = Rig::listening();
        rig.say("hello");
        rig.calls();

        rig.speech(SpeechEvent::Failed(failure(FailureKind::Connection)));

        assert_eq!(
            rig.calls(),
            [
                Call::StopSpeech,
                saved("hello", Status::Failed),
                Call::Render,
            ]
        );
        assert_eq!(rig.shown_text(), "hello");
        assert_eq!(rig.notice_text(), "It broke.");
        assert_eq!(rig.notice_action(), None);
    }

    #[test]
    fn a_failure_after_the_text_is_complete_changes_nothing() {
        let mut rig = Rig::finished("hello");

        rig.speech(SpeechEvent::Failed(failure(FailureKind::Connection)));
        rig.controller.warn("A warning".into());

        assert_eq!(rig.shown_state(), State::Finished);
        assert_eq!(rig.notice(), Some(Notice::Warning("A warning".into())));
    }

    #[test]
    fn escape_stops_the_microphone_first_and_closes() {
        let mut rig = Rig::listening();
        rig.say("hello");
        rig.calls();

        rig.popup(Event::Escape);

        assert_eq!(
            rig.calls(),
            [
                Call::StopSpeech,
                saved("hello", Status::Canceled),
                Call::Hide,
            ]
        );
        assert_eq!(rig.history(), [("hello".into(), Status::Canceled)]);
    }

    // Inserting

    #[test]
    fn nothing_is_inserted_twice() {
        let mut rig = Rig::finished("hello");
        rig.popup(ENTER);
        rig.calls();

        rig.popup(ENTER);
        rig.popup(Event::InsertButton);
        rig.popup(Event::Escape);
        // The pop-up must not come back and catch the typing.
        rig.open();
        assert_eq!(rig.calls(), []);

        rig.insert();
        rig.insert();
        assert_eq!(typed(&rig.calls()), "hello");
    }

    #[test]
    fn without_permission_the_pop_up_stays_open_with_the_text() {
        let mut rig = Rig::finished("hello");
        rig.controller.platform.readiness = Readiness::NeedsPermission;

        rig.popup(ENTER);

        assert_eq!(rig.calls(), [Call::RequestTypingAccess, Call::Render,]);
        assert!(rig.is_open());
        assert_eq!(
            rig.notice_action(),
            Some(NoticeAction::OpenAccessibilitySettings)
        );
    }

    #[test]
    fn permission_to_type_is_asked_for_once_and_not_before_inserting() {
        let mut rig = Rig::launched();
        rig.controller.platform.readiness = Readiness::NeedsPermission;
        rig.load(Settings::default());
        rig.key();
        rig.started();
        rig.finish_with("hello");
        assert!(!rig.calls().contains(&Call::RequestTypingAccess));

        rig.popup(ENTER);
        rig.popup(ENTER);

        let requests = rig
            .calls()
            .iter()
            .filter(|call| **call == Call::RequestTypingAccess)
            .count();
        assert_eq!(requests, 1);
    }

    #[test]
    fn inserting_works_once_permission_is_given() {
        let mut rig = Rig::finished("hello");
        rig.controller.platform.readiness = Readiness::NeedsPermission;
        rig.popup(ENTER);
        rig.calls();

        rig.controller.platform.readiness = Readiness::Ready;
        rig.popup(ENTER);
        rig.insert();

        assert_eq!(typed(&rig.calls()), "hello");
        assert!(!rig.is_open());
    }

    #[test]
    fn a_password_field_that_blocks_keys_after_hiding_brings_the_pop_up_back() {
        let mut rig = Rig::finished("hello");
        rig.popup(ENTER);
        rig.calls();

        rig.controller.platform.readiness = Readiness::SecureInput;
        rig.timer(Timer::Insert);

        assert_eq!(rig.calls(), [Call::Render, Call::BringBack]);
        assert!(rig.notice_text().contains("password field"));
        assert_eq!(rig.shown_text(), "hello");
        rig.popup(Event::Escape);
        assert!(!rig.is_open());
    }

    #[test]
    fn a_copy_that_failed_is_reported_in_the_next_pop_up() {
        let mut rig = Rig::finished("hello");
        rig.controller.platform.copy_result = Err(CopyError);

        rig.popup(Event::Copy { selection: None });
        assert!(!rig.is_open());
        rig.open();

        assert!(rig.notice_text().contains("could not be copied"));
        assert_eq!(rig.history(), [("hello".into(), Status::Completed)]);
    }

    #[test]
    fn a_second_enter_while_finishing_inserts_when_complete() {
        let mut rig = Rig::listening();
        rig.say("hello");
        rig.popup(ENTER);
        rig.popup(ENTER);
        rig.speech(SpeechEvent::Finished);

        rig.insert();

        assert_eq!(typed(&rig.calls()), "hello");
        assert!(!rig.is_open());
    }

    #[test]
    fn an_insert_waits_until_enter_is_let_go() {
        let mut rig = Rig::finished("hello");
        rig.controller.platform.enter_down = true;

        rig.popup(ENTER);
        assert_eq!(rig.calls(), [Call::After(ENTER_CHECK, Timer::Enter),]);

        // The pop-up is still open, but what will be inserted is settled.
        rig.popup(ENTER);
        rig.popup(Event::Enter { repeat: true });
        rig.popup(Event::InsertButton);
        rig.popup(Event::Edited("x".into()));
        assert_eq!(rig.calls(), []);
        rig.timer(Timer::Enter);
        assert_eq!(rig.calls(), [Call::After(ENTER_CHECK, Timer::Enter)]);

        rig.controller.platform.enter_down = false;
        rig.timer(Timer::Enter);
        assert_eq!(
            rig.calls(),
            [Call::Hide, Call::After(FOCUS_DELAY, Timer::Insert)]
        );
        rig.insert();
        assert_eq!(typed(&rig.calls()), "hello");
        assert!(!rig.is_open());
    }

    #[test]
    fn escape_while_enter_is_held_cancels_the_insert_and_closes() {
        let mut rig = Rig::finished("hello");
        rig.controller.platform.enter_down = true;
        rig.popup(ENTER);
        rig.calls();

        rig.popup(Event::Escape);
        assert_eq!(rig.calls(), [saved("hello", Status::Completed), Call::Hide]);

        rig.controller.platform.enter_down = false;
        rig.timer(Timer::Enter);
        assert_eq!(rig.calls(), []);
    }

    #[test]
    fn the_shortcut_focuses_a_pop_up_that_waits_for_enter() {
        let mut rig = Rig::finished("hello");
        rig.controller.platform.enter_down = true;
        rig.popup(ENTER);
        rig.calls();

        rig.open();

        assert_eq!(rig.calls(), [Call::Focus]);
    }

    #[test]
    fn closing_without_words_also_waits_until_enter_is_let_go() {
        for open_microphone in [false, true] {
            let mut rig = if open_microphone {
                Rig::listening()
            } else {
                let mut rig = Rig::idle();
                rig.open();
                rig
            };
            rig.controller.platform.enter_down = true;
            rig.popup(ENTER);
            if open_microphone {
                rig.speech(SpeechEvent::Finished);
            }
            // Must not open the microphone after all.
            rig.key();
            let calls = rig.calls();
            assert!(rig.is_open());
            assert!(!starts_speech(&calls));
            assert!(!calls.contains(&Call::Hide));

            rig.controller.platform.enter_down = false;
            rig.timer(Timer::Enter);
            assert!(!rig.is_open());
            assert_eq!(rig.calls(), [Call::Hide]);
        }
    }

    #[test]
    fn typing_waits_until_another_app_is_active() {
        let mut rig = Rig::finished("hello");
        rig.controller.platform.active = true;
        rig.popup(ENTER);
        rig.calls();

        rig.pass(FOCUS_DELAY);
        rig.timer(Timer::Insert);
        assert_eq!(rig.calls(), [Call::After(FOCUS_DELAY, Timer::Insert)]);

        rig.controller.platform.active = false;
        rig.pass(FOCUS_DELAY);
        rig.insert();
        assert_eq!(typed(&rig.calls()), "hello");
        assert!(!rig.is_open());
    }

    #[test]
    fn an_app_that_never_becomes_active_brings_the_pop_up_back_after_a_second() {
        let mut rig = Rig::finished("hello");
        rig.controller.platform.active = true;
        rig.popup(ENTER);
        rig.calls();

        for _ in 0..19 {
            rig.pass(FOCUS_DELAY);
            rig.timer(Timer::Insert);
            assert_eq!(rig.calls(), [Call::After(FOCUS_DELAY, Timer::Insert)]);
        }
        rig.pass(FOCUS_DELAY);
        rig.timer(Timer::Insert);

        assert_eq!(rig.calls(), [Call::Render, Call::BringBack]);
        assert!(rig.notice_text().contains("did not come back"));
        assert_eq!(rig.shown_text(), "hello");
    }

    /// Inserting, up to where the first character is typed.
    fn typing(text: &str) -> Rig {
        let mut rig = Rig::finished(text);
        rig.popup(ENTER);
        // The clipboard is left alone.
        assert_eq!(
            rig.calls(),
            [Call::Hide, Call::After(FOCUS_DELAY, Timer::Insert)]
        );
        rig
    }

    fn next_character() -> Call {
        Call::After(TYPE_DELAY, Timer::Type)
    }

    #[test]
    fn inserting_types_the_text_on_one_line_and_leaves_the_clipboard_alone() {
        let mut rig = typing("a\nb");

        rig.timer(Timer::Insert);
        for _ in 0..3 {
            rig.timer(Timer::Type);
        }

        assert_eq!(
            rig.calls(),
            [
                Call::Type('a'),
                next_character(),
                Call::Type(' '),
                next_character(),
                Call::Type('b'),
                next_character(),
                saved("a\nb", Status::Completed),
                Call::Hide,
            ]
        );
        assert!(!rig.is_open());
    }

    #[test]
    fn typing_stops_when_another_app_comes_to_the_front() {
        let mut rig = typing("hello");
        rig.timer(Timer::Insert);
        rig.calls();

        rig.controller.platform.front_app = Some(RunningApp(2));
        rig.timer(Timer::Type);

        assert_eq!(rig.calls(), [Call::Render, Call::BringBack]);
        assert!(rig.notice_text().contains("Typing stopped"));
        assert_eq!(rig.shown_text(), "hello");
        rig.timer(Timer::Type);
        assert_eq!(rig.calls(), []);
    }

    #[test]
    fn typing_waits_while_a_modifier_is_held() {
        let mut rig = typing("a");
        rig.controller.platform.modifier_down = true;
        rig.timer(Timer::Insert);
        assert_eq!(rig.calls(), [next_character()]);

        rig.controller.platform.modifier_down = false;
        rig.timer(Timer::Type);
        assert_eq!(rig.calls(), [Call::Type('a'), next_character()]);
    }

    #[test]
    fn keys_and_the_shortcut_do_not_disturb_typing() {
        let mut rig = typing("hello");
        rig.timer(Timer::Insert);
        rig.calls();

        rig.popup(ENTER);
        rig.popup(Event::Escape);
        rig.open();

        assert_eq!(rig.calls(), []);
    }

    #[test]
    fn a_character_that_cannot_be_typed_brings_the_pop_up_back() {
        let mut rig = typing("hello");
        rig.controller.platform.typing_result = Err(TypingError);

        rig.timer(Timer::Insert);

        assert_eq!(
            rig.calls(),
            [Call::Type('h'), Call::Render, Call::BringBack]
        );
        assert!(rig.notice_text().contains("could not be typed"));
    }

    #[test]
    fn closing_about_returns_the_keyboard_to_the_previous_app() {
        let mut rig = Rig::idle();
        rig.controller.open_about(rig.now);
        assert_eq!(rig.calls(), [Call::ShowAbout]);
        rig.controller.platform.active = true;

        rig.controller.about_closed();

        assert_eq!(rig.calls(), [Call::CloseAbout, Call::HideApp]);
    }

    #[test]
    fn about_does_not_disturb_a_dictation() {
        let mut rig = Rig::listening();
        rig.controller.open_about(rig.now);
        rig.controller.platform.active = true;
        rig.controller.about_closed();
        assert_eq!(rig.calls(), [Call::ShowAbout, Call::CloseAbout]);
        assert!(rig.is_open());
    }

    fn shortcut(rig: &mut Rig) {
        rig.controller.shortcut_pressed(rig.now);
    }

    #[test]
    fn the_shortcut_opens_then_finishes_and_inserts() {
        let mut rig = Rig::idle();
        shortcut(&mut rig);
        assert!(rig.is_open());
        rig.key();
        rig.started();
        rig.say("hello");
        rig.calls();

        shortcut(&mut rig);
        assert!(rig.calls().contains(&Call::FinishSpeech));
        rig.speech(SpeechEvent::Finished);
        rig.insert();

        assert_eq!(typed(&rig.calls()), "hello");
        assert!(!rig.is_open());
    }

    #[test]
    fn the_shortcut_inserts_a_finished_dictation_with_its_edits() {
        let mut rig = Rig::finished("hello");
        rig.popup(Event::Edited("hello, edited".into()));
        shortcut(&mut rig);
        rig.insert();
        assert_eq!(typed(&rig.calls()), "hello, edited");
    }

    #[test]
    fn the_shortcut_closes_a_dictation_without_words() {
        let mut rig = Rig::listening();
        shortcut(&mut rig);
        rig.speech(SpeechEvent::Finished);
        assert!(!rig.is_open());
        assert_eq!(typed(&rig.calls()), "");
    }

    #[test]
    fn the_shortcut_only_brings_forward_what_failed_or_has_no_text() {
        let mut broken = Rig::listening();
        broken.say("hello");
        broken.speech(SpeechEvent::Failed(failure(FailureKind::Connection)));
        let mut emptied = Rig::finished("hello");
        emptied.popup(Event::Edited(String::new()));
        for mut rig in [broken, emptied] {
            rig.calls();
            shortcut(&mut rig);
            assert_eq!(rig.calls(), [Call::Focus]);
        }
    }

    #[test]
    fn the_shortcut_does_not_disturb_an_insert() {
        let mut rig = typing("hello");
        shortcut(&mut rig);
        rig.timer(Timer::Insert);
        rig.calls();
        shortcut(&mut rig);
        assert_eq!(rig.calls(), []);
    }

    #[test]
    fn command_c_while_listening_copies_the_last_words_too() {
        let mut rig = Rig::listening();
        rig.say("hello");
        rig.popup(Event::Copy { selection: None });
        assert!(!rig.calls().contains(&Call::Copy("hello".into())));

        rig.say("hello world");
        rig.speech(SpeechEvent::Finished);

        let calls = rig.calls();
        assert!(calls.contains(&Call::Copy("hello world".into())));
        assert_eq!(typed(&calls), "");
        assert!(!rig.is_open());
        assert_eq!(rig.history(), [("hello world".into(), Status::Completed)]);
    }

    // History

    #[test]
    fn each_dictation_has_one_entry_of_its_own() {
        let mut rig = Rig::finished("one");
        rig.popup(Event::Edited("one, edited".into()));
        rig.popup(Event::Escape);

        rig.open();
        rig.key();
        rig.started();
        rig.finish_with("two");
        rig.popup(Event::Escape);

        assert_eq!(
            rig.history(),
            [
                ("one, edited".into(), Status::Completed),
                ("two".into(), Status::Completed),
            ]
        );
    }

    #[test]
    fn a_dictation_that_ends_without_words_leaves_no_entry() {
        let mut rig = Rig::listening();
        rig.say("uh");
        rig.pass(Duration::from_secs(1));
        rig.timer(Timer::Tick);
        rig.say("");
        rig.calls();

        rig.popup(Event::Escape);

        assert_eq!(rig.calls(), [Call::StopSpeech, Call::Discard, Call::Hide]);
        assert_eq!(rig.history(), []);
    }

    #[test]
    fn text_typed_after_a_discard_is_saved_as_a_new_entry() {
        let mut rig = Rig::listening();
        rig.say("uh");
        rig.pass(Duration::from_secs(1));
        rig.timer(Timer::Tick);
        rig.say("");
        rig.speech(SpeechEvent::Failed(failure(FailureKind::Connection)));
        assert!(rig.calls().contains(&Call::Discard));

        rig.popup(Event::Edited("typed".into()));
        rig.popup(Event::Escape);

        assert_eq!(rig.history(), [("typed".into(), Status::Failed)]);
    }

    #[test]
    fn a_history_failure_warns_and_the_dictation_goes_on() {
        let mut rig = Rig::listening();
        rig.say("hello");

        rig.controller.history_failed(&StoreError::UnknownVersion);

        assert!(matches!(rig.notice(), Some(Notice::Warning(_))));
        assert!(rig.notice_text().contains("History could not be updated"));
        assert_eq!(rig.shown_state(), State::Listening);
        assert_eq!(rig.shown_text(), "hello");
        rig.say("hello again");
        assert_eq!(rig.shown_text(), "hello again");
        assert!(rig.notice_text().contains("History could not be updated"));
    }

    #[test]
    fn repeated_history_failures_are_shown_once() {
        let mut rig = Rig::listening();

        rig.controller.history_failed(&StoreError::UnknownVersion);
        let once = rig.notice();
        rig.controller.history_failed(&StoreError::UnknownVersion);

        assert_eq!(rig.notice(), once);
    }

    #[test]
    fn a_history_failure_after_closing_is_shown_in_the_next_pop_up() {
        let mut rig = Rig::finished("hello");
        rig.popup(ENTER);
        rig.controller.history_failed(&StoreError::UnknownVersion);
        assert_eq!(rig.notice(), None);
        rig.insert();
        assert!(!rig.is_open());

        rig.open();

        assert!(rig.notice_text().contains("History could not be updated"));
    }

    // Quitting

    #[test]
    fn quitting_saves_the_dictation_before_waiting_for_storage() {
        let mut rig = Rig::listening();
        rig.say("hello");
        rig.calls();

        rig.controller.quit(rig.now);

        assert_eq!(
            rig.calls(),
            [
                Call::StopSpeech,
                saved("hello", Status::Canceled),
                Call::Hide,
                Call::Flush,
            ]
        );
    }

    #[test]
    fn quitting_while_the_microphone_opens_stops_it_as_soon_as_it_is_open() {
        let mut rig = Rig::idle();
        rig.open();
        rig.key();
        rig.calls();

        rig.controller.quit(rig.now);
        assert_eq!(rig.calls(), [Call::Hide, Call::Flush]);
        rig.started();

        assert_eq!(rig.calls(), [Call::StopSpeech]);
        assert_eq!(rig.history(), []);
    }

    #[test]
    fn quitting_during_an_insert_saves_the_text_as_completed() {
        let mut rig = Rig::finished("hello");
        rig.popup(ENTER);
        rig.calls();

        rig.controller.quit(rig.now);
        rig.timer(Timer::Insert);

        assert_eq!(
            rig.calls(),
            [saved("hello", Status::Completed), Call::Hide, Call::Flush]
        );
    }

    #[test]
    fn quitting_with_nothing_open_still_waits_for_storage() {
        let mut rig = Rig::idle();

        rig.controller.quit(rig.now);

        assert_eq!(rig.calls(), [Call::Flush]);
    }
}
