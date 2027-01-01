//! A row about something macOS has to allow.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::NSStackView;

use super::controls::{ActionButton, Send};
use crate::settings_model::{Action, Permission, SettingsModel};
use crate::ui::components::button::Face;
use crate::ui::components::card::{entry, hint, row};
use crate::ui::components::color::Ink;
use crate::ui::components::icon::Icon;
use crate::ui::components::label::Label;

/// Whether it is allowed, and the button that helps if not.
pub(super) struct PermissionRow {
    view: Retained<NSStackView>,
    permission: Permission,
    icon: Icon,
    status: Label,
    button: ActionButton,
}

impl PermissionRow {
    pub(super) fn new(
        mtm: MainThreadMarker,
        send: &Send,
        permission: Permission,
        title: &str,
        purpose: &str,
    ) -> Self {
        let icon = Icon::new(mtm, Ink::Plain);
        let status = Label::minor(mtm);
        let button = ActionButton::push(mtm, send);
        let view = row(
            mtm,
            &[
                &entry(
                    mtm,
                    Label::new(mtm, title).view(),
                    &[icon.view(), status.view(), button.view()],
                ),
                hint(mtm, purpose).view(),
            ],
        );
        Self {
            view,
            permission,
            icon,
            status,
            button,
        }
    }

    pub(super) fn view(&self) -> &NSStackView {
        &self.view
    }

    pub(super) fn render(&self, model: &SettingsModel) {
        let shown = model.permission(self.permission);
        let (image, status) = match shown.allowed {
            Some(true) => ("checkmark.circle.fill", "Allowed"),
            Some(false) => ("exclamationmark.triangle.fill", "Not allowed"),
            None => ("", ""),
        };
        self.icon.view().setHidden(shown.allowed.is_none());
        // The words beside it say the same.
        self.icon.set(image, "");
        self.status.set(status);
        let allow = Action::Allow(self.permission);
        self.button.set(
            shown
                .button
                .map(|title| (Face::new(title, "hand.raised"), allow)),
        );
    }
}
