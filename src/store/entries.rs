//! The entries of History that are still being written.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{Record, SaveKind, Store, StoreError, Translated};
use crate::debug::debug_name_only;
use crate::dictation::Status;

/// The History entry of one dictation, created by its first save.
///
/// Its ID is known only on the thread that uses the [`Store`], so saves queued one after
/// another reach the same entry in order, without anyone waiting for the ID.
#[derive(Clone)]
pub struct DictationEntry {
    created_ms: i64,
    /// `None` until the entry exists, and again once the next save must create another.
    id: Arc<Mutex<Option<i64>>>,
}

debug_name_only!(DictationEntry);

impl DictationEntry {
    /// The entry of a dictation started at this time; nothing is written yet.
    #[must_use]
    pub fn new(started: SystemTime) -> Self {
        Self {
            created_ms: epoch_ms(started),
            id: Arc::default(),
        }
    }

    /// Writes the dictation, creating the entry if there is none. An entry deleted from History
    /// stays deleted.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn save(&self, store: &mut Store, text: &str, status: Status) -> Result<(), StoreError> {
        let mut id = self.id();
        let id = match *id {
            Some(id) => id,
            None => *id.insert(store.create_dictation(self.created_ms, text)?),
        };
        store.update_dictation(id, text, status)
    }

    /// Removes the entry if there is one; a later save creates another.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn discard(&self, store: &mut Store) -> Result<(), StoreError> {
        let mut id = self.id();
        if let Some(created) = *id {
            store.delete(created)?;
            *id = None;
        }
        Ok(())
    }

    /// Notes that the owner has changed the text, so that it is saved again even if the entry
    /// was deleted from History before.
    ///
    /// # Errors
    /// If the database cannot be read.
    pub fn edited(&self, store: &mut Store) -> Result<(), StoreError> {
        let mut id = self.id();
        if let Some(created) = *id
            && !store.has(created)?
        {
            *id = None;
        }
        Ok(())
    }

    fn id(&self) -> MutexGuard<'_, Option<i64>> {
        lock(&self.id)
    }
}

/// The History entry of one prompt, which works like a [`DictationEntry`].
#[derive(Clone, Default)]
pub struct PromptingEntry {
    id: Arc<Mutex<Option<i64>>>,
}

debug_name_only!(PromptingEntry);

impl PromptingEntry {
    /// The entry of a prompt that is in History under this ID.
    #[must_use]
    pub fn saved(id: i64) -> Self {
        Self {
            id: Arc::new(Mutex::new(Some(id))),
        }
    }

    /// Writes the messages. One deleted from History stays deleted until the owner sends
    /// another message.
    ///
    /// # Errors
    /// If the database cannot be used.
    pub fn save(
        &self,
        store: &mut Store,
        record: &Record,
        kind: SaveKind,
    ) -> Result<(), StoreError> {
        let mut id = lock(&self.id);
        let known = match *id {
            Some(known) if store.has(known)? => Some(known),
            Some(_) if kind == SaveKind::Update => return Ok(()),
            Some(_) | None => None,
        };
        *id = Some(store.write_prompting(known, record)?);
        Ok(())
    }
}

/// The History entry of one translation, which works like a [`DictationEntry`].
#[derive(Clone, Default)]
pub struct TranslationEntry {
    id: Arc<Mutex<Option<i64>>>,
}

debug_name_only!(TranslationEntry);

impl TranslationEntry {
    /// Writes the translation, creating the entry if there is none. An entry deleted from
    /// History stays deleted.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn save(&self, store: &mut Store, translated: &Translated) -> Result<(), StoreError> {
        let mut id = lock(&self.id);
        if let Some(id) = *id {
            return store.update_translation(id, translated);
        }
        *id = Some(store.add_translation(translated)?);
        Ok(())
    }
}

fn lock(id: &Mutex<Option<i64>>) -> MutexGuard<'_, Option<i64>> {
    // It only ever holds a finished value, so a panic elsewhere does not spoil it.
    id.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A moment in milliseconds since the Unix epoch.
#[must_use]
pub fn epoch_ms(moment: SystemTime) -> i64 {
    let since_epoch = moment.duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since_epoch.as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use diesel::connection::SimpleConnection;

    use super::super::history::Kind;
    use super::super::tests::{message, open, prompt, record, rows, texts, translated};
    use super::super::{About, EntryId};
    use super::*;
    use crate::text::Role;

    #[test]
    fn a_save_after_a_discard_creates_the_entry_again() {
        let (_dir, _path, mut store) = open();
        let entry = DictationEntry::new(UNIX_EPOCH);
        entry.save(&mut store, "uh", Status::Canceled).unwrap();
        entry.discard(&mut store).unwrap();

        entry.save(&mut store, "typed", Status::Failed).unwrap();

        assert_eq!(
            texts(&store.page(Some(Kind::Dictation), 0).unwrap()),
            ["typed"]
        );
    }

    #[test]
    fn a_dictation_deleted_from_history_stays_deleted_when_it_is_saved_again() {
        let (_dir, _path, mut store) = open();
        let entry = DictationEntry::new(UNIX_EPOCH);
        entry.save(&mut store, "one", Status::Completed).unwrap();
        // An edit made before the deletion does not bring the text back either.
        entry.edited(&mut store).unwrap();
        store.clear(Some(Kind::Dictation)).unwrap();

        entry
            .save(&mut store, "one, edited", Status::Completed)
            .unwrap();

        assert_eq!(
            texts(&store.page(Some(Kind::Dictation), 0).unwrap()),
            [""; 0]
        );
    }

    #[test]
    fn a_dictation_edited_after_it_was_deleted_is_saved_as_a_new_entry() {
        let (_dir, _path, mut store) = open();
        let entry = DictationEntry::new(UNIX_EPOCH);
        entry.save(&mut store, "one", Status::Completed).unwrap();
        store.clear(Some(Kind::Dictation)).unwrap();

        entry.edited(&mut store).unwrap();
        assert_eq!(
            texts(&store.page(Some(Kind::Dictation), 0).unwrap()),
            [""; 0]
        );
        entry.save(&mut store, "two", Status::Completed).unwrap();
        entry.edited(&mut store).unwrap();
        entry.save(&mut store, "two!", Status::Completed).unwrap();

        assert_eq!(
            texts(&store.page(Some(Kind::Dictation), 0).unwrap()),
            ["two!"]
        );
    }

    #[test]
    fn a_prompt_comes_back_as_it_was_saved_last() {
        let (_dir, path, mut store) = open();
        let entry = PromptingEntry::default();
        let mut talk = record(5);
        entry.save(&mut store, &talk, SaveKind::Sent).unwrap();
        talk.active_ms = 9;
        talk.messages.pop();
        talk.messages
            .push(message(Role::Assistant, "half an ans", false));
        entry.save(&mut store, &talk, SaveKind::Update).unwrap();
        drop(store);

        // As after a crash: the answer is still marked incomplete.
        let mut store = Store::open(&path).unwrap();
        let page = store.page(Some(Kind::Prompt), 0).unwrap();
        let [shown] = &*page.entries else {
            panic!("expected one entry");
        };
        assert_eq!(shown.created_ms, 9);
        assert_eq!(
            shown.about,
            About::Prompting {
                title: "Refine message".into(),
                first: "question".into()
            }
        );
        assert_eq!(shown.text, "You: question\n\nAI (incomplete): half an ans");
        assert_eq!(shown.id, EntryId::Prompting(1));
        assert_eq!(store.prompting(1).unwrap(), Some(talk));
    }

    #[test]
    fn messages_taken_back_are_gone_from_the_database() {
        let (_dir, _path, mut store) = open();
        let entry = PromptingEntry::default();
        let mut talk = record(5);
        entry.save(&mut store, &talk, SaveKind::Sent).unwrap();
        talk.messages.pop();
        entry.save(&mut store, &talk, SaveKind::Sent).unwrap();
        assert_eq!(rows(&mut store), 1);
    }

    #[test]
    fn a_deleted_prompt_comes_back_only_with_a_new_message() {
        let (_dir, _path, mut store) = open();
        let entry = PromptingEntry::default();
        entry.save(&mut store, &record(5), SaveKind::Sent).unwrap();
        let id = lock(&entry.id).unwrap();
        store.delete(id).unwrap();
        assert_eq!(rows(&mut store), 0);
        assert!(store.prompting(id).unwrap().is_none());

        entry
            .save(&mut store, &record(6), SaveKind::Update)
            .unwrap();
        assert_eq!(store.page(Some(Kind::Prompt), 0).unwrap().entries, []);

        entry.save(&mut store, &record(7), SaveKind::Sent).unwrap();
        assert_eq!(store.page(Some(Kind::Prompt), 0).unwrap().entries.len(), 1);
    }

    #[test]
    fn a_reopened_prompt_goes_on_in_the_same_entry() {
        let (_dir, _path, mut store) = open();
        let id = prompt(&mut store, &record(5));
        PromptingEntry::saved(id)
            .save(&mut store, &record(6), SaveKind::Sent)
            .unwrap();
        let page = store.page(Some(Kind::Prompt), 0).unwrap();
        assert_eq!(page.entries.len(), 1);
        assert_eq!(page.entries[0].id, EntryId::Prompting(id));
    }

    #[test]
    fn a_translation_that_goes_on_stays_one_entry_and_a_deleted_one_stays_away() {
        let (_dir, _path, mut store) = open();
        let entry = TranslationEntry::default();
        entry.save(&mut store, &translated(1, None)).unwrap();
        entry.save(&mut store, &translated(2, Some("en"))).unwrap();
        let page = store.page(Some(Kind::Translation), 0).unwrap();
        assert_eq!(texts(&page), ["English: Hello\n\nUkrainian: Привіт"]);
        store.clear(Some(Kind::Translation)).unwrap();
        entry.save(&mut store, &translated(3, None)).unwrap();
        assert_eq!(
            store
                .page(Some(Kind::Translation), 0)
                .unwrap()
                .entries
                .len(),
            0
        );
    }

    #[test]
    fn an_entry_that_could_not_be_created_is_created_by_the_next_save() {
        let (_dir, _path, mut store) = open();
        let entry = DictationEntry::new(UNIX_EPOCH);
        store.conn.batch_execute("PRAGMA query_only = ON").unwrap();
        assert!(entry.save(&mut store, "one", Status::InProgress).is_err());
        store.conn.batch_execute("PRAGMA query_only = OFF").unwrap();

        entry
            .save(&mut store, "one two", Status::Completed)
            .unwrap();

        let page = store.page(Some(Kind::Dictation), 0).unwrap();
        assert_eq!(texts(&page), ["one two"]);
    }
}
