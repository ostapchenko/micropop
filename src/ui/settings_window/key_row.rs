//! The row for a provider's API key.

use std::cell::Cell;
use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSStackView, NSStackViewDistribution};
use objc2_foundation::ns_string;

use super::controls::Send;
use crate::secrets::ApiKey;
use crate::settings_model::{Action, KeyView};
use crate::ui::components::button::{Button, Face};
use crate::ui::components::card::{FIELD_WIDTH, entry, hint, notice, row};
use crate::ui::components::field::TextField;
use crate::ui::components::label::Label;
use crate::ui::components::layout::{line, set_width};
use crate::ui::components::name;
use crate::ui::components::notice::NoticeView;

/// What the row leads to, which depends on whose key it is.
#[derive(Clone, Copy)]
pub(super) struct KeyActions {
    /// The field was changed, and is now empty or not.
    pub(super) edit: fn(bool) -> Action,
    /// Test was clicked.
    pub(super) test: fn(ApiKey) -> Action,
    /// Save was clicked.
    pub(super) save: fn(ApiKey) -> Action,
}

/// The field for the API key, its buttons and what is said about it.
pub(super) struct KeyRow {
    view: Retained<NSStackView>,
    field: TextField,
    test: Button,
    save: Button,
    notice: NoticeView,
    hint: Label,
    /// The [`KeyView::field`] shown.
    shown: Cell<u64>,
}

impl KeyRow {
    /// A row for the key of the provider that `actions` are about.
    pub(super) fn new(mtm: MainThreadMarker, send: &Send, actions: KeyActions) -> Self {
        let field = TextField::secret(mtm, "API key", {
            let send = Rc::clone(send);
            move |typed| send((actions.edit)(ApiKey::new(&typed).is_empty()))
        });
        // The key is read from the field only when a button needs it.
        let button = |face, action: fn(ApiKey) -> Action| {
            let (field, send) = (field.view().clone(), Rc::clone(send));
            Button::new(mtm, move || {
                send(action(ApiKey::new(&field.stringValue().to_string())));
            })
            .with(face)
        };
        let test = button(Face::new("Test", "bolt"), actions.test);
        let save = button(Face::new("Save", "checkmark"), actions.save);
        name(test.view(), "Test API key");
        name(save.view(), "Save API key");
        // Return saves.
        save.view().setKeyEquivalent(ns_string!("\r"));
        let notice = notice(mtm);
        let hint = hint(mtm, "");
        hint.view().setHidden(false);
        // The field takes what the buttons leave.
        let controls = line(mtm, &[field.view(), test.view(), save.view()]);
        controls.setDistribution(NSStackViewDistribution::Fill);
        set_width(&controls, FIELD_WIDTH);
        let view = row(
            mtm,
            &[
                &entry(mtm, Label::new(mtm, "API key").view(), &[&controls]),
                notice.view(),
                hint.view(),
            ],
        );
        Self {
            view,
            field,
            test,
            save,
            notice,
            hint,
            shown: Cell::new(0),
        }
    }

    pub(super) fn view(&self) -> &NSStackView {
        &self.view
    }

    pub(super) fn render(&self, key: &KeyView) {
        if self.shown.replace(key.field) != key.field {
            self.field.set("");
        }
        self.field.set_placeholder(key.placeholder);
        self.field.view().setEnabled(key.can_edit);
        self.test.view().setEnabled(key.can_test);
        self.save.view().setEnabled(key.can_save);
        self.notice.set(key.notice.as_ref());
        self.hint.set(key.hint);
    }
}
