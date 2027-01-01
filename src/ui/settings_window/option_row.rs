//! The controls for an option of a provider.

use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::NSStackView;

use super::controls::Send;
use crate::services::{Choice, Mode, ModeText, OptionSpec};
use crate::settings_model::{Action, AudioAction, OptionView};
use crate::ui::components::card::{entry, hint, row};
use crate::ui::components::label::Label;
use crate::ui::components::layout::column;
use crate::ui::components::pick_list::{PickList, Picked};
use crate::ui::components::picker::Picker;

/// The controls for one option of a service.
pub(super) struct OptionRow {
    pub(super) spec: &'static OptionSpec,
    pub(super) view: Retained<NSStackView>,
    /// The ways to use the choices.
    mode: Picker<Mode>,
    /// What is said about each of them.
    texts: Vec<(Mode, ModeText)>,
    help: Label,
    /// In place of the list while it is empty.
    empty: Label,
    /// Shown only while picking, as is the menu that adds to it.
    list: PickList<&'static str>,
}

impl OptionRow {
    pub(super) fn new(mtm: MainThreadMarker, spec: &'static OptionSpec, send: &Send) -> Self {
        let help = hint(mtm, spec.help);
        let option = spec.id;
        let mode = Picker::new(mtm, spec.label, {
            let send = Rc::clone(send);
            move |mode| send(Action::Audio(start(option, mode)))
        });
        let list = PickList::new(mtm, &format!("Add to {}", spec.label), {
            let send = Rc::clone(send);
            move |picked| {
                send(Action::Audio(match picked {
                    Picked::Added(value) => AudioAction::Pick { option, value },
                    Picked::Removed(value) => AudioAction::Unpick { option, value },
                    Picked::Moved(value, to) => AudioAction::Move { option, value, to },
                }));
            }
        });
        let empty = hint(mtm, "");
        let title = Label::new(mtm, spec.label);
        let way = entry(mtm, title.view(), &[list.head(), mode.view()]);
        let choosing = row(mtm, &[&way, help.view(), empty.view()]);
        let view = column(mtm, &[&choosing, list.view()]);
        view.setSpacing(0.0);
        let ways = [
            (Mode::None, Some(spec.none)),
            (Mode::Together, spec.together),
            (Mode::OneAtATime, Some(spec.one_at_a_time)),
        ];
        let texts = ways
            .into_iter()
            .filter_map(|(mode, text)| Some((mode, text?)))
            .collect();
        Self {
            spec,
            view,
            mode,
            texts,
            help,
            empty,
            list,
        }
    }

    pub(super) fn render(&self, view: &OptionView, enabled: bool) {
        let ways = self
            .texts
            .iter()
            .map(|(way, text)| (text.label.to_owned(), *way));
        self.mode.set(ways.collect(), &view.mode);
        self.mode.view().setEnabled(enabled);
        let used = self.texts.iter().find(|(way, _)| *way == view.mode);
        self.help
            .set_or_hide(used.map_or("", |(_, text)| text.help));

        let titled = |choice: &Choice| (choice.label.to_owned(), choice.value);
        let none = self.texts.first().map_or("", |(_, text)| text.label);
        let is_picking = view.mode != Mode::None;
        let is_empty = view.chosen.is_empty();
        self.empty
            .set(&format!("Nothing chosen yet, so {none} is used."));
        self.empty.view().setHidden(!is_picking || !is_empty);
        self.list.head().setHidden(!is_picking);
        self.list.view().setHidden(!is_picking || is_empty);
        let chosen = view.chosen.iter().map(titled).collect();
        self.list.set(&chosen, enabled, true);
        let left = self.spec.choices.iter();
        let left = left.filter(|choice| !view.chosen.contains(choice));
        self.list
            .offer(left.map(titled).collect(), enabled, self.spec.max);
    }
}

/// What choosing a way to use the choices of an option does.
fn start(option: &'static str, mode: Mode) -> AudioAction {
    match mode {
        Mode::None => AudioAction::PickNone(option),
        Mode::Together | Mode::OneAtATime => AudioAction::StartPicking {
            option,
            one_at_a_time: mode == Mode::OneAtATime,
        },
    }
}
