//! The pop-up that shows a dictation.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBox, NSButton, NSColor, NSFont, NSFontWeightMedium, NSImageView, NSLayoutConstraint,
    NSStackView, NSStackViewGravity, NSTextField, NSView, NSWindowOrderingMode,
};
use objc2_foundation::{NSArray, NSEdgeInsets, NSObject, NSPoint, NSString, ns_string};

use super::controls::{IconButton, listen_button, rounded};
use super::keys::{KeyAction, KeyPress, edit_command, key_action};
use super::language_menu::LanguageMenu;
use super::logo;
use super::menu_bar::Command;
use super::microphone_menu::MicrophoneMenu;
use super::notice::NoticeView;
use super::panel::Panel;
use super::text_box::TextBox;
use super::tip::Side;
use super::waveform::{Motion, Waveform};
use super::{column, line, shade, symbol};
use crate::dictation::{Event, Next, State};
use crate::level::Level;
use crate::microphones::{Device, Devices, MenuEvent};
use crate::notice::{Notice, NoticeAction};
use crate::services::Switcher;

const WIDTH: f64 = 480.0;
const MARGIN: f64 = 16.0;
const MAX_LINES: usize = 10;
/// How far the field reaches beyond the text in it, and how it looks.
const FIELD_MARGIN: (f64, f64) = (8.0, 5.0);
const FIELD_RADIUS: f64 = 8.0;
const FIELD_SHADE: f64 = 0.08;

/// How far a dictation has come, as the owner sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// Getting ready; the microphone is not on yet.
    Starting,
    /// macOS is asking the owner to allow the microphone.
    WaitingForPermission,
    /// The dictation itself. Listening means that the microphone is on.
    Running(State),
}

impl Stage {
    /// The state that decides everything but the status row. Before the microphone is on, the
    /// same keys work as while listening.
    fn state(&self) -> &State {
        match self {
            Self::Starting | Self::WaitingForPermission => &State::Listening,
            Self::Running(state) => state,
        }
    }
}

/// What the owner did with a menu of the pop-up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Menu {
    /// Something with the menu of microphones.
    Microphone(MenuEvent),
    /// This language was chosen.
    Language(&'static str),
}

/// The Dictation pop-up. It shows what it is given and reports what the owner does.
pub struct DictationPopup {
    parts: Rc<Parts>,
}

impl DictationPopup {
    /// A hidden pop-up, which shows this level while listening.
    ///
    /// The closures run while macOS is still handling the key press or click, so they should
    /// pass the news on and return, and must not drop the pop-up.
    #[must_use]
    pub fn new(
        mtm: MainThreadMarker,
        level: Level,
        on_event: impl Fn(Event) + 'static,
        on_action: impl Fn(NoticeAction) + 'static,
        on_menu: impl Fn(Menu) + 'static,
        on_command: impl Fn(Command) + 'static,
    ) -> Self {
        // Everything inside refers back weakly, so the pop-up does not keep itself alive.
        Self {
            parts: Rc::new_cyclic(|parts| {
                Parts::new(
                    mtm,
                    parts,
                    level,
                    Box::new(on_event),
                    on_action,
                    on_menu,
                    Box::new(on_command),
                )
            }),
        }
    }

    /// Opens the pop-up on the screen with the mouse pointer, ready for keys.
    pub fn show(&self) {
        self.parts.panel.focus_view(self.parts.text_box.input());
        self.parts.panel.show();
    }

    /// Opens the pop-up again for the same dictation, where the owner left it.
    pub fn bring_back(&self) {
        self.parts.panel.focus_view(self.parts.text_box.input());
        self.parts.panel.bring_back();
    }

    /// Whether the pop-up can be dragged at this point of its window.
    #[must_use]
    pub fn is_handle(&self, point: NSPoint) -> bool {
        self.parts.panel.is_handle(point)
    }

    /// Closes the pop-up and empties it; the next text rendered starts afresh.
    pub fn hide(&self) {
        self.parts.text_box.end_composing();
        self.parts.listen.end_tip();
        self.parts.panel.hide();
        self.parts.waveform.set(Motion::Hidden);
        self.parts.text_box.set_text("");
        self.parts.shown.replace(None);
    }

    /// Whether the pop-up has the keyboard.
    #[must_use]
    pub fn has_keyboard(&self) -> bool {
        self.parts.panel.has_keyboard()
    }

    /// Gives the open pop-up the keyboard again.
    pub fn focus(&self) {
        self.parts.panel.focus();
    }

    /// Shows a dictation. Why one failed is not shown unless `notice` says it.
    ///
    /// Once the text is finished the owner may be editing it, so from then on `text` is ignored
    /// until the pop-up has been hidden or listens again.
    pub fn render(&self, stage: &Stage, text: &str, notice: Option<&Notice>) {
        self.parts.render(stage, text, notice);
    }

    /// Shows whether the text is being read aloud.
    pub fn set_reading(&self, reading: bool) {
        listen_button(&self.parts.listen, reading);
    }

    /// Offers these microphones and shows the one in use.
    pub fn set_microphones(&self, devices: &Devices, chosen: Option<&Device>) {
        self.parts.microphones.set(devices, chosen);
        self.parts.panel.fit();
    }

    /// Offers these languages to switch between, or none.
    pub fn set_languages(&self, languages: Option<&Switcher>) {
        self.parts.languages.set(languages);
        self.parts.panel.fit();
    }
}

struct Parts {
    panel: Panel,
    status_icon: Retained<NSImageView>,
    status_label: Retained<NSTextField>,
    languages: LanguageMenu,
    microphones: MicrophoneMenu,
    text_box: TextBox,
    /// Behind the text once it can be edited, so that it looks like a field.
    field: Retained<NSBox>,
    notice: NoticeView,
    /// Where the buttons are once there is something to insert.
    waveform: Waveform,
    buttons: [Retained<NSButton>; 2],
    listen: IconButton,
    hint: Retained<NSTextField>,
    // The buttons hold their target weakly.
    _target: Retained<ButtonTarget>,
    on_event: Box<dyn Fn(Event)>,
    on_command: Box<dyn Fn(Command)>,
    /// The stage rendered last; `None` until the first render after opening.
    shown: RefCell<Option<Stage>>,
}

impl Parts {
    fn new(
        mtm: MainThreadMarker,
        this: &Weak<Self>,
        level: Level,
        on_event: Box<dyn Fn(Event)>,
        on_action: impl Fn(NoticeAction) + 'static,
        on_menu: impl Fn(Menu) + 'static,
        on_command: Box<dyn Fn(Command)>,
    ) -> Self {
        let status_icon = NSImageView::new(mtm);
        let status_label = NSTextField::labelWithString(ns_string!(""), mtm);
        // SAFETY: the constant is a number that AppKit provides.
        let weight = unsafe { NSFontWeightMedium };
        status_label.setFont(Some(&NSFont::systemFontOfSize_weight(
            NSFont::systemFontSize(),
            weight,
        )));
        let logo = logo::tile(mtm, logo::SIDE);
        let status_row = line(mtm, &[&logo, &status_icon, &status_label]);
        // The icon belongs to the words, and not to the logo.
        status_row.setCustomSpacing_afterView(12.0, &logo);
        status_row.setCustomSpacing_afterView(5.0, &status_icon);
        let on_menu = Rc::new(on_menu);
        let languages = LanguageMenu::new(mtm, {
            let on_menu = Rc::clone(&on_menu);
            move |value| on_menu(Menu::Language(value))
        });
        let microphones = MicrophoneMenu::new(mtm, move |event| on_menu(Menu::Microphone(event)));
        status_row.addView_inGravity(languages.view(), NSStackViewGravity::Trailing);
        status_row.addView_inGravity(microphones.view(), NSStackViewGravity::Trailing);

        let text_box = TextBox::new(mtm, MAX_LINES, "Dictated text", {
            let this = this.clone();
            move || {
                if let Some(parts) = this.upgrade() {
                    parts.edited();
                }
            }
        });
        let notice = NoticeView::new(mtm, on_action);

        let target = ButtonTarget::new(mtm, this.clone());
        let insert = button(mtm, "Insert", &target, sel!(insert:));
        // Only looks like the default button: a real one would answer Enter itself.
        insert.setBezelColor(Some(&NSColor::controlAccentColor()));
        let copy = button(mtm, "Copy", &target, sel!(copyText:));
        let hint = NSTextField::labelWithString(ns_string!(""), mtm);
        hint.setFont(Some(&NSFont::systemFontOfSize(
            NSFont::smallSystemFontSize(),
        )));
        hint.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let waveform = Waveform::new(mtm, level);
        let listen = IconButton::new(mtm, Side::Above, {
            let this = this.clone();
            move || {
                if let Some(parts) = this.upgrade() {
                    (parts.on_event)(Event::Listen);
                }
            }
        });
        listen_button(&listen, false);
        let bottom_row = line(mtm, &[waveform.view(), &insert, &copy, listen.view()]);
        bottom_row.addView_inGravity(&hint, NSStackViewGravity::Trailing);

        let rows = [&status_row, text_box.view(), notice.view(), &bottom_row];
        let content = full_rows(mtm, &rows);
        let field = field_behind(mtm, text_box.view(), &content);
        let panel = Panel::new(mtm, &content, {
            let this = this.clone();
            move |press| this.upgrade().is_some_and(|parts| parts.key(press))
        });

        Self {
            panel,
            status_icon,
            status_label,
            languages,
            microphones,
            text_box,
            field,
            notice,
            waveform,
            buttons: [insert, copy],
            listen,
            hint,
            _target: target,
            on_event,
            on_command,
            shown: RefCell::new(None),
        }
    }

    fn render(&self, stage: &Stage, text: &str, notice: Option<&Notice>) {
        let update = text_update(
            self.shown.borrow().as_ref().map(Stage::state),
            stage.state(),
        );
        if self.shown.borrow().as_ref() != Some(stage) {
            self.show_status(stage);
            self.waveform.set(motion(stage));
            self.shown.replace(Some(stage.clone()));
        }
        self.notice.set(notice);

        match update {
            TextUpdate::Follow => {
                self.text_box.set_editable(false);
                // Unchanged text stays where the owner has scrolled it.
                if self.text_box.text() != text {
                    self.text_box.set_text(text);
                    self.panel.fit();
                    self.text_box.scroll_to_end();
                }
            }
            TextUpdate::HandOver => {
                self.text_box.set_text(text);
                // An earlier dictation may have ended with this same text.
                self.text_box.forget_edits();
                self.text_box.set_editable(true);
                // Not selected: a stray key would replace all of it.
                self.text_box.place_cursor_at_end();
            }
            TextUpdate::Keep => {}
        }
        self.field.setHidden(!self.text_box.is_editable());
        self.show_choices();
        self.panel.fit();
    }

    fn show_status(&self, stage: &Stage) {
        let (name, color) = status_symbol(stage);
        let words = status(stage);
        self.status_icon.setImage(symbol(name, words).as_deref());
        self.status_icon.setContentTintColor(Some(&color));
        self.status_label.setStringValue(&NSString::from_str(words));
    }

    /// Shows the hint and buttons that fit the state and whether there is text.
    fn show_choices(&self) {
        let shown = self.shown.borrow();
        let Some(state) = shown.as_ref().map(Stage::state) else {
            return;
        };
        let empty = self.text_box.is_empty();
        self.hint
            .setStringValue(&NSString::from_str(hint(state, empty)));
        for button in &self.buttons {
            button.setHidden(!has_buttons(state, empty));
        }
        let readable = !empty && has_buttons(state, empty);
        self.listen.view().setHidden(!readable);
    }

    fn edited(&self) {
        self.show_choices();
        self.text_box.fit();
        self.panel.fit();
        self.text_box.scroll_to_cursor();
        (self.on_event)(Event::Edited(self.text_box.text()));
    }

    /// Acts on a key press, and says whether it did.
    fn key(&self, press: KeyPress) -> bool {
        let composing = self.text_box.is_composing();
        match key_action(press.key, press.modifiers, press.repeat, composing) {
            KeyAction::Enter { repeat } => (self.on_event)(Event::Enter { repeat }),
            KeyAction::NewLine => self.text_box.add_line(),
            KeyAction::Copy => self.copy(),
            KeyAction::Escape => (self.on_event)(Event::Escape),
            KeyAction::Run(command) => (self.on_command)(command),
            KeyAction::Swap => return false,
            KeyAction::PassThrough => {
                let Some(command) = edit_command(press.key, press.modifiers) else {
                    return false;
                };
                self.text_box.edit(command);
            }
        }
        true
    }

    fn copy(&self) {
        (self.on_event)(Event::Copy {
            selection: self.text_box.selection(),
        });
    }
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and ButtonTarget does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Weak<Parts>]
    struct ButtonTarget;

    impl ButtonTarget {
        #[unsafe(method(insert:))]
        fn insert(&self, _sender: &NSButton) {
            if let Some(parts) = self.ivars().upgrade() {
                (parts.on_event)(Event::InsertButton);
            }
        }

        #[unsafe(method(copyText:))]
        fn copy_text(&self, _sender: &NSButton) {
            if let Some(parts) = self.ivars().upgrade() {
                parts.copy();
            }
        }
    }
);

impl ButtonTarget {
    fn new(mtm: MainThreadMarker, parts: Weak<Parts>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(parts);
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }
}

fn button(
    mtm: MainThreadMarker,
    title: &str,
    target: &ButtonTarget,
    action: Sel,
) -> Retained<NSButton> {
    let title = NSString::from_str(title);
    // SAFETY: `target` implements the actions passed here, each taking the sender, and `Parts`
    // keeps it as long as the buttons.
    unsafe { NSButton::buttonWithTitle_target_action(&title, Some(target), Some(action), mtm) }
}

/// Full-width rows below each other, with a margin around them.
fn full_rows(mtm: MainThreadMarker, rows: &[&NSView]) -> Retained<NSStackView> {
    let column = column(mtm, rows);
    column.setSpacing(10.0);
    column.setEdgeInsets(NSEdgeInsets {
        top: MARGIN,
        left: MARGIN,
        bottom: MARGIN,
        right: MARGIN,
    });
    for row in rows {
        row.widthAnchor()
            .constraintEqualToConstant(WIDTH - 2.0 * MARGIN)
            .setActive(true);
    }
    column
}

/// A hidden field around the text. It takes no room, so that showing it moves nothing.
fn field_behind(mtm: MainThreadMarker, text: &NSView, content: &NSStackView) -> Retained<NSBox> {
    let field = rounded(mtm, FIELD_RADIUS);
    field.setBorderWidth(0.0);
    field.setFillColor(&shade(FIELD_SHADE));
    field.setHidden(true);
    field.setTranslatesAutoresizingMaskIntoConstraints(false);
    content.addSubview_positioned_relativeTo(&field, NSWindowOrderingMode::Below, None);
    let (x, y) = FIELD_MARGIN;
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        field
            .topAnchor()
            .constraintEqualToAnchor_constant(&text.topAnchor(), -y),
        field
            .bottomAnchor()
            .constraintEqualToAnchor_constant(&text.bottomAnchor(), y),
        field
            .leadingAnchor()
            .constraintEqualToAnchor_constant(&text.leadingAnchor(), -x),
        field
            .trailingAnchor()
            .constraintEqualToAnchor_constant(&text.trailingAnchor(), x),
    ]));
    field
}

/// What a render does to the text box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextUpdate {
    /// Show the live text, read-only, with its end in view.
    Follow,
    /// Show the final text with the cursor at its end, and let the owner edit it.
    HandOver,
    /// Leave the box alone: the owner's edits in it are newer than what is rendered.
    Keep,
}

fn text_update(shown: Option<&State>, state: &State) -> TextUpdate {
    match (state, shown) {
        (State::Listening | State::Finishing { .. }, _) => TextUpdate::Follow,
        (State::Closed, _)
        | (State::Finished, Some(State::Finished))
        | (State::Failed(_), Some(State::Failed(_))) => TextUpdate::Keep,
        (State::Finished | State::Failed(_), _) => TextUpdate::HandOver,
    }
}

/// The keys that work in a state, with or without text.
fn hint(state: &State, empty: bool) -> &'static str {
    match state {
        State::Failed(_) if empty => "Esc close",
        State::Listening => "Enter finish · ⌘C copy · Esc cancel",
        State::Finishing { next: Next::Review } => "Enter insert · Esc cancel",
        State::Finishing { next: Next::Insert } => "Inserts when ready · Esc cancel",
        State::Finishing { next: Next::Copy } => "Copies when ready · Esc cancel",
        State::Finished | State::Failed(_) => "Enter insert · ⌘C copy · Esc close",
        State::Closed => "",
    }
}

/// The wave moves only while the microphone is on.
fn motion(stage: &Stage) -> Motion {
    match stage {
        Stage::Starting | Stage::WaitingForPermission | Stage::Running(State::Finishing { .. }) => {
            Motion::Resting
        }
        Stage::Running(State::Listening) => Motion::Moving,
        Stage::Running(State::Finished | State::Failed(_) | State::Closed) => Motion::Hidden,
    }
}

/// The words of the status row.
fn status(stage: &Stage) -> &'static str {
    match stage {
        Stage::Starting => "Starting…",
        Stage::WaitingForPermission => "Waiting for microphone permission",
        Stage::Running(State::Listening) => "Listening",
        Stage::Running(State::Finishing { .. }) => "Finishing…",
        Stage::Running(State::Finished) => "Ready to edit or insert",
        Stage::Running(State::Failed(_)) => "Failed",
        Stage::Running(State::Closed) => "Closed",
    }
}

/// The symbol of the status row and its color.
fn status_symbol(stage: &Stage) -> (&'static str, Retained<NSColor>) {
    match stage {
        Stage::Running(State::Listening) => ("mic.fill", NSColor::systemRedColor()),
        Stage::Starting | Stage::WaitingForPermission | Stage::Running(State::Finishing { .. }) => {
            ("ellipsis.circle", NSColor::secondaryLabelColor())
        }
        Stage::Running(State::Finished) => ("checkmark.circle.fill", NSColor::systemGreenColor()),
        Stage::Running(State::Failed(_)) => ("xmark.circle.fill", NSColor::systemRedColor()),
        Stage::Running(State::Closed) => ("circle", NSColor::secondaryLabelColor()),
    }
}

/// Whether inserting and copying are offered. A failure may leave nothing to insert.
fn has_buttons(state: &State, empty: bool) -> bool {
    match state {
        State::Finished => true,
        State::Failed(_) => !empty,
        State::Listening | State::Finishing { .. } | State::Closed => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{Failure, FailureKind};

    const FINISHING: State = State::Finishing { next: Next::Review };

    fn failed() -> State {
        State::Failed(Failure {
            kind: FailureKind::Connection,
            message: "Connection lost".into(),
        })
    }

    #[test]
    fn hints_name_the_keys_of_each_state() {
        let finishing = |next| hint(&State::Finishing { next }, false);
        assert_eq!(
            hint(&State::Listening, true),
            "Enter finish · ⌘C copy · Esc cancel"
        );
        assert_eq!(finishing(Next::Review), "Enter insert · Esc cancel");
        assert_eq!(finishing(Next::Insert), "Inserts when ready · Esc cancel");
        assert_eq!(finishing(Next::Copy), "Copies when ready · Esc cancel");
        for state in [State::Finished, failed()] {
            assert_eq!(hint(&state, false), "Enter insert · ⌘C copy · Esc close");
        }
    }

    #[test]
    fn every_stage_is_named_in_words() {
        for (stage, words) in [
            (Stage::Starting, "Starting…"),
            (
                Stage::WaitingForPermission,
                "Waiting for microphone permission",
            ),
            (Stage::Running(State::Listening), "Listening"),
            (Stage::Running(FINISHING), "Finishing…"),
            (Stage::Running(State::Finished), "Ready to edit or insert"),
            (Stage::Running(failed()), "Failed"),
        ] {
            assert_eq!(status(&stage), words);
        }
    }

    #[test]
    fn only_listening_shows_the_red_microphone() {
        assert_eq!(
            status_symbol(&Stage::Running(State::Listening)).0,
            "mic.fill"
        );
        for stage in [Stage::Starting, Stage::WaitingForPermission] {
            assert_eq!(status_symbol(&stage).0, "ellipsis.circle");
        }
    }

    #[test]
    fn insert_and_copy_are_offered_once_the_text_is_final() {
        assert!(has_buttons(&State::Finished, false));
        assert!(has_buttons(&failed(), false));
        assert!(!has_buttons(&State::Listening, false));
        assert!(!has_buttons(&FINISHING, false));
    }

    #[test]
    fn a_failure_without_text_can_only_be_closed() {
        assert_eq!(hint(&failed(), true), "Esc close");
        assert!(!has_buttons(&failed(), true));
    }

    #[test]
    fn live_text_is_followed() {
        for shown in [None, Some(&State::Listening), Some(&State::Finished)] {
            assert_eq!(text_update(shown, &State::Listening), TextUpdate::Follow);
            assert_eq!(text_update(shown, &FINISHING), TextUpdate::Follow);
        }
    }

    #[test]
    fn text_is_handed_over_on_entering_finished_or_failed() {
        for shown in [None, Some(&State::Listening), Some(&FINISHING)] {
            for state in [State::Finished, failed()] {
                assert_eq!(text_update(shown, &state), TextUpdate::HandOver);
            }
        }
    }

    #[test]
    fn later_renders_leave_the_owners_text_alone() {
        for state in [State::Finished, failed()] {
            assert_eq!(text_update(Some(&state), &state), TextUpdate::Keep);
        }
    }

    #[test]
    fn closing_leaves_the_text_alone() {
        assert_eq!(
            text_update(Some(&State::Finished), &State::Closed),
            TextUpdate::Keep
        );
    }
}
