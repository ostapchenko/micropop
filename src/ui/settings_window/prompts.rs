//! The page about prompts: all of them, or the editor for one of them in
//! its place.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSStackView, NSView};

use super::Page;
use super::controls::{ActionButton, Send, switch};
use super::model_row::OwnModelCard;
use super::shortcut_row::{CANCEL, RECORD};
use crate::settings_model::{Action, Editor, Feature, PromptAction, PromptRow, SettingsModel};
use crate::ui::components::button::{Face, IconButton};
use crate::ui::components::card::{
    CARD_WIDTH, Card, FIELD_WIDTH, PAGE_WIDTH, actions, entry, hint, notice, on_card, page, row,
    section, title_row,
};
use crate::ui::components::color::Ink;
use crate::ui::components::field::{TextArea, TextField};
use crate::ui::components::label::Label;
use crate::ui::components::layout::{add_trailing, line, set_height, set_width};
use crate::ui::components::name;
use crate::ui::components::notice::NoticeView;
use crate::ui::components::sortable::{ROW_WIDTH, SortableList};
use crate::ui::components::switch::Switch;
use crate::ui::components::tip::Side;

const INSTRUCTIONS_HEIGHT: f64 = 170.0;
/// Leaves room for the button that closes the editor.
const TITLE_WIDTH: f64 = PAGE_WIDTH - 130.0;
const ROW_HEIGHT: f64 = 44.0;
/// The size of the symbols in the list. They are easy to hit, and as large as the text.
const SYMBOL_SIDE: f64 = 24.0;
const SYMBOL: f64 = 13.0;

/// How the buttons look that answer whether to delete a prompt.
const KEEP: Face<'_> = Face::new("Keep It", "xmark");
const DELETE: Face<'_> = Face::danger("Delete This Prompt", "trash");

/// The list of prompts and the editor.
pub(super) struct PromptsPage {
    mtm: MainThreadMarker,
    view: Retained<NSStackView>,
    /// Everything but the editor.
    overview: Retained<NSStackView>,
    card: Retained<NSView>,
    list: SortableList,
    rows: Rc<RefCell<Vec<ListRow>>>,
    add: ActionButton,
    takes_selection: Switch,
    model: OwnModelCard,
    editor: EditorView,
    send: Send,
}

impl PromptsPage {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let rows = Rc::<RefCell<Vec<ListRow>>>::default();
        let list = SortableList::new(mtm, ROW_HEIGHT, {
            let (rows, send) = (Rc::downgrade(&rows), Rc::clone(send));
            move |from, to| {
                let id = rows
                    .upgrade()
                    .and_then(|rows| rows.borrow().get(from).map(|row| row.id.borrow().clone()));
                if let Some(id) = id {
                    send(Action::Prompt(PromptAction::Move { id, to }));
                }
            }
        });
        let card = on_card(mtm, list.view());
        let add = ActionButton::push(mtm, send);
        let takes_selection = switch(
            mtm,
            send,
            "Start with selected text",
            Action::PromptsTakeSelection,
        );
        let opening = Card::new(
            mtm,
            &[&row(
                mtm,
                &[
                    &takes_selection.entry(mtm),
                    hint(
                        mtm,
                        "A shortcut fills in what is selected in the app in front. Nothing is \
                         sent until you press Enter. Some apps don't share their selection.",
                    )
                    .view(),
                ],
            )],
        );
        let model = OwnModelCard::new(mtm, send, Feature::Prompts);
        let overview = page(
            mtm,
            &[
                &title_row(mtm, &Label::title(mtm, "Prompts"), &[add.view()]),
                &section(
                    mtm,
                    "",
                    &card,
                    "A prompt tells the AI what to do with what you write. Its shortcut opens it \
                     in any app. Drag prompts into the order you want in the menu.",
                ),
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
            list,
            rows,
            add,
            takes_selection,
            model,
            editor,
            send: Rc::clone(send),
        }
    }

    fn render_list(&self, prompts: &[PromptRow], can_change: bool) {
        let mut rows = self.rows.borrow_mut();
        while rows.len() > prompts.len() {
            rows.pop();
            self.list.pop();
        }
        while rows.len() < prompts.len() {
            let row = ListRow::new(self.mtm, &self.send);
            self.list.push(self.mtm, &row.view);
            rows.push(row);
        }
        for (place, (row, prompt)) in rows.iter().zip(prompts).enumerate() {
            row.render(prompt, can_change);
            self.list.name_row(place, &prompt.title);
        }
        self.list.settle(can_change);
    }
}

impl Page for PromptsPage {
    fn view(&self) -> &NSView {
        &self.view
    }

    fn render(&self, model: &SettingsModel) {
        let prompts = model.prompts();
        let editor = model.editor();
        let can_change = model.can_change();
        self.overview.setHidden(editor.is_some());
        self.card.setHidden(prompts.is_empty());
        self.render_list(&prompts, can_change);
        self.add.set(Some((
            Face::new("Add Prompt", "plus"),
            Action::Prompt(PromptAction::Add),
        )));
        self.add.view().setEnabled(can_change);
        self.takes_selection
            .set(model.prompts_take_selection(), can_change);
        self.model.render(model);
        self.editor.render(editor.as_ref(), can_change);
    }
}

/// One prompt in the list.
struct ListRow {
    view: Retained<NSStackView>,
    /// The ID of the prompt shown, which its buttons are about.
    id: Rc<RefCell<String>>,
    title: Label,
    shortcut: Label,
    edit: IconButton,
    delete: IconButton,
    /// In place of the others while the owner is asked.
    keep: ActionButton,
    confirm: ActionButton,
}

impl ListRow {
    fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let id = Rc::<RefCell<String>>::default();
        let button = |action: fn(String) -> PromptAction| {
            let (id, send) = (Rc::clone(&id), Rc::clone(send));
            IconButton::new(mtm, Side::Above, move || {
                let id = id.borrow().clone();
                send(Action::Prompt(action(id)));
            })
            .sized(SYMBOL_SIDE, SYMBOL_SIDE, SYMBOL)
        };
        let edit = button(PromptAction::Edit);
        let delete = button(PromptAction::Delete);
        let [keep, confirm] = [(); 2].map(|()| ActionButton::push(mtm, send));
        let title = Label::new(mtm, "").at_most(ROW_WIDTH / 2.0);
        let shortcut = Label::minor(mtm);
        let view = line(mtm, &[title.view()]);
        add_trailing(
            &view,
            &[
                shortcut.view(),
                edit.view(),
                delete.view(),
                keep.view(),
                confirm.view(),
            ],
        );
        view.setCustomSpacing_afterView(2.0, edit.view());
        set_width(&view, ROW_WIDTH);
        Self {
            view,
            id,
            title,
            shortcut,
            edit,
            delete,
            keep,
            confirm,
        }
    }

    fn render(&self, prompt: &PromptRow, can_change: bool) {
        if *self.id.borrow() != prompt.id {
            self.id.replace(prompt.id.clone());
            for button in [&self.edit, &self.delete] {
                button.end_tip();
            }
        }
        self.title.set(&prompt.title);
        let (words, ink) = match (prompt.shortcut.as_str(), prompt.broken) {
            ("", _) => ("No shortcut".to_owned(), Ink::Faint),
            (shortcut, false) => (shortcut.to_owned(), Ink::Plain),
            (shortcut, true) => (format!("{shortcut} does not work"), Ink::Danger),
        };
        self.shortcut.set(&words);
        self.shortcut.set_ink(ink);
        let title = &prompt.title;
        self.edit.set(
            "square.and.pencil",
            &format!("Edit {title}"),
            "",
            Ink::Plain,
        );
        self.delete
            .set("trash", &format!("Delete {title}"), "", Ink::Danger);
        self.delete.view().setEnabled(can_change);

        let asks = prompt.asks_to_delete;
        for usual in [
            self.shortcut.view() as &NSView,
            self.edit.view(),
            self.delete.view(),
        ] {
            usual.setHidden(asks);
        }
        let answer = |face, action| asks.then_some((face, Action::Prompt(action)));
        self.keep.set(answer(KEEP, PromptAction::KeepIt));
        self.confirm
            .set(answer(DELETE, PromptAction::ConfirmDelete));
    }
}

struct EditorView {
    view: Retained<NSStackView>,
    back: ActionButton,
    title: Label,
    name: TextField,
    instructions: TextArea,
    shortcut: Label,
    record: ActionButton,
    clear: ActionButton,
    shortcut_notice: NoticeView,
    delete: ActionButton,
    keep: ActionButton,
    /// The ID of the prompt whose texts are in the fields.
    shown: RefCell<Option<String>>,
}

impl EditorView {
    fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let push = || ActionButton::push(mtm, send);
        let edits = |action: fn(String) -> PromptAction| {
            let send = Rc::clone(send);
            move |text| send(Action::Prompt(action(text)))
        };
        let back = push();
        let heading = Label::title(mtm, "").at_most(TITLE_WIDTH);

        let name_field = TextField::new(mtm, "Prompt name", edits(PromptAction::Rename));
        set_width(name_field.view(), FIELD_WIDTH);
        let shortcut = Label::minor(mtm);
        let (record, clear) = (push(), push());
        let shortcut_notice = notice(mtm);
        let about = Card::new(
            mtm,
            &[
                &row(
                    mtm,
                    &[&entry(
                        mtm,
                        Label::new(mtm, "Name").view(),
                        &[name_field.view()],
                    )],
                ),
                &row(
                    mtm,
                    &[
                        &entry(
                            mtm,
                            Label::new(mtm, "Shortcut").view(),
                            &[shortcut.view(), record.view(), clear.view()],
                        ),
                        shortcut_notice.view(),
                    ],
                ),
            ],
        );
        let instructions = TextArea::new(mtm, "Prompt instructions", edits(PromptAction::Instruct));
        set_width(instructions.view(), CARD_WIDTH);
        set_height(instructions.view(), INSTRUCTIONS_HEIGHT);
        let (delete, keep) = (push(), push());
        let bottom = actions(mtm, PAGE_WIDTH, &[keep.view(), delete.view()]);

        let instructions_card = Card::new(
            mtm,
            &[&row(
                mtm,
                &[
                    instructions.view(),
                    hint(
                        mtm,
                        "Saved as you type. An open prompt keeps the instructions it \
                         started with.",
                    )
                    .view(),
                ],
            )],
        );
        let view = page(
            mtm,
            &[
                &title_row(mtm, &heading, &[back.view()]),
                about.view(),
                &section(mtm, "Instructions", instructions_card.view(), ""),
                &bottom,
            ],
        );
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
            delete,
            keep,
            shown: RefCell::new(None),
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
            self.name.set(&prompt.name);
            self.instructions.set(&prompt.instructions);
            self.shown.replace(Some(prompt.id.clone()));
        }
        self.title.set(prompt.title());
        self.name.view().setEnabled(can_change);
        self.instructions.text().setEditable(can_change);
        self.back.set(Some((
            Face::new("All Prompts", "chevron.left"),
            Action::Prompt(PromptAction::Done),
        )));
        self.render_shortcut(editor);
        self.render_bottom(editor);
        for button in [&self.record, &self.clear, &self.delete] {
            button.view().setEnabled(can_change);
        }
    }

    fn render_shortcut(&self, editor: &Editor) {
        let shortcut = &editor.shortcut;
        self.shortcut.set(&shortcut.text);
        self.record.set(Some(if shortcut.recording {
            (CANCEL, Action::StopRecording)
        } else {
            (RECORD, Action::Prompt(PromptAction::Record))
        }));
        name(self.record.view(), "Record a shortcut for this prompt");
        let can_clear = editor.prompt.shortcut.is_some() && !shortcut.recording;
        let clear = || {
            (
                Face::new("Remove", "xmark"),
                Action::Prompt(PromptAction::ClearShortcut),
            )
        };
        self.clear.set(can_clear.then(clear));
        name(self.clear.view(), "Remove this prompt's shortcut");
        self.shortcut_notice.set(shortcut.notice.as_ref());
    }

    fn render_bottom(&self, editor: &Editor) {
        let asks = editor.asks_to_delete;
        let (face, action) = if asks {
            (DELETE, PromptAction::ConfirmDelete)
        } else {
            let id = editor.prompt.id.clone();
            (Face::danger("Delete…", "trash"), PromptAction::Delete(id))
        };
        self.delete.set(Some((face, Action::Prompt(action))));
        self.keep
            .set(asks.then_some((KEEP, Action::Prompt(PromptAction::KeepIt))));
    }
}
