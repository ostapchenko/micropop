//! The macOS side of the app: starts it, and carries out what the controller decides.

mod platform;

use std::cell::RefCell;
use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::mem;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::time::Instant;

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSWorkspace,
    NSWorkspaceSessionDidResignActiveNotification, NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{
    NSDistributedNotificationCenter, NSNotification, NSNotificationSuspensionBehavior, NSObject,
    NSObjectProtocol, NSString, NSURL, ns_string,
};
use tokio::runtime::Runtime;

use crate::audio::{self};
use crate::controller::Controller;
use crate::login;
use crate::notice::NoticeAction;
use crate::settings_model::Pane;
use crate::text::{self};

use platform::MacPlatform;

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
        let platform = MacPlatform::new(mtm, data_folder, runtime);
        Self {
            controller: Controller::new(platform, audio::all(), text::all()),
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
            Command::Converse(place) => {
                self.controller
                    .start_listed_conversation(place, Instant::now());
            }
            Command::Settings => self.open_settings(),
            Command::History => self.open_history(),
            Command::About => self.controller.open_about(Instant::now()),
            Command::Quit => quit(),
        }
    }

    fn notice_action(&mut self, action: NoticeAction) {
        match action {
            NoticeAction::OpenAudioSettings => {
                self.controller
                    .open_settings_at(Pane::Audio, Instant::now());
            }
            NoticeAction::OpenTextSettings => {
                self.controller.open_settings_at(Pane::Text, Instant::now());
            }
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
        Err(_) => eprintln!("Micropop could not save what was open"),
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
            let at_login = login::opened_at_login(self.mtm());
            on_main(move |app| app.controller.launch(at_login));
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
    use super::*;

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
