//! The pop-up that shows a prompt in use.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Instant;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSButton, NSLayoutAttribute, NSLayoutConstraint, NSScrollView, NSStackView, NSView,
};
use objc2_foundation::{NSArray, NSInteger, NSPoint, NSRect, NSSize};

use super::components::button::{Button, Face, IconButton, listen_button};
use super::components::color::{Ink, shade};
use super::components::label::Label;
use super::components::layout::{
    TopDown, add_trailing, column, fill, full_rows, line, rounded, scrolling, set_height, set_width,
};
use super::components::logo;
use super::components::motion::{Ticker, after, fade_in, is_reduced, typed_further};
use super::components::notice::NoticeView;
use super::components::panel::Panel;
use super::components::text_box::TextBox;
use super::components::tip::Side;
use super::components::voice_bar::VoiceBar;
use super::components::waiting::Waiting;
use super::keys::{EditCommand, KeyAction, KeyPress, edit_command, key_action};
use super::menu_bar::Command;
use crate::debug::debug_name_only;
use crate::level::Level;
use crate::notice::{Notice, NoticeAction};
use crate::prompting::{Cursor, Event, Prompting, Selected};
use crate::text::Role;

pub use super::components::voice_bar::Listening;

const WIDTH: f64 = 560.0;
const MARGIN: f64 = 16.0;
const INNER_WIDTH: f64 = WIDTH - 2.0 * MARGIN;
const MAX_LINES: usize = 10;
/// The part of the screen's height the pop-up may take.
const SCREEN_PART: f64 = 0.6;
/// What is left of the messages however little room there is.
const SMALLEST_TRANSCRIPT: f64 = 80.0;
/// How close to its end the transcript counts as being there.
const NEAR_END: f64 = 24.0;
/// Answers stop short of the right edge, which belongs to the owner.
const ANSWER_WIDTH: f64 = INNER_WIDTH - 40.0;
/// The widest text in the owner's bubble, and the space around it.
const BUBBLE_WIDTH: f64 = 380.0;
const BUBBLE_PADDING: NSSize = NSSize::new(12.0, 8.0);
const BUBBLE_RADIUS: f64 = 16.0;
/// How strong the shade of the bubble and of the text box is.
const BUBBLE_SHADE: f64 = 0.11;
const BOX_SHADE: f64 = 0.06;
/// The space inside the frame of the text box, and the room for its buttons.
const BOX_PADDING: f64 = 12.0;
const BUTTON: f64 = 28.0;
const LINE: f64 = 18.0;
/// The size of the symbol that sends.
const SEND_SYMBOL: f64 = 17.0;
/// Seconds for which a click on Copy is confirmed.
const CONFIRMED: f64 = 1.2;

/// What the pop-up shows.
pub struct Scene<'a> {
    /// The name of the prompt.
    pub title: &'a str,
    /// The prompt in use.
    pub prompting: &'a Prompting,
    /// What the microphone is doing.
    pub listening: Listening,
}

debug_name_only!(Scene<'_>);

/// The pop-up of a prompt. It shows what it is given and reports what the owner does.
pub struct PromptingPopup {
    parts: Rc<Parts>,
}

debug_name_only!(PromptingPopup);

impl PromptingPopup {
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
                    Box::new(on_command),
                )
            }),
        }
    }

    /// Opens the pop-up on the screen with the mouse pointer, ready for typing.
    pub fn show(&self) {
        self.parts.focus_draft();
        self.parts.panel.show();
        // Only now is it known how high this screen is.
        self.parts.fit(true);
    }

    /// Opens the pop-up again for the same prompt, where the owner left it.
    pub fn bring_back(&self) {
        self.parts.panel.bring_back();
    }

    /// Closes the pop-up and empties it; the next render fills it again.
    pub fn hide(&self) {
        self.parts.draft.end_composing();
        self.parts.panel.hide();
        self.parts.clear();
    }

    /// Gives the open pop-up the keyboard again.
    pub fn focus(&self) {
        self.parts.panel.focus();
    }

    /// Shows that the message at this place is being read aloud, or none.
    pub fn set_reading(&self, place: Option<usize>) {
        for (row, message) in self.parts.rows.borrow().iter().enumerate() {
            listen_button(&message.listen, place == Some(row));
        }
    }

    /// Whether the pop-up has the keyboard.
    #[must_use]
    pub fn has_keyboard(&self) -> bool {
        self.parts.panel.has_keyboard()
    }

    /// The text box as it is now.
    #[must_use]
    pub fn cursor(&self) -> Cursor {
        self.parts.draft.cursor()
    }

    /// Whether the pop-up can be dragged at this point of its window.
    #[must_use]
    pub fn is_handle(&self, point: NSPoint) -> bool {
        self.parts.panel.is_handle(point)
    }

    /// Shows a prompt. Where the owner can type, what they typed is newer and stays.
    pub fn render(&self, scene: &Scene<'_>, notice: Option<&Notice>) {
        self.parts.render(scene, notice);
    }
}

/// Where the keyboard is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Draft,
    /// The message at this place.
    Message(usize),
}

struct Row {
    role: Role,
    view: Retained<NSView>,
    text: TextBox,
    /// The width of the text, for a bubble that fits it.
    width: Retained<NSLayoutConstraint>,
    /// What can be done with an answer.
    actions: Retained<NSStackView>,
    copy: Rc<IconButton>,
    insert: IconButton,
    listen: IconButton,
    edit: IconButton,
    incomplete: Label,
    /// Whether it is the answer that can be edited and inserted.
    editable: Cell<bool>,
    /// Whether it is being edited, and so shows its Markdown.
    editing: Cell<bool>,
    /// The text on screen as it was written. What is seen of an answer is without its marks.
    shown: RefCell<String>,
    /// What the row is to show, once all of it has been typed out.
    wanted: RefCell<Wanted>,
    /// Whether the text is still being typed out.
    typing: Cell<bool>,
    /// When to type on. Drawing a long answer takes a while, and must not take all the time.
    rests_until: Cell<Option<Instant>>,
}

/// What a row is to show.
#[derive(Debug, Clone, Default)]
struct Wanted {
    text: String,
    complete: bool,
    editable: bool,
    /// Whether more of it is on its way.
    coming: bool,
}

struct Parts {
    mtm: MainThreadMarker,
    this: Weak<Self>,
    panel: Panel,
    content: Retained<NSStackView>,
    title: Label,
    transcript: Retained<NSScrollView>,
    transcript_height: Retained<NSLayoutConstraint>,
    page: Retained<TopDown>,
    messages: Retained<NSStackView>,
    rows: RefCell<Vec<Row>>,
    /// Types out an answer, which arrives in uneven pieces.
    typist: Ticker,
    /// The last of the messages: the answer on its way.
    waiting: Waiting,
    draft: TextBox,
    send: IconButton,
    notice: NoticeView,
    voice: VoiceBar,
    retry: Button,
    hint: Label,
    on_event: Box<dyn Fn(Event)>,
    on_command: Box<dyn Fn(Command)>,
    /// The [`Prompting::draft_changes`] shown; 0 for none.
    draft_shown: Cell<u64>,
    /// What decides the hint, apart from whether there is text.
    situation: Cell<Situation>,
}

/// What the keys depend on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Situation {
    listening: bool,
    answering: bool,
    has_answer: bool,
}

impl Parts {
    fn new(
        mtm: MainThreadMarker,
        this: &Weak<Self>,
        level: Level,
        on_event: Box<dyn Fn(Event)>,
        on_action: impl Fn(NoticeAction) + 'static,
        on_command: Box<dyn Fn(Command)>,
    ) -> Self {
        let title = Label::small_title(mtm);
        let title_row = line(mtm, &[&logo::tile(mtm, logo::SIDE), title.view()]);

        let messages = column(mtm, &[]);
        messages.setSpacing(18.0);
        let page = TopDown::around(mtm, &messages);
        let (transcript, transcript_height) = scrolled(mtm, &page);

        let waiting = Waiting::new(mtm);
        waiting.view().setHidden(true);
        messages.addArrangedSubview(waiting.view());

        let draft = TextBox::new(mtm, MAX_LINES, "Message", {
            let this = Weak::clone(this);
            move || with(&this, Self::draft_edited)
        });
        let icon = |act: fn(&Self)| {
            let this = Weak::clone(this);
            IconButton::new(mtm, Side::Above, move || with(&this, act))
        };
        let send = icon(Self::send_or_stop).sized(BUTTON, LINE, SEND_SYMBOL);
        let input_row = input_box(mtm, draft.view(), send.view());

        let notice = NoticeView::new(mtm, on_action);
        let voice = VoiceBar::new(mtm, level, {
            let this = Weak::clone(this);
            move || {
                with(&this, |parts| {
                    parts.report(Event::Microphone(parts.draft.cursor()));
                });
            }
        });
        let retry = Button::new(mtm, {
            let this = Weak::clone(this);
            move || with(&this, |parts| parts.report(Event::Retry))
        })
        .with(Face::new("Try Again", "arrow.clockwise"));
        let hint = Label::small(mtm);
        let bottom_row = line(mtm, &[voice.view(), retry.view()]);
        add_trailing(&bottom_row, &[hint.view()]);

        let content = full_rows(
            mtm,
            &[
                &title_row,
                &transcript,
                &input_row,
                notice.view(),
                &bottom_row,
            ],
            WIDTH,
            MARGIN,
        );
        let panel = Panel::for_reading(mtm, &content, {
            let this = Weak::clone(this);
            move |press| this.upgrade().is_some_and(|parts| parts.key(press))
        });

        Self {
            mtm,
            this: Weak::clone(this),
            panel,
            content,
            title,
            transcript,
            transcript_height,
            page,
            messages,
            rows: RefCell::default(),
            typist: Ticker::default(),
            waiting,
            draft,
            send,
            notice,
            voice,
            retry,
            hint,
            on_event,
            on_command,
            draft_shown: Cell::new(0),
            situation: Cell::default(),
        }
    }

    fn report(&self, event: Event) {
        (self.on_event)(event);
    }

    /// The round button: what Enter does in the text box, or Escape while an answer arrives.
    fn send_or_stop(&self) {
        self.report(if self.situation.get().answering {
            Event::Escape
        } else {
            Event::Enter {
                repeat: false,
                in_answer: false,
            }
        });
    }

    fn focus_draft(&self) {
        self.panel.focus_view(self.draft.input());
    }

    fn clear(&self) {
        for row in self.rows.take() {
            row.view.removeFromSuperview();
            // AppKit keeps text views for a while after they are gone.
            row.text.set_text("");
        }
        self.draft.set_text("");
        self.draft_shown.set(0);
        self.voice.rest();
        self.waiting.set(false);
        self.typist.stop();
        self.send.end_tip();
    }

    fn render(&self, scene: &Scene<'_>, notice: Option<&Notice>) {
        let prompting = scene.prompting;
        let at_end = self.is_at_end();
        self.title.set(scene.title);
        let grown = self.render_messages(prompting);
        self.render_draft(prompting, scene.listening);
        self.notice.set(notice);

        self.situation.set(Situation {
            listening: scene.listening != Listening::Off,
            answering: prompting.is_answering(),
            has_answer: prompting.latest_answer().is_some(),
        });
        self.voice.set(scene.listening);
        self.retry.view().setHidden(!prompting.can_retry());
        self.show_choices();
        self.fit(at_end || grown);
    }

    /// Brings the rows in line with the messages. Returns whether there are more of them.
    fn render_messages(&self, prompting: &Prompting) -> bool {
        let messages = prompting.messages();
        let mut rows = self.rows.borrow_mut();
        while rows.len() > messages.len() {
            if let Some(row) = rows.pop() {
                row.view.removeFromSuperview();
            }
        }
        let before = rows.len();
        // One from History appears at once.
        let one_more = before + 1 == messages.len();
        for (place, message) in messages.iter().enumerate() {
            if rows.len() == place {
                let row = self.row(place, message.role);
                // The dots stay last.
                let end = NSInteger::try_from(place).unwrap_or(0);
                self.messages.insertArrangedSubview_atIndex(&row.view, end);
                if one_more {
                    fade_in(&row.view);
                }
                rows.push(row);
            }
            if let Some(row) = rows.get(place) {
                let last = place + 1 == messages.len();
                let coming = last && prompting.is_answering();
                row.render(Wanted {
                    text: message.text.clone(),
                    complete: message.complete,
                    editable: prompting.latest_answer() == Some(place),
                    coming,
                });
            }
        }
        if rows.iter().any(|row| row.typing.get()) && !self.typist.is_running() {
            let this = Weak::clone(&self.this);
            self.typist
                .start(self.mtm, move || with(&this, Self::type_on));
        }
        let none = messages.is_empty();
        self.transcript.setHidden(none);
        self.draft.set_placeholder(if none {
            "Write a message"
        } else {
            "Write a follow-up"
        });
        let waiting = prompting.is_answering();
        self.waiting.set(waiting);
        self.waiting.view().setHidden(!waiting);
        if rows.len() != before {
            // The messages move away from under the mouse.
            rows.iter().for_each(Row::end_tips);
        }
        rows.len() > before
    }

    /// Types a little more of the answers that are not all there yet.
    fn type_on(&self) {
        let at_end = self.is_at_end();
        let mut typing = false;
        for row in &*self.rows.borrow() {
            row.type_on();
            typing |= row.typing.get() && row.is_behind();
        }
        if !typing {
            // The next piece starts it again.
            self.typist.stop();
        }
        self.fit(at_end);
    }

    fn row(&self, place: usize, role: Role) -> Row {
        let mtm = self.mtm;
        let description = match role {
            Role::User => "Your message",
            Role::Assistant => "Answer",
        };
        let text = TextBox::unlimited(mtm, description, {
            let this = Weak::clone(&self.this);
            move || with(&this, |parts| parts.answer_edited(place))
        });
        text.set_editable(false);
        let width = text
            .view()
            .widthAnchor()
            .constraintEqualToConstant(ANSWER_WIDTH);
        width.setActive(true);

        let copy = Rc::new(IconButton::new(mtm, Side::AfterLine, {
            let this = Weak::clone(&self.this);
            move || with(&this, |parts| parts.copy_message(place))
        }));
        let insert = IconButton::new(mtm, Side::AfterLine, {
            let this = Weak::clone(&self.this);
            move || {
                with(&this, |parts| {
                    parts.report(Event::Enter {
                        repeat: false,
                        in_answer: true,
                    });
                });
            }
        });
        let listen = IconButton::new(mtm, Side::AfterLine, {
            let this = Weak::clone(&self.this);
            move || with(&this, |parts| parts.report(Event::Listen(place)))
        });
        listen_button(&listen, false);
        copy.set(COPY.0, COPY.1, "", Ink::Plain);
        insert.set("text.insert", "Insert into the app", "↩", Ink::Plain);
        let edit = IconButton::new(mtm, Side::AfterLine, {
            let this = Weak::clone(&self.this);
            move || with(&this, |parts| parts.toggle_editing(place))
        });
        edit_button(&edit, false);
        let incomplete = Label::small(mtm);
        incomplete.set("Incomplete");
        let actions = line(
            mtm,
            &[
                copy.view(),
                listen.view(),
                edit.view(),
                insert.view(),
                incomplete.view(),
            ],
        );
        actions.setSpacing(12.0);
        for button in [copy.view(), listen.view(), edit.view(), insert.view()] {
            set_height(button, LINE);
        }

        let view = match role {
            Role::User => bubble(mtm, text.view()),
            Role::Assistant => answer(mtm, text.view(), &actions),
        };
        Row {
            role,
            view,
            text,
            width,
            actions,
            copy,
            insert,
            listen,
            edit,
            incomplete,
            editable: Cell::new(false),
            editing: Cell::new(false),
            shown: RefCell::default(),
            wanted: RefCell::default(),
            typing: Cell::new(false),
            rests_until: Cell::new(None),
        }
    }

    /// Copies an answer, and shows for a moment that it did.
    fn copy_message(&self, place: usize) {
        self.report(Event::CopyMessage(place));
        let Some(copy) = self
            .rows
            .borrow()
            .get(place)
            .map(|row| Rc::clone(&row.copy))
        else {
            return;
        };
        copy.set("checkmark", "Copied", "", Ink::Strong);
        let copy = Rc::downgrade(&copy);
        after(self.mtm, CONFIRMED, move || {
            if let Some(copy) = copy.upgrade() {
                copy.set(COPY.0, COPY.1, "", Ink::Plain);
            }
        });
    }

    fn render_draft(&self, prompting: &Prompting, listening: Listening) {
        let changes = prompting.draft_changes();
        if self.draft_shown.replace(changes) != changes {
            self.draft.end_composing();
            self.draft.set_text(prompting.draft());
            self.draft.forget_edits();
            self.draft.place_cursor(prompting.draft_cursor());
            self.draft.scroll_to_cursor();
        }
        // While listening, the box belongs to the microphone.
        self.draft.set_editable(listening == Listening::Off);
    }

    /// Shows the hint and the round button that fit what can be done now.
    fn show_choices(&self) {
        let blank = self.draft.text().trim().is_empty();
        let situation = self.situation.get();
        self.hint.set(hint(situation, blank));
        let (image, label, key, works) = if situation.answering {
            ("stop.circle.fill", "Stop", "esc", !situation.listening)
        } else {
            let works = !blank && !situation.listening;
            ("arrow.up.circle.fill", "Send", "↩", works)
        };
        let ink = if works { Ink::Strong } else { Ink::Faint };
        self.send.set(image, label, key, ink);
        self.send.view().setEnabled(works);
    }

    fn draft_edited(&self) {
        self.show_choices();
        self.fit(self.is_at_end());
        self.draft.scroll_to_cursor();
        self.report(Event::DraftEdited(self.draft.text()));
    }

    fn answer_edited(&self, place: usize) {
        let text = self.rows.borrow().get(place).map(|row| {
            let text = row.text.text();
            row.shown.replace(text.clone());
            text
        });
        if let Some(text) = text {
            self.fit(false);
            self.report(Event::AnswerEdited(text));
        }
    }

    /// Shows the Markdown of an answer to edit it, or how it looks again.
    fn toggle_editing(&self, place: usize) {
        let editing = {
            let rows = self.rows.borrow();
            let Some(row) = rows.get(place).filter(|row| row.editable.get()) else {
                return;
            };
            row.set_editing(!row.editing.get());
            if row.editing.get() {
                self.panel.focus_view(row.text.input());
                row.text.place_cursor_at_end();
            }
            row.editing.get()
        };
        if !editing {
            self.focus_draft();
        }
        self.fit(true);
    }

    /// The answer that is being edited.
    fn edited(&self) -> Option<usize> {
        self.rows.borrow().iter().position(|row| row.editing.get())
    }

    fn is_at_end(&self) -> bool {
        let shown = self.transcript.documentVisibleRect();
        shown.max().y + NEAR_END >= self.page.frame().size.height
    }

    /// Gives everything the height it needs, and the messages what the screen leaves for them.
    fn fit(&self, to_end: bool) {
        self.content.layoutSubtreeIfNeeded();
        self.draft.fit();
        for row in &*self.rows.borrow() {
            row.text.fit();
        }
        let wanted = self.messages.fittingSize().height.ceil();
        self.transcript_height.setConstant(wanted);
        let too_high = self.content.fittingSize().height - self.panel.screen_height() * SCREEN_PART;
        if too_high > 0.0 {
            let left = (wanted - too_high).floor();
            self.transcript_height
                .setConstant(left.max(SMALLEST_TRANSCRIPT).min(wanted));
        }
        self.panel.fit();
        self.transcript.layoutSubtreeIfNeeded();
        if to_end {
            let end = NSPoint::new(0.0, self.page.frame().size.height - 1.0);
            self.page
                .scrollRectToVisible(NSRect::new(end, NSSize::new(1.0, 1.0)));
        }
    }

    fn focused(&self) -> Focus {
        let rows = self.rows.borrow();
        let place = rows
            .iter()
            .position(|row| self.panel.is_focused(row.text.input()));
        place.map_or(Focus::Draft, Focus::Message)
    }

    /// Runs `f` with the text box that has the keyboard.
    fn with_focused<T>(&self, f: impl FnOnce(&TextBox) -> T) -> T {
        if let Focus::Message(place) = self.focused()
            && let Some(row) = self.rows.borrow().get(place)
        {
            return f(&row.text);
        }
        f(&self.draft)
    }

    /// Acts on a key press, and says whether it did.
    fn key(&self, press: KeyPress) -> bool {
        let composing = self.with_focused(TextBox::is_composing);
        match key_action(press.key, press.modifiers, press.repeat, composing) {
            KeyAction::Enter { repeat } => {
                let in_answer = match self.focused() {
                    Focus::Draft => false,
                    Focus::Message(place) => self
                        .rows
                        .borrow()
                        .get(place)
                        .is_some_and(|row| row.editable.get()),
                };
                self.report(Event::Enter { repeat, in_answer });
            }
            KeyAction::NewLine => self.with_focused(TextBox::add_line),
            KeyAction::Copy => self.copy(),
            KeyAction::Escape => match self.edited() {
                // The edits are kept.
                Some(place) => self.toggle_editing(place),
                None => self.report(Event::Escape),
            },
            KeyAction::Run(command) => (self.on_command)(command),
            KeyAction::Swap => return false,
            KeyAction::PassThrough => {
                let Some(command) = edit_command(press.key, press.modifiers) else {
                    return false;
                };
                let reads = !self.with_focused(TextBox::is_editable);
                if command == EditCommand::Paste && reads {
                    // An older answer was clicked, and the text is meant for the box.
                    self.focus_draft();
                }
                // The edit is reported while the rows are in use, so they are only read there.
                self.with_focused(|text| text.edit(command));
            }
        }
        true
    }

    fn copy(&self) {
        let selection = self.with_focused(TextBox::selection);
        self.report(Event::Copy(match (selection, self.focused()) {
            (None, _) => Selected::Nothing,
            (Some(text), Focus::Draft) => Selected::Draft(text),
            (Some(text), Focus::Message(_)) => Selected::Message(text),
        }));
    }
}

impl Row {
    fn render(&self, wanted: Wanted) {
        // An answer seen from its start is typed out, also what is left of it at its end.
        if self.role == Role::Assistant && wanted.coming && !is_reduced() {
            self.typing.set(true);
        }
        self.wanted.replace(wanted);
        if !(self.typing.get() && self.is_behind()) {
            self.settle();
        }
    }

    /// Whether there is text that has not been typed out.
    fn is_behind(&self) -> bool {
        *self.shown.borrow() != self.wanted.borrow().text
    }

    fn type_on(&self) {
        if !self.typing.get() {
            return;
        }
        let started = Instant::now();
        if self.rests_until.get().is_some_and(|until| started < until) {
            return;
        }
        let next = typed_further(&self.shown.borrow(), &self.wanted.borrow().text).to_owned();
        self.show(&next);
        self.rests_until
            .set(Some(Instant::now() + started.elapsed() * 2));
        if !self.is_behind() {
            self.settle();
        }
    }

    /// Shows this text, an answer as it is meant to look.
    fn show(&self, text: &str) {
        if *self.shown.borrow() == text {
            return;
        }
        self.shown.replace(text.to_owned());
        match self.role {
            Role::User => self.text.follow(text),
            Role::Assistant => self.text.show_markdown(text),
        }
    }

    fn set_editing(&self, editing: bool) {
        self.editing.set(editing);
        edit_button(&self.edit, editing);
        let text = self.shown.borrow();
        if editing {
            self.text.show_source(&text);
        } else {
            self.text.end_composing();
            self.text.show_markdown(&text);
            self.text.forget_edits();
        }
        self.text.set_editable(editing);
    }

    fn end_tips(&self) {
        self.copy.end_tip();
        self.insert.end_tip();
        self.listen.end_tip();
        self.edit.end_tip();
    }

    /// Shows the whole text and what can be done with it.
    fn settle(&self) {
        let wanted = self.wanted.borrow();
        if self.editing.get() && !wanted.editable {
            self.set_editing(false);
        }
        // While the owner edits it, what is on screen is newer.
        if !self.editing.get() {
            self.show(&wanted.text);
        }
        if !wanted.coming {
            self.typing.set(false);
        }
        self.editable.set(wanted.editable);
        if self.role == Role::User {
            let natural = self.text.natural_width();
            self.width.setConstant(natural.min(BUBBLE_WIDTH));
        }
        self.actions.setHidden(wanted.coming);
        self.insert.view().setHidden(!wanted.editable);
        self.edit.view().setHidden(!wanted.editable);
        self.incomplete.view().setHidden(wanted.complete);
    }
}

fn edit_button(button: &IconButton, editing: bool) {
    let (image, label) = if editing {
        ("checkmark", "Done editing")
    } else {
        ("square.and.pencil", "Edit this answer")
    };
    button.set(image, label, "", Ink::Plain);
}

/// The symbol and name of the Copy button.
const COPY: (&str, &str) = ("doc.on.doc", "Copy this answer");

/// The owner's message: on a soft shade, at the right.
fn bubble(mtm: MainThreadMarker, text: &NSView) -> Retained<NSView> {
    let back = rounded(mtm, BUBBLE_RADIUS, &shade(BUBBLE_SHADE));
    let bubble = framed(mtm, &back, text, BUBBLE_PADDING);
    let row = NSView::new(mtm);
    bubble.setTranslatesAutoresizingMaskIntoConstraints(false);
    row.addSubview(&bubble);
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        row.widthAnchor().constraintEqualToConstant(INNER_WIDTH),
        bubble.topAnchor().constraintEqualToAnchor(&row.topAnchor()),
        bubble
            .bottomAnchor()
            .constraintEqualToAnchor(&row.bottomAnchor()),
        bubble
            .trailingAnchor()
            .constraintEqualToAnchor(&row.trailingAnchor()),
    ]));
    row
}

/// An answer: plain text, with what can be done with it below.
fn answer(mtm: MainThreadMarker, text: &NSView, actions: &NSView) -> Retained<NSView> {
    let answer = column(mtm, &[text, actions]);
    answer.setSpacing(8.0);
    Retained::into_super(answer)
}

/// The text box with its buttons, in one frame.
fn input_box(mtm: MainThreadMarker, draft: &NSView, button: &NSButton) -> Retained<NSView> {
    let inner = INNER_WIDTH - 2.0 * BOX_PADDING;
    set_width(draft, inner - BUTTON - 2.0);
    let row = line(mtm, &[draft]);
    row.setSpacing(2.0);
    row.setAlignment(NSLayoutAttribute::Bottom);
    add_trailing(&row, &[button]);
    set_width(&row, inner);
    let back = rounded(mtm, BUBBLE_RADIUS, &shade(BOX_SHADE));
    framed(mtm, &back, &row, NSSize::new(BOX_PADDING, 9.0))
}

/// A view on a background that is larger by this much on every side.
fn framed(
    mtm: MainThreadMarker,
    back: &NSView,
    content: &NSView,
    padding: NSSize,
) -> Retained<NSView> {
    let frame = NSView::new(mtm);
    fill(&frame, back, 0.0, 0.0);
    fill(&frame, content, padding.width, padding.height);
    frame
}

fn with(parts: &Weak<Parts>, f: impl FnOnce(&Parts)) {
    if let Some(parts) = parts.upgrade() {
        f(&parts);
    }
}

/// The messages in a view that scrolls once they are higher than the returned constraint says.
fn scrolled(
    mtm: MainThreadMarker,
    page: &TopDown,
) -> (Retained<NSScrollView>, Retained<NSLayoutConstraint>) {
    let scroll = scrolling(mtm, page);
    let clip = scroll.contentView();
    let height = scroll.heightAnchor().constraintEqualToConstant(0.0);
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        page.topAnchor().constraintEqualToAnchor(&clip.topAnchor()),
        page.leadingAnchor()
            .constraintEqualToAnchor(&clip.leadingAnchor()),
        page.widthAnchor().constraintEqualToConstant(INNER_WIDTH),
        height.clone(),
    ]));
    (scroll, height)
}

/// The keys that work now.
fn hint(situation: Situation, blank: bool) -> &'static str {
    match situation {
        Situation {
            listening: true, ..
        } => "Enter stop · Esc stop",
        Situation {
            answering: true, ..
        } => "Esc stop",
        _ if !blank => "Enter send · Esc close",
        Situation {
            has_answer: true, ..
        } => "Enter insert · ⌘C copy · Esc close",
        _ => "Esc close",
    }
}
