//! The decisions behind the Settings window, without any interface code.

mod key;

use std::collections::BTreeSet;

use global_hotkey::hotkey::{HotKey, Modifiers};

use crate::microphones::Device;
use crate::notice::Notice;
use crate::secrets::{ApiKey, SecretError};
use crate::services::{Choice, OptionKind, OptionSpec};
use crate::settings::{OptionValues, Settings, stt_account};
use crate::shortcuts::{self, DICTATION, ShortcutError};
use crate::store::StoreError;
use crate::stt::SttService;
use key::Key;

pub use key::{KeyView, Test, TestFailure, TestedKey};

/// The key code of Escape.
const ESCAPE: u16 = 53;

/// What Settings needs to know about a service.
#[derive(Debug, Clone, Copy)]
pub struct ServiceInfo {
    /// The name it is saved under.
    pub id: &'static str,
    /// The name on screen.
    pub name: &'static str,
    /// What can be chosen.
    pub options: &'static [OptionSpec],
}

impl From<&dyn SttService> for ServiceInfo {
    fn from(service: &dyn SttService) -> Self {
        Self {
            id: service.id(),
            name: service.name(),
            options: service.options(),
        }
    }
}

/// What the owner did in the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Start recording a shortcut.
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
    /// Use the service with this ID.
    ChooseService(&'static str),
    /// Pick a value of an option.
    Pick {
        /// The option's ID.
        option: &'static str,
        /// The choice's value.
        value: &'static str,
    },
    /// Show what can be picked for an option, before anything is.
    StartPicking(&'static str),
    /// Take back one picked value.
    Unpick {
        /// The option's ID.
        option: &'static str,
        /// The choice's value.
        value: &'static str,
    },
    /// Pick nothing for the option with this ID.
    PickNone(&'static str),
    /// The key field was changed.
    EditKey {
        /// Whether nothing is left in it.
        empty: bool,
    },
    /// Try the key in the field, or the saved one if the field is untouched.
    TestKey(ApiKey),
    /// Save the key in the field.
    SaveKey(ApiKey),
    /// Ask whether to replace settings that could not be read.
    StartOver,
    /// Replace them.
    ConfirmStartOver,
    /// Leave them alone after all.
    CancelStartOver,
    /// The window was closed.
    Close,
}

/// What the app must do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Release the shortcuts, so their keys can be recorded.
    PauseShortcuts,
    /// Listen for the shortcuts again.
    ResumeShortcuts,
    /// Use this combination for dictation.
    SetShortcut(HotKey),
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
    TestKey {
        /// Comes back with the result.
        test: Test,
        /// The service's ID.
        service: &'static str,
        /// The key to try.
        key: TestedKey,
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
    ShortcutSet(HotKey, Result<(), ShortcutError>),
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
    KeySaved(Result<(), SecretError>),
    /// After [`Effect::TestKey`].
    KeyTested {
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

/// What the row of an option shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionView {
    /// The option.
    pub spec: &'static OptionSpec,
    /// What is picked.
    pub chosen: Vec<Choice>,
    /// Whether the choices are offered. Only of interest where none may be picked.
    pub picking: bool,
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
    services: Vec<ServiceInfo>,
    /// What is in use. While the stored settings are unreadable these are the defaults.
    settings: Settings,
    storage: Storage,
    /// Why the settings in use are not the stored ones.
    not_stored: Option<String>,
    open: bool,
    recording: bool,
    /// What came of the last change to the shortcut.
    shortcut_notice: Option<Notice>,
    /// `None` while the shortcut works.
    shortcut_fault: Option<ShortcutFault>,
    /// Options whose choices are offered although none is picked.
    picking: BTreeSet<&'static str>,
    key: Key,
}

impl SettingsModel {
    /// Settings that wait for [`loaded`](Self::loaded).
    #[must_use]
    pub fn new(services: Vec<ServiceInfo>) -> Self {
        Self {
            services,
            settings: Settings::default(),
            storage: Storage::Loading,
            not_stored: None,
            open: false,
            recording: false,
            shortcut_notice: None,
            shortcut_fault: None,
            picking: BTreeSet::new(),
            key: Key::default(),
        }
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
            self.find_key()
        } else {
            Vec::new()
        }
    }

    /// Takes in that the saved shortcut could not be set.
    pub fn shortcut_not_set(&mut self, error: &ShortcutError) {
        self.shortcut_fault = Some(ShortcutFault::NotSet(sentence(error)));
    }

    /// The window opens, or comes to the front.
    pub fn open(&mut self) -> Vec<Effect> {
        if self.open {
            return Vec::new();
        }
        self.open = true;
        // A key still being saved answers by itself.
        if self.storage == Storage::Loading || self.key.is_saving() {
            return Vec::new();
        }
        self.key.start_afresh();
        self.find_key()
    }

    /// Takes in what the owner did.
    pub fn act(&mut self, action: Action) -> Vec<Effect> {
        match action {
            Action::Record => self.record(),
            Action::Press { code, modifiers } => self.press(code, modifiers),
            Action::StopRecording => self.stop_recording(),
            Action::ChooseService(id) => self.choose_service(id),
            Action::Pick { option, value } => self.pick(option, value),
            Action::StartPicking(option) => {
                if self.can_change() {
                    self.picking.insert(option);
                }
                Vec::new()
            }
            Action::Unpick { option, value } => {
                let mut values = self.chosen(option);
                values.retain(|chosen| *chosen != value);
                self.set_option(option, &values)
            }
            Action::PickNone(option) => self.set_option(option, &[]),
            Action::EditKey { empty } => {
                self.key.edit(empty);
                Vec::new()
            }
            Action::TestKey(key) => self.test_key(key),
            Action::SaveKey(key) => self.save_key(key),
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
                self.shortcut_notice = paused.err().map(|error| Notice::Warning(sentence(&error)));
                Vec::new()
            }
            Answer::ShortcutsResumed(Ok(())) => {
                if let Some(ShortcutFault::NotResumed(_)) = self.shortcut_fault {
                    self.shortcut_fault = None;
                }
                Vec::new()
            }
            Answer::ShortcutsResumed(Err(error)) => {
                self.shortcut_fault = Some(ShortcutFault::NotResumed(sentence(&error)));
                if self.open {
                    Vec::new()
                } else {
                    vec![Effect::Warn(sentence(&error))]
                }
            }
            Answer::ShortcutSet(key, result) => self.shortcut_set(key, result),
            Answer::Stored(result) => self.stored(result),
            Answer::KeyFound { account, found } => {
                if self.account().as_ref() == Some(&account) {
                    self.key.found(found);
                }
                Vec::new()
            }
            Answer::KeySaved(result) => match self.key.saved(result) {
                Some(trouble) if !self.open => vec![Effect::Warn(trouble)],
                Some(_) | None => Vec::new(),
            },
            Answer::KeyTested { test, result } => {
                let name = self.service().map_or("The service", |service| service.name);
                self.key.tested(test, result, name);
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
                    ("Replace Settings", Action::ConfirmStartOver),
                    ("Cancel", Action::CancelStartOver),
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

    /// The shortcut's row.
    #[must_use]
    pub fn shortcut(&self) -> ShortcutView {
        let saved = self.settings.shortcuts.get(DICTATION);
        let text = if self.recording {
            "Press the new shortcut".into()
        } else {
            saved
                .and_then(|text| shortcuts::parse(text).ok())
                .map_or_else(|| "None".into(), |key| shortcuts::display(&key))
        };
        ShortcutView {
            text,
            recording: self.recording,
            notice: self.shortcut_problem(),
        }
    }

    /// One notice for both, as the row has room for one.
    fn shortcut_problem(&self) -> Option<Notice> {
        let Some(ShortcutFault::NotSet(fault) | ShortcutFault::NotResumed(fault)) =
            &self.shortcut_fault
        else {
            return self.shortcut_notice.clone();
        };
        Some(problem(match &self.shortcut_notice {
            Some(Notice::Error { text, .. } | Notice::Warning(text) | Notice::Info(text)) => {
                format!("{fault} {text}")
            }
            None => fault.clone(),
        }))
    }

    /// The services to choose from.
    #[must_use]
    pub fn services(&self) -> &[ServiceInfo] {
        &self.services
    }

    /// The chosen service; `None` if the saved one does not exist.
    #[must_use]
    pub fn service(&self) -> Option<&ServiceInfo> {
        self.services
            .iter()
            .find(|service| service.id == self.settings.stt)
    }

    /// Whether another service can be chosen now. The key of this one may still be on its way.
    #[must_use]
    pub fn can_choose_service(&self) -> bool {
        self.can_change() && !self.key.is_saving()
    }

    /// The rows of the chosen service's options.
    #[must_use]
    pub fn options(&self) -> Vec<OptionView> {
        let Some(service) = self.service() else {
            return Vec::new();
        };
        let saved = self.saved_options(service.id);
        service
            .options
            .iter()
            .map(|spec| {
                let chosen = spec.chosen(&saved);
                OptionView {
                    spec,
                    picking: !chosen.is_empty() || self.picking.contains(spec.id),
                    chosen,
                }
            })
            .collect()
    }

    /// The key's row.
    #[must_use]
    pub fn key(&self) -> KeyView {
        self.key.view(self.key_is_usable())
    }

    /// Keys are not part of the stored settings, so they work even if those are unreadable.
    fn key_is_usable(&self) -> bool {
        self.storage != Storage::Loading && self.service().is_some()
    }

    /// The name the chosen service's key and options are saved under.
    fn account(&self) -> Option<String> {
        self.service().map(|service| stt_account(service.id))
    }

    fn saved_options(&self, service: &str) -> OptionValues {
        self.settings
            .options
            .get(&stt_account(service))
            .cloned()
            .unwrap_or_default()
    }

    /// The usable values of an option of the chosen service.
    fn chosen(&self, option: &str) -> Vec<&'static str> {
        self.options()
            .iter()
            .filter(|view| view.spec.id == option)
            .flat_map(|view| &view.chosen)
            .map(|choice| choice.value)
            .collect()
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

    fn record(&mut self) -> Vec<Effect> {
        if self.recording || !self.can_change() {
            return Vec::new();
        }
        self.recording = true;
        self.shortcut_notice = None;
        vec![Effect::PauseShortcuts]
    }

    fn stop_recording(&mut self) -> Vec<Effect> {
        if !self.recording {
            return Vec::new();
        }
        self.recording = false;
        self.shortcut_notice = None;
        vec![Effect::ResumeShortcuts]
    }

    fn press(&mut self, code: u16, modifiers: Modifiers) -> Vec<Effect> {
        if !self.recording {
            return Vec::new();
        }
        if code == ESCAPE && modifiers.is_empty() {
            return self.stop_recording();
        }
        match shortcuts::from_press(code, modifiers) {
            Ok(key) => {
                let mut effects = self.stop_recording();
                // The old one is back first, so that it stays if macOS refuses the new one.
                effects.push(Effect::SetShortcut(key));
                effects
            }
            Err(error) => {
                self.shortcut_notice = Some(problem(sentence(&error)));
                Vec::new()
            }
        }
    }

    fn shortcut_set(&mut self, key: HotKey, result: Result<(), ShortcutError>) -> Vec<Effect> {
        self.shortcut_notice = match result {
            Ok(()) => None,
            Err(error @ ShortcutError::NotReleased(_)) => Some(Notice::Warning(format!(
                "The new shortcut works. {}",
                sentence(&error)
            ))),
            Err(
                error @ (ShortcutError::Unrecognized
                | ShortcutError::NeedsModifier
                | ShortcutError::InUse(_)
                | ShortcutError::Refused(_)
                | ShortcutError::NotResumed(_)
                | ShortcutError::Unavailable(_)),
            ) => {
                self.shortcut_notice = Some(problem(format!(
                    "{} The shortcut was not changed.",
                    sentence(&error)
                )));
                return Vec::new();
            }
        };
        self.shortcut_fault = None;
        self.change(|settings| {
            settings.shortcuts.insert(DICTATION.into(), key.to_string());
        })
    }

    fn choose_service(&mut self, id: &'static str) -> Vec<Effect> {
        if !self.can_choose_service() {
            return Vec::new();
        }
        let mut effects = self.change(|settings| settings.stt = id.into());
        if !effects.is_empty() {
            self.picking.clear();
            self.key.start_afresh();
            effects.extend(self.find_key());
        }
        effects
    }

    fn pick(&mut self, option: &'static str, value: &'static str) -> Vec<Effect> {
        let views = self.options();
        let Some(view) = views.iter().find(|view| view.spec.id == option) else {
            return Vec::new();
        };
        let mut values = self.chosen(option);
        match view.spec.kind {
            OptionKind::One => values = vec![value],
            OptionKind::UpTo { max, .. } => {
                if values.len() >= max || values.contains(&value) {
                    return Vec::new();
                }
                values.push(value);
            }
        }
        self.set_option(option, &values)
    }

    fn set_option(&mut self, option: &'static str, values: &[&str]) -> Vec<Effect> {
        let Some(account) = self.account() else {
            return Vec::new();
        };
        if values.is_empty() {
            self.picking.remove(option);
        }
        self.change(|settings| {
            let options = settings.options.entry(account).or_default();
            if values.is_empty() {
                options.remove(option);
            } else {
                let values = values.iter().map(ToString::to_string).collect();
                options.insert(option.into(), values);
            }
        })
    }

    fn find_key(&self) -> Vec<Effect> {
        self.account()
            .map(|account| Effect::FindKey { account })
            .into_iter()
            .collect()
    }

    fn test_key(&mut self, typed: ApiKey) -> Vec<Effect> {
        let Some(service) = self.service().filter(|_| self.key_is_usable()).copied() else {
            return Vec::new();
        };
        let test = self.key.test(typed);
        test.map(|(test, key)| Effect::TestKey {
            test,
            service: service.id,
            key,
        })
        .into_iter()
        .collect()
    }

    fn save_key(&mut self, key: ApiKey) -> Vec<Effect> {
        match self.account().filter(|_| self.key_is_usable()) {
            Some(account) if self.key.save(&key) => vec![Effect::SaveKey { account, key }],
            Some(_) | None => Vec::new(),
        }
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
        self.picking.clear();
        self.cancel_start_over();
        let effects = self.stop_recording();
        self.shortcut_notice = None;
        self.key.close();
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
    use super::*;

    const CHOICES: &[Choice] = &[
        choice("en", "English"),
        choice("uk", "Ukrainian"),
        choice("de", "German"),
        choice("fr", "French"),
    ];
    const LANGUAGES: OptionSpec = OptionSpec {
        id: "languages",
        label: "Languages",
        kind: OptionKind::UpTo {
            max: 3,
            empty_label: "Automatic",
        },
        choices: CHOICES,
        help: "Help",
    };
    const MODEL: OptionSpec = OptionSpec {
        id: "model",
        label: "Model",
        kind: OptionKind::One,
        choices: &[choice("big", "Big"), choice("small", "Small")],
        help: "",
    };
    const M: u16 = 46;
    const D: u16 = 2;

    const fn choice(value: &'static str, label: &'static str) -> Choice {
        Choice { value, label }
    }

    pub(super) fn unopened() -> SettingsModel {
        let service = |id, name| ServiceInfo {
            id,
            name,
            options: &[MODEL, LANGUAGES],
        };
        SettingsModel::new(vec![
            service("deepgram", "Deepgram"),
            service("echo", "Echo"),
        ])
    }

    /// Open, with the default settings and this knowledge about a saved key.
    pub(super) fn opened(has_key: bool) -> SettingsModel {
        opened_with(Settings::default(), has_key)
    }

    fn opened_with(settings: Settings, has_key: bool) -> SettingsModel {
        let mut model = unopened();
        model.loaded(Ok(settings));
        model.open();
        find(&mut model, "stt.deepgram", Ok(has_key));
        model
    }

    /// Open, while the stored settings could not be read.
    pub(super) fn unreadable() -> SettingsModel {
        let mut model = unopened();
        model.loaded(Err(StoreError::Settings));
        model.open();
        find(&mut model, "stt.deepgram", Ok(false));
        model
    }

    pub(super) fn find(model: &mut SettingsModel, account: &str, found: Result<bool, SecretError>) {
        let account = account.into();
        model.answer(Answer::KeyFound { account, found });
    }

    fn with_languages(codes: &[&str]) -> Settings {
        let codes = codes.iter().map(ToString::to_string).collect();
        let options = OptionValues::from([("languages".into(), codes)]);
        Settings {
            options: [("stt.deepgram".to_owned(), options)].into(),
            ..Settings::default()
        }
    }

    fn pick(value: &'static str) -> Action {
        Action::Pick {
            option: "languages",
            value,
        }
    }

    fn unpick(value: &'static str) -> Action {
        Action::Unpick {
            option: "languages",
            value,
        }
    }

    /// The saved languages of a service in the settings in use.
    fn saved_languages(model: &SettingsModel, account: &str) -> Vec<String> {
        model
            .current()
            .and_then(|settings| settings.options.get(account)?.get("languages").cloned())
            .unwrap_or_default()
    }

    fn languages(model: &SettingsModel) -> OptionView {
        model.options().remove(1)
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

    pub(super) fn text(notice: Option<Notice>) -> String {
        match notice {
            Some(Notice::Error { text, .. } | Notice::Warning(text) | Notice::Info(text)) => text,
            None => String::new(),
        }
    }

    // Options

    #[test]
    fn a_fourth_language_is_refused() {
        let mut model = opened(false);
        for value in ["en", "uk", "de"] {
            assert_eq!(model.act(pick(value)).len(), 1, "{value} is stored");
        }

        assert_eq!(model.act(pick("fr")), []);

        assert_eq!(saved_languages(&model, "stt.deepgram"), ["en", "uk", "de"]);
    }

    #[test]
    fn removing_the_last_language_returns_to_automatic() {
        let mut model = opened_with(with_languages(&["en", "uk"]), false);
        model.act(unpick("en"));
        assert!(languages(&model).picking);

        let effects = model.act(unpick("uk"));

        assert!(matches!(effects.as_slice(), [Effect::Store(_)]));
        assert!(!languages(&model).picking);
        assert_eq!(saved_languages(&model, "stt.deepgram"), [""; 0]);
    }

    #[test]
    fn choosing_without_picking_anything_stays_automatic() {
        let mut model = opened(false);

        assert_eq!(model.act(Action::StartPicking("languages")), []);
        assert!(languages(&model).picking);
        assert_eq!(model.current(), Some(&Settings::default()));

        model.act(Action::Close);
        model.open();
        assert!(!languages(&model).picking);
    }

    #[test]
    fn automatic_takes_back_every_language() {
        let mut model = opened_with(with_languages(&["en", "uk"]), false);
        model.act(Action::PickNone("languages"));
        assert_eq!(saved_languages(&model, "stt.deepgram"), [""; 0]);
        assert!(!languages(&model).picking);
    }

    #[test]
    fn options_are_kept_per_service() {
        let mut model = opened(false);
        model.act(pick("en"));
        model.act(Action::ChooseService("echo"));
        assert_eq!(languages(&model).chosen, []);
        model.act(pick("uk"));

        model.act(Action::ChooseService("deepgram"));

        assert_eq!(languages(&model).chosen, [choice("en", "English")]);
        assert_eq!(saved_languages(&model, "stt.echo"), ["uk"]);
    }

    #[test]
    fn a_single_choice_replaces_the_one_before() {
        let mut model = opened(false);
        assert_eq!(model.options()[0].chosen, [choice("big", "Big")]);
        model.act(Action::Pick {
            option: "model",
            value: "small",
        });
        assert_eq!(model.options()[0].chosen, [choice("small", "Small")]);
    }

    #[test]
    fn duplicate_and_unknown_saved_languages_are_not_shown_and_go_with_the_next_change() {
        let mut model = opened_with(with_languages(&["en", "xx", "en"]), false);
        assert_eq!(languages(&model).chosen, [choice("en", "English")]);

        model.act(pick("uk"));

        assert_eq!(saved_languages(&model, "stt.deepgram"), ["en", "uk"]);
    }

    #[test]
    fn a_saved_service_that_does_not_exist_leaves_the_choice_open() {
        let settings = Settings {
            stt: "gone".into(),
            ..Settings::default()
        };
        let mut model = unopened();
        model.loaded(Ok(settings));
        assert_eq!(model.open(), []);
        assert!(model.service().is_none());
        assert_eq!(model.options(), []);
        assert!(!model.key().can_edit);

        model.act(Action::ChooseService("echo"));

        assert_eq!(model.current().unwrap().stt, "echo");
    }

    #[test]
    fn changes_are_stored_at_once_and_repeating_one_stores_nothing() {
        let mut model = opened(false);
        let effects = model.act(pick("en"));
        assert_eq!(effects, [Effect::Store(with_languages(&["en"]))]);
        assert_eq!(model.current(), Some(&with_languages(&["en"])));
        assert_eq!(model.act(pick("en")), []);
        assert_eq!(model.act(Action::ChooseService("deepgram")), []);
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
            [Effect::ResumeShortcuts, Effect::SetShortcut(key)]
        );
        assert!(!model.shortcut().recording);
        let effects = model.answer(Answer::ShortcutSet(key, Ok(())));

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

            let effects = model.answer(Answer::ShortcutSet(combination("ctrl+KeyD"), Err(error)));

            assert_eq!(effects, []);
            assert_eq!(saved_shortcut(&model), combination("ctrl+shift+KeyM"));
            assert!(text(model.shortcut().notice).contains("not changed"));
        }
    }

    #[test]
    fn a_shortcut_that_works_although_the_old_one_was_not_released_is_stored() {
        let mut model = opened(false);
        model.act(Action::Record);
        model.act(press(D, Modifiers::CONTROL));
        let key = combination("ctrl+KeyD");
        let error = ShortcutError::NotReleased(vec![DICTATION.into()]);

        let effects = model.answer(Answer::ShortcutSet(key, Err(error)));

        assert!(matches!(effects.as_slice(), [Effect::Store(_)]));
        assert_eq!(saved_shortcut(&model), key);
        let notice = text(model.shortcut().notice);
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
            assert!(text(model.shortcut().notice).contains(reason));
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
        assert!(text(model.shortcut().notice).contains("Could not restore"));

        // A refusal of the new one must not hide that the old one is gone.
        let refused = Err(ShortcutError::Refused("taken".into()));
        model.answer(Answer::ShortcutSet(combination("ctrl+KeyD"), refused));
        let notice = text(model.shortcut().notice);
        assert!(notice.contains("Could not restore") && notice.contains("taken"));

        model.act(Action::Close);
        let effects = model.answer(Answer::ShortcutsResumed(lost()));
        assert!(matches!(effects.as_slice(), [Effect::Warn(_)]));
    }

    #[test]
    fn a_shortcut_that_does_not_work_is_shown_until_one_does() {
        let mut model = unopened();
        model.loaded(Ok(Settings::default()));
        model.shortcut_not_set(&ShortcutError::Refused("taken".into()));
        let shown = |model: &SettingsModel| text(model.shortcut().notice);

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

        model.answer(Answer::ShortcutSet(combination("ctrl+KeyD"), Ok(())));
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
        assert!(text(model.shortcut().notice).contains("Could not restore"));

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

        let account = String::from("stt.deepgram");
        let effects = model.loaded(Ok(Settings::default()));

        assert_eq!(effects, [Effect::FindKey { account }]);
        assert!(model.can_change());
    }

    #[test]
    fn unreadable_settings_are_never_overwritten_without_a_confirmation() {
        let mut model = unreadable();
        assert!(text(model.banner().map(|banner| banner.notice)).contains("left as they are"));

        for action in [
            Action::Record,
            pick("en"),
            Action::PickNone("languages"),
            Action::ChooseService("echo"),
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

        assert!(text(model.banner().map(|banner| banner.notice)).contains("different version"));
        assert!(matches!(
            model.act(pick("en")).as_slice(),
            [Effect::Store(_)]
        ));
    }

    #[test]
    fn a_change_that_was_not_stored_is_shown_until_one_is() {
        let mut model = opened(false);
        model.act(pick("en"));
        assert_eq!(model.answer(Answer::Stored(Err(StoreError::Settings))), []);
        assert!(text(model.banner().map(|banner| banner.notice)).contains("not saved"));

        model.act(pick("uk"));
        model.answer(Answer::Stored(Ok(())));
        assert_eq!(model.banner(), None);

        model.act(Action::Close);
        let effects = model.answer(Answer::Stored(Err(StoreError::Settings)));
        assert!(matches!(effects.as_slice(), [Effect::Warn(_)]));
    }
}
