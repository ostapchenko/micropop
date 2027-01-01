//! Carries out with macOS what the controller decides.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use futures_util::future::BoxFuture;
use global_hotkey::hotkey::HotKey;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSSound,
    NSWorkspace,
};
use objc2_core_graphics::CGRequestPostEventAccess;
use objc2_foundation::{NSString, NSURL, ns_string};
use tokio::runtime::{Handle, Runtime};

use crate::audio::AudioService;
use crate::clipboard::{self, CopyError};
use crate::config;
use crate::controller::{
    Archive, Asking, GlobalShortcuts, Keys, Listening, Platform, Popup, Popups, Preferences,
    Selection, Session, Sound, Speaking, Speech, Timer, Typing,
};
use crate::dictation::Status;
use crate::history_model::{Deletion, Load, View};
use crate::keyboard;
use crate::level::Level;
use crate::login;
use crate::microphones::{Device, Devices};
use crate::notice::Notice;
use crate::prompting::Cursor;
use crate::prompts::{self, Prompt};
use crate::secrets::{ApiKey, KeychainSecrets, Secrets};
use crate::selection;
use crate::services::{Failure, Switcher};
use crate::settings::{OptionValues, Settings, Theme};
use crate::settings_model::{Answer, Permission, SettingsModel, Test, TestFailure, TestedKey};
use crate::shortcuts::{DICTATION, ShortcutError, Shortcuts, TRANSLATION};
use crate::speech::SpeechInput;
use crate::speech::microphone::{self, MicAccess};
use crate::store::{
    DictationEntry, PromptingEntry, Record, SaveKind, Store, StoreError, StoreWorker, Translated,
    TranslationEntry,
};
use crate::text::{Request, Sending, TextService};
use crate::typing::{self, Readiness, RunningApp, TypingError};
use crate::ui;
use crate::ui::about_window::AboutWindow;
use crate::ui::dictation_popup::{DictationPopup, Menu, Stage};
use crate::ui::history_window::HistoryWindow;
use crate::ui::menu_bar::MenuBar;
use crate::ui::prompting_popup::{PromptingPopup, Scene};
use crate::ui::settings_window::SettingsWindow;
use crate::ui::translation_popup::{Scene as TranslationScene, TranslationPopup};
use crate::voice::{Passage, Reading, VoiceService};

use super::{on_main, send, with_app};

/// Compared to the system volume, so that the sounds are soft.
const SOUND_VOLUME: f32 = 0.4;

const MICROPHONE_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Microphone";
const ACCESSIBILITY_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Accessibility";

/// Carries out the controller's wishes with macOS. It decides nothing itself.
pub(super) struct MacPlatform {
    mtm: MainThreadMarker,
    menu_bar: MenuBar,
    popup: DictationPopup,
    /// `None` until the first prompt.
    prompting: Option<PromptingPopup>,
    /// `None` until the first translation.
    translation: Option<TranslationPopup>,
    /// How loud the microphone is, which the pop-up shows.
    level: Level,
    shortcuts: Result<Shortcuts, ShortcutError>,
    /// `None` while closed.
    settings_window: Option<SettingsWindow>,
    /// `None` while closed.
    history_window: Option<HistoryWindow>,
    /// `None` while closed.
    about_window: Option<AboutWindow>,
    store: StoreWorker,
    runtime: Runtime,
    /// Uses the Keychain and opens the microphone, one after the other, as both can take seconds.
    background: DispatchRetained<DispatchQueue>,
    /// Looks up the microphones and asks about opening at login, so that opening a microphone
    /// does not wait for either.
    devices: DispatchRetained<DispatchQueue>,
}

impl MacPlatform {
    /// Everything set up, and nothing on screen but the menu bar symbol.
    pub(super) fn new(mtm: MainThreadMarker, data_folder: &Path, runtime: Runtime) -> Self {
        let level = Level::default();
        Self {
            mtm,
            menu_bar: MenuBar::new(mtm, send),
            popup: DictationPopup::new(
                mtm,
                level.clone(),
                |event| on_main(|app| app.controller.popup_event(event, Instant::now())),
                |action| on_main(move |app| app.notice_action(action)),
                |event| {
                    on_main(move |app| match event {
                        Menu::Microphone(event) => app.controller.microphone_menu(event),
                        Menu::Language(value) => app.controller.language_chosen(value),
                    });
                },
                send,
            ),
            prompting: None,
            translation: None,
            level,
            shortcuts: Shortcuts::new(mtm, |name| {
                if name == DICTATION {
                    on_main(|app| app.controller.shortcut_pressed(Instant::now()));
                } else if name == TRANSLATION {
                    on_main(|app| app.controller.translation_pressed(Instant::now()));
                } else if let Some(id) = prompts::of_shortcut(name) {
                    let id = id.to_owned();
                    on_main(move |app| app.controller.prompt_pressed(&id, Instant::now()));
                }
            }),
            settings_window: None,
            history_window: None,
            about_window: None,
            store: StoreWorker::start(data_folder.join(config::app::DATABASE)),
            runtime,
            background: DispatchQueue::new(&format!("{}.speech", config::app::ID), None),
            devices: DispatchQueue::new(&format!("{}.devices", config::app::ID), None),
        }
    }

    fn with_shortcuts(
        &mut self,
        f: impl FnOnce(&mut Shortcuts) -> Result<(), ShortcutError>,
    ) -> Result<(), ShortcutError> {
        match &mut self.shortcuts {
            Ok(shortcuts) => f(shortcuts),
            Err(error) => Err(error.clone()),
        }
    }

    /// Asks a service something with this key, which may have to be read first.
    fn with_key<T: Send + 'static>(
        &self,
        account: String,
        key: TestedKey,
        ask: impl FnOnce(ApiKey) -> BoxFuture<'static, Result<T, Failure>> + Send + 'static,
        done: impl FnOnce(Result<T, TestFailure>) + Send + 'static,
    ) {
        let runtime = self.runtime.handle().clone();
        self.background.exec_async(move || {
            let key = key_to_test(&KeychainSecrets, &account, key);
            ask_with_key(&runtime, key, ask, done);
        });
    }

    fn prompting(&mut self) -> &PromptingPopup {
        self.prompting.get_or_insert_with(|| {
            PromptingPopup::new(
                self.mtm,
                self.level.clone(),
                |event| {
                    on_main(|app| app.controller.prompting_event(event, Instant::now()));
                },
                |action| on_main(move |app| app.notice_action(action)),
                send,
            )
        })
    }

    fn translation(&mut self) -> &TranslationPopup {
        self.translation.get_or_insert_with(|| {
            TranslationPopup::new(
                self.mtm,
                self.level.clone(),
                |event| {
                    on_main(|app| app.controller.translation_event(event, Instant::now()));
                },
                |action| on_main(move |app| app.notice_action(action)),
                send,
            )
        })
    }

    /// Undoes hiding the app, by `hide` or by the owner, as a hidden app may show no windows.
    fn unhide(&self) {
        let app = NSApplication::sharedApplication(self.mtm);
        if app.isHidden() {
            app.unhideWithoutActivation();
        }
    }
}

impl Keys for MacPlatform {
    fn read_key(&mut self, session: Session, account: String) {
        self.background.exec_async(move || {
            let key = KeychainSecrets.get(&account);
            on_main(move |app| app.controller.key_read(session, key, Instant::now()));
        });
    }
}

impl Listening for MacPlatform {
    type Speech = SpeechInput;

    fn microphone_access(&mut self) -> MicAccess {
        microphone::access()
    }

    fn request_microphone(&mut self, session: Session) {
        microphone::request_access(move |granted| {
            on_main(move |app| {
                app.controller
                    .microphone_answered(session, granted, Instant::now());
            });
        });
    }

    fn start_speech(
        &mut self,
        session: Session,
        service: Arc<dyn AudioService>,
        key: ApiKey,
        options: OptionValues,
        device: Option<Device>,
    ) {
        let runtime = self.runtime.handle().clone();
        let level = self.level.clone();
        self.background.exec_async(move || {
            let started = SpeechInput::start(
                &*service,
                &runtime,
                key,
                &options,
                device,
                level,
                move |event| {
                    on_main(move |app| {
                        app.controller.speech_event(session, event, Instant::now());
                    });
                },
            );
            on_main(move |app| {
                app.controller
                    .speech_started(session, started, Instant::now());
            });
        });
    }

    fn switch_microphone(
        &mut self,
        session: Session,
        speech: &SpeechInput,
        device: Option<Device>,
    ) {
        let switch = speech.microphone_switch();
        self.background.exec_async(move || {
            let switched = switch.switch_to(device.clone());
            on_main(move |app| {
                app.controller
                    .microphone_switched(session, device, switched);
            });
        });
    }

    fn change_language(
        &mut self,
        speech: &SpeechInput,
        service: Arc<dyn AudioService>,
        key: ApiKey,
        options: OptionValues,
    ) {
        speech.restart(&*service, self.runtime.handle(), key, &options);
    }

    fn load_microphones(&mut self) {
        self.devices.exec_async(|| {
            let devices = microphone::devices();
            on_main(move |app| app.controller.microphones_loaded(devices));
        });
    }

    fn play(&mut self, sound: Sound) {
        let sound = match sound {
            Sound::Listening => ns_string!("Tink"),
            Sound::Stopped => ns_string!("Pop"),
        };
        // macOS has both, and without one the pop-up still shows what is going on.
        if let Some(sound) = NSSound::soundNamed(sound) {
            sound.setVolume(SOUND_VOLUME);
            // One that is still playing would not start again.
            sound.stop();
            sound.play();
        }
    }
}

impl Asking for MacPlatform {
    fn send(
        &mut self,
        session: Session,
        service: Arc<dyn TextService>,
        key: ApiKey,
        request: Request,
    ) -> Sending {
        let on_event = move |event| {
            on_main(move |app| app.controller.text_event(session, event, Instant::now()));
        };
        service.send(self.runtime.handle(), key, request, Box::new(on_event))
    }
}

impl Speaking for MacPlatform {
    fn read_aloud(
        &mut self,
        session: Session,
        service: Arc<dyn VoiceService>,
        key: ApiKey,
        text: String,
        language: &str,
    ) -> Reading {
        let on_end = move |ended: Result<(), Failure>| {
            on_main(move |app| app.controller.read_aloud(session, ended));
        };
        let runtime = self.runtime.handle();
        service.read(self.mtm, runtime, key, text, language, Box::new(on_end))
    }

    fn show_reading(&mut self, passage: Option<Passage>) {
        self.popup.set_reading(passage == Some(Passage::Dictation));
        if let Some(prompting) = &self.prompting {
            prompting.set_reading(match passage {
                Some(Passage::Message(place)) => Some(place),
                Some(Passage::Dictation | Passage::Translation(_)) | None => None,
            });
        }
        if let Some(translation) = &self.translation {
            translation.set_reading(match passage {
                Some(Passage::Translation(side)) => Some(side),
                Some(Passage::Dictation | Passage::Message(_)) | None => None,
            });
        }
    }
}

impl Selection for MacPlatform {
    fn read_selection(&mut self, session: Session) {
        let app = typing::front_app(self.mtm);
        self.devices.exec_async(move || {
            let text = app.and_then(selection::read);
            on_main(move |app| {
                app.controller.selection_read(session, text, Instant::now());
            });
        });
    }
}

impl Popups for MacPlatform {
    fn show(&mut self, popup: Popup) {
        self.unhide();
        match popup {
            Popup::Dictation => self.popup.show(),
            Popup::Prompting => self.prompting().show(),
            Popup::Translation => self.translation().show(),
        }
    }

    fn bring_back(&mut self, popup: Popup) {
        self.unhide();
        match popup {
            Popup::Dictation => self.popup.bring_back(),
            Popup::Prompting => self.prompting().bring_back(),
            Popup::Translation => self.translation().bring_back(),
        }
    }

    fn focus(&mut self, popup: Popup) {
        self.unhide();
        match popup {
            Popup::Dictation => self.popup.focus(),
            Popup::Prompting => self.prompting().focus(),
            Popup::Translation => self.translation().focus(),
        }
    }

    fn hide(&mut self, popup: Popup) {
        match popup {
            Popup::Dictation => self.popup.hide(),
            Popup::Prompting => self.prompting().hide(),
            Popup::Translation => self.translation().hide(),
        }
    }

    fn hide_app(&mut self) {
        NSApplication::sharedApplication(self.mtm).hide(None);
    }

    fn focus_window(&mut self) {
        ui::focus_front_window(self.mtm);
    }

    fn is_active(&mut self) -> bool {
        NSApplication::sharedApplication(self.mtm).isActive()
    }

    fn render(&mut self, stage: &Stage, text: &str, notice: Option<&Notice>) {
        self.popup.render(stage, text, notice);
    }

    fn render_prompting(&mut self, scene: &Scene<'_>, notice: Option<&Notice>) {
        self.prompting().render(scene, notice);
    }

    fn render_translation(&mut self, scene: &TranslationScene<'_>, notice: Option<&Notice>) {
        self.translation().render(scene, notice);
    }

    fn has_keyboard(&mut self, popup: Popup) -> bool {
        match popup {
            Popup::Dictation => self.popup.has_keyboard(),
            Popup::Prompting => self.prompting().has_keyboard(),
            Popup::Translation => self.translation().has_keyboard(),
        }
    }

    fn cursor(&mut self, popup: Popup) -> Cursor {
        match popup {
            // A dictation has no microphone button.
            Popup::Dictation => Cursor::default(),
            Popup::Prompting => self.prompting().cursor(),
            Popup::Translation => self.translation().cursor(),
        }
    }

    fn show_microphones(&mut self, devices: &Devices, chosen: Option<&Device>) {
        self.popup.set_microphones(devices, chosen);
    }

    fn show_languages(&mut self, languages: Option<&Switcher>) {
        self.popup.set_languages(languages);
    }
}

impl Typing for MacPlatform {
    fn enter_is_down(&mut self) -> bool {
        keyboard::enter_is_down()
    }

    fn modifier_is_down(&mut self) -> bool {
        keyboard::modifier_is_down()
    }

    fn copy(&mut self, text: &str) -> Result<(), CopyError> {
        clipboard::copy(self.mtm, text)
    }

    fn typing_readiness(&mut self) -> Readiness {
        typing::readiness(self.mtm)
    }

    fn request_typing_access(&mut self) {
        // The answer only says whether access was there already, which is known.
        CGRequestPostEventAccess();
    }

    fn front_app(&mut self) -> Option<RunningApp> {
        typing::front_app(self.mtm)
    }

    fn type_character(&mut self, character: char) -> Result<(), TypingError> {
        typing::type_character(self.mtm, character)
    }
}

impl GlobalShortcuts for MacPlatform {
    fn pause_shortcuts(&mut self) -> Result<(), ShortcutError> {
        self.with_shortcuts(Shortcuts::pause)
    }

    fn resume_shortcuts(&mut self) -> Result<(), ShortcutError> {
        self.with_shortcuts(Shortcuts::resume)
    }

    fn set_shortcut(&mut self, name: &str, key: HotKey) -> Result<(), ShortcutError> {
        let set = self.with_shortcuts(|shortcuts| shortcuts.set(name, key));
        // `NotReleased` is about the previous combination; the new one works.
        if matches!(set, Ok(()) | Err(ShortcutError::NotReleased(_))) {
            self.menu_bar.show_shortcut(name, &key);
        }
        set
    }

    fn remove_shortcut(&mut self, name: &str) -> Result<(), ShortcutError> {
        self.with_shortcuts(|shortcuts| shortcuts.remove(name))
    }

    fn show_prompts(&mut self, prompts: &[Prompt]) {
        self.menu_bar.show_prompts(prompts);
    }
}

impl Preferences for MacPlatform {
    fn load_settings(&mut self) {
        self.store.run(Store::load_settings, |loaded| {
            on_main(|app| app.controller.settings_loaded(loaded, Instant::now()));
        });
    }

    fn store_settings(&mut self, settings: Settings) {
        self.store.run(
            move |store| store.save_settings(&settings),
            |stored| answer_settings(Answer::Stored(stored)),
        );
    }

    fn use_theme(&mut self, theme: Theme) {
        // SAFETY: both are constants of AppKit.
        let (light, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
        let name = match theme {
            Theme::System => None,
            Theme::Light => Some(light),
            Theme::Dark => Some(dark),
        };
        let appearance = name.and_then(NSAppearance::appearanceNamed);
        // Windows without an appearance of their own take this one. The menu bar keeps its own.
        NSApplication::sharedApplication(self.mtm).setAppearance(appearance.as_deref());
    }

    fn show_settings(&mut self, settings: &SettingsModel) {
        self.unhide();
        let window = self.settings_window.get_or_insert_with(|| {
            SettingsWindow::new(self.mtm, |action| {
                on_main(|app| app.controller.settings_action(action));
            })
        });
        window.render(settings);
        window.show();
    }

    fn render_settings(&mut self, settings: &SettingsModel) {
        if let Some(window) = &self.settings_window {
            window.render(settings);
        }
    }

    fn close_settings(&mut self) {
        // A key left in the field goes with the window.
        self.settings_window = None;
    }

    fn find_login(&mut self) {
        self.devices
            .exec_async(|| answer_settings(Answer::LoginFound(login::read())));
    }

    fn change_login(&mut self, on: bool) {
        self.devices
            .exec_async(move || answer_settings(Answer::LoginChanged(login::change(on))));
    }

    fn open_login_items(&mut self) {
        login::open_system_settings(self.mtm);
    }

    fn open_privacy_settings(&mut self, permission: Permission) -> bool {
        let link = match permission {
            Permission::Microphone => MICROPHONE_SETTINGS,
            Permission::Accessibility => ACCESSIBILITY_SETTINGS,
        };
        NSURL::URLWithString(&NSString::from_str(link))
            .is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url))
    }

    fn find_key(&mut self, account: String) {
        self.background.exec_async(move || {
            let found = KeychainSecrets.get(&account).map(|key| key.is_some());
            answer_settings(Answer::KeyFound { account, found });
        });
    }

    fn save_key(&mut self, account: String, key: ApiKey) {
        self.background.exec_async(move || {
            let result = KeychainSecrets.set(&account, &key);
            answer_settings(Answer::KeySaved { account, result });
        });
    }

    fn test_key(
        &mut self,
        test: Test,
        service: Arc<dyn AudioService>,
        account: String,
        key: TestedKey,
    ) {
        let done = move |result| answer_settings(Answer::AudioKeyTested { test, result });
        self.with_key(account, key, move |key| service.check_key(key), done);
    }

    fn test_text_key(
        &mut self,
        test: Test,
        service: Arc<dyn TextService>,
        account: String,
        key: TestedKey,
    ) {
        let done = move |result| answer_settings(Answer::TextKeyTested { test, result });
        self.with_key(account, key, move |key| service.check_key(key), done);
    }

    fn load_models(&mut self, service: Arc<dyn TextService>, account: String) {
        let id = service.id();
        let done = move |result| {
            answer_settings(Answer::ModelsLoaded {
                service: id,
                result,
            });
        };
        if service.needs_key() {
            let ask = move |key| service.models(key);
            self.with_key(account, TestedKey::Saved, ask, done);
        } else {
            let models = service.models(ApiKey::new(""));
            self.runtime
                .spawn(async move { done(models.await.map_err(TestFailure::Service)) });
        }
    }
}

impl Archive for MacPlatform {
    fn save(&mut self, entry: &DictationEntry, text: String, status: Status) {
        let entry = entry.clone();
        self.store
            .run(move |store| entry.save(store, &text, status), written);
    }

    fn discard(&mut self, entry: &DictationEntry) {
        let entry = entry.clone();
        self.store.run(move |store| entry.discard(store), written);
    }

    fn note_edit(&mut self, entry: &DictationEntry) {
        let entry = entry.clone();
        self.store.run(move |store| entry.edited(store), written);
    }

    fn save_prompting(&mut self, entry: &PromptingEntry, record: Record, kind: SaveKind) {
        let entry = entry.clone();
        self.store
            .run(move |store| entry.save(store, &record, kind), written);
    }

    fn save_translation(&mut self, entry: &TranslationEntry, translated: Translated) {
        let entry = entry.clone();
        self.store
            .run(move |store| entry.save(store, &translated), written);
    }

    fn load_prompting(&mut self, id: i64) {
        self.store.run(
            move |store| store.prompting(id),
            move |loaded| {
                on_main(move |app| {
                    app.controller.prompting_loaded(id, loaded, Instant::now());
                });
            },
        );
    }

    fn purge_history(&mut self, before_ms: i64) {
        self.store.run(
            move |store| store.delete_before(before_ms),
            |purged| match purged {
                Ok(true) => on_main(|app| app.controller.history_purged()),
                Ok(false) => {}
                Err(error) => written(Err(error)),
            },
        );
    }

    fn delete(&mut self, deletion: Deletion) {
        self.store.run(
            move |store| deletion.carry_out(store),
            |deleted| {
                if let Err(error) = deleted {
                    // Said here too, because the app may be quitting.
                    eprintln!("Micropop could not delete from History: {error}");
                    on_main(move |app| app.controller.deletion_failed(&error));
                }
            },
        );
    }

    fn load_history(&mut self, load: Load) {
        self.store.run(
            move |store| load.read(store),
            move |page| on_main(move |app| app.controller.history_loaded(load, page)),
        );
    }

    fn show_history(&mut self, view: &View) {
        self.unhide();
        let window = self.history_window.get_or_insert_with(|| {
            HistoryWindow::new(self.mtm, |action| {
                on_main(|app| app.controller.history_action(action));
            })
        });
        window.render(view);
        window.show();
    }

    fn render_history(&mut self, view: &View) {
        if let Some(window) = &self.history_window {
            window.render(view);
        }
    }

    fn close_history(&mut self) {
        // The texts on screen go with the window.
        self.history_window = None;
    }

    fn flush(&mut self) {
        self.store.flush();
    }
}

impl Platform for MacPlatform {
    fn show_about(&mut self) {
        self.unhide();
        self.about_window
            .get_or_insert_with(|| {
                AboutWindow::new(self.mtm, || on_main(|app| app.controller.about_closed()))
            })
            .show();
    }

    fn close_about(&mut self) {
        self.about_window = None;
    }

    fn after(&mut self, delay: Duration, session: Session, timer: Timer) {
        // Fails only for delays of centuries.
        let when = DispatchTime::try_from(delay).unwrap_or(DispatchTime::FOREVER);
        // The main queue also runs while a menu is open.
        let queued = DispatchQueue::main().after(when, move || {
            with_app(|app| app.controller.timer(session, timer, Instant::now()));
        });
        if queued.is_err() {
            eprintln!("Micropop could not start a timer");
        }
    }
}

impl Speech for SpeechInput {
    fn finish(&mut self) {
        SpeechInput::finish(self);
    }

    fn tick(&mut self) {
        SpeechInput::tick(self);
    }
}

/// Passes on to the settings how something they asked for turned out.
fn answer_settings(answer: Answer) {
    on_main(|app| app.controller.settings_answer(answer));
}

fn key_to_test(
    secrets: &dyn Secrets,
    account: &str,
    key: TestedKey,
) -> Result<ApiKey, TestFailure> {
    match key {
        TestedKey::Typed(key) => Ok(key),
        TestedKey::Saved => secrets
            .get(account)
            .map_err(TestFailure::Keychain)?
            .ok_or(TestFailure::NoKey),
    }
}

/// Asks a service something that needs a key. The question runs on `runtime`, which its
/// connection needs.
fn ask_with_key<T: Send + 'static>(
    runtime: &Handle,
    key: Result<ApiKey, TestFailure>,
    ask: impl FnOnce(ApiKey) -> BoxFuture<'static, Result<T, Failure>> + Send + 'static,
    done: impl FnOnce(Result<T, TestFailure>) + Send + 'static,
) {
    runtime.spawn(async move {
        done(match key {
            Ok(key) => ask(key).await.map_err(TestFailure::Service),
            Err(failure) => Err(failure),
        });
    });
}

/// Passes on a failure to write to History.
fn written(result: Result<(), StoreError>) {
    if let Err(error) = result {
        // Said here too, because the app may be quitting.
        eprintln!("Micropop could not update History: {error}");
        on_main(move |app| app.controller.history_failed(&error));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::audio::deepgram::Deepgram;
    use crate::secrets::MemorySecrets;
    use crate::services::FailureKind;

    #[test]
    fn a_key_is_checked_from_a_thread_outside_the_runtime() {
        let runtime = Runtime::new().unwrap();
        // Nothing listens on this port.
        let service = Deepgram::new("ws://127.0.0.1:1".into(), Duration::from_secs(1));
        let (send, receive) = mpsc::channel();

        ask_with_key(
            runtime.handle(),
            Ok(ApiKey::new("key")),
            move |key| service.check_key(key),
            move |r| {
                send.send(r).unwrap();
            },
        );

        let checked = receive.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(
            checked,
            Err(TestFailure::Service(Failure {
                kind: FailureKind::Connection,
                ..
            }))
        ));
    }

    #[test]
    fn an_untouched_field_tests_the_saved_key() {
        let secrets = MemorySecrets::default();
        let key = |tested| key_to_test(&secrets, "audio.deepgram", tested);
        assert_eq!(key(TestedKey::Saved), Err(TestFailure::NoKey));
        secrets
            .set("audio.deepgram", &ApiKey::new("saved"))
            .unwrap();
        assert_eq!(key(TestedKey::Saved), Ok(ApiKey::new("saved")));
        let typed = TestedKey::Typed(ApiKey::new("typed"));
        assert_eq!(key(typed), Ok(ApiKey::new("typed")));
    }
}
