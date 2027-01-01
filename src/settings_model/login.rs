//! Opening Micropop at login, as the General page shows it.

use super::{Effect, SettingsModel, problem, sentence};
use crate::login::{LoginError, OpenAtLogin};
use crate::notice::Notice;

/// What the owner did about opening at login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginAction {
    /// Turn it on or off.
    Turn(bool),
    /// Show the list in System Settings where macOS has it turned off.
    OpenSystemSettings,
}

/// What the row about opening at login shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginView {
    /// Whether the switch is on.
    pub on: bool,
    /// Whether the switch can be used.
    pub can_change: bool,
    /// Whether only System Settings can allow it.
    pub blocked: bool,
    /// What needs saying about it.
    pub notice: Option<Notice>,
}

/// What is known about opening at login.
#[derive(Debug, Default)]
pub(super) struct Login {
    /// `None` until macOS has told.
    now: Option<OpenAtLogin>,
    /// What macOS is being asked for.
    wanted: Option<bool>,
    /// Why the last change did not work.
    failure: Option<LoginError>,
}

impl Login {
    /// Takes in what macOS says. What it said before a change under way is out of date.
    pub(super) fn found(&mut self, now: OpenAtLogin) {
        if self.wanted.is_some() {
            return;
        }
        if self.now.replace(now) != Some(now) {
            // It was about the state before.
            self.failure = None;
        }
    }

    pub(super) fn changed(&mut self, result: Result<OpenAtLogin, LoginError>) {
        self.wanted = None;
        match result {
            Ok(now) => self.now = Some(now),
            Err(error) => self.failure = Some(error),
        }
    }

    pub(super) fn close(&mut self) {
        self.failure = None;
    }
}

impl SettingsModel {
    pub(super) fn act_on_login(&mut self, action: LoginAction) -> Vec<Effect> {
        match action {
            LoginAction::Turn(on) => {
                if !self.login().can_change {
                    return Vec::new();
                }
                self.login.wanted = Some(on);
                self.login.failure = None;
                vec![Effect::ChangeLogin(on)]
            }
            LoginAction::OpenSystemSettings => vec![Effect::OpenLoginItems],
        }
    }

    /// The row about opening at login.
    #[must_use]
    pub fn login(&self) -> LoginView {
        let Login {
            now,
            wanted,
            failure,
        } = &self.login;
        let blocked = *now == Some(OpenAtLogin::Blocked) && wanted.is_none();
        let notice = if let Some(error) = failure {
            Some(problem(format!(
                "This could not be changed. {}",
                sentence(error)
            )))
        } else {
            blocked.then(|| {
                Notice::Warning("macOS has this turned off. Allow Micropop in Login Items.".into())
            })
        };
        LoginView {
            on: wanted.unwrap_or(matches!(now, Some(OpenAtLogin::On | OpenAtLogin::Blocked))),
            can_change: now.is_some() && wanted.is_none(),
            blocked,
            notice,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{opened, unreadable};
    use super::super::{Action, Answer, Pane};
    use super::*;

    const ASKED: [Effect; 2] = [Effect::FindLogin, Effect::FindPermissions];

    fn turn(on: bool) -> Action {
        Action::Login(LoginAction::Turn(on))
    }

    fn knowing(now: OpenAtLogin) -> SettingsModel {
        let mut model = opened(true);
        model.answer(Answer::LoginFound(now));
        model
    }

    #[test]
    fn macos_is_asked_each_time_the_window_gets_the_keyboard() {
        let mut model = opened(true);
        assert_eq!(model.act(Action::GotKeyboard), ASKED);
        assert!(!model.login().can_change, "nothing is known yet");
        model.answer(Answer::LoginFound(OpenAtLogin::On));
        assert!(model.login().on && model.login().can_change);
        // The owner turned it off in System Settings and came back.
        assert_eq!(model.act(Action::GotKeyboard), ASKED);
        model.answer(Answer::LoginFound(OpenAtLogin::Off));
        assert!(!model.login().on);
    }

    #[test]
    fn the_switch_moves_at_once_and_waits_for_macos() {
        let mut model = knowing(OpenAtLogin::Off);
        assert_eq!(model.act(turn(true)), [Effect::ChangeLogin(true)]);
        let waiting = model.login();
        assert!(waiting.on && !waiting.can_change);
        assert_eq!(model.act(turn(false)), []);
        // Read before the change.
        model.answer(Answer::LoginFound(OpenAtLogin::Off));
        assert!(model.login().on);

        model.answer(Answer::LoginChanged(Ok(OpenAtLogin::On)));
        assert!(model.login().on && model.login().can_change);
        assert_eq!(model.login().notice, None);
    }

    #[test]
    fn a_refusal_puts_the_switch_back_and_says_why_until_the_next_try() {
        let mut model = knowing(OpenAtLogin::Off);
        model.act(turn(true));
        model.answer(Answer::LoginChanged(Err(LoginError("Not allowed".into()))));
        let view = model.login();
        assert!(!view.on && view.can_change);
        let text = "This could not be changed. Not allowed.";
        assert_eq!(view.notice, Some(problem(text.into())));
        model.act(turn(true));
        assert_eq!(model.login().notice, None);
    }

    #[test]
    fn a_refusal_is_forgotten_once_macos_says_something_else() {
        let mut model = knowing(OpenAtLogin::Off);
        model.act(turn(true));
        model.answer(Answer::LoginChanged(Err(LoginError("Not allowed".into()))));
        model.answer(Answer::LoginFound(OpenAtLogin::Off));
        assert!(matches!(model.login().notice, Some(Notice::Error { .. })));
        model.answer(Answer::LoginFound(OpenAtLogin::Blocked));
        assert!(matches!(model.login().notice, Some(Notice::Warning(_))));
        model.answer(Answer::LoginFound(OpenAtLogin::On));
        assert_eq!(model.login().notice, None);
    }

    #[test]
    fn what_system_settings_blocks_is_explained_and_can_be_opened_or_turned_off() {
        let mut model = knowing(OpenAtLogin::Blocked);
        let view = model.login();
        assert!(view.on && view.blocked && view.can_change);
        assert!(matches!(view.notice, Some(Notice::Warning(_))));
        let open = Action::Login(LoginAction::OpenSystemSettings);
        assert_eq!(model.act(open), [Effect::OpenLoginItems]);
        assert_eq!(model.act(turn(false)), [Effect::ChangeLogin(false)]);
        assert!(!model.login().blocked);
    }

    #[test]
    fn it_can_be_changed_while_the_stored_settings_are_unreadable() {
        let mut model = unreadable();
        model.answer(Answer::LoginFound(OpenAtLogin::Off));
        assert_eq!(model.act(turn(true)), [Effect::ChangeLogin(true)]);
    }

    #[test]
    fn the_window_opens_on_the_general_page() {
        let mut model = opened(true);
        assert_eq!(model.pane(), Pane::General);
        model.act(Action::ShowPane(Pane::Text));
        model.act(Action::Close);
        model.open();
        assert_eq!(model.pane(), Pane::General);
    }
}
