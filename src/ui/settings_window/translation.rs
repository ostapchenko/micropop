//! The page about translating.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSStackView, NSView};

use super::Page;
use super::controls::{Send, menu, switch};
use super::model_row::OwnModelCard;
use super::shortcut_row::ShortcutRow;
use crate::config::behavior::MOST_LANGUAGES;
use crate::services::Choice;
use crate::settings_model::{
    Action, Feature, SettingsModel, TONES, TranslationAction, TranslationView,
};
use crate::ui::components::button::IconButton;
use crate::ui::components::card::{Card, entry, hint, on_card, page, row, section, section_with};
use crate::ui::components::color::Ink;
use crate::ui::components::label::Label;
use crate::ui::components::layout::{add_trailing, line, set_width};
use crate::ui::components::picker::Picker;
use crate::ui::components::sortable::{ROW_WIDTH, SortableList};
use crate::ui::components::switch::Switch;
use crate::ui::components::tip::Side;

const ROW_HEIGHT: f64 = 36.0;
/// The size of the symbols in the list.
const SYMBOL_SIDE: f64 = 24.0;
const SYMBOL: f64 = 11.0;

/// The controls for the shortcut, the languages, how to translate, and the model.
pub(super) struct TranslationPage {
    view: Retained<NSStackView>,
    shortcut: ShortcutRow,
    takes_selection: Switch,
    languages: Languages,
    while_typing: Switch,
    tone: Picker<Action>,
    model: OwnModelCard,
}

impl TranslationPage {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let shortcut = ShortcutRow::new(
            mtm,
            send,
            Action::Translation(TranslationAction::Record),
            "Record a new translation shortcut",
            "Opens a translation in any app.",
        );
        let takes_selection = switch(mtm, send, "Start with selected text", |on| {
            Action::Translation(TranslationAction::TakeSelection(on))
        });
        let opening = Card::new(
            mtm,
            &[
                shortcut.view(),
                &row(
                    mtm,
                    &[
                        &takes_selection.entry(mtm),
                        hint(
                            mtm,
                            "What is selected in the app in front is filled in, and sent at once \
                             if you translate while typing. Some apps don't share their \
                             selection.",
                        )
                        .view(),
                    ],
                ),
            ],
        );
        let languages = Languages::new(mtm, send);
        let while_typing = switch(mtm, send, "Translate while typing", |on| {
            Action::Translation(TranslationAction::WhileTyping(on))
        });
        let tone = menu(mtm, send, "Tone");
        let translating = Card::new(
            mtm,
            &[
                &row(
                    mtm,
                    &[
                        &while_typing.entry(mtm),
                        hint(
                            mtm,
                            "Sends the text whenever you pause. Turned off, only Enter sends it, \
                             which costs less.",
                        )
                        .view(),
                    ],
                ),
                &row(
                    mtm,
                    &[
                        &entry(mtm, Label::new(mtm, "Tone").view(), &[tone.view()]),
                        hint(
                            mtm,
                            "For languages that address people differently, such as tú and usted in \
                             Spanish.",
                        )
                        .view(),
                    ],
                ),
            ],
        );
        let model = OwnModelCard::new(mtm, send, Feature::Translation);
        let view = page(
            mtm,
            &[
                Label::title(mtm, "Translation").view(),
                &section(mtm, "", opening.view(), ""),
                &section_with(
                    mtm,
                    "Languages",
                    &[languages.count.view(), languages.add.view()],
                    &languages.card,
                    "Offered on both sides, in this order. Drag to change it. At least two are \
                     needed.",
                ),
                &section(mtm, "Translating", translating.view(), ""),
                &section(
                    mtm,
                    "Model",
                    model.view(),
                    "A smaller model often translates just as well, and answers sooner.",
                ),
            ],
        );
        Self {
            view,
            shortcut,
            takes_selection,
            languages,
            while_typing,
            tone,
            model,
        }
    }
}

impl Page for TranslationPage {
    fn view(&self) -> &NSView {
        &self.view
    }

    fn render(&self, model: &SettingsModel) {
        let shown = model.translation();
        let can_change = model.can_change();
        self.shortcut.render(&shown.shortcut, can_change);
        self.takes_selection.set(shown.takes_selection, can_change);
        self.languages.render(&shown, can_change);
        self.while_typing.set(shown.while_typing, can_change);
        self.tone.offer(
            TONES
                .iter()
                .map(|(tone, title)| {
                    let set = TranslationAction::SetTone(*tone);
                    (title.to_string(), Action::Translation(set))
                })
                .collect(),
        );
        self.tone.select(shown.tone);
        self.tone.view().setEnabled(can_change);
        self.model.render(model);
    }
}

/// The languages to translate between, in the owner's order.
struct Languages {
    mtm: MainThreadMarker,
    card: Retained<NSView>,
    list: SortableList,
    rows: Rc<RefCell<Vec<LanguageRow>>>,
    count: Label,
    add: Picker<&'static str>,
    send: Send,
}

impl Languages {
    fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let rows = Rc::<RefCell<Vec<LanguageRow>>>::default();
        let list = SortableList::new(mtm, ROW_HEIGHT, {
            let (rows, send) = (Rc::downgrade(&rows), Rc::clone(send));
            move |from, to| {
                let language = rows
                    .upgrade()
                    .and_then(|rows| rows.borrow().get(from).map(|row| row.language.get()));
                if let Some(language) = language {
                    send(Action::Translation(TranslationAction::Move {
                        language,
                        to,
                    }));
                }
            }
        });
        let adds = Rc::clone(send);
        let add = Picker::adding(mtm, "Add a language", "Add", move |value| {
            adds(Action::Translation(TranslationAction::Add(value)));
        });
        Self {
            mtm,
            card: on_card(mtm, list.view()),
            list,
            rows,
            count: Label::small(mtm),
            add,
            send: Rc::clone(send),
        }
    }

    fn render(&self, shown: &TranslationView, can_change: bool) {
        let mut rows = self.rows.borrow_mut();
        while rows.len() > shown.languages.len() {
            rows.pop();
            self.list.pop();
        }
        while rows.len() < shown.languages.len() {
            let row = LanguageRow::new(self.mtm, &self.send);
            self.list.push(self.mtm, &row.view);
            rows.push(row);
        }
        for (place, (row, language)) in rows.iter().zip(&shown.languages).enumerate() {
            row.render(*language, can_change && shown.can_remove);
            self.list.name_row(place, language.label);
        }
        self.list.settle(can_change);

        let count = shown.languages.len();
        self.count.set(&format!("{count} of {MOST_LANGUAGES}"));
        let more = shown.more.iter();
        self.add
            .offer(more.map(|one| (one.label.to_owned(), one.value)).collect());
        self.add
            .view()
            .setEnabled(can_change && !shown.more.is_empty());
    }
}

/// One language in the list.
struct LanguageRow {
    view: Retained<NSStackView>,
    /// The code of the language shown, which the button is about.
    language: Rc<Cell<&'static str>>,
    title: Label,
    remove: IconButton,
}

impl LanguageRow {
    fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let language = Rc::<Cell<&'static str>>::default();
        let remove = IconButton::new(mtm, Side::Above, {
            let (language, send) = (Rc::clone(&language), Rc::clone(send));
            move || {
                send(Action::Translation(TranslationAction::Remove(
                    language.get(),
                )));
            }
        })
        .sized(SYMBOL_SIDE, SYMBOL_SIDE, SYMBOL);
        let title = Label::new(mtm, "");
        let view = line(mtm, &[title.view()]);
        add_trailing(&view, &[remove.view()]);
        set_width(&view, ROW_WIDTH);
        Self {
            view,
            language,
            title,
            remove,
        }
    }

    fn render(&self, language: Choice, can_remove: bool) {
        if self.language.replace(language.value) != language.value {
            self.remove.end_tip();
        }
        self.title.set(language.label);
        let label = format!("Remove {}", language.label);
        let ink = if can_remove { Ink::Plain } else { Ink::Faint };
        self.remove.set("xmark", &label, "", ink);
        self.remove.view().setEnabled(can_remove);
    }
}
