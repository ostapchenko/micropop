//! The row for a provider's API key.

use std::cell::Cell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSControl, NSControlTextEditingDelegate, NSSecureTextField, NSStackView, NSTextField,
    NSTextFieldDelegate, NSTextView, NSView,
};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSString, ns_string};

use super::form::{entry, hint, label, notice, row};
use crate::secrets::ApiKey;
use crate::settings_model::{Action, KeyView};
use crate::ui::controls::ComputedButton;
use crate::ui::name;
use crate::ui::notice::NoticeView;
use crate::ui::settings_controls::Send;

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

struct DelegateIvars {
    edit: fn(bool) -> Action,
    send: Send,
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and KeyDelegate does not implement
    // Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateIvars]
    struct KeyDelegate;

    // SAFETY: NSObjectProtocol has no requirements beyond what NSObject provides.
    unsafe impl NSObjectProtocol for KeyDelegate {}

    // SAFETY: the method signatures match those of NSControlTextEditingDelegate.
    unsafe impl NSControlTextEditingDelegate for KeyDelegate {
        #[unsafe(method(controlTextDidChange:))]
        fn text_did_change(&self, notification: &NSNotification) {
            let field = notification.object();
            if let Some(field) = field.and_then(|field| field.downcast().ok()) {
                self.report_edit(&field);
            }
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, control: &NSControl, _text_view: &NSTextView, command: Sel) -> bool {
            // Deleting in an empty field changes no text, but it is how the owner clears a
            // field that says "Saved".
            let deletes = command == sel!(deleteBackward:) || command == sel!(deleteForward:);
            let field = control
                .downcast_ref::<NSSecureTextField>()
                .filter(|field| deletes && typed_key(field).is_empty());
            if let Some(field) = field {
                self.report_edit(field);
            }
            field.is_some()
        }
    }

    // SAFETY: NSTextFieldDelegate has only optional methods, and none is implemented.
    unsafe impl NSTextFieldDelegate for KeyDelegate {}
);

impl KeyDelegate {
    fn new(mtm: MainThreadMarker, edit: fn(bool) -> Action, send: Send) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars { edit, send });
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }

    fn report_edit(&self, field: &NSSecureTextField) {
        let empty = typed_key(field).is_empty();
        (self.ivars().send)((self.ivars().edit)(empty));
    }
}

fn typed_key(field: &NSSecureTextField) -> ApiKey {
    ApiKey::new(&field.stringValue().to_string())
}

/// The field for the API key, its buttons and what is said about it.
pub(super) struct KeyRow {
    view: Retained<NSStackView>,
    field: Retained<NSSecureTextField>,
    test: ComputedButton,
    save: ComputedButton,
    notice: NoticeView,
    hint: Retained<NSTextField>,
    /// The [`KeyView::field`] shown.
    shown: Cell<u64>,
    // The field holds it weakly.
    _delegate: Retained<KeyDelegate>,
}

impl KeyRow {
    /// A row for the key of the provider that `actions` are about.
    pub(super) fn new(mtm: MainThreadMarker, send: &Send, actions: KeyActions) -> Self {
        let field = NSSecureTextField::new(mtm);
        name(&field, "API key");
        field
            .widthAnchor()
            .constraintEqualToConstant(210.0)
            .setActive(true);
        // The key is read from the field only when a button needs it.
        let button = |title, action: fn(ApiKey) -> Action| {
            let (field, send) = (field.clone(), Rc::clone(send));
            ComputedButton::new(mtm, title, move || send(action(typed_key(&field))))
        };
        let test = button("Test", actions.test);
        let save = button("Save", actions.save);
        name(test.view(), "Test API key");
        name(save.view(), "Save API key");
        // Return saves.
        save.view().setKeyEquivalent(ns_string!("\r"));
        let delegate = KeyDelegate::new(mtm, actions.edit, Rc::clone(send));
        // SAFETY: the field holds its delegate weakly, and `KeyRow` keeps it.
        unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
        let notice = notice(mtm);
        let hint = hint(mtm, "");
        hint.setHidden(false);
        let controls: [&NSView; 3] = [&field, test.view(), save.view()];
        let view = row(
            mtm,
            &[
                &entry(mtm, &label(mtm, "API key"), &controls),
                notice.view(),
                &hint,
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
            _delegate: delegate,
        }
    }

    pub(super) fn view(&self) -> &NSStackView {
        &self.view
    }

    pub(super) fn render(&self, key: &KeyView) {
        if self.shown.replace(key.field) != key.field {
            self.field.setStringValue(ns_string!(""));
        }
        self.field
            .setPlaceholderString(Some(&NSString::from_str(key.placeholder)));
        self.field.setEnabled(key.can_edit);
        self.test.view().setEnabled(key.can_test);
        self.save.view().setEnabled(key.can_save);
        self.notice.set(key.notice.as_ref());
        self.hint.setStringValue(&NSString::from_str(key.hint));
    }
}
