//! What macOS has to allow, as the General page shows it.

use super::{Effect, SettingsModel};
use crate::speech::microphone::MicAccess;

/// Something macOS lets an app do only if the owner agrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    /// Hearing the owner.
    Microphone,
    /// Typing into other apps.
    Accessibility,
}

/// What the row about a permission shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionView {
    /// Whether it is given; `None` until macOS has told.
    pub allowed: Option<bool>,
    /// The title of the button that helps to give it, if that is needed.
    pub button: Option<&'static str>,
}

/// What is known about the permissions.
#[derive(Debug, Default)]
pub(super) struct Permissions {
    /// `None` until macOS has told.
    microphone: Option<MicAccess>,
    /// As above.
    accessibility: Option<bool>,
}

impl Permissions {
    pub(super) fn found(&mut self, microphone: MicAccess, accessibility: bool) {
        self.microphone = Some(microphone);
        self.accessibility = Some(accessibility);
    }
}

impl SettingsModel {
    pub(super) fn allow(&self, permission: Permission) -> Vec<Effect> {
        let ask = Effect::AskPermission(permission);
        let open = Effect::OpenPrivacySettings(permission);
        match permission {
            Permission::Microphone => match self.permissions.microphone {
                Some(MicAccess::NotAsked) => vec![ask],
                // macOS asks only once.
                Some(MicAccess::Blocked) => vec![open],
                Some(MicAccess::Allowed) | None => Vec::new(),
            },
            Permission::Accessibility => match self.permissions.accessibility {
                // macOS does not say whether it has asked before. Asking also puts Micropop in
                // the list that opens.
                Some(false) => vec![ask, open],
                Some(true) | None => Vec::new(),
            },
        }
    }

    /// The row about this permission.
    #[must_use]
    pub fn permission(&self, permission: Permission) -> PermissionView {
        const OPEN: &str = "Open System Settings…";
        let (allowed, button) = match permission {
            Permission::Microphone => {
                let access = self.permissions.microphone;
                let button = match access {
                    Some(MicAccess::NotAsked) => Some("Allow…"),
                    Some(MicAccess::Blocked) => Some(OPEN),
                    Some(MicAccess::Allowed) | None => None,
                };
                (access.map(|access| access == MicAccess::Allowed), button)
            }
            Permission::Accessibility => {
                let allowed = self.permissions.accessibility;
                (allowed, (allowed == Some(false)).then_some(OPEN))
            }
        };
        PermissionView { allowed, button }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{opened, unreadable};
    use super::super::{Action, Answer};
    use super::*;

    fn knowing(microphone: MicAccess, accessibility: bool) -> SettingsModel {
        let mut model = opened(true);
        model.answer(Answer::PermissionsFound {
            microphone,
            accessibility,
        });
        model
    }

    #[test]
    fn nothing_is_said_or_offered_before_macos_has_told() {
        let mut model = opened(true);
        for permission in [Permission::Microphone, Permission::Accessibility] {
            let view = model.permission(permission);
            assert_eq!((view.allowed, view.button), (None, None));
            assert_eq!(model.act(Action::Allow(permission)), []);
        }
    }

    #[test]
    fn a_given_permission_offers_nothing() {
        let mut model = knowing(MicAccess::Allowed, true);
        for permission in [Permission::Microphone, Permission::Accessibility] {
            let view = model.permission(permission);
            assert_eq!((view.allowed, view.button), (Some(true), None));
            assert_eq!(model.act(Action::Allow(permission)), []);
        }
    }

    #[test]
    fn macos_asks_about_the_microphone_once_and_then_system_settings_opens() {
        let microphone = Permission::Microphone;
        let mut model = knowing(MicAccess::NotAsked, true);
        assert_eq!(model.permission(microphone).button, Some("Allow…"));
        let effects = model.act(Action::Allow(microphone));
        assert_eq!(effects, [Effect::AskPermission(microphone)]);

        let mut model = knowing(MicAccess::Blocked, true);
        assert_eq!(model.permission(microphone).allowed, Some(false));
        let effects = model.act(Action::Allow(microphone));
        assert_eq!(effects, [Effect::OpenPrivacySettings(microphone)]);
    }

    #[test]
    fn allowing_accessibility_gets_micropop_into_the_list_and_opens_it() {
        let accessibility = Permission::Accessibility;
        let mut model = knowing(MicAccess::Allowed, false);
        assert_eq!(
            model.act(Action::Allow(accessibility)),
            [
                Effect::AskPermission(accessibility),
                Effect::OpenPrivacySettings(accessibility)
            ]
        );
    }

    #[test]
    fn permissions_can_be_given_while_the_stored_settings_are_unreadable() {
        let mut model = unreadable();
        model.answer(Answer::PermissionsFound {
            microphone: MicAccess::NotAsked,
            accessibility: true,
        });
        let effects = model.act(Action::Allow(Permission::Microphone));
        assert_eq!(effects, [Effect::AskPermission(Permission::Microphone)]);
    }
}
