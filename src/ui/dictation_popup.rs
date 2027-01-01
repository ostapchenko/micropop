//! The pop-up that shows a dictation.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSBox, NSLayoutConstraint, NSStackView, NSView, NSWindowOrderingMode};
use objc2_foundation::{NSArray, NSPoint};

use super::components::button::{Button, Face, IconButton, listen_button};
use super::components::color::{Ink, shade};
use super::components::icon::Icon;
use super::components::label::Label;
use super::components::layout::{add_trailing, full_rows, line, rounded};
use super::components::logo;
use super::components::notice::NoticeView;
use super::components::panel::Panel;
use super::components::text_box::TextBox;
use super::components::tip::Side;
use super::components::voice_bar::{self, Listening, VoiceBar};
use super::keys::{KeyAction, KeyPress, edit_command, key_action};
use super::language_menu::LanguageMenu;
use super::menu_bar::Command;
use super::microphone_menu::MicrophoneMenu;
use crate::debug::debug_name_only;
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

    /// What the microphone is doing.
    fn listening(&self) -> Listening {
        match self {
            Self::Starting => Listening::Starting,
            Self::WaitingForPermission => Listening::WaitingForPermission,
            Self::Running(State::Listening) => Listening::On,
            Self::Running(State::Finishing { .. }) => Listening::Finishing,
            Self::Running(State::Finished | State::Failed(_) | State::Closed) => Listening::Off,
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

debug_name_only!(DictationPopup);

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
        self.parts.voice.rest();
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
    status_icon: Icon,
    status_label: Label,
    languages: LanguageMenu,
    microphones: MicrophoneMenu,
    text_box: TextBox,
    /// Behind the text once it can be edited, so that it looks like a field.
    field: Retained<NSBox>,
    notice: NoticeView,
    /// Where the buttons are once there is something to insert.
    voice: VoiceBar,
    buttons: [Button; 2],
    listen: IconButton,
    hint: Label,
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
        let status_icon = Icon::new(mtm, Ink::Strong);
        let status_label = Label::status(mtm);
        let logo = logo::tile(mtm, logo::SIDE);
        let status_row = line(mtm, &[&logo, status_icon.view(), status_label.view()]);
        // The icon belongs to the words, and not to the logo.
        status_row.setCustomSpacing_afterView(12.0, &logo);
        status_row.setCustomSpacing_afterView(5.0, status_icon.view());
        let on_menu = Rc::new(on_menu);
        let languages = LanguageMenu::new(mtm, {
            let on_menu = Rc::clone(&on_menu);
            move |value| on_menu(Menu::Language(value))
        });
        let microphones = MicrophoneMenu::new(mtm, move |event| on_menu(Menu::Microphone(event)));
        add_trailing(&status_row, &[languages.view(), microphones.view()]);

        let text_box = TextBox::new(mtm, MAX_LINES, "Dictated text", {
            let this = Weak::clone(this);
            move || {
                if let Some(parts) = this.upgrade() {
                    parts.edited();
                }
            }
        });
        let notice = NoticeView::new(mtm, on_action);

        let on_click = |act: fn(&Self)| {
            let this = Weak::clone(this);
            move || {
                if let Some(parts) = this.upgrade() {
                    act(&parts);
                }
            }
        };
        let insert = Button::new(mtm, on_click(|parts| parts.report(Event::InsertButton)))
            .with(Face::new("Insert", "text.insert"))
            .prominent();
        let copy = Button::new(mtm, on_click(Self::copy)).with(Face::new("Copy", "doc.on.doc"));
        let hint = Label::small(mtm);
        let finish = on_click(|parts| parts.report(Event::Enter { repeat: false }));
        let voice = VoiceBar::new(mtm, level, finish).without_words();
        let listen = on_click(|parts| parts.report(Event::Listen));
        let listen = IconButton::new(mtm, Side::Above, listen).bordered();
        listen_button(&listen, false);
        let bottom_row = line(
            mtm,
            &[voice.view(), insert.view(), copy.view(), listen.view()],
        );
        add_trailing(&bottom_row, &[hint.view()]);

        let rows = [&status_row, text_box.view(), notice.view(), &bottom_row];
        let content = full_rows(mtm, &rows, WIDTH, MARGIN);
        let field = field_behind(mtm, text_box.view(), &content);
        let panel = Panel::new(mtm, &content, {
            let this = Weak::clone(this);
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
            voice,
            buttons: [insert, copy],
            listen,
            hint,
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
            self.microphones.set_wanted(has_microphones(stage));
            let listening = stage.listening();
            self.voice.set(listening);
            self.voice.view().setHidden(listening == Listening::Off);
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
        let words = status(stage);
        let icon = status_symbol(stage);
        // While it listens, the microphone beside the wave says it.
        self.status_icon.view().setHidden(icon.is_none());
        if let Some(name) = icon {
            self.status_icon.set(name, words);
        }
        self.status_label.set(words);
    }

    /// Shows the hint and buttons that fit the state and whether there is text.
    fn show_choices(&self) {
        let shown = self.shown.borrow();
        let Some(state) = shown.as_ref().map(Stage::state) else {
            return;
        };
        let empty = self.text_box.is_empty();
        self.hint.set(hint(state, empty));
        for button in &self.buttons {
            button.view().setHidden(!has_buttons(state, empty));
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

    fn report(&self, event: Event) {
        (self.on_event)(event);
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

/// A hidden field around the text. It takes no room, so that showing it moves nothing.
fn field_behind(mtm: MainThreadMarker, text: &NSView, content: &NSStackView) -> Retained<NSBox> {
    let field = rounded(mtm, FIELD_RADIUS, &shade(FIELD_SHADE));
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

/// Whether the microphone can be chosen. The status needs the room otherwise.
fn has_microphones(stage: &Stage) -> bool {
    !matches!(
        stage,
        Stage::WaitingForPermission | Stage::Running(State::Finished)
    )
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

/// The words of the status row.
fn status(stage: &Stage) -> &'static str {
    match stage {
        Stage::Running(State::Finished) => "Ready to edit or insert",
        Stage::Running(State::Failed(_)) => "Failed",
        Stage::Running(State::Closed) => "Closed",
        live => voice_bar::status(live.listening()),
    }
}

/// The symbol of the status row, once the microphone is off.
fn status_symbol(stage: &Stage) -> Option<&'static str> {
    match stage {
        Stage::Running(State::Finished) => Some("checkmark.circle.fill"),
        Stage::Running(State::Failed(_)) => Some("xmark.circle.fill"),
        _ => None,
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
    fn a_dictation_has_a_voice_bar_or_a_symbol_but_never_both() {
        for stage in [
            Stage::Starting,
            Stage::WaitingForPermission,
            Stage::Running(State::Listening),
            Stage::Running(FINISHING),
            Stage::Running(State::Finished),
            Stage::Running(failed()),
        ] {
            let has_bar = stage.listening() != Listening::Off;
            assert_ne!(has_bar, status_symbol(&stage).is_some(), "{stage:?}");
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
