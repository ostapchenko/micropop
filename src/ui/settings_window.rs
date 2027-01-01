//! The Settings window. It shows a [`SettingsModel`] and reports what the owner does.

mod about;
mod audio;
mod controls;
mod dictation;
mod general;
mod key_row;
mod model_field;
mod model_row;
mod option_row;
mod permission_row;
mod prompts;
mod shortcut_row;
mod sidebar;
mod text;
mod translation;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use global_hotkey::hotkey::Modifiers;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSEvent, NSEventModifierFlags, NSEventType, NSLayoutConstraint,
    NSScrollView, NSSplitViewController, NSSplitViewItem, NSStackView, NSView, NSViewController,
    NSWindow, NSWindowCollectionBehavior, NSWindowDelegate, NSWindowStyleMask,
    NSWindowTitleVisibility,
};
use objc2_foundation::{
    NSArray, NSEdgeInsets, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize,
    ns_string,
};

use super::back::is_back;
use super::components::button::Face;
use super::components::card::{PAGE_WIDTH, actions, notice_of_width};
use super::components::layout::{TopDown, around, column, scrolling, set_width};
use super::components::notice::NoticeView;
use super::present;
use crate::debug::debug_name_only;
use crate::settings_model::{Action, Pane, SettingsModel};
use about::AboutPage;
use audio::AudioPage;
use controls::{ActionButton, Send};
use dictation::DictationPage;
use general::GeneralPage;
use prompts::PromptsPage;
use sidebar::Sidebar;
use text::TextPage;
use translation::TranslationPage;

const SIZE: NSSize = NSSize::new(SIDEBAR_WIDTH + PAGE_WIDTH + 2.0 * MARGIN, 700.0);
const SIDEBAR_WIDTH: f64 = 190.0;
const MARGIN: f64 = 24.0;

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
        // Keys are taken here while recording, and what goes back always, before any view or menu
        // sees them.
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            if !self.takes(event) {
                // SAFETY: the superclass implements this method with this signature.
                let () = unsafe { msg_send![super(self), sendEvent: event] };
            }
        }

        // Combinations are offered here first, and sent as events only if this returns false.
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            // SAFETY: the superclass implements this method with this signature.
            self.takes(event) || unsafe { msg_send![super(self), performKeyEquivalent: event] }
        }
    }
);

impl RecorderWindow {
    fn new(mtm: MainThreadMarker, send: Send) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(WindowIvars {
            recording: Cell::new(false),
            send,
        });
        let content = NSRect::new(NSPoint::ZERO, SIZE);
        // The sidebar reaches up to the window's buttons.
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::FullSizeContentView;
        // SAFETY: this is NSWindow's designated initialiser with the argument types it takes.
        unsafe {
            msg_send![
                super(this),
                initWithContentRect: content,
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: true,
            ]
        }
    }

    fn takes(&self, event: &NSEvent) -> bool {
        // While recording, the keys that go back are as good as any.
        self.records(event) || self.go_back(event)
    }

    /// Goes back to the page before, if this asks for it, and says whether it did.
    fn go_back(&self, event: &NSEvent) -> bool {
        let back = is_back(event);
        if back {
            (self.ivars().send)(Action::Back);
        }
        back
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

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and Delegate does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Send]
    struct Delegate;

    // SAFETY: NSObjectProtocol has no requirements beyond what NSObject provides.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the method signatures match those of NSWindowDelegate.
    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, notification: &NSNotification) {
            // Ends editing, so that what is typed still counts.
            let window = notification.object();
            if let Some(window) = window.and_then(|window| window.downcast::<NSWindow>().ok()) {
                window.makeFirstResponder(None);
            }
            (self.ivars())(Action::Close);
        }

        #[unsafe(method(windowDidBecomeKey:))]
        fn window_did_become_key(&self, _notification: &NSNotification) {
            (self.ivars())(Action::GotKeyboard);
        }

        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, _notification: &NSNotification) {
            (self.ivars())(Action::StopRecording);
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker, send: Send) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(send);
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }
}

/// A page of the window.
trait Page {
    /// What is on it.
    fn view(&self) -> &NSView;

    /// Shows the settings as they are now.
    fn render(&self, model: &SettingsModel);
}

/// Every page there is. A feature or provider adds its own here and to the sidebar.
fn pages(mtm: MainThreadMarker, send: &Send) -> Vec<(Pane, Box<dyn Page>)> {
    vec![
        (Pane::General, Box::new(GeneralPage::new(mtm, send))),
        (Pane::Dictation, Box::new(DictationPage::new(mtm, send))),
        (Pane::Prompts, Box::new(PromptsPage::new(mtm, send))),
        (Pane::Translation, Box::new(TranslationPage::new(mtm, send))),
        (Pane::Audio, Box::new(AudioPage::new(mtm, send))),
        (Pane::Text, Box::new(TextPage::new(mtm, send))),
        (Pane::About, Box::new(AboutPage::new(mtm))),
    ]
}

/// The Settings window.
pub struct SettingsWindow {
    window: Retained<RecorderWindow>,
    sidebar: Sidebar,
    /// Scrolls the page if it is higher than the window.
    scroll: Retained<NSScrollView>,
    /// What the scroll view shows now: the page, and the prompt edited there.
    shown: RefCell<Option<(Pane, Option<String>)>>,
    banner: NoticeView,
    banner_buttons: [ActionButton; 2],
    /// The row with these buttons.
    banner_choices: Retained<NSStackView>,
    pages: Vec<(Pane, Box<dyn Page>)>,
    // The window holds it weakly.
    _delegate: Retained<Delegate>,
}

debug_name_only!(SettingsWindow);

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
        window.setTitlebarAppearsTransparent(true);
        // The page has its own.
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);

        let banner = notice_of_width(mtm, PAGE_WIDTH);
        let banner_buttons = [(); 2].map(|()| ActionButton::push(mtm, &send));
        let banner_choices = actions(
            mtm,
            PAGE_WIDTH,
            &[banner_buttons[0].view(), banner_buttons[1].view()],
        );

        let pages = pages(mtm, &send);
        let sidebar = Sidebar::new(mtm, &send);
        let stack = column(mtm, &[banner.view(), &banner_choices]);
        for (_, page) in &pages {
            stack.addArrangedSubview(page.view());
        }
        let scroll = scrolled(mtm, &stack);
        window.setContentViewController(Some(&split(mtm, sidebar.view(), &scroll)));
        window.setContentSize(SIZE);
        window.setInitialFirstResponder(Some(sidebar.input()));

        let delegate = Delegate::new(mtm, send);
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));

        Self {
            window,
            sidebar,
            scroll,
            shown: RefCell::new(None),
            banner,
            banner_buttons,
            banner_choices,
            pages,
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
        self.sidebar.select(model.pane());
        self.window.ivars().recording.set(model.is_recording());
        for (pane, page) in &self.pages {
            page.view().setHidden(model.pane() != *pane);
            page.render(model);
        }

        // Another page starts at its top.
        let now = (model.pane(), model.editor().map(|editor| editor.prompt.id));
        if self.shown.replace(Some(now.clone())) != Some(now) {
            let clip = self.scroll.contentView();
            let top = NSPoint::new(0.0, -self.scroll.contentInsets().top);
            clip.scrollToPoint(top);
            self.scroll.reflectScrolledClipView(&clip);
        }
    }

    fn render_banner(&self, model: &SettingsModel) {
        let banner = model.banner();
        self.banner
            .set(banner.as_ref().map(|banner| &banner.notice));
        let choices = banner.map_or_default(|banner| banner.choices);
        self.banner_choices.setHidden(choices.is_empty());
        let mut choices = choices.into_iter();
        for button in &self.banner_buttons {
            button.set(
                choices
                    .next()
                    .map(|(title, action)| (banner_face(title, &action), action)),
            );
        }
    }
}

/// How a button of the banner looks.
fn banner_face(title: &'static str, action: &Action) -> Face<'static> {
    match action {
        Action::StartOver | Action::ConfirmStartOver => Face::danger(title, "trash"),
        _ => Face::new(title, "xmark"),
    }
}

/// The pages, one of which is visible, in a view that scrolls if it is too high.
fn scrolled(mtm: MainThreadMarker, pages: &NSStackView) -> Retained<NSScrollView> {
    pages.setSpacing(12.0);
    pages.setEdgeInsets(NSEdgeInsets {
        top: 0.0,
        ..around(MARGIN)
    });
    set_width(pages, PAGE_WIDTH + 2.0 * MARGIN);
    let page = TopDown::around(mtm, pages);
    let scroll = scrolling(mtm, &page);
    let clip = scroll.contentView();
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        page.topAnchor().constraintEqualToAnchor(&clip.topAnchor()),
        page.leadingAnchor()
            .constraintEqualToAnchor(&clip.leadingAnchor()),
    ]));
    scroll
}

/// The sidebar with the page beside it.
fn split(
    mtm: MainThreadMarker,
    sidebar: &NSView,
    page: &NSView,
) -> Retained<NSSplitViewController> {
    let controller = |view: &NSView| {
        let controller = NSViewController::new(mtm);
        controller.setView(view);
        controller
    };
    let sidebar = NSSplitViewItem::sidebarWithViewController(&controller(sidebar));
    sidebar.setMinimumThickness(SIDEBAR_WIDTH);
    sidebar.setMaximumThickness(SIDEBAR_WIDTH);
    sidebar.setCanCollapse(false);
    let page_item = NSSplitViewItem::splitViewItemWithViewController(&controller(page));
    page_item.setMinimumThickness(PAGE_WIDTH + 2.0 * MARGIN);
    let split = NSSplitViewController::new(mtm);
    split.addSplitViewItem(&sidebar);
    split.addSplitViewItem(&page_item);
    split
}
