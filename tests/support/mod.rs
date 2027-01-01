//! What the window tests have in common. They run on the main thread, where `AppKit` works and
//! the standard test runner never runs tests.

mod screen;
mod silence;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitCode;

use objc2::rc::{Retained, autoreleasepool};
use objc2::{ClassType, DowncastTarget, MainThreadMarker, Message};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSEvent, NSEventModifierFlags, NSEventType,
    NSView, NSWindow,
};
use objc2_foundation::{NSDate, NSPoint, NSRunLoop, NSString};

pub(crate) use screen::show_unseen;

/// A test and its name.
pub(crate) type Check = (&'static str, fn(MainThreadMarker));

/// Makes the `main` that runs these tests in order.
macro_rules! run_checks {
    ($($name:ident),* $(,)?) => {
        fn main() -> std::process::ExitCode {
            support::run(&[$((stringify!($name), $name)),*])
        }
    };
}
pub(crate) use run_checks;

/// Runs each check without a sound, and fails if one fails.
pub(crate) fn run(checks: &[Check]) -> ExitCode {
    // `main` runs on the main thread.
    let mtm = MainThreadMarker::new().unwrap();
    // Keeps this process out of the Dock and from ever becoming the active app.
    NSApplication::sharedApplication(mtm)
        .setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
    silence::install(mtm);

    let mut failures = 0;
    for (name, check) in checks {
        let passed = catch_unwind(AssertUnwindSafe(|| {
            autoreleasepool(|_| check(mtm));
            assert_eq!(silence::beeps(), 0, "AppKit would have beeped");
        }))
        .is_ok();
        println!("test {name} ... {}", if passed { "ok" } else { "FAILED" });
        failures += usize::from(!passed);
    }
    println!("\n{} passed; {failures} failed", checks.len() - failures);
    if failures == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// What `make` returns, and the window it made.
pub(crate) fn with_window<T>(
    mtm: MainThreadMarker,
    make: impl FnOnce() -> T,
) -> (T, Retained<NSWindow>) {
    let app = NSApplication::sharedApplication(mtm);
    let before = app.windows();
    let result = make();
    let window = app
        .windows()
        .iter()
        .find(|window| !before.containsObject(window))
        .unwrap();
    (result, window)
}

/// Every view of a kind in the window.
pub(crate) fn views<T: ClassType + Message + DowncastTarget>(
    window: &NSWindow,
) -> Vec<Retained<T>> {
    fn collect<T: ClassType + Message + DowncastTarget>(
        view: &NSView,
        found: &mut Vec<Retained<T>>,
    ) {
        for child in &view.subviews() {
            if let Some(wanted) = child.downcast_ref::<T>() {
                found.push(wanted.retain());
            }
            collect(&child, found);
        }
    }
    let mut found = Vec::new();
    collect(&window.contentView().unwrap(), &mut found);
    found
}

/// A key event, to be handed straight to the window.
pub(crate) fn key_event(
    window: &NSWindow,
    kind: NSEventType,
    code: u16,
    characters: &str,
    modifiers: NSEventModifierFlags,
    repeat: bool,
) -> Retained<NSEvent> {
    let characters = NSString::from_str(characters);
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        kind,
        NSPoint::ZERO,
        modifiers,
        0.0,
        window.windowNumber(),
        None,
        &characters,
        &characters,
        repeat,
        code,
    )
    .unwrap()
}

/// Lets notifications that wait for the end of the event arrive.
#[expect(
    clippy::allow_attributes,
    reason = "`expect` would fail in the tests that use it"
)]
#[allow(dead_code, reason = "not every window test needs it")]
pub(crate) fn settle_notifications() {
    let soon = NSDate::dateWithTimeIntervalSinceNow(0.05);
    NSRunLoop::currentRunLoop().runUntilDate(&soon);
}
