//! Hands finished text to the app the owner came from, for whatever feature has it.

use std::time::{Duration, Instant};
use std::vec;

use crate::dictation::Event;
use crate::notice::{Notice, NoticeAction};
use crate::typing::{self, Readiness, RunningApp};

use super::{Controller, Open, Platform, Timer};

/// How long the previous app gets to take the keyboard back before the typing.
pub(super) const FOCUS_DELAY: Duration = Duration::from_millis(50);
/// How long Micropop waits for macOS to make the previous app active again.
pub(super) const SWITCH_LIMIT: Duration = Duration::from_secs(1);
/// How long each typed character gets before the next, so that a remote computer keeps up.
pub(super) const TYPE_DELAY: Duration = Duration::from_millis(10);
/// How often a held Enter is checked.
pub(super) const ENTER_CHECK: Duration = Duration::from_millis(10);

/// How far the pop-up is with leaving the screen to the previous app.
pub(super) enum Leaving {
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

impl<P: Platform> Controller<P> {
    pub(super) fn insert(&mut self, text: String, now: Instant) {
        let trouble = self.typing_trouble();
        let Some(open) = &mut self.open else { return };
        open.inserting = text;
        open.notice = trouble;
        if open.notice.is_some() {
            self.render();
        } else if self.platform.enter_is_down() {
            self.wait_for_enter();
        } else {
            self.leave_for_typing(now);
        }
    }

    pub(super) fn wait_for_enter(&mut self) {
        let Some(open) = &mut self.open else { return };
        open.leaving = Leaving::WhenEnterIsUp;
        self.platform.after(ENTER_CHECK, open.session, Timer::Enter);
    }

    pub(super) fn leave_for_typing(&mut self, now: Instant) {
        let Some(open) = &mut self.open else { return };
        open.leaving = Leaving::Hidden { since: now };
        let (session, popup) = (open.session, open.work.popup());
        self.hide_popup(popup);
        self.platform.after(FOCUS_DELAY, session, Timer::Insert);
    }

    pub(super) fn start_typing(&mut self, now: Instant) {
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
        let text: Vec<char> = typing::single_line(&open.inserting).chars().collect();
        open.leaving = Leaving::Typing {
            rest: text.into_iter(),
            into,
        };
        self.type_next(now);
    }

    /// Closes the pop-up after an insert, or brings it back to say what went wrong.
    pub(super) fn inserted(&mut self, trouble: Option<Notice>, now: Instant) {
        let Some(open) = &mut self.open else { return };
        open.leaving = Leaving::No;
        open.notice = trouble;
        if open.notice.is_some() {
            let popup = open.work.popup();
            self.render();
            self.platform.bring_back(popup);
        } else {
            self.converse(crate::conversation::Event::Inserted, now);
            self.translate(crate::translation::Event::Inserted, now);
            self.handle(Event::Inserted, now);
        }
    }

    /// Types one character, and comes back for the next.
    pub(super) fn type_next(&mut self, now: Instant) {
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
    pub(super) fn typing_trouble(&mut self) -> Option<Notice> {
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
}
