//! The macOS side of the app: starts it, and carries out what the controller decides.

use std::cell::RefCell;
use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::mem;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use global_hotkey::hotkey::HotKey;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSWorkspace,
    NSWorkspaceSessionDidResignActiveNotification, NSWorkspaceWillSleepNotification,
};
use objc2_core_graphics::CGRequestPostEventAccess;
use objc2_foundation::{
    NSDistributedNotificationCenter, NSNotification, NSNotificationSuspensionBehavior, NSObject,
    NSObjectProtocol, NSString, NSURL, ns_string,
};
use tokio::runtime::{Handle, Runtime};

use crate::clipboard::{self, CopyError};
use crate::controller::{Controller, Platform, Session, Speech, Timer};
use crate::dictation::Status;
use crate::history_model::{Deletion, Load, View};
use crate::keyboard;
use crate::level::Level;
use crate::microphones::{Device, Devices};
use crate::notice::{Notice, NoticeAction};
use crate::secrets::{ApiKey, KeychainSecrets, Secrets};
use crate::services::Failure;
use crate::settings::{OptionValues, Settings};
use crate::settings_model::{Answer, SettingsModel, Test, TestFailure, TestedKey};
use crate::shortcuts::{DICTATION, ShortcutError, Shortcuts};
use crate::speech::SpeechInput;
use crate::speech::microphone::{self, MicAccess};
use crate::store::{DictationEntry, StoreError, StoreWorker};
use crate::stt::{self, SttService};
use crate::typing::{self, Readiness, RunningApp, TypingError};
use crate::ui;
use crate::ui::about_window::AboutWindow;
use crate::ui::dictation_popup::{DictationPopup, Stage};
use crate::ui::history_window::HistoryWindow;
use crate::ui::menu_bar::MenuBar;
use crate::ui::settings_window::SettingsWindow;

pub use crate::ui::menu_bar::Command;

/// Where Micropop keeps its files, inside the home folder.
const DATA_FOLDER: &str = "Library/Application Support/Micropop";
const MICROPHONE_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Microphone";
const ACCESSIBILITY_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Accessibility";

thread_local! {
    /// Set on the main thread by [`run`] until the app quits; empty on every other thread.
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// The running app, which lives on the main thread.
pub struct App {
    controller: Controller<MacPlatform>,
}

impl App {
    fn new(mtm: MainThreadMarker, data_folder: &Path, runtime: Runtime) -> Self {
        let level = Level::default();
        let platform = MacPlatform {
            mtm,
            menu_bar: MenuBar::new(mtm, send),
            popup: DictationPopup::new(
                mtm,
                level.clone(),
                |event| on_main(|app| app.controller.popup_event(event, Instant::now())),
                |action| on_main(move |app| app.notice_action(action)),
                |event| on_main(move |app| app.controller.microphone_menu(event)),
                send,
            ),
            level,
            shortcuts: Shortcuts::new(mtm, |name| {
                if name == DICTATION {
                    on_main(|app| app.controller.shortcut_pressed(Instant::now()));
                }
            }),
            settings_window: None,
            history_window: None,
            about_window: None,
            store: StoreWorker::start(data_folder.join("history.sqlite")),
            runtime,
            background: DispatchQueue::new("com.ostapchen.micropop.speech", None),
            devices: DispatchQueue::new("com.ostapchen.micropop.devices", None),
        };
        Self {
            controller: Controller::new(platform, stt::all()),
        }
    }

    /// Opens a dictation, or returns to the open one.
    pub fn start_dictation(&mut self) {
        self.controller.start_dictation(Instant::now());
    }

    /// Opens the Settings window, or brings it to the front.
    pub fn open_settings(&mut self) {
        self.controller.open_settings(Instant::now());
    }

    /// Opens the History window, or brings it to the front.
    pub fn open_history(&mut self) {
        self.controller.open_history(Instant::now());
    }

    /// Carries out a command from the menu or the system.
    pub fn command(&mut self, command: Command) {
        match command {
            Command::Dictate => self.start_dictation(),
            Command::Settings => self.open_settings(),
            Command::History => self.open_history(),
            Command::About => self.controller.open_about(Instant::now()),
            Command::Quit => quit(),
        }
    }

    fn notice_action(&mut self, action: NoticeAction) {
        match action {
            NoticeAction::OpenSettings => self.open_settings(),
            NoticeAction::OpenMicrophoneSettings => self.open_link(MICROPHONE_SETTINGS),
            NoticeAction::OpenAccessibilitySettings => self.open_link(ACCESSIBILITY_SETTINGS),
        }
    }

    fn open_link(&mut self, link: &str) {
        let opened = NSURL::URLWithString(&NSString::from_str(link))
            .is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url));
        if !opened {
            self.controller
                .warn("System Settings could not be opened.".into());
        }
    }
}

/// Runs `f` on the main thread with the app, from any thread. Does nothing once the app quits.
pub fn on_main(f: impl FnOnce(&mut App) + Send + 'static) {
    DispatchQueue::main().exec_async(move || with_app(f));
}

/// Runs `f` with the app, from a block on the main queue.
fn with_app(f: impl FnOnce(&mut App)) {
    // The main queue never starts a block inside another, even under a nested
    // run loop, so the app is not already borrowed here.
    APP.with_borrow_mut(|app| {
        if let Some(app) = app {
            f(app);
        }
    });
}

/// Sends a command to the app once the current event has been handled.
fn send(command: Command) {
    on_main(move |app| app.command(command));
}

/// Has macOS end the app, which leads to [`save_and_end`] like every other way of quitting.
fn quit() {
    // In a block of its own, because the app must not be borrowed when that happens.
    DispatchQueue::main().exec_async(|| {
        if let Some(mtm) = MainThreadMarker::new() {
            NSApplication::sharedApplication(mtm).terminate(None);
        }
    });
}

/// Saves everything as the app ends.
fn save_and_end() {
    // Panicking would abort, so an app that is still in use is only reported.
    let app = APP.with(|app| app.try_borrow_mut().map(|mut app| app.take()));
    match app {
        Ok(Some(mut app)) => {
            app.controller.quit(Instant::now());
            // The process is about to exit, which frees everything at once. Dropping it
            // instead could wait for the network or upset AppKit while it shuts down.
            mem::forget(app);
        }
        Ok(None) => {}
        Err(_) => eprintln!("Micropop could not save the open dictation"),
    }
}

/// Carries out the controller's wishes with macOS. It decides nothing about dictation.
struct MacPlatform {
    mtm: MainThreadMarker,
    menu_bar: MenuBar,
    popup: DictationPopup,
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
    /// Looks up the microphones, so that opening one does not wait for it.
    devices: DispatchRetained<DispatchQueue>,
}

impl MacPlatform {
    fn with_shortcuts(
        &mut self,
        f: impl FnOnce(&mut Shortcuts) -> Result<(), ShortcutError>,
    ) -> Result<(), ShortcutError> {
        match &mut self.shortcuts {
            Ok(shortcuts) => f(shortcuts),
            Err(error) => Err(error.clone()),
        }
    }

    /// Undoes hiding the app, by `hide` or by the owner, as a hidden app may show no windows.
    fn unhide(&self) {
        let app = NSApplication::sharedApplication(self.mtm);
        if app.isHidden() {
            app.unhideWithoutActivation();
        }
    }
}

impl Platform for MacPlatform {
    type Speech = SpeechInput;

    fn show(&mut self) {
        self.unhide();
        self.popup.show();
    }

    fn bring_back(&mut self) {
        self.unhide();
        self.popup.bring_back();
    }

    fn focus(&mut self) {
        self.unhide();
        self.popup.focus();
    }

    fn hide(&mut self) {
        self.popup.hide();
    }

    fn hide_app(&mut self) {
        NSApplication::sharedApplication(self.mtm).hide(None);
    }

    fn focus_window(&mut self) {
        ui::focus_front_window(self.mtm);
    }

    fn render(&mut self, stage: &Stage, text: &str, notice: Option<&Notice>) {
        self.popup.render(stage, text, notice);
    }

    fn is_active(&mut self) -> bool {
        NSApplication::sharedApplication(self.mtm).isActive()
    }

    fn enter_is_down(&mut self) -> bool {
        keyboard::enter_is_down()
    }

    fn modifier_is_down(&mut self) -> bool {
        keyboard::modifier_is_down()
    }

    fn read_key(&mut self, session: Session, account: String) {
        self.background.exec_async(move || {
            let key = KeychainSecrets.get(&account);
            on_main(move |app| app.controller.key_read(session, key, Instant::now()));
        });
    }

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
        service: Arc<dyn SttService>,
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

    fn load_microphones(&mut self) {
        self.devices.exec_async(|| {
            let devices = microphone::devices();
            on_main(move |app| app.controller.microphones_loaded(devices));
        });
    }

    fn show_microphones(&mut self, devices: &Devices, chosen: Option<&Device>) {
        self.popup.set_microphones(devices, chosen);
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

    fn load_settings(&mut self) {
        self.store.run(
            |store| store.load_settings(),
            |loaded| on_main(|app| app.controller.settings_loaded(loaded, Instant::now())),
        );
    }

    fn set_shortcut(&mut self, name: &str, key: HotKey) -> Result<(), ShortcutError> {
        let set = self.with_shortcuts(|shortcuts| shortcuts.set(name, key));
        // `NotReleased` is about the previous combination; the new one works.
        if name == DICTATION && matches!(set, Ok(()) | Err(ShortcutError::NotReleased(_))) {
            self.menu_bar.show_shortcut(&key);
        }
        set
    }

    fn pause_shortcuts(&mut self) -> Result<(), ShortcutError> {
        self.with_shortcuts(Shortcuts::pause)
    }

    fn resume_shortcuts(&mut self) -> Result<(), ShortcutError> {
        self.with_shortcuts(Shortcuts::resume)
    }

    fn store_settings(&mut self, settings: Settings) {
        self.store.run(
            move |store| store.save_settings(&settings),
            |stored| answer_settings(Answer::Stored(stored)),
        );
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

    fn find_key(&mut self, account: String) {
        self.background.exec_async(move || {
            let found = KeychainSecrets.get(&account).map(|key| key.is_some());
            answer_settings(Answer::KeyFound { account, found });
        });
    }

    fn save_key(&mut self, account: String, key: ApiKey) {
        self.background.exec_async(move || {
            let saved = KeychainSecrets.set(&account, &key);
            answer_settings(Answer::KeySaved(saved));
        });
    }

    fn test_key(
        &mut self,
        test: Test,
        service: Arc<dyn SttService>,
        account: String,
        key: TestedKey,
    ) {
        let runtime = self.runtime.handle().clone();
        self.background.exec_async(move || {
            let done = move |result| answer_settings(Answer::KeyTested { test, result });
            match key_to_test(&KeychainSecrets, &account, key) {
                Ok(key) => check_key(&runtime, service, key, move |checked| {
                    done(checked.map_err(TestFailure::Service));
                }),
                Err(failure) => done(Err(failure)),
            }
        });
    }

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

    fn delete(&mut self, deletion: Deletion) {
        self.store.run(
            move |store| match deletion {
                Deletion::Entry(id) => store.delete_dictation(id),
                Deletion::All => store.clear_dictations(),
            },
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
            move |store| store.dictations(load.page),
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

    fn close_history(&mut self) {
        // The texts on screen go with the window.
        self.history_window = None;
    }

    fn flush(&mut self) {
        self.store.flush();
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

/// Asks the service about a key. The question runs on `runtime`, which its connection needs.
fn check_key(
    runtime: &Handle,
    service: Arc<dyn SttService>,
    key: ApiKey,
    done: impl FnOnce(Result<(), Failure>) + Send + 'static,
) {
    runtime.spawn(async move { done(service.check_key(key).await) });
}

/// Passes on a failure to write to History.
fn written(result: Result<(), StoreError>) {
    if let Err(error) = result {
        // Said here too, because the app may be quitting.
        eprintln!("Micropop could not update History: {error}");
        on_main(move |app| app.controller.history_failed(&error));
    }
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and Delegate does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Delegate;

    impl Delegate {
        // The Mac was locked, goes to sleep or shows another user.
        #[unsafe(method(ownerLeft:))]
        fn owner_left(&self, _notification: &NSNotification) {
            on_main(|app| app.controller.away(Instant::now()));
        }
    }

    // SAFETY: NSObjectProtocol has no requirements beyond what NSObject provides.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the method signatures match those of NSApplicationDelegate.
    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            on_main(|app| app.controller.launch());
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(&self, _app: &NSApplication, _has_windows: bool) -> bool {
            send(Command::Dictate);
            false
        }

        // Called for the menu, an Apple event and logging out alike.
        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _notification: &NSNotification) {
            save_and_end();
        }
    }
);

impl Delegate {
    /// Asks macOS to say when the owner leaves the Mac, for as long as the delegate lives.
    fn watch_for_leaving(&self) {
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        // SAFETY: both constants are immutable strings that AppKit provides.
        let names = unsafe {
            [
                NSWorkspaceWillSleepNotification,
                NSWorkspaceSessionDidResignActiveNotification,
            ]
        };
        for name in names {
            // SAFETY: `ownerLeft:` takes the notification. The center holds the delegate weakly.
            unsafe {
                workspace.addObserver_selector_name_object(
                    self,
                    sel!(ownerLeft:),
                    Some(name),
                    None,
                );
            }
        }
        // SAFETY: as above.
        unsafe {
            NSDistributedNotificationCenter::defaultCenter()
                .addObserver_selector_name_object_suspensionBehavior(
                    self,
                    sel!(ownerLeft:),
                    Some(ns_string!("com.apple.screenIsLocked")),
                    None,
                    // Otherwise it would wait until Micropop is the active app.
                    NSNotificationSuspensionBehavior::DeliverImmediately,
                );
        }
    }

    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }
}

/// Makes this the only Micropop using the folder for as long as the returned file is open.
///
/// macOS sees to that itself when the app is opened normally, but not when its executable is
/// started directly. The system releases the lock however the process ends.
fn claim(data_folder: &Path) -> Result<File, TryLockError> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(data_folder)
        .map_err(TryLockError::Error)?;
    let file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(data_folder.join("running.lock"))
        .map_err(TryLockError::Error)?;
    file.try_lock()?;
    Ok(file)
}

/// Starts Micropop and runs until it quits.
pub fn run() -> ! {
    let Some(mtm) = MainThreadMarker::new() else {
        give_up("Micropop must be started on the main thread");
    };
    let Some(home) = std::env::home_dir() else {
        give_up("Micropop could not find the home folder");
    };
    let data_folder = home.join(DATA_FOLDER);
    // Held until the process ends.
    let _claim = match claim(&data_folder) {
        Ok(file) => Some(file),
        Err(TryLockError::WouldBlock) => give_up("Micropop is already running"),
        // Most likely History fails too, which the pop-up explains. Dictation still works.
        Err(TryLockError::Error(error)) => {
            eprintln!("Micropop could not check whether it is already running: {error}");
            None
        }
    };
    // One thread is plenty for one connection.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap_or_else(|error| give_up(&format!("Micropop could not start: {error}")));

    let app = NSApplication::sharedApplication(mtm);
    let hidden = NSApplicationActivationPolicy::Accessory;
    // The bundled app starts without a Dock icon, and macOS answers no to what is already so.
    if app.activationPolicy() != hidden && !app.setActivationPolicy(hidden) {
        eprintln!("Micropop could not hide its Dock icon");
    }
    // The application holds its delegate weakly; this binding outlives `app.run`.
    let delegate = Delegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    delegate.watch_for_leaving();
    // Reopened after a restart, Micropop would start listening without being asked.
    app.disableRelaunchOnLogin();
    APP.set(Some(App::new(mtm, &data_folder, runtime)));

    app.run();
    std::process::exit(0)
}

fn give_up(reason: &str) -> ! {
    eprintln!("{reason}");
    std::process::exit(1)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::secrets::MemorySecrets;
    use crate::services::FailureKind;
    use crate::stt::deepgram::Deepgram;

    #[test]
    fn a_key_is_checked_from_a_thread_outside_the_runtime() {
        let runtime = Runtime::new().unwrap();
        // Nothing listens on this port.
        let service = Deepgram::new("ws://127.0.0.1:1".into(), Duration::from_secs(1));
        let (send, receive) = mpsc::channel();

        check_key(
            runtime.handle(),
            Arc::new(service),
            ApiKey::new("key"),
            move |r| {
                send.send(r).unwrap();
            },
        );

        let checked = receive.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(checked.unwrap_err().kind, FailureKind::Connection);
    }

    #[test]
    fn an_untouched_field_tests_the_saved_key() {
        let secrets = MemorySecrets::default();
        let key = |tested| key_to_test(&secrets, "stt.deepgram", tested);
        assert_eq!(key(TestedKey::Saved), Err(TestFailure::NoKey));
        secrets.set("stt.deepgram", &ApiKey::new("saved")).unwrap();
        assert_eq!(key(TestedKey::Saved), Ok(ApiKey::new("saved")));
        let typed = TestedKey::Typed(ApiKey::new("typed"));
        assert_eq!(key(typed), Ok(ApiKey::new("typed")));
    }

    #[test]
    fn only_one_micropop_can_use_the_folder_at_a_time() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().join("Micropop");
        let first = claim(&folder).unwrap();

        assert!(matches!(claim(&folder), Err(TryLockError::WouldBlock)));

        drop(first);
        assert!(claim(&folder).is_ok());
    }

    #[test]
    fn a_folder_that_cannot_be_made_is_not_taken_for_a_running_micropop() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("file");
        std::fs::write(&file, "").unwrap();

        assert!(matches!(claim(&file), Err(TryLockError::Error(_))));
    }
}
