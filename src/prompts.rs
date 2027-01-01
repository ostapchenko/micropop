//! The prompts the owner can choose from.

use std::fmt;

use crate::config::defaults;

/// What the name of a prompt's shortcut starts with; the prompt's ID follows.
const SHORTCUT_PREFIX: &str = "prompt.";

/// What the AI is asked to do, chosen before the first message.
#[derive(Clone, PartialEq, Eq)]
pub struct Prompt {
    /// Never changes, whatever the name.
    pub id: String,
    /// The name on screen.
    pub name: String,
    /// What the service is told before the messages.
    pub instructions: String,
    /// The key combination that opens it.
    pub shortcut: Option<String>,
}

impl fmt::Debug for Prompt {
    /// Leaves out what the owner wrote, which must not end up in a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Prompt")
            .field("id", &self.id)
            .field("shortcut", &self.shortcut)
            .finish_non_exhaustive()
    }
}

impl Prompt {
    /// The name, or a stand-in while it has none.
    #[must_use]
    pub fn title(&self) -> &str {
        let name = self.name.trim();
        if name.is_empty() { "Untitled" } else { name }
    }

    /// The name its global shortcut is registered under.
    #[must_use]
    pub fn shortcut_name(&self) -> String {
        format!("{SHORTCUT_PREFIX}{}", self.id)
    }
}

/// The ID of the prompt that a global shortcut of this name opens.
#[must_use]
pub fn of_shortcut(name: &str) -> Option<&str> {
    name.strip_prefix(SHORTCUT_PREFIX)
}

/// The prompts Micropop comes with.
#[must_use]
pub fn ready_made() -> Vec<Prompt> {
    defaults::PROMPTS
        .iter()
        .map(|one| Prompt {
            id: one.id.into(),
            name: one.name.into(),
            instructions: one.instructions.into(),
            shortcut: Some(one.shortcut.into()),
        })
        .collect()
}

/// A new prompt with an ID that none of these has.
#[must_use]
pub fn another(prompts: &[Prompt]) -> Prompt {
    let id = (0..=prompts.len())
        .map(|number| format!("own-{number}"))
        .find(|id| prompts.iter().all(|prompt| prompt.id != *id))
        // Never needed: there is one number more than there are prompts.
        .unwrap_or_default();
    Prompt {
        id,
        name: "New prompt".into(),
        instructions: String::new(),
        shortcut: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_prompt_gets_an_id_of_its_own() {
        let mut prompts = ready_made();
        for _ in 0..3 {
            prompts.push(another(&prompts));
        }
        prompts.remove(2);
        let new = another(&prompts);
        assert!(prompts.iter().all(|prompt| prompt.id != new.id));
    }

    #[test]
    fn a_shortcut_s_name_leads_back_to_its_prompt() {
        let prompt = &ready_made()[0];
        assert_eq!(of_shortcut(&prompt.shortcut_name()), Some("refine"));
        assert_eq!(of_shortcut("dictation"), None);
    }

    #[test]
    fn debug_output_hides_what_the_owner_wrote() {
        let debug = format!("{:?}", ready_made()[0]);
        assert!(!debug.contains("Improve"), "{debug}");
    }
}
