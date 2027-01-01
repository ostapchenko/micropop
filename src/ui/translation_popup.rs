//! The pop-up that shows a translation: the text on the left, and its translation on the right.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use objc2::rc::Retained;
use objc2::{MainThreadMarker, Message as _};
use objc2_app_kit::{
    NSColor, NSLayoutConstraint, NSStackView, NSStackViewGravity, NSTextField, NSView,
};
use objc2_foundation::{NSArray, NSEdgeInsets, NSPoint, NSString};

use super::controls::{IconButton, listen_button, rounded, small_label};
use super::keys::{EditCommand, KeyAction, KeyPress, edit_command, key_action};
use super::listening::{Listening, microphone_button, motion, status};
use super::logo;
use super::menu_bar::Command;
use super::motion::{Ticker, is_reduced, typed_further};
use super::notice::NoticeView;
use super::panel::Panel;
use super::picker::Picker;
use super::text_box::TextBox;
use super::tip::Side as TipSide;
use super::waiting::Waiting;
use super::waveform::{Motion, Waveform};
use super::{column, line, shade};
use crate::draft::Cursor;
use crate::languages;
use crate::level::Level;
use crate::notice::{Notice, NoticeAction};
use crate::translation::{Event, Selected, Side, Translation};

const SIDE_WIDTH: f64 = 350.0;
const WIDTH: f64 = SIDE_WIDTH * 2.0;
/// What is between the edge of the pop-up and its sides.
const MARGIN: f64 = 8.0;
/// The space inside a side.
const PADDING: f64 = 14.0;
const TEXT_WIDTH: f64 = SIDE_WIDTH - 2.0 * PADDING;
/// A little less than the corners of the pop-up, which are around it.
const RADIUS: f64 = 10.0;
/// How strong the shade behind the text to translate is.
const SIDE_SHADE: f64 = 0.06;
/// How many lines there are at least and at most.
const FEWEST_LINES: usize = 8;
const MOST_LINES: usize = 18;
/// The round button between the sides.
const SWAP: f64 = 30.0;
const SWAP_SHADE: f64 = 0.14;
/// The height of the row of symbols below a text.
const SYMBOLS: f64 = 18.0;
/// How much is seen of a translation that is about to be replaced.
const OUTDATED: f64 = 0.45;

/// What the pop-up shows.
pub struct Scene<'a> {
    /// The translation.
    pub translation: &'a Translation,
    /// What the microphone is doing.
    pub listening: Listening,
}

/// The translation pop-up. It shows what it is given and reports what the owner does.
pub struct TranslationPopup {
    parts: Rc<Parts>,
}

impl TranslationPopup {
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
        self.parts.panel.focus_view(self.parts.source.text.input());
        self.parts.fit();
        self.parts.panel.show();
    }

    /// Opens the pop-up again for the same translation, where the owner left it.
    pub fn bring_back(&self) {
        self.parts.panel.bring_back();
    }

    /// Closes the pop-up and empties it; the next render fills it again.
    pub fn hide(&self) {
        self.parts.source.text.end_composing();
        self.parts.panel.hide();
        self.parts.clear();
    }

    /// Gives the open pop-up the keyboard again.
    pub fn focus(&self) {
        self.parts.panel.focus();
    }

    /// Whether the pop-up has the keyboard.
    #[must_use]
    pub fn has_keyboard(&self) -> bool {
        self.parts.panel.has_keyboard()
    }

    /// The text box as it is now.
    #[must_use]
    pub fn cursor(&self) -> Cursor {
        self.parts.source.text.cursor()
    }

    /// Whether the pop-up can be dragged at this point of its window.
    #[must_use]
    pub fn is_handle(&self, point: NSPoint) -> bool {
        self.parts.panel.is_handle(point)
    }

    /// Shows a translation. Where the owner can type, what they typed is newer and stays.
    pub fn render(&self, scene: &Scene<'_>, notice: Option<&Notice>) {
        self.parts.render(scene, notice);
    }

    /// Shows which side is being read aloud, or none.
    pub fn set_reading(&self, side: Option<Side>) {
        listen_button(&self.parts.source.listen, side == Some(Side::Source));
        listen_button(&self.parts.result.listen, side == Some(Side::Result));
    }
}

/// One of the two texts with its language above and its buttons below.
struct Half {
    view: Retained<NSStackView>,
    text: TextBox,
    listen: IconButton,
}

impl Half {
    fn new(
        mtm: MainThreadMarker,
        corner: &[&NSView],
        language: &NSView,
        text: TextBox,
        listen: IconButton,
        buttons: &[&NSView],
    ) -> Self {
        let head = line(mtm, corner);
        head.addView_inGravity(language, NSStackViewGravity::Center);
        let symbols = line(mtm, buttons);
        symbols.setSpacing(14.0);
        symbols
            .heightAnchor()
            .constraintEqualToConstant(SYMBOLS)
            .setActive(true);
        let view = column(mtm, &[&head, text.view(), &symbols]);
        view.setSpacing(12.0);
        view.setEdgeInsets(around(PADDING));
        for part in [&*head as &NSView, text.view(), &symbols] {
            set_width(part, TEXT_WIDTH);
        }
        listen_button(&listen, false);
        Self { view, text, listen }
    }
}

struct Parts {
    mtm: MainThreadMarker,
    this: Weak<Self>,
    panel: Panel,
    source: Half,
    result: Half,
    from: Picker<Option<String>>,
    to: Picker<String>,
    swap: IconButton,
    microphone: IconButton,
    copy: IconButton,
    insert: IconButton,
    /// Shown until the first words of a translation arrive.
    waiting: Waiting,
    /// Types out the translation, which arrives in uneven pieces.
    typist: Ticker,
    /// The translation to show once all of it has been typed out.
    wanted: RefCell<String>,
    waveform: Waveform,
    status: Retained<NSTextField>,
    hint: Retained<NSTextField>,
    notice: NoticeView,
    on_event: Box<dyn Fn(Event)>,
    on_command: Box<dyn Fn(Command)>,
    /// The [`Translation::source_changes`] shown; 0 for none.
    source_shown: Cell<u64>,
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
        let icon = |event: fn(&Self) -> Event| {
            let this = this.clone();
            IconButton::new(mtm, TipSide::Above, move || {
                with(&this, |parts| parts.report(event(parts)));
            })
        };
        let from = Picker::new(mtm, "Translate from", {
            let this = this.clone();
            move |code| with(&this, |parts| parts.report(Event::From(code)))
        });
        let to = Picker::new(mtm, "Translate to", {
            let this = this.clone();
            move |code| with(&this, |parts| parts.report(Event::To(code)))
        });
        for menu in [from.view(), to.view()] {
            menu.setBordered(false);
        }

        let text = TextBox::new(mtm, MOST_LINES, "Text to translate", {
            let this = this.clone();
            move || with(&this, Self::edited)
        });
        text.set_placeholder("Enter text…");
        let microphone = icon(|parts| Event::Microphone(parts.source.text.cursor()));
        let listen = icon(|_| Event::Listen(Side::Source));
        let source = {
            let (microphone, listen_view) = (microphone.view(), listen.view().retain());
            let buttons: [&NSView; 2] = [microphone, &listen_view];
            Half::new(
                mtm,
                &[&logo::tile(mtm, logo::SIDE)],
                from.view(),
                text,
                listen,
                &buttons,
            )
        };

        let text = TextBox::new(mtm, MOST_LINES, "Translation", || {});
        text.set_placeholder("Translation");
        text.set_editable(false);
        let listen = icon(|_| Event::Listen(Side::Result));
        let copy = icon(|_| Event::Copy(Selected::Nothing));
        let insert = icon(|_| Event::InsertButton);
        let plain = NSColor::secondaryLabelColor();
        copy.set("doc.on.doc", "Copy the translation", "⌘C", &plain);
        insert.set("text.insert", "Insert into the app", "", &plain);
        let waiting = Waiting::new(mtm);
        waiting.view().setHidden(true);
        let result = {
            let listen_view = listen.view().retain();
            let below: [&NSView; 4] = [copy.view(), insert.view(), &listen_view, waiting.view()];
            Half::new(mtm, &[], to.view(), text, listen, &below)
        };

        let swap = icon(|_| Event::Swap);
        let plain = NSColor::labelColor();
        swap.set("arrow.left.arrow.right", "Swap", "⌘S", &plain);
        let sides = side_by_side(mtm, &source.view, &result.view, swap.view());
        let notice = NoticeView::new(mtm, on_action);
        let waveform = Waveform::new(mtm, level);
        let (status, hint) = (small_label(mtm), small_label(mtm));
        let bottom = line(mtm, &[waveform.view(), &status]);
        bottom.addView_inGravity(&hint, NSStackViewGravity::Trailing);
        for row in [notice.view(), &bottom] {
            set_width(row, WIDTH - 2.0 * PADDING);
        }
        let content = above_each_other(mtm, &sides, &[notice.view(), &bottom]);
        let panel = Panel::for_reading(mtm, &content, {
            let this = this.clone();
            move |press| this.upgrade().is_some_and(|parts| parts.key(press))
        });

        Self {
            mtm,
            this: this.clone(),
            panel,
            source,
            result,
            from,
            to,
            swap,
            microphone,
            copy,
            insert,
            waiting,
            typist: Ticker::default(),
            wanted: RefCell::default(),
            waveform,
            status,
            hint,
            notice,
            on_event,
            on_command,
            source_shown: Cell::new(0),
        }
    }

    fn report(&self, event: Event) {
        (self.on_event)(event);
    }

    fn clear(&self) {
        self.typist.stop();
        self.wanted.take();
        for half in [&self.source, &self.result] {
            half.text.set_text("");
            half.listen.end_tip();
        }
        for button in [&self.swap, &self.microphone, &self.copy, &self.insert] {
            button.end_tip();
        }
        self.source_shown.set(0);
        self.waveform.set(Motion::Hidden);
        self.waiting.set(false);
    }

    fn render(&self, scene: &Scene<'_>, notice: Option<&Notice>) {
        let translation = scene.translation;
        self.render_languages(translation);
        self.render_source(translation, scene.listening);
        self.render_result(translation);
        self.status
            .setStringValue(&NSString::from_str(status(scene.listening)));
        self.waveform.set(motion(scene.listening));
        let hint = hint(translation, scene.listening);
        self.hint.setStringValue(&NSString::from_str(hint));
        self.notice.set(notice);
        self.fit();
    }

    fn render_languages(&self, translation: &Translation) {
        let named = |code: &String| (languages::name(code).to_owned(), code.clone());
        let found = translation.detected().map(languages::name);
        let detect = found.map_or_else(
            || "Detect Language".to_owned(),
            |language| format!("{language} (detected)"),
        );
        let offered = translation.languages().iter().map(named);
        let from = offered
            .clone()
            .map(|(title, code)| (title, Some(code)))
            .collect::<Vec<_>>();
        self.from.set(
            [(detect, None)].into_iter().chain(from).collect(),
            &translation.from().map(str::to_owned),
        );
        self.to.set(offered.collect(), &translation.to().to_owned());
    }

    fn render_source(&self, translation: &Translation, listening: Listening) {
        let text = &self.source.text;
        let changes = translation.source_changes();
        if self.source_shown.replace(changes) != changes {
            text.end_composing();
            text.set_text(translation.source());
            text.forget_edits();
            text.place_cursor(translation.source_cursor());
            text.scroll_to_cursor();
        }
        // While listening, the box belongs to the microphone.
        text.set_editable(listening == Listening::Off);
        microphone_button(&self.microphone, listening);
        let blank = translation.source().trim().is_empty();
        self.source.listen.view().setHidden(blank);
        let can_swap = listening == Listening::Off;
        self.swap.view().setEnabled(can_swap);
    }

    fn render_result(&self, translation: &Translation) {
        let text = &self.result.text;
        self.wanted.replace(translation.result().to_owned());
        // Only what grows at its end is typed out. Another text takes the place of the one before.
        let shown = text.text();
        let grows = translation.result().starts_with(&shown)
            && (self.typist.is_running() || translation.is_translating());
        if is_reduced() || !grows {
            self.typist.stop();
            text.follow(translation.result());
        } else if !self.typist.is_running() && shown != translation.result() {
            let this = self.this.clone();
            self.typist
                .start(self.mtm, move || with(&this, Self::type_on));
        }
        text.input().setAlphaValue(if translation.is_outdated() {
            OUTDATED
        } else {
            1.0
        });
        let usable = translation.can_copy();
        for button in [&self.copy, &self.insert, &self.result.listen] {
            button.view().setHidden(!usable);
        }
        self.waiting.set(translation.is_waiting());
        self.waiting.view().setHidden(!translation.is_waiting());
    }

    /// Types a little more of a translation that is not all there yet.
    fn type_on(&self) {
        let text = &self.result.text;
        let shown = text.text();
        let next = typed_further(&shown, &self.wanted.borrow()).to_owned();
        if next == shown {
            // The next piece starts it again.
            self.typist.stop();
        } else {
            text.follow(&next);
            self.fit();
            text.scroll_to_end();
        }
    }

    fn edited(&self) {
        self.fit();
        self.source.text.scroll_to_cursor();
        self.report(Event::Edited(self.source.text.text()));
    }

    /// Gives both texts the height that the longer one needs.
    fn fit(&self) {
        let texts = [&self.source.text, &self.result.text];
        let lines = texts.iter().filter_map(|text| text.lines()).max();
        for text in texts {
            text.set_lines(lines.unwrap_or(0).max(FEWEST_LINES));
        }
        self.panel.fit();
    }

    /// The text that has the keyboard.
    fn focused(&self) -> (Side, &TextBox) {
        if self.panel.is_focused(self.result.text.input()) {
            (Side::Result, &self.result.text)
        } else {
            (Side::Source, &self.source.text)
        }
    }

    /// Acts on a key press, and says whether it did.
    fn key(&self, press: KeyPress) -> bool {
        let (side, text) = self.focused();
        match key_action(
            press.key,
            press.modifiers,
            press.repeat,
            text.is_composing(),
        ) {
            KeyAction::Enter { repeat } => self.report(Event::Enter { repeat }),
            KeyAction::NewLine => text.add_line(),
            KeyAction::Copy => {
                let part = text.selection();
                self.report(Event::Copy(
                    part.map_or(Selected::Nothing, |part| Selected::Part(side, part)),
                ));
            }
            KeyAction::Escape => self.report(Event::Escape),
            KeyAction::Swap => self.report(Event::Swap),
            KeyAction::Run(command) => (self.on_command)(command),
            KeyAction::PassThrough => {
                let Some(command) = edit_command(press.key, press.modifiers) else {
                    return false;
                };
                if command == EditCommand::Paste && !text.is_editable() {
                    // The translation was clicked, and the text is meant for the other side.
                    self.panel.focus_view(self.source.text.input());
                    self.source.text.edit(command);
                } else {
                    text.edit(command);
                }
            }
        }
        true
    }
}

fn with(parts: &Weak<Parts>, f: impl FnOnce(&Parts)) {
    if let Some(parts) = parts.upgrade() {
        f(&parts);
    }
}

fn around(space: f64) -> NSEdgeInsets {
    NSEdgeInsets {
        top: space,
        left: space,
        bottom: space,
        right: space,
    }
}

fn set_width(view: &NSView, width: f64) {
    view.widthAnchor()
        .constraintEqualToConstant(width)
        .setActive(true);
}

/// The two sides, which reach almost to the edge, with these rows below.
fn above_each_other(
    mtm: MainThreadMarker,
    sides: &NSView,
    below: &[&NSView],
) -> Retained<NSStackView> {
    let rows = column(mtm, below);
    rows.setSpacing(10.0);
    rows.setEdgeInsets(NSEdgeInsets {
        top: 10.0,
        bottom: 6.0,
        ..around(PADDING)
    });
    let content = column(mtm, &[sides, &rows]);
    content.setSpacing(0.0);
    content.setEdgeInsets(around(MARGIN));
    content
}

/// The two sides, the left one on a soft shade, with the round button where they meet.
fn side_by_side(
    mtm: MainThreadMarker,
    left: &NSView,
    right: &NSView,
    swap: &NSView,
) -> Retained<NSView> {
    let sides = NSView::new(mtm);
    let back = rounded(mtm, RADIUS);
    back.setBorderWidth(0.0);
    back.setFillColor(&shade(SIDE_SHADE));
    let round = rounded(mtm, SWAP / 2.0);
    round.setBorderWidth(0.0);
    round.setFillColor(&shade(SWAP_SHADE));
    for view in [&*back as &NSView, left, right, &round, swap] {
        view.setTranslatesAutoresizingMaskIntoConstraints(false);
        sides.addSubview(view);
    }
    for view in [left, right, &back] {
        set_width(view, SIDE_WIDTH);
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
            view.topAnchor().constraintEqualToAnchor(&sides.topAnchor()),
            view.bottomAnchor()
                .constraintEqualToAnchor(&sides.bottomAnchor()),
        ]));
    }
    for view in [&*round as &NSView, swap] {
        set_width(view, SWAP);
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
            view.heightAnchor().constraintEqualToConstant(SWAP),
            view.centerXAnchor()
                .constraintEqualToAnchor(&back.trailingAnchor()),
            view.centerYAnchor()
                .constraintEqualToAnchor(&sides.centerYAnchor()),
        ]));
    }
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        sides.widthAnchor().constraintEqualToConstant(WIDTH),
        left.leadingAnchor()
            .constraintEqualToAnchor(&sides.leadingAnchor()),
        back.leadingAnchor()
            .constraintEqualToAnchor(&sides.leadingAnchor()),
        right
            .trailingAnchor()
            .constraintEqualToAnchor(&sides.trailingAnchor()),
    ]));
    sides
}

/// The keys that work now.
fn hint(translation: &Translation, listening: Listening) -> &'static str {
    if listening != Listening::Off {
        "Enter stop · Esc stop"
    } else if translation.source().trim().is_empty() {
        "Esc close"
    } else if translation.is_ready() {
        "Enter insert · ⌘C copy · Esc close"
    } else if translation.inserts_when_ready() {
        "Inserts when ready · Esc close"
    } else if translation.is_translating() && !translation.is_outdated() {
        "Enter insert when ready · Esc close"
    } else {
        "Enter translate · Esc close"
    }
}
