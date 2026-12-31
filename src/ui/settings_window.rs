//! The Settings window. It shows a [`SettingsModel`] and reports what the owner does.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use global_hotkey::hotkey::Modifiers;
use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSControl, NSControlTextEditingDelegate, NSEvent,
    NSEventModifierFlags, NSEventType, NSFont, NSLayoutAttribute, NSSecureTextField, NSStackView,
    NSTextAlignment, NSTextField, NSTextFieldDelegate, NSTextView, NSView, NSWindow,
    NSWindowCollectionBehavior, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    NSEdgeInsets, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
    ns_string,
};

use super::controls::ComputedButton;
use super::notice::NoticeView;
use super::panel::resized_frame;
use super::settings_controls::{ActionButton, PopUp, Send};
use super::{GAP, column, line, name, present};
use crate::secrets::ApiKey;
use crate::services::{OptionKind, OptionSpec};
use crate::settings_model::{Action, KeyView, OptionView, SettingsModel};

const WIDTH: f64 = 600.0;
const MARGIN: f64 = 20.0;
const LABEL_WIDTH: f64 = 110.0;
const CONTROLS_WIDTH: f64 = WIDTH - 2.0 * MARGIN - LABEL_WIDTH - GAP;

struct WindowIvars {
    /// Whether key presses are taken as a shortcut.
    recording: Cell<bool>,
    send: Send,
}

define_class!(
    // SAFETY: NSWindow's subclassing rules are kept (every override calls super for what it does
    // not handle), and RecorderWindow does not implement Drop.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[ivars = WindowIvars]
    struct RecorderWindow;

    impl RecorderWindow {
        // Keys are taken here while recording, before any view or menu sees them.
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            if !self.records(event) {
                // SAFETY: the superclass implements this method with this signature.
                let () = unsafe { msg_send![super(self), sendEvent: event] };
            }
        }

        // Combinations are offered here first, and sent as events only if this returns false.
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            // SAFETY: the superclass implements this method with this signature.
            self.records(event) || unsafe { msg_send![super(self), performKeyEquivalent: event] }
        }
    }
);

impl RecorderWindow {
    fn new(mtm: MainThreadMarker, send: Send) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(WindowIvars {
            recording: Cell::new(false),
            send,
        });
        let content = NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, WIDTH));
        // SAFETY: this is NSWindow's designated initialiser with the argument types it takes.
        unsafe {
            msg_send![
                super(this),
                initWithContentRect: content,
                styleMask: NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                backing: NSBackingStoreType::Buffered,
                defer: true,
            ]
        }
    }

    fn records(&self, event: &NSEvent) -> bool {
        let taken = self.ivars().recording.get() && event.r#type() == NSEventType::KeyDown;
        if taken {
            (self.ivars().send)(Action::Press {
                code: event.keyCode(),
                modifiers: held(event.modifierFlags()),
            });
        }
        taken
    }
}

/// The modifier keys a shortcut can have, leaving out Caps Lock and the like.
fn held(flags: NSEventModifierFlags) -> Modifiers {
    [
        (NSEventModifierFlags::Control, Modifiers::CONTROL),
        (NSEventModifierFlags::Option, Modifiers::ALT),
        (NSEventModifierFlags::Shift, Modifiers::SHIFT),
        (NSEventModifierFlags::Command, Modifiers::META),
    ]
    .into_iter()
    .filter(|(flag, _)| flags.contains(*flag))
    .map(|(_, modifier)| modifier)
    .collect()
}

struct DelegateIvars {
    key_field: Retained<NSSecureTextField>,
    send: Send,
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and Delegate does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateIvars]
    struct Delegate;

    // SAFETY: NSObjectProtocol has no requirements beyond what NSObject provides.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the method signatures match those of NSWindowDelegate.
    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            (self.ivars().send)(Action::Close);
        }

        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, _notification: &NSNotification) {
            (self.ivars().send)(Action::StopRecording);
        }
    }

    // SAFETY: the method signatures match those of NSControlTextEditingDelegate.
    unsafe impl NSControlTextEditingDelegate for Delegate {
        #[unsafe(method(controlTextDidChange:))]
        fn text_did_change(&self, _notification: &NSNotification) {
            self.report_edit();
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, _control: &NSControl, _text_view: &NSTextView, command: Sel) -> bool {
            // Deleting in an empty field changes no text, but it is how the owner clears a
            // field that says "Saved".
            let deletes = command == sel!(deleteBackward:) || command == sel!(deleteForward:);
            let clears = deletes && typed_key(&self.ivars().key_field).is_empty();
            if clears {
                self.report_edit();
            }
            clears
        }
    }

    // SAFETY: NSTextFieldDelegate has only optional methods, and none is implemented.
    unsafe impl NSTextFieldDelegate for Delegate {}
);

impl Delegate {
    fn new(
        mtm: MainThreadMarker,
        key_field: Retained<NSSecureTextField>,
        send: Send,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars { key_field, send });
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }

    fn report_edit(&self) {
        let empty = typed_key(&self.ivars().key_field).is_empty();
        (self.ivars().send)(Action::EditKey { empty });
    }
}

fn typed_key(field: &NSSecureTextField) -> ApiKey {
    ApiKey::new(&field.stringValue().to_string())
}

/// The Settings window.
pub struct SettingsWindow {
    window: Retained<RecorderWindow>,
    content: Retained<NSStackView>,
    banner: NoticeView,
    banner_buttons: [ActionButton; 2],
    /// The row with these buttons.
    banner_choices: Retained<NSStackView>,
    shortcut: Retained<NSTextField>,
    record: ActionButton,
    shortcut_notice: NoticeView,
    service: PopUp,
    key: KeyRow,
    /// Holds a row for each option of the chosen service.
    options_view: Retained<NSStackView>,
    options: RefCell<Vec<OptionRow>>,
    send: Send,
    // The window and the key field hold it weakly.
    _delegate: Retained<Delegate>,
}

impl SettingsWindow {
    /// A hidden window.
    ///
    /// `on_action` runs while macOS is still handling the key press or click, so it should pass
    /// the news on and return, and must not drop the window.
    #[must_use]
    pub fn new(mtm: MainThreadMarker, on_action: impl Fn(Action) + 'static) -> Self {
        let send: Send = Rc::new(on_action);
        let window = RecorderWindow::new(mtm, Rc::clone(&send));
        // SAFETY: closing must not release the window, which `SettingsWindow` owns.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(ns_string!("Micropop Settings"));
        window.setCollectionBehavior(NSWindowCollectionBehavior::MoveToActiveSpace);
        // macOS would keep a picture of the window on disk.
        window.setRestorable(false);

        let banner = notice(mtm);
        banner
            .view()
            .widthAnchor()
            .constraintEqualToConstant(WIDTH - 2.0 * MARGIN)
            .setActive(true);
        let banner_buttons = [(); 2].map(|()| ActionButton::push(mtm, &send));
        let banner_choices = line(mtm, &[banner_buttons[0].view(), banner_buttons[1].view()]);

        let shortcut = NSTextField::labelWithString(ns_string!(""), mtm);
        shortcut.setFont(Some(&NSFont::systemFontOfSize(NSFont::systemFontSize())));
        let record = ActionButton::push(mtm, &send);
        let shortcut_notice = notice(mtm);

        let service = PopUp::choice(mtm, &send);
        name(service.view(), "Speech to text service");
        let key = KeyRow::new(mtm, &send);
        let options_view = column(mtm, &[]);
        options_view.setSpacing(12.0);

        let content = column(
            mtm,
            &[
                banner.view(),
                &banner_choices,
                &heading(mtm, "Dictation"),
                &labelled(
                    mtm,
                    "Shortcut",
                    &[
                        &line(mtm, &[&shortcut, record.view()]),
                        shortcut_notice.view(),
                        &small(mtm, "A new shortcut is saved and works at once."),
                    ],
                ),
                &heading(mtm, "Services"),
                &labelled(mtm, "Speech to text", &[service.view()]),
                &key.view(mtm),
                &options_view,
                &labelled(
                    mtm,
                    "",
                    &[&small(
                        mtm,
                        "The service and its options are saved at once and used from the next \
                         dictation. The key is saved only when you click Save.",
                    )],
                ),
            ],
        );
        content.setSpacing(12.0);
        content.setEdgeInsets(NSEdgeInsets {
            top: MARGIN,
            left: MARGIN,
            bottom: MARGIN,
            right: MARGIN,
        });
        content
            .widthAnchor()
            .constraintEqualToConstant(WIDTH)
            .setActive(true);
        window.setContentView(Some(&content));

        let delegate = Delegate::new(mtm, key.field.clone(), Rc::clone(&send));
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // SAFETY: the field holds its delegate weakly, and `SettingsWindow` keeps both.
        unsafe {
            key.field
                .setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        }

        Self {
            window,
            content,
            banner,
            banner_buttons,
            banner_choices,
            shortcut,
            record,
            shortcut_notice,
            service,
            key,
            options_view,
            options: RefCell::new(Vec::new()),
            send,
            _delegate: delegate,
        }
    }

    /// Opens the window, or brings it to the front, and gives it the keyboard.
    pub fn show(&self) {
        present(&self.window);
    }

    /// Shows the settings as they are now.
    pub fn render(&self, model: &SettingsModel) {
        self.render_banner(model);
        self.render_shortcut(model);

        self.service.set(
            model
                .services()
                .iter()
                .map(|service| (service.name, Action::ChooseService(service.id)))
                .collect(),
        );
        let chosen = model.service().map(|service| service.id);
        self.service.select(
            model
                .services()
                .iter()
                .position(|service| Some(service.id) == chosen),
        );
        self.service.view().setEnabled(model.can_choose_service());

        self.key.render(&model.key());
        self.render_options(model);
        self.fit();
    }

    fn render_banner(&self, model: &SettingsModel) {
        let banner = model.banner();
        self.banner
            .set(banner.as_ref().map(|banner| &banner.notice));
        let choices = banner.map_or_default(|banner| banner.choices);
        self.banner_choices.setHidden(choices.is_empty());
        let mut choices = choices.into_iter();
        for button in &self.banner_buttons {
            button.set(choices.next());
        }
    }

    fn render_shortcut(&self, model: &SettingsModel) {
        let shortcut = model.shortcut();
        self.window.ivars().recording.set(shortcut.recording);
        self.shortcut
            .setStringValue(&NSString::from_str(&shortcut.text));
        let (title, action, label) = if shortcut.recording {
            ("Cancel", Action::StopRecording, "Cancel recording")
        } else {
            ("Record", Action::Record, "Record a new dictation shortcut")
        };
        self.record.set(Some((title, action)));
        name(self.record.view(), label);
        self.record.view().setEnabled(model.can_change());
        self.shortcut_notice.set(shortcut.notice.as_ref());
    }

    fn render_options(&self, model: &SettingsModel) {
        let views = model.options();
        let mut rows = self.options.borrow_mut();
        // Rows are rebuilt only for another service, so that a click keeps the focus.
        let same = rows.len() == views.len()
            && rows
                .iter()
                .zip(&views)
                .all(|(row, view)| std::ptr::eq(row.spec, view.spec));
        if !same {
            for row in rows.drain(..) {
                row.view.removeFromSuperview();
            }
            for view in &views {
                let row = OptionRow::new(self.window.mtm(), view.spec, &self.send);
                self.options_view.addArrangedSubview(&row.view);
                rows.push(row);
            }
        }
        for (row, view) in rows.iter().zip(&views) {
            row.render(view, model.can_change());
        }
    }

    /// Makes the window as high as its content, keeping its title bar where it is.
    fn fit(&self) {
        self.content.layoutSubtreeIfNeeded();
        let size = NSSize::new(WIDTH, self.content.fittingSize().height.ceil());
        let height = self
            .window
            .frameRectForContentRect(NSRect::new(NSPoint::ZERO, size))
            .size
            .height;
        let current = self.window.frame();
        let visible = self.window.screen().map(|screen| screen.visibleFrame());
        let frame = resized_frame(current, height, visible);
        if frame != current {
            self.window.setFrame_display(frame, true);
        }
    }
}

/// The field for the API key, its buttons and what is said about it.
struct KeyRow {
    field: Retained<NSSecureTextField>,
    test: ComputedButton,
    save: ComputedButton,
    notice: NoticeView,
    hint: Retained<NSTextField>,
    /// The [`KeyView::field`] shown.
    shown: Cell<u64>,
}

impl KeyRow {
    fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let field = NSSecureTextField::new(mtm);
        name(&field, "API key");
        field
            .widthAnchor()
            .constraintEqualToConstant(250.0)
            .setActive(true);
        // The key is read from the field only when a button needs it.
        let button = |title, action: fn(ApiKey) -> Action| {
            let (field, send) = (field.clone(), Rc::clone(send));
            ComputedButton::new(mtm, title, move || send(action(typed_key(&field))))
        };
        let test = button("Test", Action::TestKey);
        let save = button("Save", Action::SaveKey);
        name(test.view(), "Test API key");
        name(save.view(), "Save API key");
        // Return saves.
        save.view().setKeyEquivalent(ns_string!("\r"));
        Self {
            field,
            test,
            save,
            notice: notice(mtm),
            hint: small(mtm, ""),
            shown: Cell::new(0),
        }
    }

    /// The view to put in a layout.
    fn view(&self, mtm: MainThreadMarker) -> Retained<NSStackView> {
        let field = line(mtm, &[&self.field, self.test.view(), self.save.view()]);
        labelled(mtm, "API key", &[&field, self.notice.view(), &self.hint])
    }

    fn render(&self, key: &KeyView) {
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

/// The controls for one option of a service.
struct OptionRow {
    spec: &'static OptionSpec,
    view: Retained<NSStackView>,
    controls: OptionControls,
}

enum OptionControls {
    One(PopUp),
    UpTo {
        none: ActionButton,
        some: ActionButton,
        /// One for each choice that can be chips at the same time.
        chips: Vec<ActionButton>,
        /// The row with these buttons.
        chip_row: Retained<NSStackView>,
        /// The row with the menu, shown only while picking.
        picker: Retained<NSStackView>,
        add: PopUp,
        count: Retained<NSTextField>,
        max: usize,
        empty_label: &'static str,
    },
}

impl OptionRow {
    fn new(mtm: MainThreadMarker, spec: &'static OptionSpec, send: &Send) -> Self {
        let help = small(mtm, spec.help);
        help.setHidden(spec.help.is_empty());
        let (controls, view) = match spec.kind {
            OptionKind::One => {
                let menu = PopUp::choice(mtm, send);
                name(menu.view(), spec.label);
                let view = labelled(mtm, spec.label, &[menu.view(), &help]);
                (OptionControls::One(menu), view)
            }
            OptionKind::UpTo { max, empty_label } => {
                let none = ActionButton::radio(mtm, send);
                let some = ActionButton::radio(mtm, send);
                let chips: Vec<_> = (0..max)
                    .map(|_| ActionButton::removable(mtm, send))
                    .collect();
                let add = PopUp::titled(mtm, "Add", send);
                name(add.view(), &format!("Add to {}", spec.label));
                let count = small(mtm, "");
                let picker = line(mtm, &[add.view(), &count]);
                let buttons: Vec<&NSView> = chips.iter().map(|button| &***button.view()).collect();
                let chip_row = line(mtm, &buttons);
                let view = labelled(
                    mtm,
                    spec.label,
                    &[none.view(), some.view(), &chip_row, &picker, &help],
                );
                let controls = OptionControls::UpTo {
                    none,
                    some,
                    chips,
                    chip_row,
                    picker,
                    add,
                    count,
                    max,
                    empty_label,
                };
                (controls, view)
            }
        };
        Self {
            spec,
            view,
            controls,
        }
    }

    fn render(&self, view: &OptionView, enabled: bool) {
        let option = self.spec.id;
        let pick = |value| Action::Pick { option, value };
        match &self.controls {
            OptionControls::One(menu) => {
                let choices = self.spec.choices.iter();
                menu.set(
                    choices
                        .clone()
                        .map(|choice| (choice.label, pick(choice.value)))
                        .collect(),
                );
                let mut choices = choices;
                menu.select(choices.position(|choice| view.chosen.first() == Some(choice)));
                menu.view().setEnabled(enabled);
            }
            OptionControls::UpTo {
                none,
                some,
                chips,
                chip_row,
                picker,
                add,
                count,
                max,
                empty_label,
            } => {
                none.set(Some((*empty_label, Action::PickNone(option))));
                some.set(Some((
                    &format!("Choose up to {max}"),
                    Action::StartPicking(option),
                )));
                none.set_on(!view.picking);
                some.set_on(view.picking);

                chip_row.setHidden(view.chosen.is_empty());
                let mut chosen = view.chosen.iter();
                for button in chips {
                    let choice = chosen.next();
                    button.set(choice.map(|choice| {
                        let value = choice.value;
                        (choice.label, Action::Unpick { option, value })
                    }));
                    if let Some(choice) = choice {
                        name(button.view(), &format!("Remove {}", choice.label));
                    }
                    button.view().setEnabled(enabled);
                }

                let left = self.spec.choices.iter();
                add.set(
                    left.filter(|choice| !view.chosen.contains(choice))
                        .map(|choice| (choice.label, pick(choice.value)))
                        .collect(),
                );
                let words = match view.chosen.len() {
                    0 => format!("Nothing chosen yet, so {empty_label} is used."),
                    full if full == *max => {
                        format!("{full} of {max} chosen. Remove one to change.")
                    }
                    some => format!("{some} of {max} chosen"),
                };
                count.setStringValue(&NSString::from_str(&words));
                picker.setHidden(!view.picking);
                for control in [none.view(), some.view()] {
                    control.setEnabled(enabled);
                }
                add.view().setEnabled(enabled && view.chosen.len() < *max);
            }
        }
    }
}

/// A row for a message; Settings offers what can be done about it itself.
fn notice(mtm: MainThreadMarker) -> NoticeView {
    NoticeView::new(mtm, |_| {})
}

fn heading(mtm: MainThreadMarker, text: &str) -> Retained<NSTextField> {
    let heading = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    heading.setFont(Some(&NSFont::boldSystemFontOfSize(
        NSFont::systemFontSize() + 1.0,
    )));
    heading
}

/// A small explanation that wraps.
fn small(mtm: MainThreadMarker, text: &str) -> Retained<NSTextField> {
    let label = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
    label.setFont(Some(&NSFont::systemFontOfSize(
        NSFont::smallSystemFontSize(),
    )));
    label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    label.setSelectable(false);
    label
}

/// Controls below each other, with their label on the left.
fn labelled(mtm: MainThreadMarker, label: &str, controls: &[&NSView]) -> Retained<NSStackView> {
    let label = NSTextField::labelWithString(&NSString::from_str(label), mtm);
    label.setAlignment(NSTextAlignment::Right);
    label
        .widthAnchor()
        .constraintEqualToConstant(LABEL_WIDTH)
        .setActive(true);
    let controls = column(mtm, controls);
    controls.setSpacing(6.0);
    controls
        .widthAnchor()
        .constraintEqualToConstant(CONTROLS_WIDTH)
        .setActive(true);
    let row = line(mtm, &[&label, &controls]);
    row.setAlignment(NSLayoutAttribute::FirstBaseline);
    row
}
