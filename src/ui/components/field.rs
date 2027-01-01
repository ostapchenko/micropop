//! Fields to type in.

use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBorderType, NSColor, NSControl, NSControlTextEditingDelegate, NSFont, NSScrollView,
    NSSecureTextField, NSTextDelegate, NSTextField, NSTextFieldDelegate, NSTextView,
    NSTextViewDelegate, NSView,
};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSSize, NSString};

use super::name;

struct Ivars {
    /// Takes what is in the field after each change.
    on_edit: Box<dyn Fn(String)>,
    /// Whether deleting in an empty field counts as a change.
    reports_empty: bool,
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and Delegate does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Delegate;

    // SAFETY: NSObjectProtocol has no requirements beyond what NSObject provides.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the method signatures match those of NSControlTextEditingDelegate.
    unsafe impl NSControlTextEditingDelegate for Delegate {
        #[unsafe(method(controlTextDidChange:))]
        fn field_did_change(&self, notification: &NSNotification) {
            let field = notification.object();
            if let Some(field) = field.and_then(|field| field.downcast::<NSTextField>().ok()) {
                (self.ivars().on_edit)(field.stringValue().to_string());
            }
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, control: &NSControl, _text: &NSTextView, command: Sel) -> bool {
            let deletes = command == sel!(deleteBackward:) || command == sel!(deleteForward:);
            let empty = control.stringValue().length() == 0;
            let reports = self.ivars().reports_empty && deletes && empty;
            if reports {
                (self.ivars().on_edit)(String::new());
            }
            reports
        }
    }

    // SAFETY: NSTextFieldDelegate has only optional methods, and none is implemented.
    unsafe impl NSTextFieldDelegate for Delegate {}

    // SAFETY: the method signature matches that of NSTextDelegate.
    unsafe impl NSTextDelegate for Delegate {
        #[unsafe(method(textDidChange:))]
        fn area_did_change(&self, notification: &NSNotification) {
            let view = notification.object();
            if let Some(view) = view.and_then(|view| view.downcast::<NSTextView>().ok()) {
                (self.ivars().on_edit)(view.string().to_string());
            }
        }
    }

    // SAFETY: NSTextViewDelegate has only optional methods, and none is implemented.
    unsafe impl NSTextViewDelegate for Delegate {}
);

impl Delegate {
    fn new(
        mtm: MainThreadMarker,
        reports_empty: bool,
        on_edit: impl Fn(String) + 'static,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            on_edit: Box::new(on_edit),
            reports_empty,
        });
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }
}

/// A field for one line.
pub(in crate::ui) struct TextField {
    view: Retained<NSTextField>,
    // The field holds it weakly.
    _delegate: Retained<Delegate>,
}

impl TextField {
    /// An empty field that `VoiceOver` calls `label`. `on_edit` takes the text after each change
    /// the owner makes, and never for changes from code.
    pub(in crate::ui) fn new(
        mtm: MainThreadMarker,
        label: &str,
        on_edit: impl Fn(String) + 'static,
    ) -> Self {
        let delegate = Delegate::new(mtm, false, on_edit);
        Self::of(NSTextField::new(mtm), label, delegate)
    }

    /// A field that hides what is in it. Deleting while it is empty counts as an edit, which is
    /// how the owner clears what the field only says it has.
    pub(in crate::ui) fn secret(
        mtm: MainThreadMarker,
        label: &str,
        on_edit: impl Fn(String) + 'static,
    ) -> Self {
        let delegate = Delegate::new(mtm, true, on_edit);
        let view = Retained::into_super(NSSecureTextField::new(mtm));
        Self::of(view, label, delegate)
    }

    fn of(view: Retained<NSTextField>, label: &str, delegate: Retained<Delegate>) -> Self {
        name(&view, label);
        // SAFETY: the field holds its delegate weakly, and `TextField` keeps it.
        unsafe { view.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
        Self {
            view,
            _delegate: delegate,
        }
    }

    /// Changes what is in the field.
    pub(in crate::ui) fn set(&self, text: &str) {
        self.view.setStringValue(&NSString::from_str(text));
    }

    /// Shows this while the field is empty.
    pub(in crate::ui) fn set_placeholder(&self, words: &str) {
        self.view
            .setPlaceholderString(Some(&NSString::from_str(words)));
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &Retained<NSTextField> {
        &self.view
    }
}

/// A field for a longer text, which scrolls.
pub(in crate::ui) struct TextArea {
    view: Retained<NSScrollView>,
    text: Retained<NSTextView>,
    // The text view holds it weakly.
    _delegate: Option<Retained<Delegate>>,
}

impl TextArea {
    /// An empty field that `VoiceOver` calls `label`, and that reports edits as a
    /// [`TextField`] does.
    pub(in crate::ui) fn new(
        mtm: MainThreadMarker,
        label: &str,
        on_edit: impl Fn(String) + 'static,
    ) -> Self {
        let scroll = NSTextView::scrollablePlainDocumentContentTextView(mtm);
        scroll.setDrawsBackground(false);
        scroll.setAutohidesScrollers(true);
        let text = text_in(mtm, &scroll, label, NSFont::systemFontSize());
        text.setAllowsUndo(true);
        text.setDrawsBackground(false);
        text.setAutomaticQuoteSubstitutionEnabled(false);
        text.setAutomaticDashSubstitutionEnabled(false);
        text.setAutomaticTextReplacementEnabled(false);
        text.setTextContainerInset(NSSize::ZERO);
        // SAFETY: the view keeps its text container for as long as it lives.
        if let Some(container) = unsafe { text.textContainer() } {
            // Lines the text up with what is below it.
            container.setLineFragmentPadding(0.0);
        }
        let delegate = Delegate::new(mtm, false, on_edit);
        text.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        Self {
            view: scroll,
            text,
            _delegate: Some(delegate),
        }
    }

    /// A text that can only be read, with a border.
    pub(in crate::ui) fn reading(mtm: MainThreadMarker, label: &str) -> Self {
        let scroll = NSTextView::scrollableTextView(mtm);
        scroll.setBorderType(NSBorderType::BezelBorder);
        let text = text_in(mtm, &scroll, label, 14.0);
        text.setEditable(false);
        text.setTextContainerInset(NSSize::new(4.0, 8.0));
        Self {
            view: scroll,
            text,
            _delegate: None,
        }
    }

    /// Changes what is in the field.
    pub(in crate::ui) fn set(&self, text: &str) {
        self.text.setString(&NSString::from_str(text));
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSView {
        &self.view
    }

    /// The view with the text.
    pub(in crate::ui) fn text(&self) -> &Retained<NSTextView> {
        &self.text
    }
}

fn text_in(
    mtm: MainThreadMarker,
    scroll: &NSScrollView,
    label: &str,
    size: f64,
) -> Retained<NSTextView> {
    let text = scroll
        .documentView()
        .and_then(|view| view.downcast::<NSTextView>().ok())
        // Never needed: that is what the scroll view was made with.
        .unwrap_or_else(|| NSTextView::new(mtm));
    text.setRichText(false);
    text.setFont(Some(&NSFont::systemFontOfSize(size)));
    text.setTextColor(Some(&NSColor::labelColor()));
    name(&text, label);
    text
}
