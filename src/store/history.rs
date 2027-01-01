//! Listing, writing and deleting what is in History.

use std::collections::BTreeMap;
use std::fmt;

use diesel::dsl::exists;
use diesel::prelude::*;
use diesel::select;

use super::models::{
    HistoryDictation, HistoryEntry, HistoryMessage, HistoryPrompt, HistoryTranslation,
    NewHistoryEntry,
};
use super::schema::{
    history_dictations, history_entries, history_messages, history_prompts, history_translations,
};
use super::{Store, StoreError};
use crate::config::behavior::PAGE_SIZE;
use crate::debug::debug_name_only;
use crate::dictation::Status;
use crate::languages;
use crate::text::{Message, Role, transcript};
use crate::translation;

/// A kind of entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Dictations.
    Dictation,
    /// Prompts with their messages.
    Prompt,
    /// Translations.
    Translation,
}

impl Kind {
    /// The text it is saved as.
    fn name(self) -> &'static str {
        match self {
            Self::Dictation => "dictation",
            Self::Prompt => "prompt",
            Self::Translation => "translation",
        }
    }
}

/// What kind of entry it is, and what only that kind has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// A dictation, and how it ended.
    Dictation(Status),
    /// A prompt with its messages.
    Prompting {
        /// The name of its prompt.
        title: String,
        /// How its first message begins.
        first: String,
    },
    /// A translation.
    Translation {
        /// The code of the language of the text, if it is known.
        from: Option<String>,
        /// The code of the language of the translation.
        to: String,
    },
}

/// Identifies an entry. No two have the same number, whatever their kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryId {
    /// The dictation with this number.
    Dictation(i64),
    /// The prompt entry with this number.
    Prompting(i64),
    /// The translation with this number.
    Translation(i64),
}

/// One dictation, prompt or translation in History.
#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    /// Identifies the entry for updates and deletion.
    pub id: EntryId,
    /// When the dictation started, the prompt last went on or the translation was first finished,
    /// in milliseconds since the Unix epoch.
    pub created_ms: i64,
    /// What kind of entry it is.
    pub about: About,
    /// The dictated text, the prompt with its messages, or the text with its translation.
    pub text: String,
}

impl fmt::Debug for Entry {
    /// Leaves out the text, which must not end up in a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entry")
            .field("id", &self.id)
            .field("created_ms", &self.created_ms)
            .finish_non_exhaustive()
    }
}

/// One page of History, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The entries on this page.
    pub entries: Vec<Entry>,
    /// The number of this page, starting at 0.
    pub page: usize,
    /// How many pages there are; at least 1.
    pub pages: usize,
}

/// A prompt with its messages, as it is saved.
#[derive(Clone, PartialEq, Eq)]
pub struct Record {
    /// When it started, in milliseconds since the Unix epoch.
    pub created_ms: i64,
    /// When the last message was written, likewise.
    pub active_ms: i64,
    /// The ID of its prompt.
    pub prompt: String,
    /// The name the prompt had.
    pub title: String,
    /// The instructions the prompt had.
    pub instructions: String,
    /// Everything said.
    pub messages: Vec<Message>,
}

debug_name_only!(Record);

/// A translation as it is saved.
#[derive(Clone, PartialEq, Eq)]
pub struct Translated {
    /// When it was finished, in milliseconds since the Unix epoch.
    pub created_ms: i64,
    /// What was translated, and into what.
    pub job: translation::Job,
    /// The translation.
    pub result: String,
}

debug_name_only!(Translated);

/// Why a prompt is saved, which decides whether one deleted meanwhile comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveKind {
    /// The owner sent a message, and so goes on with it.
    Sent,
    /// Anything else.
    Update,
}

/// An entry with the details of its kind, as they are read together.
type Joined = (
    HistoryEntry,
    Option<HistoryDictation>,
    Option<HistoryPrompt>,
    Option<HistoryTranslation>,
);

/// The entries of this kind, or of every one, except a dictation in progress.
macro_rules! listed {
    ($kind:expr) => {{
        let status = history_dictations::status.nullable();
        let finished = status
            .is_null()
            .or(status.ne(status_name(Status::InProgress)));
        let query = history_entries::table
            .left_join(history_dictations::table)
            .left_join(history_prompts::table)
            .left_join(history_translations::table)
            .filter(finished)
            .into_boxed();
        match $kind {
            Some(kind) => query.filter(history_entries::kind.eq(Kind::name(kind))),
            None => query,
        }
    }};
}

impl Store {
    /// Returns a page of this kind, or of everything, except a dictation in progress. Past the
    /// end gives the last page.
    ///
    /// # Errors
    /// If the database cannot be read or holds an entry that is not known.
    pub fn page(&mut self, kind: Option<Kind>, page: usize) -> Result<Page, StoreError> {
        let count: i64 = listed!(kind).count().get_result(&mut self.conn)?;
        let (page, pages) = place(page, u32::try_from(count).unwrap_or(u32::MAX));
        let rows: Vec<Joined> = listed!(kind)
            .order((
                history_entries::active_at.desc(),
                history_entries::id.desc(),
            ))
            .limit(PAGE_SIZE.into())
            .offset(i64::from(page) * i64::from(PAGE_SIZE))
            .select((
                HistoryEntry::as_select(),
                Option::<HistoryDictation>::as_select(),
                Option::<HistoryPrompt>::as_select(),
                Option::<HistoryTranslation>::as_select(),
            ))
            .load(&mut self.conn)?;
        let prompts = rows.iter().filter(|row| row.2.is_some());
        let mut messages = self.messages(prompts.map(|row| row.0.id).collect())?;
        let entries = rows
            .into_iter()
            .map(|row| {
                let messages = messages.remove(&row.0.id).unwrap_or_default();
                read_entry(row, &messages)
            })
            .collect::<Result<_, _>>()?;
        Ok(Page {
            entries,
            page: page as usize,
            pages: pages as usize,
        })
    }

    /// Removes one entry.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn delete(&mut self, id: i64) -> Result<(), StoreError> {
        diesel::delete(history_entries::table.find(id)).execute(&mut self.conn)?;
        Ok(())
    }

    /// Removes every entry of this kind, or everything, except a dictation in progress.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn clear(&mut self, kind: Option<Kind>) -> Result<(), StoreError> {
        let mut all = diesel::delete(history_entries::table)
            .filter(history_entries::id.ne_all(in_progress()))
            .into_boxed();
        if let Some(kind) = kind {
            all = all.filter(history_entries::kind.eq(kind.name()));
        }
        all.execute(&mut self.conn)?;
        Ok(())
    }

    /// Removes what was last active before this moment, except a dictation in progress. Returns
    /// whether there was anything.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn delete_before(&mut self, ms: i64) -> Result<bool, StoreError> {
        let deleted = diesel::delete(history_entries::table)
            .filter(history_entries::active_at.lt(ms))
            .filter(history_entries::id.ne_all(in_progress()))
            .execute(&mut self.conn)?;
        Ok(deleted > 0)
    }

    /// Whether the entry is still there.
    pub(super) fn has(&mut self, id: i64) -> Result<bool, StoreError> {
        let entry = history_entries::table.find(id);
        Ok(select(exists(entry)).get_result(&mut self.conn)?)
    }

    /// Marks dictations in progress as failed: only one Micropop runs at a time, so they are left
    /// over from one that stopped unexpectedly.
    pub(super) fn fail_unfinished(&mut self) -> Result<(), StoreError> {
        let unfinished = history_dictations::status.eq(status_name(Status::InProgress));
        diesel::update(history_dictations::table.filter(unfinished))
            .set(history_dictations::status.eq(status_name(Status::Failed)))
            .execute(&mut self.conn)?;
        Ok(())
    }

    /// Adds an in-progress dictation and returns its ID.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn create_dictation(&mut self, created_ms: i64, text: &str) -> Result<i64, StoreError> {
        self.conn.transaction(|conn| {
            let entry_id = add_entry(conn, Kind::Dictation, created_ms, created_ms)?;
            diesel::insert_into(history_dictations::table)
                .values(HistoryDictation {
                    entry_id,
                    status: status_name(Status::InProgress).into(),
                    text: text.into(),
                })
                .execute(conn)?;
            Ok(entry_id)
        })
    }

    /// Replaces a dictation's text and status; a deleted one stays deleted.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn update_dictation(
        &mut self,
        id: i64,
        text: &str,
        status: Status,
    ) -> Result<(), StoreError> {
        diesel::update(history_dictations::table.find(id))
            .set(HistoryDictation {
                entry_id: id,
                status: status_name(status).into(),
                text: text.into(),
            })
            .execute(&mut self.conn)?;
        Ok(())
    }

    /// Writes a translation and returns its ID.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn add_translation(&mut self, translated: &Translated) -> Result<i64, StoreError> {
        let created = translated.created_ms;
        self.conn.transaction(|conn| {
            let id = add_entry(conn, Kind::Translation, created, created)?;
            diesel::insert_into(history_translations::table)
                .values(translation_row(id, translated))
                .execute(conn)?;
            Ok(id)
        })
    }

    /// Replaces a translation; a deleted one stays deleted.
    pub(super) fn update_translation(
        &mut self,
        id: i64,
        translated: &Translated,
    ) -> Result<(), StoreError> {
        diesel::update(history_translations::table.find(id))
            .set(translation_row(id, translated))
            .execute(&mut self.conn)?;
        Ok(())
    }

    /// Returns a prompt with its messages; `None` if it was deleted.
    ///
    /// # Errors
    /// If the database cannot be read.
    pub fn prompting(&mut self, id: i64) -> Result<Option<Record>, StoreError> {
        let found: Option<(HistoryEntry, HistoryPrompt)> = history_entries::table
            .inner_join(history_prompts::table)
            .filter(history_entries::id.eq(id))
            .select((HistoryEntry::as_select(), HistoryPrompt::as_select()))
            .first(&mut self.conn)
            .optional()?;
        let Some((entry, prompt)) = found else {
            return Ok(None);
        };
        let messages = self.messages(vec![id])?.remove(&id).unwrap_or_default();
        Ok(Some(Record {
            created_ms: entry.created_at,
            active_ms: entry.active_at,
            prompt: prompt.prompt_id,
            title: prompt.title,
            instructions: prompt.instructions,
            messages,
        }))
    }

    /// Writes a prompt under this ID, or a new one, and returns the ID.
    pub(super) fn write_prompting(
        &mut self,
        id: Option<i64>,
        record: &Record,
    ) -> Result<i64, StoreError> {
        self.conn.transaction(|conn| {
            let id = if let Some(id) = id {
                diesel::update(history_entries::table.find(id))
                    .set(history_entries::active_at.eq(record.active_ms))
                    .execute(conn)?;
                id
            } else {
                let id = add_entry(conn, Kind::Prompt, record.created_ms, record.active_ms)?;
                diesel::insert_into(history_prompts::table)
                    .values(HistoryPrompt {
                        entry_id: id,
                        prompt_id: record.prompt.clone(),
                        title: record.title.clone(),
                        instructions: record.instructions.clone(),
                    })
                    .execute(conn)?;
                id
            };
            let rows: Vec<_> = (0..)
                .zip(&record.messages)
                .map(|(position, message)| HistoryMessage {
                    entry_id: id,
                    position,
                    role: role_name(message.role).into(),
                    text: message.text.clone(),
                    complete: message.complete,
                })
                .collect();
            let old = history_messages::entry_id.eq(id);
            diesel::delete(history_messages::table.filter(old)).execute(conn)?;
            diesel::insert_into(history_messages::table)
                .values(rows)
                .execute(conn)?;
            Ok(id)
        })
    }

    /// The messages of these prompts, each in their order.
    fn messages(&mut self, prompts: Vec<i64>) -> Result<BTreeMap<i64, Vec<Message>>, StoreError> {
        let rows: Vec<HistoryMessage> = history_messages::table
            .filter(history_messages::entry_id.eq_any(prompts))
            .order((history_messages::entry_id, history_messages::position))
            .select(HistoryMessage::as_select())
            .load(&mut self.conn)?;
        let mut messages = BTreeMap::<_, Vec<_>>::new();
        for row in rows {
            messages.entry(row.entry_id).or_default().push(Message {
                role: role_named(&row.role)?,
                text: row.text,
                complete: row.complete,
            });
        }
        Ok(messages)
    }
}

/// The IDs of dictations that are still going on.
#[diesel::dsl::auto_type]
fn in_progress() -> _ {
    let status: &'static str = status_name(Status::InProgress);
    history_dictations::table
        .filter(history_dictations::status.eq(status))
        .select(history_dictations::entry_id)
}

fn add_entry(
    conn: &mut SqliteConnection,
    kind: Kind,
    created_at: i64,
    active_at: i64,
) -> Result<i64, StoreError> {
    Ok(diesel::insert_into(history_entries::table)
        .values(NewHistoryEntry {
            kind: kind.name(),
            created_at,
            active_at,
        })
        .returning(history_entries::id)
        .get_result(conn)?)
}

fn translation_row(entry_id: i64, translated: &Translated) -> HistoryTranslation {
    let Translated { job, result, .. } = translated;
    HistoryTranslation {
        entry_id,
        from_language: job.from.clone(),
        to_language: job.to.clone(),
        text: job.text.clone(),
        result: result.clone(),
    }
}

fn read_entry(row: Joined, messages: &[Message]) -> Result<Entry, StoreError> {
    let (HistoryEntry { id, active_at, .. }, dictation, prompt, translation) = row;
    let (id, about, text) = match (dictation, prompt, translation) {
        (Some(one), None, None) => (
            EntryId::Dictation(id),
            About::Dictation(status_named(&one.status)?),
            one.text,
        ),
        (None, Some(one), None) => (
            EntryId::Prompting(id),
            About::Prompting {
                title: one.title,
                first: messages.first().map_or_default(|first| first.text.clone()),
            },
            transcript(messages),
        ),
        (None, None, Some(one)) => {
            let titled = one.from_language.as_deref().map_or("Text", languages::name);
            let text = format!(
                "{titled}: {}\n\n{}: {}",
                one.text,
                languages::name(&one.to_language),
                one.result
            );
            let (from, to) = (one.from_language, one.to_language);
            (
                EntryId::Translation(id),
                About::Translation { from, to },
                text,
            )
        }
        _ => return Err(StoreError::UnknownEntry),
    };
    Ok(Entry {
        id,
        created_ms: active_at,
        about,
        text,
    })
}

/// The page to show and how many there are, for this many entries.
fn place(page: usize, count: u32) -> (u32, u32) {
    let pages = count.div_ceil(PAGE_SIZE).max(1);
    let page = u32::try_from(page).map_or(pages - 1, |page| page.min(pages - 1));
    (page, pages)
}

/// The text a status is saved as.
fn status_name(status: Status) -> &'static str {
    match status {
        Status::InProgress => "in_progress",
        Status::Completed => "completed",
        Status::Canceled => "canceled",
        Status::Failed => "failed",
    }
}

fn status_named(name: &str) -> Result<Status, StoreError> {
    [
        Status::InProgress,
        Status::Completed,
        Status::Canceled,
        Status::Failed,
    ]
    .into_iter()
    .find(|&status| status_name(status) == name)
    .ok_or(StoreError::UnknownEntry)
}

/// The text a role is saved as.
fn role_name(role: Role) -> &'static str {
    match role {
        Role::User => "user",
        Role::Assistant => "assistant",
    }
}

fn role_named(name: &str) -> Result<Role, StoreError> {
    [Role::User, Role::Assistant]
        .into_iter()
        .find(|&role| role_name(role) == name)
        .ok_or(StoreError::UnknownEntry)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::tests::{add, open, prompt, record, rows, texts, translated};
    use super::*;

    #[test]
    fn history_is_split_into_pages_of_twenty_newest_first() {
        let (_dir, _path, mut store) = open();
        for n in 0..45 {
            add(&mut store, n, &n.to_string(), Status::Completed);
        }

        let pages: Vec<Page> = (0..3)
            .map(|n| store.page(Some(Kind::Dictation), n).unwrap())
            .collect();

        let sizes: Vec<usize> = pages.iter().map(|p| p.entries.len()).collect();
        assert_eq!(sizes, [20, 20, 5]);
        assert!(pages.iter().all(|p| p.pages == 3));
        assert_eq!(pages[1].page, 1);
        let created: Vec<i64> = pages
            .iter()
            .flat_map(|p| p.entries.iter().map(|e| e.created_ms))
            .collect();
        assert_eq!(created, (0..45).rev().collect::<Vec<_>>());
    }

    #[test]
    fn newest_is_decided_by_creation_time_then_id() {
        let (_dir, _path, mut store) = open();
        add(&mut store, 2, "late", Status::Completed);
        add(&mut store, 1, "early", Status::Completed);
        add(&mut store, 2, "late, added last", Status::Completed);

        let page = store.page(Some(Kind::Dictation), 0).unwrap();

        assert_eq!(texts(&page), ["late, added last", "late", "early"]);
    }

    #[test]
    fn a_page_past_the_end_gives_the_last_page() {
        let (_dir, _path, mut store) = open();
        for n in 0..21 {
            add(&mut store, n, &n.to_string(), Status::Completed);
        }

        let page = store.page(Some(Kind::Dictation), usize::MAX).unwrap();

        assert_eq!((page.page, page.pages), (1, 2));
        assert_eq!(texts(&page), ["0"]);
    }

    #[test]
    fn empty_history_has_one_page() {
        let (_dir, _path, mut store) = open();

        let page = store.page(Some(Kind::Dictation), 0).unwrap();

        assert_eq!((page.page, page.pages), (0, 1));
        assert_eq!(page.entries, []);
    }

    #[test]
    fn an_update_replaces_text_and_status() {
        let (_dir, _path, mut store) = open();
        for status in [Status::Completed, Status::Canceled, Status::Failed] {
            let id = store.create_dictation(7, "draft").unwrap();
            store.update_dictation(id, "final", status).unwrap();

            let entry = store
                .page(Some(Kind::Dictation), 0)
                .unwrap()
                .entries
                .remove(0);

            let expected = Entry {
                id: EntryId::Dictation(id),
                created_ms: 7,
                about: About::Dictation(status),
                text: "final".into(),
            };
            assert_eq!(entry, expected);
            store.delete(id).unwrap();
        }
    }

    #[test]
    fn in_progress_entries_are_hidden_and_survive_clearing() {
        let (_dir, _path, mut store) = open();
        add(&mut store, 1, "done", Status::Completed);
        let id = store.create_dictation(2, "live").unwrap();

        assert_eq!(
            texts(&store.page(Some(Kind::Dictation), 0).unwrap()),
            ["done"]
        );
        store.clear(Some(Kind::Dictation)).unwrap();
        assert_eq!(store.page(Some(Kind::Dictation), 0).unwrap().entries, []);

        store
            .update_dictation(id, "live", Status::Completed)
            .unwrap();
        assert_eq!(
            texts(&store.page(Some(Kind::Dictation), 0).unwrap()),
            ["live"]
        );
    }

    #[test]
    fn reopening_marks_unfinished_entries_as_failed() {
        let (_dir, path, mut store) = open();
        store.create_dictation(1, "cut off").unwrap();
        drop(store);

        let page = Store::open(&path)
            .unwrap()
            .page(Some(Kind::Dictation), 0)
            .unwrap();

        assert_eq!(texts(&page), ["cut off"]);
        assert_eq!(page.entries[0].about, About::Dictation(Status::Failed));
    }

    #[test]
    fn delete_removes_only_that_entry() {
        let (_dir, _path, mut store) = open();
        let first = add(&mut store, 1, "first", Status::Completed);
        add(&mut store, 2, "second", Status::Completed);

        store.delete(first).unwrap();

        assert_eq!(
            texts(&store.page(Some(Kind::Dictation), 0).unwrap()),
            ["second"]
        );
    }

    #[test]
    fn deleted_text_is_overwritten_in_the_file() {
        let (_dir, path, mut store) = open();
        let secret = "zebra-quartz-".repeat(8);
        let id = add(&mut store, 1, &secret, Status::Completed);
        let holds_secret = || {
            let bytes = fs::read(&path).unwrap();
            bytes.windows(secret.len()).any(|w| w == secret.as_bytes())
        };
        assert!(holds_secret());

        store.delete(id).unwrap();

        assert!(!holds_secret());
    }

    #[test]
    fn everything_is_one_list_by_time_across_pages() {
        let (_dir, _path, mut store) = open();
        for ms in 0..15 {
            add(&mut store, 2 * ms, "dictation", Status::Completed);
            prompt(&mut store, &record(2 * ms + 1));
        }
        add(&mut store, 99, "live", Status::InProgress);
        let pages = [store.page(None, 0).unwrap(), store.page(None, 1).unwrap()];
        assert_eq!((pages[0].pages, pages[0].entries.len()), (2, 20));
        let times = pages.iter().flat_map(|page| &page.entries);
        let times: Vec<_> = times.map(|entry| entry.created_ms).collect();
        assert_eq!(times, (0..30).rev().collect::<Vec<_>>());
        let newest = &pages[0].entries[..2];
        assert!(matches!(newest[0].about, About::Prompting { .. }));
        assert_eq!(newest[1].about, About::Dictation(Status::Completed));
    }

    #[test]
    fn prompts_are_paged_by_their_last_message() {
        let (_dir, _path, mut store) = open();
        for active_ms in [3, 1, 2] {
            prompt(&mut store, &record(active_ms));
        }
        for _ in 0..PAGE_SIZE {
            prompt(&mut store, &record(0));
        }
        let page = store.page(Some(Kind::Prompt), 0).unwrap();
        let times: Vec<_> = page.entries.iter().map(|one| one.created_ms).collect();
        assert_eq!(times[..4], [3, 2, 1, 0]);
        assert_eq!((page.entries.len(), page.pages), (20, 2));
        assert_eq!(store.page(Some(Kind::Prompt), 9).unwrap().page, 1);
    }

    #[test]
    fn what_is_old_is_deleted_except_a_dictation_in_progress() {
        let (_dir, _path, mut store) = open();
        add(&mut store, 1, "live", Status::InProgress);
        for ms in [4, 5] {
            add(&mut store, ms, "dictation", Status::Completed);
            prompt(&mut store, &record(ms));
        }
        assert!(store.delete_before(5).unwrap());
        assert!(!store.delete_before(5).unwrap());
        let left = store.page(None, 0).unwrap().entries;
        assert!(left.len() == 2 && left.iter().all(|entry| entry.created_ms == 5));
        assert!(store.has(1).unwrap());

        store.clear(Some(Kind::Prompt)).unwrap();
        assert_eq!(rows(&mut store), 0);
        assert_eq!(
            store.page(Some(Kind::Dictation), 0).unwrap().entries.len(),
            1
        );
    }

    #[test]
    fn translations_are_listed_with_everything_else_and_by_themselves() {
        let (_dir, _path, mut store) = open();
        add(&mut store, 2, "said", Status::Completed);
        store.add_translation(&translated(1, Some("en"))).unwrap();
        store.add_translation(&translated(3, None)).unwrap();
        let both = [
            "Text: Hello\n\nUkrainian: Привіт",
            "English: Hello\n\nUkrainian: Привіт",
        ];
        assert_eq!(
            texts(&store.page(Some(Kind::Translation), 0).unwrap()),
            both
        );
        let all = store.page(None, 0).unwrap();
        assert_eq!(texts(&all), [both[0], "said", both[1]]);
        assert_eq!(
            store.page(Some(Kind::Dictation), 0).unwrap().entries.len(),
            1
        );
        assert_eq!(store.page(Some(Kind::Prompt), 0).unwrap().entries.len(), 0);
    }

    #[test]
    fn translations_can_be_deleted_one_by_one_by_age_and_together() {
        let (_dir, _path, mut store) = open();
        for created_ms in 1..=4 {
            store
                .add_translation(&translated(created_ms, None))
                .unwrap();
        }
        let left = |store: &mut Store| {
            store
                .page(Some(Kind::Translation), 0)
                .unwrap()
                .entries
                .len()
        };
        let EntryId::Translation(id) =
            store.page(Some(Kind::Translation), 0).unwrap().entries[0].id
        else {
            panic!("not a translation");
        };
        store.delete(id).unwrap();
        assert_eq!(left(&mut store), 3);
        assert!(store.delete_before(3).unwrap());
        assert_eq!(left(&mut store), 1);
        store.clear(Some(Kind::Translation)).unwrap();
        assert_eq!(left(&mut store), 0);
    }

    #[test]
    fn debug_output_of_an_entry_hides_the_text() {
        let entry = Entry {
            id: EntryId::Dictation(1),
            created_ms: 2,
            about: About::Dictation(Status::Completed),
            text: "private words".into(),
        };
        let page = Page {
            entries: vec![entry],
            page: 0,
            pages: 1,
        };
        assert!(!format!("{page:?}").contains("private"));
    }

    #[test]
    fn an_entry_that_is_not_known_is_an_error_without_its_text() {
        let (_dir, _path, mut store) = open();
        let id = add(&mut store, 1, "words", Status::Completed);
        diesel::update(history_dictations::table.find(id))
            .set(history_dictations::status.eq("paused"))
            .execute(&mut store.conn)
            .unwrap();
        let error = store.page(None, 0).unwrap_err();
        assert!(matches!(error, StoreError::UnknownEntry), "{error:?}");
        assert!(!error.to_string().contains("words"));
    }

    #[test]
    fn a_number_is_never_used_again() {
        let (_dir, _path, mut store) = open();
        let first = add(&mut store, 1, "one", Status::Completed);
        store.delete(first).unwrap();
        assert_ne!(prompt(&mut store, &record(2)), first);
    }
}
