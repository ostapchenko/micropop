//! Opens a feature with the text that is selected in the app in front.

use std::time::Instant;

use super::{Controller, Platform, Session};
use crate::typing::Readiness;

/// What opens once the selected text is known.
pub(super) enum Opening {
    /// A conversation with the prompt of this ID.
    Conversation(String),
    /// A translation.
    Translation,
}

/// What waits for the selected text.
pub(super) struct Selecting {
    session: Session,
    opening: Opening,
}

impl<P: Platform> Controller<P> {
    /// Opens this with the selected text, or without one if it cannot be read.
    pub(super) fn open_with_selection(&mut self, opening: Opening, now: Instant) {
        // In Micropop's own windows nothing is selected for this, and password fields are not
        // looked at.
        if self.platform.is_active() || self.platform.typing_readiness() != Readiness::Ready {
            return self.open_opening(opening, None, now);
        }
        let session = self.next_session();
        self.selecting = Some(Selecting { session, opening });
        self.platform.read_selection(session);
    }

    /// Takes in the selected text, if there is any. An earlier answer comes too late.
    pub(crate) fn selection_read(&mut self, session: Session, text: Option<String>, now: Instant) {
        let wanted = self
            .selecting
            .take_if(|selecting| selecting.session == session);
        if let Some(selecting) = wanted {
            self.open_opening(selecting.opening, text, now);
        }
    }

    fn open_opening(&mut self, opening: Opening, text: Option<String>, now: Instant) {
        match opening {
            Opening::Conversation(id) => self.converse_about(&id, text, now),
            Opening::Translation => self.start_translation(text, now),
        }
    }
}
