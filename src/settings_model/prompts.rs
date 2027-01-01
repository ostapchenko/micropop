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
    /// Move a prompt to another place in the list.
    Move {
        /// The prompt's ID.
        id: String,
        /// The place it goes to.
        to: usize,
    },
    /// Record a shortcut for the edited prompt.
    Record,
    /// Take away the shortcut of the edited prompt.
    ClearShortcut,
    /// Ask whether to delete the prompt with this ID.
    Delete(String),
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
    /// Whether the owner is asked about deleting it.
    pub asks_to_delete: bool,
}

/// The editor for one prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editor {
    /// The prompt. Its fields in the window are only filled for another ID, as what the owner
    /// types there is newer.
    pub prompt: Prompt,
    /// The shortcut's row.
    pub shortcut: ShortcutView,
    /// Whether the owner is asked about deleting it.
    pub asks_to_delete: bool,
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
                asks_to_delete: self.deleting.as_ref() == Some(&prompt.id),
            })
            .collect()
    }

    /// The editor, if it is open.
    #[must_use]
    pub fn editor(&self) -> Option<Editor> {
        let prompt = self.settings.prompts.get(self.edited_place()?)?;
        Some(Editor {
            shortcut: self.shortcut_view(&prompt.shortcut_name()),
            asks_to_delete: self.deleting.as_ref() == Some(&prompt.id),
            prompt: prompt.clone(),
        })
    }

    fn edited_place(&self) -> Option<usize> {
        self.place_of(self.editing.as_ref()?)
    }

    fn place_of(&self, id: &str) -> Option<usize> {
        let mut prompts = self.settings.prompts.iter();
        prompts.position(|prompt| prompt.id == id)
    }

    pub(super) fn act_on_prompts(&mut self, action: PromptAction) -> Vec<Effect> {
        // Doing anything else answers the question about deleting with no.
        let asked = self.deleting.take();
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
            PromptAction::Move { id, to } => self.move_prompt(&id, to),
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
            PromptAction::Delete(id) => {
                self.deleting = Some(id);
                Vec::new()
            }
            PromptAction::ConfirmDelete => {
                asked.map_or_else(Vec::new, |id| self.delete_prompt(&id))
            }
            PromptAction::KeepIt => Vec::new(),
        }
    }

    /// Opens the editor for this prompt, or closes it.
    pub(super) fn edit(&mut self, id: Option<String>) -> Vec<Effect> {
        let effects = self.stop_recording();
        self.shortcut_notice = None;
        self.editing = id;
        self.deleting = None;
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

    fn move_prompt(&mut self, id: &str, to: usize) -> Vec<Effect> {
        let Some(from) = self.place_of(id) else {
            return Vec::new();
        };
        if to >= self.settings.prompts.len() {
            return Vec::new();
        }
        self.change(|settings| {
            let prompt = settings.prompts.remove(from);
            settings.prompts.insert(to, prompt);
        })
    }

    fn delete_prompt(&mut self, id: &str) -> Vec<Effect> {
        let Some(place) = self.place_of(id).filter(|_| self.can_change()) else {
            return Vec::new();
        };
        let name = self.settings.prompts.get(place).map(Prompt::shortcut_name);
        let mut effects = self.edit(None);
        effects.extend(self.change(|settings| {
            settings.prompts.remove(place);
        }));
        effects.extend(name.map(|name| self.forget_shortcut(name)));
        effects
    }
}

#[cfg(test)]
mod tests {
    use global_hotkey::hotkey::Modifiers;

    use super::super::tests::{opened, said, unreadable};
    use super::super::{Action, Answer, Pane};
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
        assert!(matches!(&*stored, [Effect::Store(settings)]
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
    fn going_back_closes_the_editor_and_changes_nothing_else() {
        let mut model = editing("refine");
        assert_eq!(model.act(Action::Back), []);
        assert!(model.editor().is_none());
        assert_eq!(model.act(Action::Back), [], "there is nowhere to go");
        assert_eq!(titles(&model).len(), 2);
    }

    #[test]
    fn prompts_move_within_the_list() {
        let mut model = opened(true);
        act(&mut model, PromptAction::Add);
        act(&mut model, PromptAction::Done);
        let go = |id: &str, to| PromptAction::Move { id: id.into(), to };
        let stored = act(&mut model, go("refine", 2));
        assert!(matches!(&*stored, [Effect::Store(_)]));
        let moved = ["Quick question", "New prompt", "Refine message"];
        assert_eq!(titles(&model), moved);
        act(&mut model, go("refine", 0));
        assert_eq!(titles(&model)[0], "Refine message");
        for nowhere in [go("refine", 0), go("refine", 3), go("unknown", 1)] {
            assert_eq!(act(&mut model, nowhere), []);
        }
    }

    #[test]
    fn a_prompt_is_deleted_only_after_the_question_and_with_its_shortcut() {
        let mut model = editing("refine");
        let delete = || PromptAction::Delete("refine".into());
        assert_eq!(act(&mut model, PromptAction::ConfirmDelete), []);
        act(&mut model, delete());
        assert!(model.editor().unwrap().asks_to_delete);
        act(&mut model, PromptAction::KeepIt);
        assert!(!model.editor().unwrap().asks_to_delete);

        act(&mut model, delete());
        let effects = act(&mut model, PromptAction::ConfirmDelete);

        assert_eq!(titles(&model), ["Quick question"]);
        assert!(effects.contains(&Effect::RemoveShortcut("prompt.refine".into())));
        assert!(model.editor().is_none());
    }

    #[test]
    fn a_prompt_is_deleted_from_the_list_without_the_editor() {
        let mut model = opened(true);
        act(&mut model, PromptAction::Delete("question".into()));
        let asks: Vec<_> = model
            .prompts()
            .iter()
            .map(|row| row.asks_to_delete)
            .collect();
        assert_eq!(asks, [false, true]);
        act(&mut model, PromptAction::ConfirmDelete);
        assert_eq!(titles(&model), ["Refine message"]);

        act(&mut model, PromptAction::Delete("refine".into()));
        model.act(Action::ShowPane(Pane::Prompts));
        assert!(!model.prompts()[0].asks_to_delete, "leaving is no answer");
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
        let [Effect::ResumeShortcuts, Effect::SetShortcut(name, key)] = &*effects else {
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
            PromptAction::Move {
                id: "refine".into(),
                to: 1,
            },
        ] {
            assert_eq!(act(&mut model, action), []);
        }
        act(&mut model, PromptAction::Delete("refine".into()));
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
