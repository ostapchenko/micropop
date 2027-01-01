//! The page about conversations: the prompts they start with, or the editor for one of them in
//! its place.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSCellImagePosition, NSColor, NSControlTextEditingDelegate, NSFont,
    NSLineBreakMode, NSStackView, NSStackViewGravity, NSTextDelegate, NSTextField,
    NSTextFieldDelegate, NSTextView, NSTextViewDelegate, NSView,
};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSSize, NSString, ns_string};

use super::Page;
use super::form::{
    CARD_WIDTH, Card, PAGE_WIDTH, entry, hint, label, minor_label, notice, page, row, section,
    set_width, title,
};
use super::model_row::OwnModelCard;
use super::switch::Switch;
use crate::settings_model::{Action, Editor, Feature, PromptAction, PromptRow, SettingsModel};
use crate::ui::notice::NoticeView;
use crate::ui::settings_controls::{ActionButton, Send};
use crate::ui::{line, name, symbol};

const INSTRUCTIONS_HEIGHT: f64 = 170.0;

struct FieldsIvars {
    name: Retained<NSTextField>,
    send: Send,
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and Fields does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = FieldsIvars]
    struct Fields;

    // SAFETY: NSObjectProtocol has no requirements beyond what NSObject provides.
    unsafe impl NSObjectProtocol for Fields {}

    // SAFETY: the method signature matches that of NSControlTextEditingDelegate.
    unsafe impl NSControlTextEditingDelegate for Fields {
        #[unsafe(method(controlTextDidChange:))]
        fn name_did_change(&self, _notification: &NSNotification) {
            let name = self.ivars().name.stringValue().to_string();
            (self.ivars().send)(Action::Prompt(PromptAction::Rename(name)));
        }
    }

    // SAFETY: NSTextFieldDelegate has only optional methods, and none is implemented.
    unsafe impl NSTextFieldDelegate for Fields {}

    // SAFETY: the method signature matches that of NSTextDelegate.
    unsafe impl NSTextDelegate for Fields {
        #[unsafe(method(textDidChange:))]
        fn instructions_did_change(&self, notification: &NSNotification) {
            let view = notification.object();
            if let Some(view) = view.and_then(|view| view.downcast::<NSTextView>().ok()) {
                let text = view.string().to_string();
                (self.ivars().send)(Action::Prompt(PromptAction::Instruct(text)));
            }
        }
    }

    // SAFETY: NSTextViewDelegate has only optional methods, and none is implemented.
    unsafe impl NSTextViewDelegate for Fields {}
);

impl Fields {
    fn new(mtm: MainThreadMarker, name: Retained<NSTextField>, send: Send) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(FieldsIvars { name, send });
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }
}

/// The list of prompts and the editor.
pub(super) struct ConversationsPage {
    mtm: MainThreadMarker,
    view: Retained<NSStackView>,
    /// Everything but the editor.
    overview: Retained<NSStackView>,
    card: Card,
    rows: RefCell<Vec<ListRow>>,
    add: ActionButton,
    takes_selection: Switch,
    model: OwnModelCard,
    editor: EditorView,
    send: Send,
}

impl ConversationsPage {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let card = Card::new(mtm, &[]);
        let add = ActionButton::push(mtm, send);
        let takes_selection = Switch::new(
            mtm,
            send,
            "Start with selected text",
            Action::ConversationTakesSelection,
        );
        let opening = Card::new(
            mtm,
            &[&row(
                mtm,
                &[
                    &takes_selection.entry(mtm),
                    &hint(
                        mtm,
                        "A shortcut fills in what is selected in the app in front. Nothing is \
                         sent until you press Enter. Some apps don't share their selection.",
                    ),
                ],
            )],
        );
        let model = OwnModelCard::new(mtm, send, Feature::Conversations);
        let overview = page(
            mtm,
            &[
                &title(mtm, "Conversations"),
                &section(
                    mtm,
                    "Prompts",
                    card.view(),
                    "Every conversation starts with one of these, which tells the AI what to do \
                     with what you write. Its shortcut opens a new conversation in any app.",
                ),
                add.view(),
                &section(mtm, "Opening", opening.view(), ""),
                &section(mtm, "Model", model.view(), ""),
            ],
        );
        let editor = EditorView::new(mtm, send);
        let view = page(mtm, &[&overview, &editor.view]);
        Self {
            mtm,
            view,
            overview,
            card,
            rows: RefCell::default(),
            add,
            takes_selection,
            model,
            editor,
            send: Rc::clone(send),
        }
    }

    fn render_list(&self, prompts: &[PromptRow]) {
        let mut rows = self.rows.borrow_mut();
        while rows.len() > prompts.len() {
            if let Some(row) = rows.pop() {
                row.view.removeFromSuperview();
            }
        }
        while rows.len() < prompts.len() {
            let row = ListRow::new(self.mtm, &self.send);
            self.card.add(&row.view);
            rows.push(row);
        }
        for (row, prompt) in rows.iter().zip(prompts) {
            row.render(prompt);
        }
    }
}

impl Page for ConversationsPage {
    fn view(&self) -> &NSView {
        &self.view
    }

    fn render(&self, model: &SettingsModel) {
        let prompts = model.prompts();
        let editor = model.editor();
        self.overview.setHidden(editor.is_some());
        self.card.view().setHidden(prompts.is_empty());
        self.render_list(&prompts);
        self.add
            .set(Some(("Add Prompt", Action::Prompt(PromptAction::Add))));
        self.add.view().setEnabled(model.can_change());
        self.takes_selection
            .set(model.conversation_takes_selection(), model.can_change());
        self.model.render(model);
        self.editor.render(editor.as_ref(), model.can_change());
    }
}

/// One prompt in the list.
struct ListRow {
    view: Retained<NSStackView>,
    title: Retained<NSTextField>,
    shortcut: Retained<NSTextField>,
    edit: ActionButton,
}

impl ListRow {
    fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let edit = ActionButton::push(mtm, send);
        let title = label(mtm, "");
        title.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        title
            .widthAnchor()
            .constraintLessThanOrEqualToConstant(CARD_WIDTH / 2.0)
            .setActive(true);
        let shortcut = minor_label(mtm);
        let view = row(mtm, &[&entry(mtm, &title, &[&shortcut, edit.view()])]);
        Self {
            view,
            title,
            shortcut,
            edit,
        }
    }

    fn render(&self, prompt: &PromptRow) {
        self.title
            .setStringValue(&NSString::from_str(&prompt.title));
        let (words, color) = match (prompt.shortcut.as_str(), prompt.broken) {
            ("", _) => ("No shortcut".to_owned(), NSColor::tertiaryLabelColor()),
            (shortcut, false) => (shortcut.to_owned(), NSColor::secondaryLabelColor()),
            (shortcut, true) => (
                format!("{shortcut} does not work"),
                NSColor::systemRedColor(),
            ),
        };
        self.shortcut.setStringValue(&NSString::from_str(&words));
        self.shortcut.setTextColor(Some(&color));
        let edit = PromptAction::Edit(prompt.id.clone());
        self.edit.set(Some(("Edit", Action::Prompt(edit))));
        name(self.edit.view(), &format!("Edit {}", prompt.title));
    }
}

struct EditorView {
    view: Retained<NSStackView>,
    back: ActionButton,
    title: Retained<NSTextField>,
    name: Retained<NSTextField>,
    instructions: Retained<NSTextView>,
    shortcut: Retained<NSTextField>,
    record: ActionButton,
    clear: ActionButton,
    shortcut_notice: NoticeView,
    up: ActionButton,
    down: ActionButton,
    delete: ActionButton,
    keep: ActionButton,
    /// The ID of the prompt whose texts are in the fields.
    shown: RefCell<Option<String>>,
    // The fields hold it weakly.
    _fields: Retained<Fields>,
}

impl EditorView {
    fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let push = || ActionButton::push(mtm, send);
        let back = push();
        back.view().setImage(symbol("chevron.left", "").as_deref());
        back.view()
            .setImagePosition(NSCellImagePosition::ImageLeading);
        let heading = title(mtm, "");
        heading.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        set_width(&heading, PAGE_WIDTH);

        let name_field = NSTextField::new(mtm);
        name(&name_field, "Prompt name");
        set_width(&name_field, 260.0);
        let shortcut = minor_label(mtm);
        let (record, clear) = (push(), push());
        let shortcut_notice = notice(mtm);
        let about = Card::new(
            mtm,
            &[
                &row(mtm, &[&entry(mtm, &label(mtm, "Name"), &[&name_field])]),
                &row(
                    mtm,
                    &[
                        &entry(
                            mtm,
                            &label(mtm, "Shortcut"),
                            &[&shortcut, record.view(), clear.view()],
                        ),
                        shortcut_notice.view(),
                    ],
                ),
            ],
        );
        let (scroll, instructions) = instructions_field(mtm);
        let (up, down, delete, keep) = (push(), push(), push(), push());
        let bottom = line(mtm, &[up.view(), down.view()]);
        for button in [&keep, &delete] {
            bottom.addView_inGravity(button.view(), NSStackViewGravity::Trailing);
        }
        set_width(&bottom, PAGE_WIDTH);

        let fields = Fields::new(mtm, name_field.clone(), Rc::clone(send));
        // SAFETY: the field holds its delegate weakly, and `EditorView` keeps it.
        unsafe { name_field.setDelegate(Some(ProtocolObject::from_ref(&*fields))) };
        instructions.setDelegate(Some(ProtocolObject::from_ref(&*fields)));

        let instructions_card = Card::new(
            mtm,
            &[&row(
                mtm,
                &[
                    &scroll,
                    &hint(
                        mtm,
                        "Saved as you type. An open conversation keeps the instructions it \
                         started with.",
                    ),
                ],
            )],
        );
        let view = page(
            mtm,
            &[
                back.view(),
                &heading,
                about.view(),
                &section(mtm, "Instructions", instructions_card.view(), ""),
                &bottom,
            ],
        );
        view.setCustomSpacing_afterView(10.0, back.view());
        Self {
            view,
            back,
            title: heading,
            name: name_field,
            instructions,
            shortcut,
            record,
            clear,
            shortcut_notice,
            up,
            down,
            delete,
            keep,
            shown: RefCell::new(None),
            _fields: fields,
        }
    }

    fn render(&self, editor: Option<&Editor>, can_change: bool) {
        self.view.setHidden(editor.is_none());
        let Some(editor) = editor else {
            self.shown.replace(None);
            return;
        };
        let prompt = &editor.prompt;
        // The fields are newer than the model once the owner types in them.
        if self.shown.borrow().as_ref() != Some(&prompt.id) {
            self.name.setStringValue(&NSString::from_str(&prompt.name));
            self.instructions
                .setString(&NSString::from_str(&prompt.instructions));
            self.shown.replace(Some(prompt.id.clone()));
        }
        self.title
            .setStringValue(&NSString::from_str(prompt.title()));
        self.name.setEnabled(can_change);
        self.instructions.setEditable(can_change);
        self.back
            .set(Some(("All Prompts", Action::Prompt(PromptAction::Done))));
        self.render_shortcut(editor);
        self.render_bottom(editor, can_change);
        for button in [&self.record, &self.clear, &self.delete] {
            button.view().setEnabled(can_change);
        }
    }

    fn render_shortcut(&self, editor: &Editor) {
        let shortcut = &editor.shortcut;
        self.shortcut
            .setStringValue(&NSString::from_str(&shortcut.text));
        self.record.set(Some(if shortcut.recording {
            ("Cancel", Action::StopRecording)
        } else {
            ("Record", Action::Prompt(PromptAction::Record))
        }));
        name(self.record.view(), "Record a shortcut for this prompt");
        let can_clear = editor.prompt.shortcut.is_some() && !shortcut.recording;
        let clear = || ("Remove", Action::Prompt(PromptAction::ClearShortcut));
        self.clear.set(can_clear.then(clear));
        name(self.clear.view(), "Remove this prompt's shortcut");
        self.shortcut_notice.set(shortcut.notice.as_ref());
    }

    fn render_bottom(&self, editor: &Editor, can_change: bool) {
        let asks = editor.asks_to_delete;
        let usual = |title, action| (!asks).then_some((title, Action::Prompt(action)));
        self.up.set(usual("Move Up", PromptAction::MoveUp));
        self.down.set(usual("Move Down", PromptAction::MoveDown));
        self.up.view().setEnabled(can_change && editor.can_move_up);
        self.down
            .view()
            .setEnabled(can_change && editor.can_move_down);
        self.delete.set(Some(if asks {
            (
                "Delete This Prompt",
                Action::Prompt(PromptAction::ConfirmDelete),
            )
        } else {
            ("Delete…", Action::Prompt(PromptAction::Delete))
        }));
        self.keep
            .set(asks.then_some(("Keep It", Action::Prompt(PromptAction::KeepIt))));
    }
}

/// The field for the instructions, and the scroll view around it.
fn instructions_field(mtm: MainThreadMarker) -> (Retained<NSView>, Retained<NSTextView>) {
    let scroll = NSTextView::scrollablePlainDocumentContentTextView(mtm);
    scroll.setDrawsBackground(false);
    scroll.setAutohidesScrollers(true);
    set_width(&scroll, CARD_WIDTH);
    scroll
        .heightAnchor()
        .constraintEqualToConstant(INSTRUCTIONS_HEIGHT)
        .setActive(true);
    let text = scroll
        .documentView()
        .and_then(|view| view.downcast::<NSTextView>().ok())
        // Never needed: that is what the scroll view was made with.
        .unwrap_or_else(|| NSTextView::new(mtm));
    text.setRichText(false);
    text.setAllowsUndo(true);
    text.setDrawsBackground(false);
    text.setAutomaticQuoteSubstitutionEnabled(false);
    text.setAutomaticDashSubstitutionEnabled(false);
    text.setAutomaticTextReplacementEnabled(false);
    text.setFont(Some(&NSFont::systemFontOfSize(NSFont::systemFontSize())));
    text.setTextColor(Some(&NSColor::labelColor()));
    text.setTextContainerInset(NSSize::ZERO);
    // SAFETY: the view keeps its text container for as long as it lives.
    if let Some(container) = unsafe { text.textContainer() } {
        // Lines the text up with what is below it.
        container.setLineFragmentPadding(0.0);
    }
    text.setAccessibilityLabel(Some(ns_string!("Prompt instructions")));
    (Retained::into_super(scroll), text)
}
