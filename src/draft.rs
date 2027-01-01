//! A text box that the owner can type in and speak into.

use crate::speech::core::SpeechEvent;
use crate::speech::transcript::join;

/// What the microphone is doing for the text box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    /// It is off.
    Off,
    /// Words are taken in as they come. The microphone may still be on its way.
    Listening,
    /// It is off and the last words are awaited.
    Finishing,
}

/// The text box as the microphone finds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cursor {
    /// The text before the selection.
    pub before: String,
    /// The selected text, which spoken words replace.
    pub selected: String,
    /// The text after the selection.
    pub after: String,
}

/// What has to be done after something happened to the microphone. All of it also shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// Start listening.
    Start,
    /// Stop recording and collect the last words.
    Finish,
    /// Stop the speech session and discard what is still coming.
    Cancel,
    /// Nothing but to show the text and the microphone.
    Show,
}

/// The text and the microphone that writes into it.
pub(crate) struct Draft {
    text: String,
    /// How often the text was changed other than by the owner.
    changes: u64,
    /// Where the cursor belongs after the last such change, in UTF-16 units.
    cursor: usize,
    voice: Voice,
    /// What the microphone found.
    around: Cursor,
}

impl Draft {
    /// A box with this text, and the cursor at its end.
    pub(crate) fn new(text: String) -> Self {
        Self {
            cursor: text.encode_utf16().count(),
            text,
            changes: 1,
            voice: Voice::Off,
            around: Cursor::default(),
        }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Changes whenever the box on screen has to take over the text. Otherwise what the owner
    /// has typed there is newer.
    pub(crate) fn changes(&self) -> u64 {
        self.changes
    }

    /// Where the cursor belongs then, in UTF-16 units.
    pub(crate) fn cursor(&self) -> usize {
        self.cursor
    }

    pub(crate) fn voice(&self) -> Voice {
        self.voice
    }

    /// Takes in what the owner typed. While listening the box belongs to the microphone.
    pub(crate) fn edit(&mut self, text: String) -> bool {
        let takes = self.voice == Voice::Off;
        if takes {
            self.text = text;
        }
        takes
    }

    /// Replaces the text.
    pub(crate) fn set(&mut self, text: String) {
        let end = text.encode_utf16().count();
        self.place(text, end);
    }

    /// The microphone button or the dictation shortcut was pressed.
    pub(crate) fn toggle(&mut self, cursor: Cursor) -> Option<Step> {
        if self.voice != Voice::Off {
            return self.stop();
        }
        self.voice = Voice::Listening;
        self.around = cursor;
        self.write("");
        Some(Step::Start)
    }

    /// Ends listening, and waits for the last words.
    pub(crate) fn stop(&mut self) -> Option<Step> {
        if self.voice != Voice::Listening {
            return None;
        }
        self.voice = Voice::Finishing;
        Some(Step::Finish)
    }

    /// Ends listening at once, and keeps the words there are.
    pub(crate) fn cancel(&mut self) -> Option<Step> {
        let was_on = self.voice != Voice::Off;
        self.voice = Voice::Off;
        was_on.then_some(Step::Cancel)
    }

    /// Takes in what the speech session reports.
    pub(crate) fn hear(&mut self, event: SpeechEvent) -> Option<Step> {
        if self.voice == Voice::Off {
            return None;
        }
        match event {
            SpeechEvent::Text(words) => {
                self.write(&words);
                Some(Step::Show)
            }
            SpeechEvent::Idle => self.stop(),
            SpeechEvent::Finished => {
                self.voice = Voice::Off;
                Some(Step::Show)
            }
            SpeechEvent::Failed(_) => self.cancel(),
        }
    }

    /// Puts the spoken words where the cursor was. Without any, the text stays as it was.
    fn write(&mut self, words: &str) {
        let mut text = self.around.before.clone();
        if words.is_empty() {
            text += &self.around.selected;
        } else {
            join(&mut text, words);
        }
        let cursor = text.encode_utf16().count();
        if words.is_empty() {
            text += &self.around.after;
        } else if !self.around.after.is_empty() {
            join(&mut text, &self.around.after);
        }
        self.place(text, cursor);
    }

    fn place(&mut self, text: String, cursor: usize) {
        self.text = text;
        self.cursor = cursor;
        self.changes += 1;
    }
}
