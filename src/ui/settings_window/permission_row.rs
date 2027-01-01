//! A row about something macOS has to allow.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSColor, NSImageView, NSStackView, NSTextField};
use objc2_foundation::NSString;

use super::form::{entry, hint, label, minor_label, row};
use crate::settings_model::{Action, Permission, SettingsModel};
use crate::ui::settings_controls::{ActionButton, Send};
use crate::ui::symbol;

/// Whether it is allowed, and the button that helps if not.
pub(super) struct PermissionRow {
    view: Retained<NSStackView>,
    permission: Permission,
    icon: Retained<NSImageView>,
    status: Retained<NSTextField>,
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
        let icon = NSImageView::new(mtm);
        let status = minor_label(mtm);
        let button = ActionButton::push(mtm, send);
        let view = row(
            mtm,
            &[
                &entry(mtm, &label(mtm, title), &[&icon, &status, button.view()]),
                &hint(mtm, purpose),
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
        let (image, color, status) = match shown.allowed {
            Some(true) => (
                "checkmark.circle.fill",
                NSColor::systemGreenColor(),
                "Allowed",
            ),
            Some(false) => (
                "exclamationmark.triangle.fill",
                NSColor::systemOrangeColor(),
                "Not allowed",
            ),
            None => ("", NSColor::secondaryLabelColor(), ""),
        };
        self.icon.setHidden(shown.allowed.is_none());
        // The words beside it say the same.
        self.icon.setImage(symbol(image, "").as_deref());
        self.icon.setContentTintColor(Some(&color));
        self.status.setStringValue(&NSString::from_str(status));
        let allow = Action::Allow(self.permission);
        self.button.set(shown.button.map(|title| (title, allow)));
    }
}
