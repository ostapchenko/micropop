//! The prompts in Settings, and the editor for one of them.

use super::{Effect, SettingsModel, ShortcutView};
use crate::prompts::{self, Prompt};
use crate::shortcuts;

/// What the owner did with the prompts.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PromptAction {
    /// Open the editor for the prompt with this ID.
    Edit(String),
    /// Add a prompt and edit it.
    Add,
    /// Close the editor.
    Done,
    /// Give the edited prompt this name.
    Rename(String),
    /// Give the edited prompt these instructions.
    Instruct(String),
    /// Move the edited prompt one place up.
    MoveUp,
    /// Move the edited prompt one place down.
    MoveDown,
    /// Record a shortcut for the edited prompt.
    Record,
    /// Take away the shortcut of the edited prompt.
    ClearShortcut,
    /// Ask whether to delete the edited prompt.
    Delete,
    /// Delete it.
    ConfirmDelete,
    /// Keep it after all.
    KeepIt,
}

/// A prompt in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptRow {
    /// The prompt's ID.
    pub id: String,
    /// Its name.
    pub title: String,
    /// Its shortcut as menus show it; empty for none.
    pub shortcut: String,
    /// Whether its shortcut does not work.
    pub broken: bool,
}

/// The editor for one prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editor {
    /// The prompt. Its fields in the window are only filled for another ID, as what the owner
    /// types there is newer.
    pub prompt: Prompt,
    /// The shortcut's row.
    pub shortcut: ShortcutView,
    /// Whether it can move up.
    pub can_move_up: bool,
    /// Whether it can move down.
    pub can_move_down: bool,
    /// Whether the owner is asked about deleting it.
    pub asks_to_delete: bool,
}

/// The open editor.
#[derive(Debug)]
pub(super) struct Editing {
    id: String,
    asks_to_delete: bool,
}

impl SettingsModel {
    /// The prompts, in the owner's order.
    #[must_use]
    pub fn prompts(&self) -> Vec<PromptRow> {
        self.settings
            .prompts
            .iter()
            .map(|prompt| PromptRow {
                id: prompt.id.clone(),
                title: prompt.title().into(),
                shortcut: prompt
                    .shortcut
                    .as_ref()
                    .and_then(|text| shortcuts::parse(text).ok())
                    .map_or_else(String::new, |key| shortcuts::display(&key)),
                broken: self.shortcut_faults.contains_key(&prompt.shortcut_name()),
            })
            .collect()
    }

    /// The editor, if it is open.
    #[must_use]
    pub fn editor(&self) -> Option<Editor> {
        let editing = self.editing.as_ref()?;
        let place = self.edited_place()?;
        let prompt = self.settings.prompts.get(place)?;
        Some(Editor {
            shortcut: self.shortcut_view(&prompt.shortcut_name()),
            can_move_up: place > 0,
            can_move_down: place + 1 < self.settings.prompts.len(),
            asks_to_delete: editing.asks_to_delete,
            prompt: prompt.clone(),
        })
    }

    fn edited_place(&self) -> Option<usize> {
        let id = &self.editing.as_ref()?.id;
        self.settings
            .prompts
            .iter()
            .position(|prompt| prompt.id == *id)
    }

    pub(super) fn act_on_prompts(&mut self, action: PromptAction) -> Vec<Effect> {
        // Doing anything else answers the question about deleting with no.
        let asked = self
            .editing
            .as_mut()
            .is_some_and(|editing| std::mem::take(&mut editing.asks_to_delete));
        match action {
            PromptAction::Edit(id) => self.edit(Some(id)),
            PromptAction::Add => {
                if !self.can_change() {
                    return Vec::new();
                }
                let prompt = prompts::another(&self.settings.prompts);
                let mut effects = self.edit(Some(prompt.id.clone()));
                effects.extend(self.change(|settings| settings.prompts.push(prompt)));
                effects
            }
            PromptAction::Done => self.edit(None),
            PromptAction::Rename(name) => self.change_prompt(|prompt| prompt.name = name),
            PromptAction::Instruct(text) => self.change_prompt(|prompt| prompt.instructions = text),
            PromptAction::MoveUp => self.swap(|place| place.checked_sub(1)),
            PromptAction::MoveDown => self.swap(|place| place.checked_add(1)),
            PromptAction::Record => match self.edited_shortcut() {
                Some(name) => self.record(name),
                None => Vec::new(),
            },
            PromptAction::ClearShortcut => {
                let Some(name) = self.edited_shortcut().filter(|_| self.can_change()) else {
                    return Vec::new();
                };
                let mut effects = self.stop_recording();
                effects.extend(self.change_prompt(|prompt| prompt.shortcut = None));
                effects.push(self.forget_shortcut(name));
                effects
            }
            PromptAction::Delete => {
                if let Some(editing) = &mut self.editing {
                    editing.asks_to_delete = true;
                }
                Vec::new()
            }
            PromptAction::ConfirmDelete => {
                let (Some(place), Some(name)) = (self.edited_place(), self.edited_shortcut())
                else {
                    return Vec::new();
                };
                if !asked || !self.can_change() {
                    return Vec::new();
                }
                let mut effects = self.edit(None);
                effects.extend(self.change(|settings| {
                    settings.prompts.remove(place);
                }));
                effects.push(self.forget_shortcut(name));
                effects
            }
            PromptAction::KeepIt => Vec::new(),
        }
    }

    /// Opens the editor for this prompt, or closes it.
    pub(super) fn edit(&mut self, id: Option<String>) -> Vec<Effect> {
        let effects = self.stop_recording();
        self.shortcut_notice = None;
        self.editing = id.map(|id| Editing {
            id,
            asks_to_delete: false,
        });
        effects
    }

    /// The name of the edited prompt's shortcut.
    fn edited_shortcut(&self) -> Option<String> {
        let prompt = self.settings.prompts.get(self.edited_place()?)?;
        Some(prompt.shortcut_name())
    }

    fn forget_shortcut(&mut self, name: String) -> Effect {
        self.shortcut_faults.remove(&name);
        Effect::RemoveShortcut(name)
    }

    fn change_prompt(&mut self, edit: impl FnOnce(&mut Prompt)) -> Vec<Effect> {
        let Some(place) = self.edited_place() else {
            return Vec::new();
        };
        self.change(|settings| {
            if let Some(prompt) = settings.prompts.get_mut(place) {
                edit(prompt);
            }
        })
    }

    fn swap(&mut self, with: impl FnOnce(usize) -> Option<usize>) -> Vec<Effect> {
        let Some(place) = self.edited_place() else {
            return Vec::new();
        };
        let other = with(place).filter(|&other| other < self.settings.prompts.len());
        let Some(other) = other else {
            return Vec::new();
        };
        self.change(|settings| settings.prompts.swap(place, other))
    }
}

#[cfg(test)]
mod tests {
    use global_hotkey::hotkey::Modifiers;

    use super::super::tests::{opened, said, unreadable};
    use super::super::{Action, Answer};
    use super::*;
    use crate::shortcuts::ShortcutError;

    const D: u16 = 2;

    fn act(model: &mut SettingsModel, action: PromptAction) -> Vec<Effect> {
        model.act(Action::Prompt(action))
    }

    fn editing(id: &str) -> SettingsModel {
        let mut model = opened(true);
        act(&mut model, PromptAction::Edit(id.into()));
        model
    }

    fn titles(model: &SettingsModel) -> Vec<String> {
        model.prompts().into_iter().map(|row| row.title).collect()
    }

    #[test]
    fn edits_are_used_and_stored_at_once() {
        let mut model = editing("refine");
        let stored = act(&mut model, PromptAction::Rename("Polish".into()));
        assert!(matches!(&stored[..], [Effect::Store(settings)]
            if settings.prompts[0].name == "Polish"));
        act(&mut model, PromptAction::Instruct("Shorter.".into()));
        let prompt = &model.current().unwrap().prompts[0];
        assert_eq!(
            (&*prompt.name, &*prompt.instructions),
            ("Polish", "Shorter.")
        );
        assert_eq!(act(&mut model, PromptAction::Rename("Polish".into())), []);
    }

    #[test]
    fn a_new_prompt_is_added_at_the_end_and_edited() {
        let mut model = opened(true);
        act(&mut model, PromptAction::Add);
        assert_eq!(titles(&model)[2], "New prompt");
        assert_eq!(model.editor().unwrap().prompt.name, "New prompt");
        act(&mut model, PromptAction::Rename(" ".into()));
        assert_eq!(titles(&model)[2], "Untitled");
    }

    #[test]
    fn prompts_move_within_the_list() {
        let mut model = editing("question");
        let editor = model.editor().unwrap();
        assert!(editor.can_move_up && !editor.can_move_down);
        assert_eq!(act(&mut model, PromptAction::MoveDown), []);
        act(&mut model, PromptAction::MoveUp);
        assert_eq!(titles(&model), ["Quick question", "Refine message"]);
        assert_eq!(act(&mut model, PromptAction::MoveUp), []);
        assert_eq!(model.editor().unwrap().prompt.id, "question");
    }

    #[test]
    fn a_prompt_is_deleted_only_after_the_question_and_with_its_shortcut() {
        let mut model = editing("refine");
        assert_eq!(act(&mut model, PromptAction::ConfirmDelete), []);
        act(&mut model, PromptAction::Delete);
        assert!(model.editor().unwrap().asks_to_delete);
        act(&mut model, PromptAction::KeepIt);
        assert!(!model.editor().unwrap().asks_to_delete);

        act(&mut model, PromptAction::Delete);
        let effects = act(&mut model, PromptAction::ConfirmDelete);

        assert_eq!(titles(&model), ["Quick question"]);
        assert!(effects.contains(&Effect::RemoveShortcut("prompt.refine".into())));
        assert!(model.editor().is_none());
    }

    #[test]
    fn a_recorded_shortcut_goes_to_the_edited_prompt() {
        let mut model = editing("question");
        assert_eq!(
            act(&mut model, PromptAction::Record),
            [Effect::PauseShortcuts]
        );
        assert!(model.editor().unwrap().shortcut.recording);
        assert!(!model.shortcut().recording);
        let effects = model.act(Action::Press {
            code: D,
            modifiers: Modifiers::CONTROL,
        });
        let [Effect::ResumeShortcuts, Effect::SetShortcut(name, key)] = &effects[..] else {
            panic!("unexpected: {effects:?}");
        };
        assert_eq!(name, "prompt.question");
        model.answer(Answer::ShortcutSet(name.clone(), *key, Ok(())));
        assert_eq!(model.prompts()[1].shortcut, "⌃D");
        assert_eq!(model.shortcut().text, "⌃⇧M");
    }

    #[test]
    fn a_shortcut_in_use_names_the_prompt_that_has_it() {
        let mut model = editing("question");
        let key = shortcuts::parse("ctrl+shift+KeyR").unwrap();
        let taken = Err(ShortcutError::InUse("prompt.refine".into()));
        let name = "prompt.question".to_owned();
        assert_eq!(model.answer(Answer::ShortcutSet(name, key, taken)), []);
        let said = said(model.editor().unwrap().shortcut.notice);
        assert!(said.contains("Refine message"), "{said}");
        assert_eq!(model.shortcut().notice, None);
        assert_eq!(model.prompts()[1].shortcut, "⌃⇧Q");
    }

    #[test]
    fn a_shortcut_can_be_taken_away() {
        let mut model = editing("refine");
        let effects = act(&mut model, PromptAction::ClearShortcut);
        assert!(effects.contains(&Effect::RemoveShortcut("prompt.refine".into())));
        assert_eq!(model.prompts()[0].shortcut, "");
        assert_eq!(model.editor().unwrap().prompt.shortcut, None);
    }

    #[test]
    fn a_shortcut_that_does_not_work_is_marked_until_one_does() {
        let mut model = editing("refine");
        model.shortcut_not_set("prompt.refine", &ShortcutError::Refused("taken".into()));
        assert!(model.prompts()[0].broken);
        assert!(!model.prompts()[1].broken);
        assert_eq!(model.shortcut().notice, None);
        let key = shortcuts::parse("ctrl+KeyD").unwrap();
        model.answer(Answer::ShortcutSet("prompt.refine".into(), key, Ok(())));
        assert!(!model.prompts()[0].broken);
    }

    #[test]
    fn nothing_changes_while_the_stored_settings_are_unreadable() {
        let mut model = unreadable();
        act(&mut model, PromptAction::Edit("refine".into()));
        for action in [
            PromptAction::Add,
            PromptAction::Rename("x".into()),
            PromptAction::ClearShortcut,
            PromptAction::Record,
            PromptAction::MoveDown,
        ] {
            assert_eq!(act(&mut model, action), []);
        }
        act(&mut model, PromptAction::Delete);
        assert_eq!(act(&mut model, PromptAction::ConfirmDelete), []);
        assert_eq!(model.prompts().len(), 2);
    }

    #[test]
    fn closing_the_window_closes_the_editor_and_stops_recording() {
        let mut model = editing("refine");
        act(&mut model, PromptAction::Record);
        assert_eq!(model.act(Action::Close), [Effect::ResumeShortcuts]);
        assert!(model.editor().is_none());
    }
}
