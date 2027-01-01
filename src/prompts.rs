//! The prompts that conversations start with.

use std::fmt;

use serde::{Deserialize, Serialize};

/// What the name of a prompt's shortcut starts with; the prompt's ID follows.
const SHORTCUT_PREFIX: &str = "prompt.";

/// What a conversation is for.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prompt {
    /// Never changes, whatever the name.
    pub id: String,
    /// The name on screen.
    pub name: String,
    /// What the service is told before the conversation.
    pub instructions: String,
    /// The key combination that opens a conversation.
    #[serde(default)]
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
    let prompt = |id: &str, name: &str, shortcut: &str, instructions: &str| Prompt {
        id: id.into(),
        name: name.into(),
        instructions: instructions.into(),
        shortcut: Some(shortcut.into()),
    };
    vec![
        prompt(
            "refine",
            "Refine message",
            "ctrl+shift+KeyR",
            "Improve the clarity, grammar and tone of the user's message. Keep its meaning and \
             language. Reply only with the improved message, as plain text. Apply any follow-up \
             requests to the latest version.",
        ),
        prompt(
            "question",
            "Quick question",
            "ctrl+shift+KeyA",
            "Answer briefly and directly, in plain text.",
        ),
    ]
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
