//! The decisions behind the Settings window, without any interface code.

mod audio;
mod general;
mod key;
mod login;
mod models;
mod own_model;
mod permissions;
mod prompts;
mod text;
mod translation;
mod voice;

use std::collections::BTreeMap;

use global_hotkey::hotkey::{HotKey, Modifiers};

use crate::login::{LoginError, OpenAtLogin};
use crate::microphones::Device;
use crate::notice::Notice;
use crate::secrets::{ApiKey, SecretError};
use crate::settings::{Settings, text_account};
use crate::shortcuts::{self, DICTATION, ShortcutError, TRANSLATION};
use crate::speech::microphone::MicAccess;
use crate::store::StoreError;
use audio::Audio;
use login::Login;
use own_model::OwnModels;
use permissions::Permissions;
use text::Text;
use voice::Voice;

pub use audio::{AudioAction, AudioInfo, OptionView};
pub use general::{GeneralAction, GeneralView, KEEP_CHOICES, THEMES};
pub use key::{KeyView, Test, TestFailure, TestedKey};
pub use login::{LoginAction, LoginView};
pub use models::{ModelList, ModelsView, Provider, best, found, matching, search_hint};
pub use own_model::{Feature, OwnModelAction, OwnModelView};
pub use permissions::{Permission, PermissionView};
pub use prompts::{Editor, PromptAction, PromptRow};
pub use text::{TextAction, TextInfo, TextView};
pub use translation::{TONES, TranslationAction, TranslationView};
pub use voice::{VoiceAction, VoiceInfo, VoiceKey, VoicesView};

/// A page of the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Pane {
    /// What is about the whole app.
    #[default]
    General,
    /// The feature for dictating.
    Dictation,
    /// The feature for asking AI with prompts.
    Prompts,
    /// The feature for translating.
    Translation,
    /// The providers that turn speech into text, and text into speech.
    Audio,
    /// The provider that writes text.
    Text,
    /// What Micropop is, and its version.
    About,
}

/// The key code of Escape.
const ESCAPE: u16 = 53;

/// What the owner did in the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Show this part of the window.
    ShowPane(Pane),
    /// The window got the keyboard, perhaps after a visit to System Settings.
    GotKeyboard,
    /// Something else on the General page.
    General(GeneralAction),
    /// Something about opening at login.
    Login(LoginAction),
    /// Allow what macOS guards, or show where to.
    Allow(Permission),
    /// Something about the prompts.
    Prompt(PromptAction),
    /// Something on the Translation page.
    Translation(TranslationAction),
    /// Something about the model of a feature.
    OwnModel(Feature, OwnModelAction),
    /// Start prompts with the selected text, or empty.
    PromptsTakeSelection(bool),
    /// Something about the audio provider.
    Audio(AudioAction),
    /// Something about the text provider.
    Text(TextAction),
    /// Something about the voice provider.
    Voice(VoiceAction),
    /// Start a dictation when Micropop is opened, or wait in the menu bar.
    DictateWhenOpened(bool),
    /// Start recording the dictation shortcut.
    Record,
    /// A key went down while recording.
    Press {
        /// The virtual key code.
        code: u16,
        /// The modifier keys held with it.
        modifiers: Modifiers,
    },
    /// Stop recording, on request or because the window lost the keyboard.
    StopRecording,
    /// Ask whether to replace settings that could not be read.
    StartOver,
    /// Replace them.
    ConfirmStartOver,
    /// Leave them alone after all.
    CancelStartOver,
    /// Go back to the page that what is shown was opened from, if there is one.
    Back,
    /// The window was closed.
    Close,
}

/// What the app must do next.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "a few are made for each click, and never kept"
)]
pub enum Effect {
    /// Release the shortcuts, so their keys can be recorded.
    PauseShortcuts,
    /// Listen for the shortcuts again.
    ResumeShortcuts,
    /// Use this combination for the shortcut of this name.
    SetShortcut(String, HotKey),
    /// Forget the shortcut of this name.
    RemoveShortcut(String),
    /// Ask macOS whether it opens Micropop at login.
    FindLogin,
    /// Have macOS open Micropop at login, or no longer.
    ChangeLogin(bool),
    /// Show the login items in System Settings.
    OpenLoginItems,
    /// Find out what macOS allows.
    FindPermissions,
    /// Have macOS ask the owner to allow this.
    AskPermission(Permission),
    /// Show the page of System Settings where this is allowed.
    OpenPrivacySettings(Permission),
    /// Delete what is in History for longer than it is to be kept.
    DeleteOld,
    /// Write the settings to the database.
    Store(Settings),
    /// Find out whether a key is saved.
    FindKey {
        /// The name the key is saved under.
        account: String,
    },
    /// Save a key; an empty one deletes it.
    SaveKey {
        /// The name the key is saved under.
        account: String,
        /// The key.
        key: ApiKey,
    },
    /// Ask a service whether it accepts a key.
    TestAudioKey {
        /// Comes back with the result.
        test: Test,
        /// The service's ID.
        service: &'static str,
        /// The key to try.
        key: TestedKey,
    },
    /// Ask a text provider whether it accepts a key.
    TestTextKey {
        /// Comes back with the result.
        test: Test,
        /// The service's ID.
        service: &'static str,
        /// The key to try.
        key: TestedKey,
    },
    /// Look up which models a provider offers.
    LoadModels {
        /// Whose they are.
        provider: Provider,
    },
    /// Tell the owner outside the window, which is closed.
    Warn(String),
}

/// How an [`Effect`] turned out.
#[derive(Debug)]
pub enum Answer {
    /// After [`Effect::PauseShortcuts`].
    ShortcutsPaused(Result<(), ShortcutError>),
    /// After [`Effect::ResumeShortcuts`].
    ShortcutsResumed(Result<(), ShortcutError>),
    /// After [`Effect::SetShortcut`].
    ShortcutSet(String, HotKey, Result<(), ShortcutError>),
    /// After [`Effect::FindLogin`].
    LoginFound(OpenAtLogin),
    /// After [`Effect::ChangeLogin`].
    LoginChanged(Result<OpenAtLogin, LoginError>),
    /// After [`Effect::FindPermissions`].
    PermissionsFound {
        /// Whether the microphone may be used.
        microphone: MicAccess,
        /// Whether Accessibility is allowed.
        accessibility: bool,
    },
    /// After [`Effect::Store`].
    Stored(Result<(), StoreError>),
    /// After [`Effect::FindKey`].
    KeyFound {
        /// The name the key is saved under.
        account: String,
        /// Whether there is one.
        found: Result<bool, SecretError>,
    },
    /// After [`Effect::SaveKey`].
    KeySaved {
        /// The name the key is saved under.
        account: String,
        /// Whether it was saved.
        result: Result<(), SecretError>,
    },
    /// After [`Effect::TestTextKey`].
    TextKeyTested {
        /// The test this belongs to.
        test: Test,
        /// Whether the key works.
        result: Result<(), TestFailure>,
    },
    /// After [`Effect::LoadModels`].
    ModelsLoaded {
        /// Whose they are.
        provider: Provider,
        /// The models' IDs.
        result: Result<Vec<String>, TestFailure>,
    },
    /// After [`Effect::TestAudioKey`].
    AudioKeyTested {
        /// The test this belongs to.
        test: Test,
        /// Whether the key works.
        result: Result<(), TestFailure>,
    },
}

/// A message across the window, with what can be done about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    /// The message.
    pub notice: Notice,
    /// Buttons, as title and action.
    pub choices: Vec<(&'static str, Action)>,
}

/// What the shortcut's row shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutView {
    /// The combination, or what to do while recording.
    pub text: String,
    /// Whether the next key press is recorded.
    pub recording: bool,
    /// Whether the saved combination works, and what came of the last change.
    pub notice: Option<Notice>,
}

/// How far the stored settings can be trusted and replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Storage {
    /// Not read yet.
    Loading,
    /// Read, so changes may replace them.
    Ready,
    /// Not readable, for this reason. They must stay as they are.
    Unreadable(String),
    /// As before, and the owner is asked whether to replace them.
    Confirming(String),
}

/// Why the saved shortcut does not work, as a sentence.
#[derive(Debug)]
enum ShortcutFault {
    /// It could not be set at launch. Only setting one again helps.
    NotSet(String),
    /// It did not come back after a pause. The next time it may.
    NotResumed(String),
}

/// What Settings shows and what each action leads to.
#[derive(Debug)]
pub struct SettingsModel {
    /// What is in use. While the stored settings are unreadable these are the defaults.
    settings: Settings,
    storage: Storage,
    /// Why the settings in use are not the stored ones.
    not_stored: Option<String>,
    open: bool,
    pane: Pane,
    /// The name of the shortcut that is being recorded.
    recording: Option<String>,
    /// What came of the last change to a shortcut, and its name.
    shortcut_notice: Option<(String, Notice)>,
    /// The shortcuts that do not work.
    shortcut_faults: BTreeMap<String, ShortcutFault>,
    /// The ID of the prompt that is edited.
    editing: Option<String>,
    /// The ID of the prompt that the owner is asked about deleting.
    deleting: Option<String>,
    audio: Audio,
    text: Text,
    own_models: OwnModels,
    voice: Voice,
    login: Login,
    permissions: Permissions,
    /// How many days the owner wants to keep History, while asked whether to delete the rest.
    shorter_keep: Option<u32>,
}

impl SettingsModel {
    /// Settings that wait for [`loaded`](Self::loaded).
    #[must_use]
    pub fn new(services: Vec<AudioInfo>) -> Self {
        Self {
            settings: Settings::default(),
            storage: Storage::Loading,
            not_stored: None,
            open: false,
            pane: Pane::default(),
            recording: None,
            shortcut_notice: None,
            shortcut_faults: BTreeMap::new(),
            editing: None,
            deleting: None,
            audio: Audio::new(services),
            text: Text::default(),
            own_models: OwnModels::default(),
            voice: Voice::default(),
            login: Login::default(),
            permissions: Permissions::default(),
            shorter_keep: None,
        }
    }

    /// Also offers these text providers.
    #[must_use]
    pub fn with_text(mut self, services: Vec<TextInfo>) -> Self {
        self.text.services = services;
        self
    }

    /// The part of the window that is shown.
    #[must_use]
    pub fn pane(&self) -> Pane {
        self.pane
    }

    /// Turns to this part of the window.
    pub fn show_pane(&mut self, pane: Pane) -> Vec<Effect> {
        self.pane = pane;
        self.shorter_keep = None;
        self.deleting = None;
        let mut effects = self.stop_recording();
        if self.open && self.storage != Storage::Loading {
            effects.extend(self.look_up_page());
        }
        effects
    }

    /// The settings in use; `None` until loading them has succeeded or failed.
    #[must_use]
    pub fn current(&self) -> Option<&Settings> {
        (self.storage != Storage::Loading).then_some(&self.settings)
    }

    /// Whether the window is open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Takes in the stored settings, or uses the defaults if they cannot be read.
    pub fn loaded(&mut self, loaded: Result<Settings, StoreError>) -> Vec<Effect> {
        self.storage = match loaded {
            Ok(settings) => {
                self.settings = settings;
                Storage::Ready
            }
            Err(error) => Storage::Unreadable(error.to_string()),
        };
        if self.open {
            self.look_up()
        } else {
            Vec::new()
        }
    }

    /// Takes in that the saved shortcut of this name could not be set. Returns why, as a
    /// sentence.
    pub fn shortcut_not_set(&mut self, name: &str, error: &ShortcutError) -> String {
        let reason = self.explain(error);
        self.shortcut_faults
            .insert(name.into(), ShortcutFault::NotSet(reason.clone()));
        reason
    }

    /// A shortcut's error as a sentence, with the names the owner knows.
    fn explain(&self, error: &ShortcutError) -> String {
        let known = |name: &String| {
            let prompt = self
                .settings
                .prompts
                .iter()
                .find(|prompt| prompt.shortcut_name() == *name);
            prompt.map_or_else(|| name.clone(), |prompt| prompt.title().to_owned())
        };
        let all = |names: &[String]| names.iter().map(known).collect();
        sentence(&match error {
            ShortcutError::InUse(name) => ShortcutError::InUse(known(name)),
            ShortcutError::NotReleased(names) => ShortcutError::NotReleased(all(names)),
            ShortcutError::NotResumed(names) => ShortcutError::NotResumed(all(names)),
            ShortcutError::Unrecognized
            | ShortcutError::NeedsModifier
            | ShortcutError::Refused(_)
            | ShortcutError::Unavailable(_) => error.clone(),
        })
    }

    /// The window opens, or comes to the front.
    pub fn open(&mut self) -> Vec<Effect> {
        if self.open {
            return Vec::new();
        }
        self.open = true;
        if self.storage == Storage::Loading {
            return Vec::new();
        }
        // A key still being saved answers by itself.
        if !self.audio.key.is_saving() {
            self.audio.start_afresh();
        }
        if !self.voice.key.is_saving() {
            self.voice.key.start_afresh();
        }
        if !self.text.key.is_saving() {
            self.text.start_afresh();
        }
        self.look_up()
    }

    /// Finds out about both services what is not in the settings.
    fn look_up(&mut self) -> Vec<Effect> {
        let mut effects = if self.audio.key.is_saving() {
            Vec::new()
        } else {
            self.find_key()
        };
        effects.extend(self.find_voice_key());
        if let Some(service) = self.text_service().copied()
            && !self.text.key.is_saving()
        {
            effects.extend(self.text.look_up(&service));
        }
        effects.extend(self.look_up_page());
        effects
    }

    /// Takes in what the owner did.
    pub fn act(&mut self, action: Action) -> Vec<Effect> {
        match action {
            Action::ShowPane(pane) => self.show_pane(pane),
            Action::GotKeyboard => vec![Effect::FindLogin, Effect::FindPermissions],
            Action::General(action) => self.act_on_general(action),
            Action::Login(action) => self.act_on_login(action),
            Action::Allow(permission) => self.allow(permission),
            Action::Prompt(action) => self.act_on_prompts(action),
            Action::Translation(action) => self.act_on_translation(action),
            Action::OwnModel(feature, action) => self.act_on_own_model(feature, action),
            Action::PromptsTakeSelection(on) => {
                self.change(|settings| settings.prompts_take_selection = on)
            }
            Action::Audio(action) => self.act_on_audio(action),
            Action::Text(action) => self.act_on_text(action),
            Action::Voice(action) => self.act_on_voice(action),
            Action::DictateWhenOpened(on) => {
                self.change(|settings| settings.dictate_when_opened = on)
            }
            Action::Record => self.record(DICTATION.into()),
            Action::Press { code, modifiers } => self.press(code, modifiers),
            Action::StopRecording => self.stop_recording(),
            Action::StartOver => {
                if let Storage::Unreadable(reason) = &self.storage {
                    self.storage = Storage::Confirming(reason.clone());
                }
                Vec::new()
            }
            Action::CancelStartOver => {
                self.cancel_start_over();
                Vec::new()
            }
            Action::ConfirmStartOver => {
                if !matches!(self.storage, Storage::Confirming(_)) {
                    return Vec::new();
                }
                self.storage = Storage::Ready;
                vec![Effect::Store(self.settings.clone())]
            }
            Action::Back => self.act_on_prompts(PromptAction::Done),
            Action::Close => self.close(),
        }
    }

    /// The owner chose a microphone; `None` follows the system default. It is used even while
    /// the stored settings are unreadable, but then it is not stored.
    pub fn choose_microphone(&mut self, device: Option<Device>) -> Vec<Effect> {
        if self.can_change() {
            self.change(|settings| settings.microphone = device)
        } else {
            self.settings.microphone = device;
            Vec::new()
        }
    }

    /// Takes in how an effect turned out.
    pub fn answer(&mut self, answer: Answer) -> Vec<Effect> {
        match answer {
            Answer::ShortcutsPaused(paused) => {
                let notice = paused
                    .err()
                    .map(|error| Notice::Warning(self.explain(&error)));
                self.shortcut_notice = self.recording.clone().zip(notice);
                Vec::new()
            }
            Answer::ShortcutsResumed(resumed) => self.shortcuts_resumed(resumed.err().as_ref()),
            Answer::ShortcutSet(name, key, result) => self.shortcut_set(name, key, result),
            Answer::LoginFound(now) => {
                self.login.found(now);
                Vec::new()
            }
            Answer::LoginChanged(result) => {
                self.login.changed(result);
                Vec::new()
            }
            Answer::PermissionsFound {
                microphone,
                accessibility,
            } => {
                self.permissions.found(microphone, accessibility);
                Vec::new()
            }
            Answer::Stored(result) => self.stored(result),
            Answer::KeyFound { account, found } => {
                let mut effects = self.own_key_found(&account, &found);
                if self.account().as_ref() == Some(&account) {
                    effects.extend(self.audio_key_found(found));
                } else if self.own_account().as_ref() == Some(&account) {
                    self.voice.key.found(found);
                } else if let Some(service) = self.text_service().copied()
                    && text_account(service.id) == account
                {
                    effects.extend(self.text.key_found(&service, found));
                }
                effects
            }
            Answer::KeySaved { account, result } => self.key_saved(&account, result),
            Answer::TextKeyTested { test, result } => {
                let name = self
                    .text_service()
                    .map_or("The service", |service| service.name);
                self.text.tested(test, result, name);
                Vec::new()
            }
            Answer::ModelsLoaded { provider, result } => {
                self.models_loaded(provider, result);
                Vec::new()
            }
            Answer::AudioKeyTested { test, result } => {
                let name = self
                    .audio_service()
                    .map_or("The service", |service| service.name);
                self.audio.key.tested(test, result.clone(), name);
                let name = self.voice().map_or("The service", |voice| voice.name);
                self.voice.key.tested(test, result, name);
                Vec::new()
            }
        }
    }

    /// Whether the shortcut, the service and its options can be changed.
    #[must_use]
    pub fn can_change(&self) -> bool {
        self.storage == Storage::Ready
    }

    /// What needs saying about the settings as a whole.
    #[must_use]
    pub fn banner(&self) -> Option<Banner> {
        let (notice, choices) = match (&self.storage, &self.not_stored) {
            (Storage::Unreadable(reason), _) => (
                problem(format!(
                    "Your stored settings could not be used, so Micropop runs on the default \
                     ones: {reason}. The stored ones are left as they are. Quit and open Micropop \
                     to try them again, or start over with new settings."
                )),
                vec![("Start Over…", Action::StartOver)],
            ),
            (Storage::Confirming(_), _) => (
                Notice::Warning(
                    "Replace the stored settings with new ones? The old ones cannot be brought \
                     back. API keys and History stay."
                        .into(),
                ),
                vec![
                    ("Cancel", Action::CancelStartOver),
                    ("Replace Settings", Action::ConfirmStartOver),
                ],
            ),
            (Storage::Ready, Some(reason)) => (
                problem(format!(
                    "Your last changes are in use but not saved, and end when Micropop quits: \
                     {reason}. The next change tries to save them all again."
                )),
                Vec::new(),
            ),
            (Storage::Loading, _) | (Storage::Ready, None) => return None,
        };
        Some(Banner { notice, choices })
    }

    /// Whether opening Micropop starts a dictation.
    #[must_use]
    pub fn dictates_when_opened(&self) -> bool {
        self.settings.dictate_when_opened
    }

    /// Whether the next key press is recorded.
    #[must_use]
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// The dictation shortcut's row.
    #[must_use]
    pub fn shortcut(&self) -> ShortcutView {
        self.shortcut_view(DICTATION)
    }

    /// The row of the shortcut with this name.
    fn shortcut_view(&self, name: &str) -> ShortcutView {
        let recording = self.recording.as_deref() == Some(name);
        let text = if recording {
            "Press the new shortcut".into()
        } else {
            self.combination(name)
                .and_then(|text| shortcuts::parse(text).ok())
                .map_or_else(|| "None".into(), |key| shortcuts::display(&key))
        };
        ShortcutView {
            text,
            recording,
            notice: self.shortcut_problem(name),
        }
    }

    /// The saved combination of the shortcut with this name.
    fn combination(&self, name: &str) -> Option<&String> {
        if name == DICTATION {
            return self.settings.shortcuts.get(DICTATION);
        }
        if name == TRANSLATION {
            return self.settings.translation.shortcut.as_ref();
        }
        let prompts = &self.settings.prompts;
        let prompt = prompts.iter().find(|one| one.shortcut_name() == name)?;
        prompt.shortcut.as_ref()
    }

    /// One notice for both, as the row has room for one.
    fn shortcut_problem(&self, name: &str) -> Option<Notice> {
        let notice = self
            .shortcut_notice
            .as_ref()
            .filter(|(about, _)| about == name)
            .map(|(_, notice)| notice);
        let Some(ShortcutFault::NotSet(fault) | ShortcutFault::NotResumed(fault)) =
            self.shortcut_faults.get(name)
        else {
            return notice.cloned();
        };
        Some(problem(match notice {
            Some(Notice::Error { text, .. } | Notice::Warning(text) | Notice::Info(text)) => {
                format!("{fault} {text}")
            }
            None => fault.clone(),
        }))
    }

    fn models_loaded(&mut self, provider: Provider, result: Result<Vec<String>, TestFailure>) {
        if !self.open {
            return;
        }
        self.own_models_loaded(provider, &result);
        match provider {
            Provider::Audio(id) if self.audio_service().is_some_and(|one| one.id == id) => {
                self.audio.models.loaded(result);
            }
            Provider::Text(id) if self.text_service().is_some_and(|one| one.id == id) => {
                self.text.models_loaded(result);
            }
            // Of a provider that is no longer chosen.
            Provider::Audio(_) | Provider::Text(_) => {}
        }
    }

    fn key_saved(&mut self, account: &str, result: Result<(), SecretError>) -> Vec<Effect> {
        let (mut effects, trouble) = if self.account().as_deref() == Some(account) {
            self.audio_key_saved(result)
        } else if self.own_account().as_deref() == Some(account) {
            (Vec::new(), self.voice.key.saved(result))
        } else if let Some(service) = self.text_service().copied() {
            self.text.key_saved(&service, result, self.open)
        } else {
            return Vec::new();
        };
        if let Some(trouble) = trouble
            && !self.open
        {
            effects.push(Effect::Warn(trouble));
        }
        effects
    }

    /// Changes the settings in use and has them stored, if that changes anything.
    fn change(&mut self, edit: impl FnOnce(&mut Settings)) -> Vec<Effect> {
        if !self.can_change() {
            return Vec::new();
        }
        let before = self.settings.clone();
        edit(&mut self.settings);
        if self.settings == before {
            Vec::new()
        } else {
            vec![Effect::Store(self.settings.clone())]
        }
    }

    /// Starts recording the shortcut with this name.
    fn record(&mut self, name: String) -> Vec<Effect> {
        if self.recording.is_some() || !self.can_change() {
            return Vec::new();
        }
        self.recording = Some(name);
        self.shortcut_notice = None;
        vec![Effect::PauseShortcuts]
    }

    fn stop_recording(&mut self) -> Vec<Effect> {
        if self.recording.take().is_none() {
            return Vec::new();
        }
        self.shortcut_notice = None;
        vec![Effect::ResumeShortcuts]
    }

    fn shortcuts_resumed(&mut self, error: Option<&ShortcutError>) -> Vec<Effect> {
        self.shortcut_faults
            .retain(|_, fault| !matches!(fault, ShortcutFault::NotResumed(_)));
        let Some(error) = error else {
            return Vec::new();
        };
        let reason = self.explain(error);
        let names = match error {
            ShortcutError::NotResumed(names) => names.clone(),
            ShortcutError::Unrecognized
            | ShortcutError::NeedsModifier
            | ShortcutError::InUse(_)
            | ShortcutError::Refused(_)
            | ShortcutError::NotReleased(_)
            | ShortcutError::Unavailable(_) => vec![DICTATION.into()],
        };
        for name in names {
            self.shortcut_faults
                .insert(name, ShortcutFault::NotResumed(reason.clone()));
        }
        if self.open {
            Vec::new()
        } else {
            vec![Effect::Warn(reason)]
        }
    }

    fn press(&mut self, code: u16, modifiers: Modifiers) -> Vec<Effect> {
        let Some(name) = self.recording.clone() else {
            return Vec::new();
        };
        if code == ESCAPE && modifiers.is_empty() {
            return self.stop_recording();
        }
        match shortcuts::from_press(code, modifiers) {
            Ok(key) => {
                let mut effects = self.stop_recording();
                // The old one is back first, so that it stays if macOS refuses the new one.
                effects.push(Effect::SetShortcut(name, key));
                effects
            }
            Err(error) => {
                self.shortcut_notice = Some((name, problem(sentence(&error))));
                Vec::new()
            }
        }
    }

    fn shortcut_set(
        &mut self,
        name: String,
        key: HotKey,
        result: Result<(), ShortcutError>,
    ) -> Vec<Effect> {
        let reason = result.as_ref().err().map(|error| self.explain(error));
        let (taken, notice) = match (result, reason) {
            (Err(ShortcutError::NotReleased(_)), Some(reason)) => (
                true,
                Some(Notice::Warning(format!("The new shortcut works. {reason}"))),
            ),
            (Err(_), Some(reason)) => (
                false,
                Some(problem(format!("{reason} The shortcut was not changed."))),
            ),
            (Ok(()) | Err(_), _) => (true, None),
        };
        self.shortcut_notice = notice.map(|notice| (name.clone(), notice));
        if !taken {
            return Vec::new();
        }
        self.shortcut_faults.remove(&name);
        self.change(|settings| {
            let combination = key.to_string();
            if name == DICTATION {
                settings.shortcuts.insert(name, combination);
            } else if name == TRANSLATION {
                settings.translation.shortcut = Some(combination);
            } else if let Some(prompt) = settings
                .prompts
                .iter_mut()
                .find(|prompt| prompt.shortcut_name() == name)
            {
                prompt.shortcut = Some(combination);
            }
        })
    }

    fn stored(&mut self, result: Result<(), StoreError>) -> Vec<Effect> {
        let reason = match result {
            Ok(()) => {
                self.not_stored = None;
                return Vec::new();
            }
            Err(error) => error.to_string(),
        };
        self.not_stored = Some(reason.clone());
        if self.open {
            Vec::new()
        } else {
            vec![Effect::Warn(format!(
                "Your changes in Settings were not saved: {reason}."
            ))]
        }
    }

    fn cancel_start_over(&mut self) {
        if let Storage::Confirming(reason) = &self.storage {
            self.storage = Storage::Unreadable(reason.clone());
        }
    }

    fn close(&mut self) -> Vec<Effect> {
        self.open = false;
        self.audio.picking.clear();
        self.cancel_start_over();
        // Also stops recording.
        let effects = self.edit(None);
        self.audio.key.close();
        self.voice.key.close();
        self.text.key.close();
        self.login.close();
        self.shorter_keep = None;
        self.pane = Pane::default();
        effects
    }
}

fn problem(text: String) -> Notice {
    Notice::Error { text, action: None }
}

/// An error's text as a sentence. What macOS says often is one already.
fn sentence(error: &dyn std::error::Error) -> String {
    let text = error.to_string();
    if text.ends_with('.') {
        text
    } else {
        text + "."
    }
}

#[cfg(test)]
mod tests {
    use super::audio::tests::{pick, with_languages};
    use super::*;
    use crate::services::ModeText;
    use crate::services::{Choice, OptionSpec};

    const CHOICES: &[Choice] = &[
        choice("en", "English"),
        choice("uk", "Ukrainian"),
        choice("de", "German"),
        choice("fr", "French"),
    ];
    const LANGUAGES: OptionSpec = OptionSpec {
        id: "languages",
        label: "Languages",
        max: 3,
        none: NO_TEXT,
        together: Some(NO_TEXT),
        one_at_a_time: NO_TEXT,
        choices: CHOICES,
        help: "Help",
    };
    const NO_TEXT: ModeText = ModeText {
        label: "",
        help: "",
    };
    const M: u16 = 46;
    const D: u16 = 2;

    pub(super) const fn choice(value: &'static str, label: &'static str) -> Choice {
        Choice { value, label }
    }

    pub(super) fn unopened() -> SettingsModel {
        let service = |id, name| AudioInfo {
            id,
            name,
            options: &[LANGUAGES],
            needs_key: id != "free",
            default_model: (id == "echo").then_some("big"),
            models_help: "",
            help: "",
        };
        SettingsModel::new(vec![service("macos", "Main"), service("echo", "Echo")])
    }

    /// Open, with the default settings and this knowledge about a saved key.
    pub(super) fn opened(has_key: bool) -> SettingsModel {
        opened_with(Settings::default(), has_key)
    }

    pub(super) fn opened_with(settings: Settings, has_key: bool) -> SettingsModel {
        let mut model = unopened();
        model.loaded(Ok(settings));
        model.open();
        find(&mut model, "audio.macos", Ok(has_key));
        model
    }

    /// Open, while the stored settings could not be read.
    pub(super) fn unreadable() -> SettingsModel {
        let mut model = unopened();
        model.loaded(Err(StoreError::UnknownVersion));
        model.open();
        find(&mut model, "audio.macos", Ok(false));
        model
    }

    pub(super) fn find(model: &mut SettingsModel, account: &str, found: Result<bool, SecretError>) {
        let account = account.into();
        model.answer(Answer::KeyFound { account, found });
    }

    fn press(code: u16, modifiers: Modifiers) -> Action {
        Action::Press { code, modifiers }
    }

    fn combination(text: &str) -> HotKey {
        shortcuts::parse(text).unwrap()
    }

    fn saved_shortcut(model: &SettingsModel) -> HotKey {
        combination(&model.current().unwrap().shortcuts[DICTATION])
    }

    pub(super) fn said(notice: Option<Notice>) -> String {
        match notice {
            Some(Notice::Error { text, .. } | Notice::Warning(text) | Notice::Info(text)) => text,
            None => String::new(),
        }
    }

    // Options

    #[test]
    fn changes_are_stored_at_once_and_repeating_one_stores_nothing() {
        let mut model = opened(false);
        let effects = model.act(pick("en"));
        assert_eq!(effects, [Effect::Store(with_languages(&["en"]))]);
        assert_eq!(model.current(), Some(&with_languages(&["en"])));
        assert_eq!(model.act(pick("en")), []);
        assert_eq!(model.act(Action::Audio(AudioAction::Choose("macos"))), []);
    }

    #[test]
    fn a_microphone_is_used_but_not_stored_while_the_settings_are_unreadable() {
        let device = Some(Device {
            id: "1".into(),
            name: "Headset".into(),
        });
        let mut model = unreadable();
        assert_eq!(model.choose_microphone(device.clone()), []);
        assert_eq!(model.current().unwrap().microphone, device);
    }

    // Shortcut

    #[test]
    fn a_recorded_shortcut_is_used_and_stored_at_once() {
        let mut model = opened(false);
        assert_eq!(model.act(Action::Record), [Effect::PauseShortcuts]);
        assert!(model.shortcut().recording);

        let key = combination("ctrl+KeyD");
        assert_eq!(
            model.act(press(D, Modifiers::CONTROL)),
            [
                Effect::ResumeShortcuts,
                Effect::SetShortcut(DICTATION.into(), key)
            ]
        );
        assert!(!model.shortcut().recording);
        let effects = model.answer(Answer::ShortcutSet(DICTATION.into(), key, Ok(())));

        assert!(matches!(effects.as_slice(), [Effect::Store(_)]));
        assert_eq!(saved_shortcut(&model), key);
        assert_eq!(model.shortcut().text, "⌃D");
        assert_eq!(model.shortcut().notice, None);
    }

    #[test]
    fn a_refused_shortcut_keeps_the_saved_one_and_says_why() {
        for error in [
            ShortcutError::Refused("taken".into()),
            ShortcutError::InUse("other".into()),
            ShortcutError::Unavailable("no".into()),
        ] {
            let mut model = opened(false);
            model.act(Action::Record);
            model.act(press(D, Modifiers::CONTROL));

            let effects = model.answer(Answer::ShortcutSet(
                DICTATION.into(),
                combination("ctrl+KeyD"),
                Err(error),
            ));

            assert_eq!(effects, []);
            assert_eq!(saved_shortcut(&model), combination("ctrl+shift+KeyM"));
            assert!(said(model.shortcut().notice).contains("not changed"));
        }
    }

    #[test]
    fn a_shortcut_that_works_although_the_old_one_was_not_released_is_stored() {
        let mut model = opened(false);
        model.act(Action::Record);
        model.act(press(D, Modifiers::CONTROL));
        let key = combination("ctrl+KeyD");
        let error = ShortcutError::NotReleased(vec![DICTATION.into()]);

        let effects = model.answer(Answer::ShortcutSet(DICTATION.into(), key, Err(error)));

        assert!(matches!(effects.as_slice(), [Effect::Store(_)]));
        assert_eq!(saved_shortcut(&model), key);
        let notice = said(model.shortcut().notice);
        assert!(notice.contains("new shortcut works") && notice.contains("did not release"));
    }

    #[test]
    fn a_press_that_is_no_shortcut_is_explained_and_recording_goes_on() {
        let volume_up = 0x48;
        for (press, reason) in [
            (press(M, Modifiers::SHIFT), "needs Command"),
            (press(volume_up, Modifiers::CONTROL), "not a key"),
        ] {
            let mut model = opened(false);
            model.act(Action::Record);
            assert_eq!(model.act(press), []);
            assert!(model.shortcut().recording);
            assert!(said(model.shortcut().notice).contains(reason));
        }
    }

    #[test]
    fn escape_losing_the_keyboard_and_closing_all_resume_the_shortcuts_once() {
        for stop in [
            press(ESCAPE, Modifiers::empty()),
            Action::StopRecording,
            Action::Close,
        ] {
            let mut model = opened(false);
            model.act(Action::Record);
            assert_eq!(model.act(stop.clone()), [Effect::ResumeShortcuts]);
            assert!(!model.shortcut().recording);
            assert_eq!(model.act(stop), []);
            assert_eq!(saved_shortcut(&model), combination("ctrl+shift+KeyM"));
        }
    }

    #[test]
    fn keys_pressed_while_not_recording_mean_nothing() {
        let mut model = opened(false);
        assert_eq!(model.act(press(D, Modifiers::CONTROL)), []);
        assert_eq!(model.act(Action::StopRecording), []);
    }

    #[test]
    fn shortcuts_that_do_not_come_back_are_reported() {
        let lost = || Err(ShortcutError::NotResumed(vec![DICTATION.into()]));
        let mut model = opened(false);
        model.act(Action::Record);
        model.act(Action::StopRecording);
        assert_eq!(model.answer(Answer::ShortcutsResumed(lost())), []);
        assert!(said(model.shortcut().notice).contains("Could not restore"));

        // A refusal of the new one must not hide that the old one is gone.
        let refused = Err(ShortcutError::Refused("taken".into()));
        model.answer(Answer::ShortcutSet(
            DICTATION.into(),
            combination("ctrl+KeyD"),
            refused,
        ));
        let notice = said(model.shortcut().notice);
        assert!(notice.contains("Could not restore") && notice.contains("taken"));

        model.act(Action::Close);
        let effects = model.answer(Answer::ShortcutsResumed(lost()));
        assert!(matches!(effects.as_slice(), [Effect::Warn(_)]));
    }

    #[test]
    fn a_shortcut_that_does_not_work_is_shown_until_one_does() {
        let mut model = unopened();
        model.loaded(Ok(Settings::default()));
        model.shortcut_not_set(DICTATION, &ShortcutError::Refused("taken".into()));
        let shown = |model: &SettingsModel| said(model.shortcut().notice);

        // Neither the window nor recording brings a shortcut back that was never set.
        for _ in 0..2 {
            model.open();
            assert!(shown(&model).contains("taken"));
            model.act(Action::Record);
            model.answer(Answer::ShortcutsPaused(Ok(())));
            model.act(Action::StopRecording);
            model.answer(Answer::ShortcutsResumed(Ok(())));
            assert!(shown(&model).contains("taken"));
            model.act(Action::Close);
        }

        model.answer(Answer::ShortcutSet(
            DICTATION.into(),
            combination("ctrl+KeyD"),
            Ok(()),
        ));
        assert_eq!(shown(&model), "");
    }

    #[test]
    fn a_shortcut_that_did_not_come_back_is_shown_until_it_does() {
        let lost = Err(ShortcutError::NotResumed(vec![DICTATION.into()]));
        let mut model = opened(false);
        model.act(Action::Record);
        model.act(Action::Close);
        model.answer(Answer::ShortcutsResumed(lost));

        model.open();
        assert!(said(model.shortcut().notice).contains("Could not restore"));

        model.act(Action::Record);
        model.act(Action::StopRecording);
        model.answer(Answer::ShortcutsResumed(Ok(())));
        assert_eq!(model.shortcut().notice, None);
    }

    // Storage

    #[test]
    fn a_reason_that_is_a_sentence_gets_no_second_full_stop() {
        for reason in ["Not allowed", "Not allowed."] {
            let error = SecretError::NoAccess(reason.into());
            assert!(sentence(&error).ends_with("Not allowed."), "{reason}");
        }
    }

    #[test]
    fn nothing_can_be_changed_before_the_settings_are_loaded() {
        let mut model = unopened();
        assert_eq!(model.open(), []);
        assert_eq!(model.current(), None);
        assert_eq!(model.act(pick("en")), []);
        assert_eq!(model.act(Action::Record), []);

        let account = String::from("audio.macos");
        let effects = model.loaded(Ok(Settings::default()));

        assert_eq!(effects, [Effect::FindKey { account }]);
        assert!(model.can_change());
    }

    #[test]
    fn unreadable_settings_are_never_overwritten_without_a_confirmation() {
        let mut model = unreadable();
        assert!(said(model.banner().map(|banner| banner.notice)).contains("left as they are"));

        for action in [
            Action::Record,
            pick("en"),
            Action::Audio(AudioAction::PickNone("languages")),
            Action::Audio(AudioAction::Choose("echo")),
            Action::ConfirmStartOver,
            Action::StartOver,
            Action::CancelStartOver,
            Action::ConfirmStartOver,
            Action::StartOver,
            Action::Close,
        ] {
            assert_eq!(model.act(action.clone()), [], "{action:?}");
        }
        assert_eq!(model.current(), Some(&Settings::default()));

        model.open();
        assert_eq!(model.act(Action::ConfirmStartOver), [], "closing cancels");
    }

    #[test]
    fn starting_over_stores_new_settings_and_unlocks_the_window() {
        let mut model = unreadable();
        model.act(Action::StartOver);
        assert_eq!(
            model.act(Action::ConfirmStartOver),
            [Effect::Store(Settings::default())]
        );
        assert!(model.can_change());

        model.answer(Answer::Stored(Ok(())));

        assert_eq!(model.banner(), None);
    }

    #[test]
    fn starting_over_that_fails_is_shown_and_tried_again_with_the_next_change() {
        let mut model = unreadable();
        model.act(Action::StartOver);
        model.act(Action::ConfirmStartOver);

        model.answer(Answer::Stored(Err(StoreError::UnknownVersion)));

        assert!(said(model.banner().map(|banner| banner.notice)).contains("newer version"));
        assert!(matches!(
            model.act(pick("en")).as_slice(),
            [Effect::Store(_)]
        ));
    }

    #[test]
    fn a_change_that_was_not_stored_is_shown_until_one_is() {
        let mut model = opened(false);
        model.act(pick("en"));
        assert_eq!(
            model.answer(Answer::Stored(Err(StoreError::UnknownVersion))),
            []
        );
        assert!(said(model.banner().map(|banner| banner.notice)).contains("not saved"));

        model.act(pick("uk"));
        model.answer(Answer::Stored(Ok(())));
        assert_eq!(model.banner(), None);

        model.act(Action::Close);
        let effects = model.answer(Answer::Stored(Err(StoreError::UnknownVersion)));
        assert!(matches!(effects.as_slice(), [Effect::Warn(_)]));
    }
}
