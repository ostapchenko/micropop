//! The controls for an option of a provider.

use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::NSStackView;

use super::controls::{Send, menu};
use crate::services::{Choice, Mode, ModeText, OptionKind, OptionSpec};
use crate::settings_model::{Action, AudioAction, OptionView};
use crate::ui::components::card::{entry, hint, row};
use crate::ui::components::chips::Chips;
use crate::ui::components::label::Label;
use crate::ui::components::picker::Picker;

/// The controls for one option of a service.
pub(super) struct OptionRow {
    pub(super) spec: &'static OptionSpec,
    pub(super) view: Retained<NSStackView>,
    controls: OptionControls,
}

enum OptionControls {
    One(Picker<Action>),
    UpTo {
        /// The ways to use the choices.
        mode: Picker<Mode>,
        /// What is said about each of them.
        texts: Vec<(Mode, ModeText)>,
        help: Label,
        /// Shown only while picking.
        chips: Box<Chips<&'static str>>,
        max: usize,
    },
}

impl OptionRow {
    pub(super) fn new(mtm: MainThreadMarker, spec: &'static OptionSpec, send: &Send) -> Self {
        let help = hint(mtm, spec.help);
        let (controls, view) = match spec.kind {
            OptionKind::One => {
                let menu = menu(mtm, send, spec.label);
                let choice = entry(mtm, Label::new(mtm, spec.label).view(), &[menu.view()]);
                let view = row(mtm, &[&choice, help.view()]);
                (OptionControls::One(menu), view)
            }
            OptionKind::UpTo {
                max,
                none,
                together,
                one_at_a_time,
            } => {
                let option = spec.id;
                let mode = Picker::new(mtm, spec.label, {
                    let send = Rc::clone(send);
                    move |mode| send(Action::Audio(start(option, mode)))
                });
                let adds = Rc::clone(send);
                let removes = Rc::clone(send);
                let chips = Chips::new(
                    mtm,
                    &format!("Add to {}", spec.label),
                    move |value| adds(Action::Audio(AudioAction::Pick { option, value })),
                    move |value| removes(Action::Audio(AudioAction::Unpick { option, value })),
                );
                let way = entry(mtm, Label::new(mtm, spec.label).view(), &[mode.view()]);
                let view = row(mtm, &[&way, help.view(), chips.view()]);
                let controls = OptionControls::UpTo {
                    mode,
                    texts: [
                        (Mode::None, Some(none)),
                        (Mode::Together, together),
                        (Mode::OneAtATime, Some(one_at_a_time)),
                    ]
                    .into_iter()
                    .filter_map(|(mode, text)| Some((mode, text?)))
                    .collect(),
                    help,
                    chips: Box::new(chips),
                    max,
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

    pub(super) fn render(&self, view: &OptionView, enabled: bool) {
        let option = self.spec.id;
        let pick = |value| Action::Audio(AudioAction::Pick { option, value });
        match &self.controls {
            OptionControls::One(menu) => {
                let choices = self.spec.choices.iter();
                menu.offer(
                    choices
                        .clone()
                        .map(|choice| (choice.label.to_owned(), pick(choice.value)))
                        .collect(),
                );
                let mut choices = choices;
                menu.select(choices.position(|choice| view.chosen.first() == Some(choice)));
                menu.view().setEnabled(enabled);
            }
            OptionControls::UpTo {
                mode,
                texts,
                help,
                chips,
                max,
            } => {
                let ways = texts
                    .iter()
                    .map(|(way, text)| (text.label.to_owned(), *way));
                mode.set(ways.collect(), &view.mode);
                mode.view().setEnabled(enabled);
                let used = texts.iter().find(|(way, _)| *way == view.mode);
                help.set_or_hide(used.map_or("", |(_, text)| text.help));

                let titled = |choice: &Choice| (choice.label.to_owned(), choice.value);
                let none = texts.first().map_or("", |(_, text)| text.label);
                chips.view().setHidden(view.mode == Mode::None);
                chips.set(
                    view.chosen.iter().map(titled).collect(),
                    enabled,
                    &format!("Nothing chosen yet, so {none} is used."),
                );
                let left = self.spec.choices.iter();
                let left = left.filter(|choice| !view.chosen.contains(choice));
                chips.offer(left.map(titled).collect(), enabled, *max);
            }
        }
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
