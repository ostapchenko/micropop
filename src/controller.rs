//! Decides what each command, key press, callback and timer leads to.

mod audio;
mod dictation;
mod history;
mod inserting;
mod languages;
mod microphones;
mod platform;
mod prompting;
mod selection;
mod settings;
mod text;
mod translation;
mod voice;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::audio::AudioService;
use crate::dictation::{Dictation, Event, State};
use crate::draft::Voice;
use crate::history_model::HistoryModel;
use crate::microphones::Devices;
use crate::notice::{Notice, NoticeAction};
use crate::secrets::{ApiKey, SecretError};
use crate::services::{Failure, FailureKind};
use crate::settings::Settings;
use crate::settings_model::{AudioInfo, SettingsModel, TextInfo, VoiceInfo};
use crate::shortcuts::{self, DICTATION, TRANSLATION};
use crate::speech::core::SpeechEvent;
use crate::store::{DictationEntry, StoreError};
use crate::text::TextService;
use crate::voice::VoiceService;
use audio::{Microphone, Recording, recording};
use dictation::stage;
use inserting::Leaving;
use prompting::{DraftKey, Talk};
use selection::Selecting;
use text::TextFlow;
use translation::Desk;
use voice::VoiceFlow;

pub(crate) use platform::{
    Archive, Asking, GlobalShortcuts, Keys, Listening, Platform, Popups, Preferences, Selection,
    Speaking, Speech, Typing,
};

/// How often time limits are checked and live text is saved.
const TICK: Duration = Duration::from_millis(250);

/// Identifies one pop-up, recording or answer, so that callbacks of an earlier one can be told
/// apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Session(u64);

/// What a delay was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Timer {
    /// The regular check while the microphone is in use.
    Tick,
    /// Enter may have been let go.
    Enter,
    /// The previous app should have the keyboard by now.
    Insert,
    /// The next character can be typed.
    Type,
    /// The owner may have stopped typing.
    Pause,
    /// The regular look for entries to delete.
    Purge,
}

/// What is played for the owner to hear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sound {
    /// Micropop listens now.
    Listening,
    /// It no longer does.
    Stopped,
}

/// Which pop-up is meant. Only one is open at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Popup {
    /// The one for dictating.
    Dictation,
    /// The one for prompts.
    Prompting,
    /// The one for translations.
    Translation,
}

/// What the pop-up is open for.
enum Work {
    Dictation {
        dictation: Dictation,
        entry: DictationEntry,
    },
    Prompting(Box<Talk>),
    Translation(Box<Desk>),
}

impl Work {
    fn popup(&self) -> Popup {
        match self {
            Self::Dictation { .. } => Popup::Dictation,
            Self::Prompting(_) => Popup::Prompting,
            Self::Translation(_) => Popup::Translation,
        }
    }

    /// Whether words are being taken in.
    fn is_listening(&self) -> bool {
        match self {
            Self::Dictation { dictation, .. } => *dictation.state() == State::Listening,
            Self::Prompting(talk) => talk.is_listening(),
            Self::Translation(desk) => desk.voice() == Voice::Listening,
        }
    }

    /// Whether the last words are awaited.
    fn is_finishing(&self) -> bool {
        match self {
            Self::Dictation { dictation, .. } => {
                matches!(dictation.state(), State::Finishing { .. })
            }
            Self::Prompting(talk) => talk.is_finishing(),
            Self::Translation(desk) => desk.voice() == Voice::Finishing,
        }
    }

    /// Whether speech is still being taken in.
    fn is_live(&self) -> bool {
        self.is_listening() || self.is_finishing()
    }
}

/// The open pop-up.
struct Open<S> {
    session: Session,
    work: Work,
    recording: Recording<S>,
    notice: Option<Notice>,
    /// Warnings that have been shown, and stay until the pop-up closes.
    warnings: Vec<String>,
    leaving: Leaving,
    /// What is being inserted.
    inserting: String,
}

impl<S> Open<S> {
    fn new(session: Session, work: Work) -> Self {
        Self {
            session,
            work,
            recording: Recording::new(session),
            notice: None,
            warnings: Vec::new(),
            leaving: Leaving::No,
            inserting: String::new(),
        }
    }

    fn dictation(&self) -> Option<&Dictation> {
        match &self.work {
            Work::Dictation { dictation, .. } => Some(dictation),
            Work::Prompting(_) | Work::Translation(_) => None,
        }
    }
}

/// Whether a dictation opens as soon as the settings are loaded.
#[derive(Clone, Copy)]
enum FirstDictation {
    /// macOS opened Micropop, not the owner.
    No,
    /// If the settings say so.
    IfWanted,
    /// The owner has asked for one meanwhile.
    Asked,
}

/// Runs the features on a [`Platform`].
pub(crate) struct Controller<P: Platform> {
    platform: P,
    audio_services: Vec<Arc<dyn AudioService>>,
    text: TextFlow,
    voice: VoiceFlow,
    settings: SettingsModel,
    history: HistoryModel,
    /// Whether the About window is open.
    about: bool,
    /// `None` until they are looked up.
    devices: Option<Devices>,
    open: Option<Open<P::Speech>>,
    sessions: u64,
    /// Text typed in prompts but not sent.
    drafts: HashMap<DraftKey, String>,
    /// A text of a closed translation that has not been translated.
    untranslated: Option<String>,
    /// What waits for the selected text.
    selecting: Option<Selecting>,
    /// Warnings not shown yet.
    warnings: Vec<String>,
    typing_access_requested: bool,
    first_dictation: FirstDictation,
    /// Whether the owner was last told that Micropop listens.
    was_listening: bool,
}

impl<P: Platform> Controller<P> {
    /// A controller that waits for [`launch`](Self::launch).
    pub(crate) fn new(
        platform: P,
        audio_services: Vec<Arc<dyn AudioService>>,
        text_services: Vec<Arc<dyn TextService>>,
        voice_services: Vec<Arc<dyn VoiceService>>,
    ) -> Self {
        let infos = audio_services
            .iter()
            .map(|service| AudioInfo::from(&**service))
            .collect();
        let text_infos = text_services
            .iter()
            .map(|text| TextInfo::from(&**text))
            .collect();
        let voice_infos = voice_services
            .iter()
            .map(|voice| VoiceInfo::from(&**voice))
            .collect();
        Self {
            platform,
            audio_services,
            text: TextFlow::new(text_services),
            voice: VoiceFlow::new(voice_services),
            settings: SettingsModel::new(infos)
                .with_text(text_infos)
                .with_voices(voice_infos),
            history: HistoryModel::default(),
            about: false,
            devices: None,
            open: None,
            sessions: 0,
            drafts: HashMap::new(),
            untranslated: None,
            selecting: None,
            warnings: Vec::new(),
            typing_access_requested: false,
            first_dictation: FirstDictation::No,
            was_listening: false,
        }
    }

    /// Prepares the app. The first dictation opens once the settings are there, unless macOS
    /// opened Micropop by itself at login.
    pub(crate) fn launch(&mut self, at_login: bool) {
        self.first_dictation = if at_login {
            FirstDictation::No
        } else {
            FirstDictation::IfWanted
        };
        // The first use of the database also marks what a crash left behind as failed.
        self.platform.load_settings();
    }

    /// Sets up the shortcuts and opens the first dictation, if there is to be one.
    pub(crate) fn settings_loaded(&mut self, loaded: Result<Settings, StoreError>, now: Instant) {
        if let Err(error) = &loaded {
            self.warn(format!("Using the default settings: {error}."));
        }
        let effects = self.settings.loaded(loaded);
        self.set_saved_shortcuts();
        self.carry_out_settings(effects);
        // Only now is it known how long to keep what is there.
        self.purge();
        let settings = self.settings.current();
        if let Some(settings) = settings {
            self.platform.use_theme(settings.theme);
        }
        let wanted = settings.is_some_and(|settings| settings.dictate_when_opened);
        match self.first_dictation {
            FirstDictation::Asked => self.start_dictation(now),
            FirstDictation::IfWanted if wanted => self.start_dictation(now),
            FirstDictation::IfWanted | FirstDictation::No => {}
        }
    }

    fn set_saved_shortcuts(&mut self) {
        let Some(settings) = self.settings.current() else {
            return;
        };
        let dictation = settings.shortcuts.get(DICTATION).cloned();
        let translation = settings.translation.shortcut.clone();
        let prompts = settings.prompts.clone();
        if let Some(combination) = dictation
            && let Err(error) = self.set_saved_shortcut(DICTATION, &combination)
        {
            self.warn(format!(
                "The dictation shortcut does not work, but Dictate in the menu bar does. {error}"
            ));
        }
        if let Some(combination) = translation
            && let Err(error) = self.set_saved_shortcut(TRANSLATION, &combination)
        {
            self.warn(format!(
                "The translation shortcut does not work, but Translate in the menu bar does. \
                 {error}"
            ));
        }
        for prompt in &prompts {
            if let Some(combination) = &prompt.shortcut
                && let Err(error) = self.set_saved_shortcut(&prompt.shortcut_name(), combination)
            {
                self.warn(format!(
                    "The shortcut of \u{201c}{}\u{201d} does not work, but choosing it in \
                     the menu bar does. {error}",
                    prompt.title()
                ));
            }
        }
        self.platform.show_prompts(&prompts);
    }

    /// Returns what went wrong, as a sentence.
    fn set_saved_shortcut(&mut self, name: &str, combination: &str) -> Result<(), String> {
        shortcuts::parse(combination)
            .and_then(|key| self.platform.set_shortcut(name, key))
            .map_err(|error| self.settings.shortcut_not_set(name, &error))
    }

    fn next_session(&mut self) -> Session {
        self.sessions += 1;
        Session(self.sessions)
    }

    /// Hands what was heard to the work the pop-up is open for.
    fn pass_on(&mut self, event: SpeechEvent, now: Instant) {
        match &self.open {
            Some(Open {
                work: Work::Prompting(_),
                ..
            }) => self.prompt(crate::prompting::Event::Speech(event), now),
            Some(Open {
                work: Work::Translation(_),
                ..
            }) => self.translate(translation::Event::Speech(event), now),
            Some(_) | None => self.handle(Event::Speech(event), now),
        }
    }

    /// Takes in that a delay is over.
    pub(crate) fn timer(&mut self, session: Session, timer: Timer, now: Instant) {
        let open = match timer {
            Timer::Purge => return self.purge(),
            Timer::Tick => recording(&mut self.open, session),
            Timer::Enter | Timer::Insert | Timer::Type | Timer::Pause => {
                current(&mut self.open, session)
            }
        };
        let Some(open) = open else { return };
        match timer {
            Timer::Purge => {}
            Timer::Pause => self.translate(translation::Event::Paused, now),
            // Once the text is complete, nothing is left to check.
            Timer::Tick if !open.work.is_live() => {}
            Timer::Tick => {
                self.platform.after(TICK, session, Timer::Tick);
                if let Microphone::On(speech) = &mut open.recording.microphone {
                    speech.tick();
                }
                self.handle(Event::Tick, now);
            }
            Timer::Enter if self.platform.enter_is_down() => self.wait_for_enter(),
            Timer::Enter => {
                open.leaving = Leaving::No;
                if open.work.is_live() {
                    self.pass_on(SpeechEvent::Finished, now);
                } else {
                    self.leave_for_typing(now);
                }
            }
            Timer::Insert => self.start_typing(now),
            Timer::Type => self.type_next(now),
        }
    }

    /// Passes a key on to what asked for it. It is kept nowhere.
    pub(crate) fn key_read(
        &mut self,
        session: Session,
        key: Result<Option<ApiKey>, SecretError>,
        now: Instant,
    ) {
        if self.text.awaits_key(session) {
            let asked = self.text.key_read(&mut self.platform, key);
            self.answer_asked(asked, now);
        } else if self.voice.awaits_key(session) {
            self.voice_key_read(key);
        } else {
            self.audio_key_read(session, key, now);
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
        self.prompt(crate::prompting::Event::Away, now);
        self.translate(translation::Event::Away, now);
        self.handle(Event::Away, now);
    }

    /// Ends what the pop-up is open for and waits until it is saved.
    pub(crate) fn quit(&mut self, now: Instant) {
        self.dismiss(now);
        self.handle(Event::Quit, now);
        self.platform.flush();
    }

    fn close_popup(&mut self) {
        self.text.cancel();
        if let Some(open) = self.open.take() {
            self.hide_popup(open.work.popup());
            self.refresh_history();
        }
    }

    /// Closes the pop-up and returns the keyboard to where the owner was.
    fn hide_popup(&mut self, popup: Popup) {
        self.stop_reading();
        self.platform.hide(popup);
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
        let Some(open) = &self.open else { return };
        match &open.work {
            Work::Dictation { dictation, .. } => {
                if !dictation.is_live() && dictation.text().is_empty() {
                    self.popup_event(Event::Escape, now);
                }
            }
            Work::Prompting(talk) => {
                if talk.is_empty() {
                    self.dismiss(now);
                }
            }
            Work::Translation(desk) => {
                if desk.is_empty() {
                    self.dismiss(now);
                }
            }
        }
    }

    fn render(&mut self) {
        self.sound();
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
            .chain(&open.recording.notice)
            .cloned()
            .collect();
        let notice = with_warnings(open.notice.as_ref(), &warnings);
        match &open.work {
            Work::Dictation { dictation, .. } => {
                let stage = stage(&open.recording.microphone, dictation.state());
                self.platform
                    .render(&stage, dictation.text(), notice.as_ref());
            }
            Work::Prompting(talk) => {
                let scene = talk.scene(&open.recording.microphone);
                self.platform.render_prompting(&scene, notice.as_ref());
            }
            Work::Translation(desk) => {
                let scene = desk.scene(&open.recording.microphone);
                self.platform.render_translation(&scene, notice.as_ref());
            }
        }
    }
}

/// The open pop-up, if it is the one meant.
fn current<S>(open: &mut Option<Open<S>>, session: Session) -> Option<&mut Open<S>> {
    open.as_mut().filter(|open| open.session == session)
}

/// Says what failed, and offers the `settings` page where it can be put right.
fn failure_notice(failure: &Failure, settings: NoticeAction) -> Notice {
    let action = match failure.kind {
        FailureKind::NoKey | FailureKind::KeyRejected | FailureKind::NoModel => Some(settings),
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
mod tests;
