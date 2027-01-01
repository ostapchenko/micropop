//! What the controller needs from the app and from macOS, by purpose.

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use global_hotkey::hotkey::HotKey;

use crate::audio::AudioService;
use crate::clipboard::CopyError;
use crate::dictation::Status;
use crate::history_model::{Deletion, Load, View};
use crate::microphones::{Device, Devices};
use crate::notice::Notice;
use crate::prompting::Cursor;
use crate::prompts::Prompt;
use crate::secrets::ApiKey;
use crate::services::{Failure, Switcher};
use crate::settings::{OptionValues, Settings, Theme};
use crate::settings_model::{Permission, Provider, SettingsModel, Test, TestedKey};
use crate::shortcuts::ShortcutError;
use crate::speech::microphone::MicAccess;
use crate::store::{
    DictationEntry, PromptingEntry, Record, SaveKind, Translated, TranslationEntry,
};
use crate::text::{Request, Sending, TextService};
use crate::typing::{Readiness, RunningApp, TypingError};
use crate::ui::dictation_popup::Stage;
use crate::ui::prompting_popup::Scene;
use crate::ui::translation_popup::Scene as TranslationScene;
use crate::voice::{Passage, Reading, Script, VoiceService};

use super::{Popup, Session, Sound, Timer};

/// Asks a provider for its models.
pub(crate) type LookUp =
    Box<dyn FnOnce(ApiKey) -> BoxFuture<'static, Result<Vec<String>, Failure>> + Send>;

/// A speech session in progress. Dropping it stops the microphone and discards the rest.
pub(crate) trait Speech {
    /// Stops the microphone and collects the last words.
    fn finish(&mut self);

    /// Applies the time limits.
    fn tick(&mut self);
}

/// Reads API keys.
pub(crate) trait Keys {
    /// Reads the API key saved under `account`. Answers with [`Controller::key_read`].
    fn read_key(&mut self, session: Session, account: String);
}

/// What turning speech into text needs, whatever feature wants it.
pub(crate) trait Listening: Keys {
    /// A speech session.
    type Speech: Speech;

    /// Whether the microphone may be used.
    fn microphone_access(&mut self) -> MicAccess;
    /// Asks the owner to allow the microphone. Answers with [`Controller::microphone_answered`].
    fn request_microphone(&mut self, session: Session);
    /// Starts recording. Answers with [`Controller::speech_started`], and reports to
    /// [`Controller::speech_event`], possibly before that answer.
    fn start_speech(
        &mut self,
        session: Session,
        service: Arc<dyn AudioService>,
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
    /// Has the same recording go on with these options, such as another language. The text so
    /// far stays.
    fn change_language(
        &mut self,
        speech: &Self::Speech,
        service: Arc<dyn AudioService>,
        key: ApiKey,
        options: OptionValues,
    );
    /// Looks up the connected microphones. Answers with [`Controller::microphones_loaded`].
    fn load_microphones(&mut self);
    /// Plays a sound.
    fn play(&mut self, sound: Sound);
}

/// What having text written needs, whatever feature wants it.
pub(crate) trait Asking: Keys {
    /// Asks a service for an answer. Reports to [`Controller::text_event`].
    fn send(
        &mut self,
        session: Session,
        service: Arc<dyn TextService>,
        key: ApiKey,
        request: Request,
    ) -> Sending;
}

/// The text that is selected in the app in front.
pub(crate) trait Selection {
    /// Reads it. Answers with [`Controller::selection_read`].
    fn read_selection(&mut self, session: Session);
}

/// What reading a text aloud needs, whatever feature has it.
pub(crate) trait Speaking: Keys {
    /// Starts reading aloud, until what is returned is dropped. Answers with
    /// [`Controller::read_aloud`].
    fn read_aloud(
        &mut self,
        session: Session,
        service: Arc<dyn VoiceService>,
        key: ApiKey,
        script: Script,
    ) -> Reading;
    /// Shows in the open pop-up which of its texts is being read aloud.
    fn show_reading(&mut self, passage: Option<Passage>);
}

/// The pop-ups, and who has the keyboard.
pub(crate) trait Popups {
    /// Opens the pop-up and gives it the keyboard.
    fn show(&mut self, popup: Popup);
    /// Opens the pop-up again for the same work, where it was.
    fn bring_back(&mut self, popup: Popup);
    /// Gives the open pop-up the keyboard again.
    fn focus(&mut self, popup: Popup);
    /// Closes the pop-up. The keyboard returns to the active app.
    fn hide(&mut self, popup: Popup);
    /// Hides all of Micropop, which makes the previous app active again.
    fn hide_app(&mut self);
    /// Gives the keyboard to the Micropop window that had it last, pop-ups aside.
    fn focus_window(&mut self);
    /// Whether Micropop is the active app, which would receive the typing itself.
    fn is_active(&mut self) -> bool;
    /// Shows a dictation in the pop-up.
    fn render(&mut self, stage: &Stage, text: &str, notice: Option<&Notice>);
    /// Shows a prompt in its pop-up.
    fn render_prompting(&mut self, scene: &Scene<'_>, notice: Option<&Notice>);
    /// Shows a translation in its pop-up.
    fn render_translation(&mut self, scene: &TranslationScene<'_>, notice: Option<&Notice>);
    /// Whether this pop-up has the keyboard.
    fn has_keyboard(&mut self, popup: Popup) -> bool;
    /// The text box of this pop-up, as the owner left it.
    fn cursor(&mut self, popup: Popup) -> Cursor;
    /// Offers these microphones in the pop-up and shows the chosen one.
    fn show_microphones(&mut self, devices: &Devices, chosen: Option<&Device>);
    /// Offers these languages in the dictation pop-up, or none.
    fn show_languages(&mut self, languages: Option<&Switcher>);
}

/// Handing text to another app.
pub(crate) trait Typing {
    /// Whether an Enter key is physically down.
    fn enter_is_down(&mut self) -> bool;
    /// Whether Command, Control, Option or Shift is physically down.
    fn modifier_is_down(&mut self) -> bool;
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
}

/// The global shortcuts, and the menu that offers the same.
pub(crate) trait GlobalShortcuts {
    /// Releases the global shortcuts.
    fn pause_shortcuts(&mut self) -> Result<(), ShortcutError>;
    /// Listens for the global shortcuts again.
    fn resume_shortcuts(&mut self) -> Result<(), ShortcutError>;
    /// Gives a global shortcut its combination.
    fn set_shortcut(&mut self, name: &str, key: HotKey) -> Result<(), ShortcutError>;
    /// Forgets a global shortcut.
    fn remove_shortcut(&mut self, name: &str) -> Result<(), ShortcutError>;
    /// Offers these prompts in the menu.
    fn show_prompts(&mut self, prompts: &[Prompt]);
}

/// The settings, their window, and what they are about.
pub(crate) trait Preferences {
    /// Loads the settings. Answers with [`Controller::settings_loaded`].
    fn load_settings(&mut self);
    /// Writes the settings. Answers with [`Answer::Stored`](crate::settings_model::Answer).
    fn store_settings(&mut self, settings: Settings);
    /// Has every window and pop-up look like this, also the open ones.
    fn use_theme(&mut self, theme: Theme);
    /// Opens the Settings window or brings it to the front, showing this.
    fn show_settings(&mut self, settings: &SettingsModel);
    /// Updates the Settings window.
    fn render_settings(&mut self, settings: &SettingsModel);
    /// Lets go of the Settings window once it is closed.
    fn close_settings(&mut self);
    /// Asks macOS whether it opens Micropop at login. Answers with
    /// [`Answer::LoginFound`](crate::settings_model::Answer).
    fn find_login(&mut self);
    /// Has macOS open Micropop at login, or no longer. Answers with
    /// [`Answer::LoginChanged`](crate::settings_model::Answer).
    fn change_login(&mut self, on: bool);
    /// Shows the login items in System Settings.
    fn open_login_items(&mut self);
    /// Opens the page of System Settings where this is allowed. Returns whether that worked.
    fn open_privacy_settings(&mut self, permission: Permission) -> bool;
    /// Looks for a key. Answers with [`Answer::KeyFound`](crate::settings_model::Answer).
    fn find_key(&mut self, account: String);
    /// Saves a key. Answers with [`Answer::KeySaved`](crate::settings_model::Answer).
    fn save_key(&mut self, account: String, key: ApiKey);
    /// Tries a key. Answers with [`Answer::AudioKeyTested`](crate::settings_model::Answer).
    fn test_key(
        &mut self,
        test: Test,
        service: Arc<dyn AudioService>,
        account: String,
        key: TestedKey,
    );
    /// Tries a text provider's key. Answers with
    /// [`Answer::TextKeyTested`](crate::settings_model::Answer).
    fn test_text_key(
        &mut self,
        test: Test,
        service: Arc<dyn TextService>,
        account: String,
        key: TestedKey,
    );
    /// Looks up a provider's models, with its key if it needs one. Answers with
    /// [`Answer::ModelsLoaded`](crate::settings_model::Answer).
    fn load_models(&mut self, provider: Provider, needs_key: bool, look_up: LookUp);
}

/// History and its window.
pub(crate) trait Archive {
    /// Writes a dictation to History. Failures go to [`Controller::history_failed`].
    fn save(&mut self, entry: &DictationEntry, text: String, status: Status);
    /// Removes a dictation from History. Failures go to [`Controller::history_failed`].
    fn discard(&mut self, entry: &DictationEntry);
    /// Notes, in order with the other changes to History, that the owner edited a dictation.
    fn note_edit(&mut self, entry: &DictationEntry);
    /// Writes a prompt's messages to History. Failures go to [`Controller::history_failed`].
    fn save_prompting(&mut self, entry: &PromptingEntry, record: Record, kind: SaveKind);
    /// Writes a translation to History. Failures go to [`Controller::history_failed`].
    fn save_translation(&mut self, entry: &TranslationEntry, translated: Translated);
    /// Reads a prompt's messages. Answers with [`Controller::prompting_loaded`].
    fn load_prompting(&mut self, id: i64);
    /// Deletes what is in History from before this moment, in milliseconds since the Unix epoch. Calls [`Controller::history_purged`] if there were any.
    fn purge_history(&mut self, before_ms: i64);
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
    /// Waits until everything has been written.
    fn flush(&mut self);
}

/// Everything that the controller uses of the app and of macOS.
///
/// Only [`flush`](Archive::flush) waits. What takes time answers later, through the controller
/// method named.
pub(crate) trait Platform:
    Listening
    + Asking
    + Speaking
    + Selection
    + Popups
    + Typing
    + GlobalShortcuts
    + Preferences
    + Archive
{
    /// Calls [`Controller::timer`] once, after `delay`.
    fn after(&mut self, delay: Duration, session: Session, timer: Timer);
}
