//! History and settings in an `SQLite` database, and the thread that serves it.

use std::error::Error;
use std::fmt;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::dictation::Status;
use crate::languages;
use crate::settings::Settings;
use crate::text::{Message, Role, transcript};
use crate::translation;

/// How many entries a History page holds.
const PAGE_SIZE: u32 = 20;

/// The key of the one row that holds all of [`Settings`].
const SETTINGS_KEY: &str = "settings";

/// Each step brings the database one version further. Never edit a released step.
const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE dictations (
        id INTEGER PRIMARY KEY,
        created_ms INTEGER NOT NULL,
        status TEXT NOT NULL,
        text TEXT NOT NULL
    );
    CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
",
    "
    CREATE TABLE conversations (
        id INTEGER PRIMARY KEY,
        created_ms INTEGER NOT NULL,
        active_ms INTEGER NOT NULL,
        prompt TEXT NOT NULL,
        title TEXT NOT NULL,
        instructions TEXT NOT NULL
    );
    CREATE TABLE messages (
        conversation INTEGER NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
        place INTEGER NOT NULL,
        from_owner INTEGER NOT NULL,
        text TEXT NOT NULL,
        complete INTEGER NOT NULL,
        PRIMARY KEY (conversation, place)
    ) WITHOUT ROWID;
",
    "
    CREATE TABLE translations (
        id INTEGER PRIMARY KEY,
        created_ms INTEGER NOT NULL,
        from_language TEXT,
        to_language TEXT NOT NULL,
        text TEXT NOT NULL,
        result TEXT NOT NULL
    );
",
    // The ready-made prompts got other shortcuts. Ones the owner recorded are written differently
    // and stay.
    r#"
    UPDATE settings SET value = replace(
        replace(value, '"shortcut":"ctrl+shift+KeyR"', '"shortcut":"ctrl+shift+KeyE"'),
        '"shortcut":"ctrl+shift+KeyA"', '"shortcut":"ctrl+shift+KeyQ"'
    );
"#,
    // Answers can be Markdown now. Instructions the owner changed stay.
    r#"
    UPDATE settings SET value = replace(
        value,
        '"instructions":"Answer briefly and directly, in plain text."',
        '"instructions":"Answer briefly and directly."'
    );
"#,
];

/// Why the history database could not do its work.
///
/// No variant may carry dictated text or setting values.
#[derive(Debug)]
pub enum StoreError {
    /// The database folder or file could not be prepared.
    Io(io::Error),
    /// `SQLite` reported an error.
    Database(rusqlite::Error),
    /// The database has a version this Micropop does not know.
    UnknownVersion,
    /// An entry has a status this Micropop does not know.
    UnknownStatus,
    /// The settings could not be converted to or from JSON.
    // The JSON error is not kept, because its message can quote the values.
    Settings,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "could not prepare the history file: {error}"),
            Self::Database(error) => write!(f, "the history database failed: {error}"),
            Self::UnknownVersion => {
                f.write_str("the history database is from a different version of Micropop")
            }
            Self::UnknownStatus => f.write_str("a history entry has an unknown status"),
            Self::Settings => f.write_str("the saved settings could not be read or written"),
        }
    }
}

impl Error for StoreError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Database(error) => Some(error),
            Self::UnknownVersion | Self::UnknownStatus | Self::Settings => None,
        }
    }
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

/// What kind of entry it is, and what only that kind has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// A dictation, and how it ended.
    Dictation(Status),
    /// A conversation.
    Conversation {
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

/// Identifies an entry. Each kind is numbered apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryId {
    /// The dictation with this number.
    Dictation(i64),
    /// The conversation with this number.
    Conversation(i64),
    /// The translation with this number.
    Translation(i64),
}

/// One dictation, conversation or translation in History.
#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    /// Identifies the entry for updates and deletion.
    pub id: EntryId,
    /// When the dictation started, the conversation last went on or the translation was finished,
    /// in milliseconds since the Unix epoch.
    pub created_ms: i64,
    /// What kind of entry it is.
    pub about: About,
    /// The dictated text, the whole conversation, or the text with its translation.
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

/// A conversation as it is saved.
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

/// Why a conversation is saved, which decides whether one deleted meanwhile comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveKind {
    /// The owner sent a message, and so goes on with it.
    Sent,
    /// Anything else.
    Update,
}

/// The open history database.
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Opens or creates the database, readable only by this account.
    ///
    /// Entries still in progress are marked as failed: only one Micropop runs
    /// at a time, so they are left over from one that stopped unexpectedly.
    ///
    /// # Errors
    /// If the file cannot be prepared or read, or has an unknown version.
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        make_private(path)?;
        let mut conn = Connection::open(path)?;
        // First, so that what a migration removes is overwritten too.
        conn.pragma_update(None, "secure_delete", true)?;
        conn.pragma_update(None, "foreign_keys", true)?;
        migrate(&mut conn, MIGRATIONS)?;
        conn.execute(
            "UPDATE dictations SET status = ?1 WHERE status = ?2",
            [status_name(Status::Failed), status_name(Status::InProgress)],
        )?;
        Ok(Self { conn })
    }

    /// Adds an in-progress entry and returns its ID.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn create_dictation(&mut self, created_ms: i64, text: &str) -> Result<i64, StoreError> {
        self.conn.execute(
            "INSERT INTO dictations (created_ms, status, text) VALUES (?1, ?2, ?3)",
            params![created_ms, status_name(Status::InProgress), text],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Replaces an entry's text and status; a deleted entry stays deleted.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn update_dictation(
        &mut self,
        id: i64,
        text: &str,
        status: Status,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE dictations SET text = ?2, status = ?3 WHERE id = ?1",
            params![id, text, status_name(status)],
        )?;
        Ok(())
    }

    /// Returns a page of everything except dictations in progress; past the end gives the last
    /// page.
    ///
    /// # Errors
    /// If the database cannot be read or holds an unknown status.
    pub fn everything(&self, page: usize) -> Result<Page, StoreError> {
        self.entries(page, [true; 3])
    }

    /// Returns a page of finished dictations; past the end gives the last page.
    ///
    /// # Errors
    /// If the database cannot be read or holds an unknown status.
    pub fn dictations(&self, page: usize) -> Result<Page, StoreError> {
        self.entries(page, [true, false, false])
    }

    /// Returns a page of conversations; past the end gives the last page.
    ///
    /// # Errors
    /// If the database cannot be read.
    pub fn conversations(&self, page: usize) -> Result<Page, StoreError> {
        self.entries(page, [false, true, false])
    }

    /// Returns a page of translations; past the end gives the last page.
    ///
    /// # Errors
    /// If the database cannot be read.
    pub fn translations(&self, page: usize) -> Result<Page, StoreError> {
        self.entries(page, [false, false, true])
    }

    fn entries(
        &self,
        page: usize,
        [dictations, conversations, translations]: [bool; 3],
    ) -> Result<Page, StoreError> {
        let hidden = status_name(Status::InProgress);
        let count: u32 = self.conn.query_row(
            "SELECT (SELECT COUNT(*) FROM dictations WHERE ?1 AND status != ?3)
                  + (SELECT COUNT(*) FROM conversations WHERE ?2)
                  + (SELECT COUNT(*) FROM translations WHERE ?4)",
            params![dictations, conversations, hidden, translations],
            |row| row.get(0),
        )?;
        let (page, pages) = place(page, count);
        let mut query = self.conn.prepare(
            "SELECT 0 AS kind, id, created_ms AS ms, status, text, NULL, NULL
             FROM dictations WHERE ?1 AND status != ?3
             UNION ALL
             SELECT 1, id, active_ms, title, '', NULL, NULL FROM conversations WHERE ?2
             UNION ALL
             SELECT 2, id, created_ms, to_language, text, result, from_language
             FROM translations WHERE ?6
             ORDER BY ms DESC, kind, id DESC LIMIT ?4 OFFSET ?5",
        )?;
        let offset = i64::from(page) * i64::from(PAGE_SIZE);
        let entries = query
            .query_and_then(
                params![
                    dictations,
                    conversations,
                    hidden,
                    PAGE_SIZE,
                    offset,
                    translations
                ],
                |row| self.read_entry(row),
            )?
            .collect::<Result<_, _>>()?;
        Ok(Page {
            entries,
            page: page as usize,
            pages: pages as usize,
        })
    }

    fn read_entry(&self, row: &Row<'_>) -> Result<Entry, StoreError> {
        let id = row.get(1)?;
        let created_ms = row.get(2)?;
        let name: String = row.get(3)?;
        let kind: u8 = row.get(0)?;
        if kind == 2 {
            return read_translation(row, id, created_ms, name);
        }
        if kind == 1 {
            let messages = self.messages(id)?;
            let first = messages.first().map(|message| message.text.clone());
            return Ok(Entry {
                id: EntryId::Conversation(id),
                created_ms,
                about: About::Conversation {
                    title: name,
                    first: first.unwrap_or_default(),
                },
                text: transcript(&messages),
            });
        }
        Ok(Entry {
            id: EntryId::Dictation(id),
            created_ms,
            about: About::Dictation(status_named(&name)?),
            text: row.get(4)?,
        })
    }

    fn has_dictation(&self, id: i64) -> Result<bool, StoreError> {
        let found = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM dictations WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        Ok(found)
    }

    /// Removes one entry.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn delete_dictation(&mut self, id: i64) -> Result<(), StoreError> {
        self.conn
            .execute("DELETE FROM dictations WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Removes every entry except those in progress.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn clear_dictations(&mut self) -> Result<(), StoreError> {
        self.conn.execute(
            "DELETE FROM dictations WHERE status != ?1",
            [status_name(Status::InProgress)],
        )?;
        Ok(())
    }

    /// Returns a whole conversation; `None` if it was deleted.
    ///
    /// # Errors
    /// If the database cannot be read.
    pub fn conversation(&self, id: i64) -> Result<Option<Record>, StoreError> {
        let record = self
            .conn
            .query_row(
                "SELECT created_ms, active_ms, prompt, title, instructions
                 FROM conversations WHERE id = ?1",
                [id],
                |row| {
                    Ok(Record {
                        created_ms: row.get(0)?,
                        active_ms: row.get(1)?,
                        prompt: row.get(2)?,
                        title: row.get(3)?,
                        instructions: row.get(4)?,
                        messages: Vec::new(),
                    })
                },
            )
            .optional()?;
        record
            .map(|record| {
                Ok(Record {
                    messages: self.messages(id)?,
                    ..record
                })
            })
            .transpose()
    }

    fn messages(&self, conversation: i64) -> Result<Vec<Message>, StoreError> {
        let mut query = self.conn.prepare_cached(
            "SELECT from_owner, text, complete FROM messages WHERE conversation = ?1
             ORDER BY place",
        )?;
        let messages = query
            .query_map([conversation], |row| {
                let from_owner = row.get(0)?;
                Ok(Message {
                    role: if from_owner {
                        Role::User
                    } else {
                        Role::Assistant
                    },
                    text: row.get(1)?,
                    complete: row.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(messages)
    }

    /// Writes a conversation under this ID, or a new one, and returns the ID.
    fn write_conversation(&mut self, id: Option<i64>, record: &Record) -> Result<i64, StoreError> {
        let transaction = self.conn.transaction()?;
        let id = if let Some(id) = id {
            transaction.execute(
                "UPDATE conversations SET active_ms = ?2 WHERE id = ?1",
                [id, record.active_ms],
            )?;
            id
        } else {
            transaction.execute(
                "INSERT INTO conversations (created_ms, active_ms, prompt, title, instructions)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    record.created_ms,
                    record.active_ms,
                    record.prompt,
                    record.title,
                    record.instructions
                ],
            )?;
            transaction.last_insert_rowid()
        };
        let mut length = 0;
        for (place, message) in (0_i64..).zip(&record.messages) {
            transaction
                .prepare_cached(
                    "INSERT OR REPLACE INTO messages
                     (conversation, place, from_owner, text, complete)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )?
                .execute(params![
                    id,
                    place,
                    message.role == Role::User,
                    message.text,
                    message.complete
                ])?;
            length = place + 1;
        }
        transaction.execute(
            "DELETE FROM messages WHERE conversation = ?1 AND place >= ?2",
            [id, length],
        )?;
        transaction.commit()?;
        Ok(id)
    }

    fn has_conversation(&self, id: i64) -> Result<bool, StoreError> {
        let found = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM conversations WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        Ok(found)
    }

    /// Removes one conversation with its messages.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn delete_conversation(&mut self, id: i64) -> Result<(), StoreError> {
        self.conn
            .execute("DELETE FROM conversations WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Removes every conversation.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn clear_conversations(&mut self) -> Result<(), StoreError> {
        self.conn.execute("DELETE FROM conversations", [])?;
        Ok(())
    }

    /// Writes a translation and returns its ID.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn add_translation(&mut self, translated: &Translated) -> Result<i64, StoreError> {
        let Translated {
            created_ms,
            job,
            result,
        } = translated;
        self.conn.execute(
            "INSERT INTO translations (created_ms, from_language, to_language, text, result)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![created_ms, job.from, job.to, job.text, result],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Replaces a translation; a deleted one stays deleted.
    fn update_translation(&mut self, id: i64, translated: &Translated) -> Result<(), StoreError> {
        let Translated {
            created_ms,
            job,
            result,
        } = translated;
        self.conn.execute(
            "UPDATE translations SET created_ms = ?2, from_language = ?3, to_language = ?4,
             text = ?5, result = ?6 WHERE id = ?1",
            params![id, created_ms, job.from, job.to, job.text, result],
        )?;
        Ok(())
    }

    /// Removes one translation.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn delete_translation(&mut self, id: i64) -> Result<(), StoreError> {
        self.conn
            .execute("DELETE FROM translations WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Removes every translation.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn clear_translations(&mut self) -> Result<(), StoreError> {
        self.conn.execute("DELETE FROM translations", [])?;
        Ok(())
    }

    /// Removes dictations and translations from before this moment, and conversations whose last
    /// message was written before it. Returns whether there were any.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn delete_before(&mut self, ms: i64) -> Result<bool, StoreError> {
        let transaction = self.conn.transaction()?;
        let dictations = transaction.execute(
            "DELETE FROM dictations WHERE created_ms < ?1 AND status != ?2",
            params![ms, status_name(Status::InProgress)],
        )?;
        let conversations =
            transaction.execute("DELETE FROM conversations WHERE active_ms < ?1", [ms])?;
        let translations =
            transaction.execute("DELETE FROM translations WHERE created_ms < ?1", [ms])?;
        transaction.commit()?;
        Ok(dictations + conversations + translations > 0)
    }

    /// Returns the saved settings, or the defaults if none were saved.
    ///
    /// # Errors
    /// If the database cannot be read or the saved settings are not valid.
    pub fn load_settings(&self) -> Result<Settings, StoreError> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [SETTINGS_KEY],
                |row| row.get(0),
            )
            .optional()?;
        match json {
            Some(json) => serde_json::from_str(&json).map_err(|_| StoreError::Settings),
            None => Ok(Settings::default()),
        }
    }

    /// Replaces the saved settings.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn save_settings(&mut self, s: &Settings) -> Result<(), StoreError> {
        let json = serde_json::to_string(s).map_err(|_| StoreError::Settings)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            [SETTINGS_KEY, &json],
        )?;
        Ok(())
    }
}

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
            store.delete_dictation(created)?;
            *id = None;
        }
        Ok(())
    }

    /// Notes that the owner has changed the text, so that it is saved again even if the entry
    /// was deleted from History before.
    ///
    /// # Errors
    /// If the database cannot be read.
    pub fn edited(&self, store: &Store) -> Result<(), StoreError> {
        let mut id = self.id();
        if let Some(created) = *id
            && !store.has_dictation(created)?
        {
            *id = None;
        }
        Ok(())
    }

    fn id(&self) -> MutexGuard<'_, Option<i64>> {
        lock(&self.id)
    }
}

/// The History entry of one conversation, which works like a [`DictationEntry`].
#[derive(Clone, Default)]
pub struct ConversationEntry {
    id: Arc<Mutex<Option<i64>>>,
}

impl ConversationEntry {
    /// The entry of a conversation that is in History under this ID.
    #[must_use]
    pub fn saved(id: i64) -> Self {
        Self {
            id: Arc::new(Mutex::new(Some(id))),
        }
    }

    /// Writes the conversation. One deleted from History stays deleted until the owner sends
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
            Some(known) if store.has_conversation(known)? => Some(known),
            Some(_) if kind == SaveKind::Update => return Ok(()),
            Some(_) | None => None,
        };
        *id = Some(store.write_conversation(known, record)?);
        Ok(())
    }
}

/// The History entry of one translation, which works like a [`DictationEntry`].
#[derive(Clone, Default)]
pub struct TranslationEntry {
    id: Arc<Mutex<Option<i64>>>,
}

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

fn read_translation(
    row: &Row<'_>,
    id: i64,
    created_ms: i64,
    to: String,
) -> Result<Entry, StoreError> {
    let (text, result): (String, String) = (row.get(4)?, row.get(5)?);
    let from: Option<String> = row.get(6)?;
    let titled = from.as_deref().map_or("Text", languages::name);
    Ok(Entry {
        id: EntryId::Translation(id),
        created_ms,
        text: format!("{titled}: {text}\n\n{}: {result}", languages::name(&to)),
        about: About::Translation { from, to },
    })
}

/// The page to show and how many there are, for this many entries.
fn place(page: usize, count: u32) -> (u32, u32) {
    let pages = count.div_ceil(PAGE_SIZE).max(1);
    let page = u32::try_from(page).map_or(pages - 1, |page| page.min(pages - 1));
    (page, pages)
}

/// Restricts the database folder and file to this account before anything is
/// written. `SQLite` gives its journal the same mode as the database file.
fn make_private(path: &Path) -> Result<(), StoreError> {
    if let Some(folder) = path.parent() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)?;
        fs::set_permissions(folder, Permissions::from_mode(0o700))?;
    }
    // Created here so that `SQLite` never creates it with a looser mode.
    let file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(Permissions::from_mode(0o600))?;
    Ok(())
}

/// Applies the steps the database has not had yet, all or none.
fn migrate(conn: &mut Connection, migrations: &[&str]) -> Result<(), StoreError> {
    let transaction = conn.transaction()?;
    let mut version: i64 =
        transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let applied = usize::try_from(version)
        .ok()
        .filter(|&applied| applied <= migrations.len())
        .ok_or(StoreError::UnknownVersion)?;
    for step in migrations.iter().skip(applied) {
        transaction.execute_batch(step)?;
        version += 1;
    }
    transaction.pragma_update(None, "user_version", version)?;
    transaction.commit()?;
    Ok(())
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
    .ok_or(StoreError::UnknownStatus)
}

type Job = Box<dyn FnOnce(Result<&mut Store, StoreError>) + Send>;

/// Owns the [`Store`] on a thread of its own and runs jobs there in order.
pub struct StoreWorker {
    // Both are `Some` until the worker is dropped.
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl StoreWorker {
    /// Starts the thread; the database is opened for the first job.
    ///
    /// If it cannot be opened, that job gets the error and the next one tries
    /// again, so each failure is reported and a passing one is recovered from.
    #[must_use]
    pub fn start(path: PathBuf) -> StoreWorker {
        let (jobs, queue) = mpsc::channel::<Job>();
        let thread = thread::spawn(move || {
            let mut store = None;
            for job in queue {
                job(match &mut store {
                    Some(store) => Ok(store),
                    closed @ None => Store::open(&path).map(|opened| closed.insert(opened)),
                });
            }
        });
        Self {
            jobs: Some(jobs),
            thread: Some(thread),
        }
    }

    /// Queues `job`; `done` then receives its result on the worker thread.
    pub fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Store) -> Result<T, StoreError> + Send + 'static,
        done: impl FnOnce(Result<T, StoreError>) + Send + 'static,
    ) {
        self.send(Box::new(move |store| done(store.and_then(job))));
    }

    /// Waits until the jobs queued so far are done.
    pub fn flush(&self) {
        let (reached, wait) = mpsc::channel();
        self.send(Box::new(move |_| {
            // Fails only if nobody is waiting any more.
            let _ = reached.send(());
        }));
        // Fails only if the thread has stopped. `send` reports that, unless a job queued before
        // this one has just panicked, which prints a message of its own.
        let _ = wait.recv();
    }

    fn send(&self, job: Job) {
        let sent = self
            .jobs
            .as_ref()
            .is_some_and(|jobs| jobs.send(job).is_ok());
        if !sent {
            eprintln!("Micropop's storage thread has stopped");
        }
    }
}

impl Drop for StoreWorker {
    fn drop(&mut self) {
        // Closing the channel lets the thread finish the queue and end.
        self.jobs = None;
        if self
            .thread
            .take()
            .is_some_and(|thread| thread.join().is_err())
        {
            eprintln!("Micropop's storage thread stopped unexpectedly");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use tempfile::TempDir;

    use super::*;
    use crate::microphones::Device;

    /// A temporary folder and the database path inside it, two levels down.
    fn scratch() -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Micropop").join("history.sqlite");
        (dir, path)
    }

    fn open() -> (TempDir, PathBuf, Store) {
        let (dir, path) = scratch();
        let store = Store::open(&path).unwrap();
        (dir, path, store)
    }

    fn add(store: &mut Store, created_ms: i64, text: &str, status: Status) -> i64 {
        let id = store.create_dictation(created_ms, text).unwrap();
        store.update_dictation(id, text, status).unwrap();
        id
    }

    fn texts(page: &Page) -> Vec<&str> {
        page.entries.iter().map(|e| e.text.as_str()).collect()
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn version(conn: &Connection) -> i64 {
        conn.pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap()
    }

    fn save_raw_settings(store: &Store, json: &str) {
        store
            .conn
            .execute(
                "INSERT INTO settings (key, value) VALUES ('settings', ?1)",
                [json],
            )
            .unwrap();
    }

    #[test]
    fn history_is_split_into_pages_of_twenty_newest_first() {
        let (_dir, _path, mut store) = open();
        for n in 0..45 {
            add(&mut store, n, &n.to_string(), Status::Completed);
        }

        let pages: Vec<Page> = (0..3).map(|n| store.dictations(n).unwrap()).collect();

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

        let page = store.dictations(0).unwrap();

        assert_eq!(texts(&page), ["late, added last", "late", "early"]);
    }

    #[test]
    fn a_page_past_the_end_gives_the_last_page() {
        let (_dir, _path, mut store) = open();
        for n in 0..21 {
            add(&mut store, n, &n.to_string(), Status::Completed);
        }

        let page = store.dictations(usize::MAX).unwrap();

        assert_eq!((page.page, page.pages), (1, 2));
        assert_eq!(texts(&page), ["0"]);
    }

    #[test]
    fn empty_history_has_one_page() {
        let (_dir, _path, store) = open();

        let page = store.dictations(0).unwrap();

        assert_eq!((page.page, page.pages), (0, 1));
        assert_eq!(page.entries, []);
    }

    #[test]
    fn an_update_replaces_text_and_status() {
        let (_dir, _path, mut store) = open();
        for status in [Status::Completed, Status::Canceled, Status::Failed] {
            let id = store.create_dictation(7, "draft").unwrap();
            store.update_dictation(id, "final", status).unwrap();

            let entry = store.dictations(0).unwrap().entries.remove(0);

            let expected = Entry {
                id: EntryId::Dictation(id),
                created_ms: 7,
                about: About::Dictation(status),
                text: "final".into(),
            };
            assert_eq!(entry, expected);
            store.delete_dictation(id).unwrap();
        }
    }

    #[test]
    fn in_progress_entries_are_hidden_and_survive_clearing() {
        let (_dir, _path, mut store) = open();
        add(&mut store, 1, "done", Status::Completed);
        let id = store.create_dictation(2, "live").unwrap();

        assert_eq!(texts(&store.dictations(0).unwrap()), ["done"]);
        store.clear_dictations().unwrap();
        assert_eq!(store.dictations(0).unwrap().entries, []);

        store
            .update_dictation(id, "live", Status::Completed)
            .unwrap();
        assert_eq!(texts(&store.dictations(0).unwrap()), ["live"]);
    }

    #[test]
    fn reopening_marks_unfinished_entries_as_failed() {
        let (_dir, path, mut store) = open();
        store.create_dictation(1, "cut off").unwrap();
        drop(store);

        let page = Store::open(&path).unwrap().dictations(0).unwrap();

        assert_eq!(texts(&page), ["cut off"]);
        assert_eq!(page.entries[0].about, About::Dictation(Status::Failed));
    }

    #[test]
    fn delete_removes_only_that_entry() {
        let (_dir, _path, mut store) = open();
        let first = add(&mut store, 1, "first", Status::Completed);
        add(&mut store, 2, "second", Status::Completed);

        store.delete_dictation(first).unwrap();

        assert_eq!(texts(&store.dictations(0).unwrap()), ["second"]);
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

        store.delete_dictation(id).unwrap();

        assert!(!holds_secret());
    }

    #[test]
    fn an_unknown_saved_status_is_an_error() {
        let (_dir, _path, store) = open();
        store
            .conn
            .execute(
                "INSERT INTO dictations (created_ms, status, text) VALUES (1, 'paused', 'words')",
                [],
            )
            .unwrap();

        let error = store.dictations(0).unwrap_err();

        assert!(matches!(error, StoreError::UnknownStatus), "{error:?}");
        assert!(!error.to_string().contains("words"));
    }

    #[test]
    fn the_folder_and_file_are_private() {
        let (_dir, path, _store) = open();

        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(mode(&path), 0o600);
    }

    #[test]
    fn a_loose_folder_and_file_are_tightened() {
        let (_dir, path, store) = open();
        drop(store);
        set_mode(path.parent().unwrap(), 0o755);
        set_mode(&path, 0o644);

        let _store = Store::open(&path).unwrap();

        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(mode(&path), 0o600);
    }

    #[test]
    fn the_journal_is_private() {
        let (_dir, path, store) = open();
        store
            .conn
            .execute_batch(
                "BEGIN; INSERT INTO dictations (created_ms, status, text) VALUES (1, 'failed', 'x')",
            )
            .unwrap();

        assert_eq!(mode(&path.with_file_name("history.sqlite-journal")), 0o600);
    }

    #[test]
    fn missing_settings_give_the_defaults() {
        let (_dir, _path, store) = open();

        let settings = store.load_settings().unwrap();

        let shortcuts = BTreeMap::from([("dictation".into(), "ctrl+shift+KeyM".into())]);
        assert_eq!(settings.shortcuts, shortcuts);
        assert_eq!(settings.audio, "deepgram");
        assert!(settings.options.is_empty());
    }

    #[test]
    fn saved_settings_survive_reopening() {
        let (_dir, path, mut store) = open();
        let mut settings = Settings {
            audio: "other".into(),
            ..Settings::default()
        };
        let values = BTreeMap::from([("language".into(), vec!["en".into(), "uk".into()])]);
        settings.options.insert("stt.deepgram".into(), values);
        settings.microphone = Some(Device {
            id: "usb-1".into(),
            name: "Headset".into(),
        });
        store.save_settings(&Settings::default()).unwrap();
        store.save_settings(&settings).unwrap();
        drop(store);

        let loaded = Store::open(&path).unwrap().load_settings().unwrap();

        assert_eq!(loaded, settings);
    }

    #[test]
    fn unknown_settings_fields_are_tolerated() {
        let (_dir, _path, store) = open();
        save_raw_settings(
            &store,
            r#"{"shortcuts":{},"stt":"deepgram","options":{},"theme":"dark"}"#,
        );

        assert_eq!(store.load_settings().unwrap().audio, "deepgram");
    }

    #[test]
    fn settings_from_before_microphones_could_be_chosen_still_load() {
        let (_dir, _path, store) = open();
        save_raw_settings(&store, r#"{"shortcuts":{},"stt":"other","options":{}}"#);

        let loaded = store.load_settings().unwrap();

        assert_eq!((loaded.audio.as_str(), loaded.microphone), ("other", None));
    }

    #[test]
    fn unreadable_settings_are_an_error_that_hides_the_values() {
        let (_dir, _path, store) = open();
        save_raw_settings(&store, r#"{"shortcuts":"hunter2","stt":"x","options":{}}"#);

        let error = store.load_settings().unwrap_err();

        assert!(matches!(error, StoreError::Settings), "{error:?}");
        assert!(!format!("{error} {error:?}").contains("hunter2"));
    }

    #[test]
    fn a_new_file_has_the_latest_version() {
        let (_dir, _path, store) = open();

        assert_eq!(version(&store.conn), 5);
    }

    #[test]
    fn a_newer_file_is_refused_and_left_unchanged() {
        let (_dir, path, store) = open();
        store.conn.pragma_update(None, "user_version", 6).unwrap();
        store
            .conn
            .execute(
                "INSERT INTO dictations (created_ms, status, text) VALUES (1, 'in_progress', 'x')",
                [],
            )
            .unwrap();
        drop(store);
        let before = fs::read(&path).unwrap();

        let error = Store::open(&path).err().unwrap();

        assert!(matches!(error, StoreError::UnknownVersion), "{error:?}");
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn only_missing_migrations_are_applied() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn, &["CREATE TABLE a (x)"]).unwrap();

        migrate(&mut conn, &["CREATE TABLE a (x)", "CREATE TABLE b (x)"]).unwrap();

        assert_eq!(version(&conn), 2);
        assert!(conn.table_exists(None, "b").unwrap());
    }

    #[test]
    fn a_failed_migration_changes_nothing() {
        let mut conn = Connection::open_in_memory().unwrap();

        let result = migrate(&mut conn, &["CREATE TABLE a (x)", "not sql"]);

        assert!(result.is_err());
        assert_eq!(version(&conn), 0);
        assert!(!conn.table_exists(None, "a").unwrap());
    }

    #[test]
    fn worker_jobs_run_in_order_off_the_calling_thread() {
        let (_dir, path) = scratch();
        let worker = StoreWorker::start(path);
        let (results, received) = mpsc::channel();
        for n in 0..3 {
            let results = results.clone();
            worker.run(
                move |store| store.create_dictation(n, "x"),
                move |id| results.send((id.unwrap(), thread::current().id())).unwrap(),
            );
        }

        for expected in 1..=3 {
            let (id, thread_id) = received.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(id, expected);
            assert_ne!(thread_id, thread::current().id());
        }
    }

    /// Queues a job slow enough to still be running when the caller carries on.
    fn run_slow_job(worker: &StoreWorker) -> Arc<AtomicBool> {
        let finished = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&finished);
        worker.run(
            |_| {
                thread::sleep(Duration::from_millis(50));
                Ok(())
            },
            move |_| flag.store(true, Ordering::SeqCst),
        );
        finished
    }

    #[test]
    fn flush_waits_for_queued_jobs() {
        let (_dir, path) = scratch();
        let worker = StoreWorker::start(path);
        let finished = run_slow_job(&worker);

        worker.flush();

        assert!(finished.load(Ordering::SeqCst));
    }

    #[test]
    fn dropping_the_worker_finishes_queued_jobs() {
        let (_dir, path) = scratch();
        let worker = StoreWorker::start(path);
        let finished = run_slow_job(&worker);

        drop(worker);

        assert!(finished.load(Ordering::SeqCst));
    }

    #[test]
    fn a_database_that_cannot_open_fails_every_job_until_it_can() {
        let (_dir, path) = scratch();
        let folder = path.parent().unwrap();
        fs::write(folder, "a file where the folder belongs").unwrap();
        let worker = StoreWorker::start(path.clone());
        let (results, received) = mpsc::channel();
        let load = || {
            let results = results.clone();
            worker.run(
                |store| store.load_settings(),
                move |result| results.send(result).unwrap(),
            );
            received.recv_timeout(Duration::from_secs(5)).unwrap()
        };

        assert!(matches!(load(), Err(StoreError::Io(_))));
        assert!(matches!(load(), Err(StoreError::Io(_))));
        fs::remove_file(folder).unwrap();
        assert_eq!(load().unwrap(), Settings::default());
    }

    /// Queues a write of `entry` that must succeed.
    fn queue(
        worker: &StoreWorker,
        entry: &DictationEntry,
        write: impl FnOnce(&DictationEntry, &mut Store) -> Result<(), StoreError> + Send + 'static,
    ) {
        let entry = entry.clone();
        worker.run(
            move |store| write(&entry, store),
            |written| written.unwrap(),
        );
    }

    /// Every finished entry once the worker is done, newest first.
    fn finished_entries(worker: StoreWorker, path: &Path) -> Vec<Entry> {
        drop(worker);
        Store::open(path).unwrap().dictations(0).unwrap().entries
    }

    #[test]
    fn saves_queued_before_the_entry_exists_reach_the_same_entry_in_order() {
        let (_dir, path) = scratch();
        let worker = StoreWorker::start(path.clone());
        let entry = DictationEntry::new(UNIX_EPOCH + Duration::from_millis(1_234));
        run_slow_job(&worker);

        queue(&worker, &entry, |entry, store| {
            entry.save(store, "one", Status::InProgress)
        });
        queue(&worker, &entry, |entry, store| {
            entry.save(store, "one two", Status::InProgress)
        });
        queue(&worker, &entry, |entry, store| {
            entry.save(store, "one two three", Status::Completed)
        });

        let entries = finished_entries(worker, &path);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].text, "one two three");
        assert_eq!(entries[0].about, About::Dictation(Status::Completed));
        assert_eq!(entries[0].created_ms, 1_234);
    }

    #[test]
    fn a_discard_queued_before_the_entry_exists_removes_it() {
        let (_dir, path) = scratch();
        let worker = StoreWorker::start(path.clone());
        let entry = DictationEntry::new(UNIX_EPOCH);
        run_slow_job(&worker);

        queue(&worker, &entry, |entry, store| {
            entry.save(store, "uh", Status::Canceled)
        });
        queue(&worker, &entry, DictationEntry::discard);
        queue(&worker, &entry, DictationEntry::discard);

        assert_eq!(finished_entries(worker, &path), []);
    }

    #[test]
    fn a_save_after_a_discard_creates_the_entry_again() {
        let (_dir, _path, mut store) = open();
        let entry = DictationEntry::new(UNIX_EPOCH);
        entry.save(&mut store, "uh", Status::Canceled).unwrap();
        entry.discard(&mut store).unwrap();

        entry.save(&mut store, "typed", Status::Failed).unwrap();

        assert_eq!(texts(&store.dictations(0).unwrap()), ["typed"]);
    }

    #[test]
    fn a_dictation_deleted_from_history_stays_deleted_when_it_is_saved_again() {
        let (_dir, _path, mut store) = open();
        let entry = DictationEntry::new(UNIX_EPOCH);
        entry.save(&mut store, "one", Status::Completed).unwrap();
        // An edit made before the deletion does not bring the text back either.
        entry.edited(&store).unwrap();
        store.clear_dictations().unwrap();

        entry
            .save(&mut store, "one, edited", Status::Completed)
            .unwrap();

        assert_eq!(texts(&store.dictations(0).unwrap()), [""; 0]);
    }

    #[test]
    fn a_dictation_edited_after_it_was_deleted_is_saved_as_a_new_entry() {
        let (_dir, _path, mut store) = open();
        let entry = DictationEntry::new(UNIX_EPOCH);
        entry.save(&mut store, "one", Status::Completed).unwrap();
        store.clear_dictations().unwrap();

        entry.edited(&store).unwrap();
        assert_eq!(texts(&store.dictations(0).unwrap()), [""; 0]);
        entry.save(&mut store, "two", Status::Completed).unwrap();
        entry.edited(&store).unwrap();
        entry.save(&mut store, "two!", Status::Completed).unwrap();

        assert_eq!(texts(&store.dictations(0).unwrap()), ["two!"]);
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
    fn an_entry_that_could_not_be_created_is_created_by_the_next_save() {
        let (_dir, _path, mut store) = open();
        let entry = DictationEntry::new(UNIX_EPOCH);
        store.conn.pragma_update(None, "query_only", true).unwrap();
        assert!(entry.save(&mut store, "one", Status::InProgress).is_err());
        store.conn.pragma_update(None, "query_only", false).unwrap();

        entry
            .save(&mut store, "one two", Status::Completed)
            .unwrap();

        assert_eq!(texts(&store.dictations(0).unwrap()), ["one two"]);
    }

    fn message(role: Role, text: &str, complete: bool) -> Message {
        Message {
            role,
            text: text.into(),
            complete,
        }
    }

    /// A conversation last active at this moment, with one question and its answer.
    fn record(active_ms: i64) -> Record {
        Record {
            created_ms: 1,
            active_ms,
            prompt: "refine".into(),
            title: "Refine message".into(),
            instructions: "Improve it.".into(),
            messages: vec![
                message(Role::User, "question", true),
                message(Role::Assistant, "answer", true),
            ],
        }
    }

    fn converse(store: &mut Store, record: &Record) -> i64 {
        let entry = ConversationEntry::default();
        entry.save(store, record, SaveKind::Sent).unwrap();
        let id = *lock(&entry.id);
        id.unwrap()
    }

    fn rows(store: &Store) -> i64 {
        store
            .conn
            .query_row("SELECT COUNT(*) FROM messages", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn a_conversation_comes_back_as_it_was_saved_last() {
        let (_dir, path, mut store) = open();
        let entry = ConversationEntry::default();
        let mut talk = record(5);
        entry.save(&mut store, &talk, SaveKind::Sent).unwrap();
        talk.active_ms = 9;
        talk.messages.pop();
        talk.messages
            .push(message(Role::Assistant, "half an ans", false));
        entry.save(&mut store, &talk, SaveKind::Update).unwrap();
        drop(store);

        // As after a crash: the answer is still marked incomplete.
        let store = Store::open(&path).unwrap();
        let page = store.conversations(0).unwrap();
        let [shown] = &page.entries[..] else {
            panic!("expected one entry");
        };
        assert_eq!(shown.created_ms, 9);
        assert_eq!(
            shown.about,
            About::Conversation {
                title: "Refine message".into(),
                first: "question".into()
            }
        );
        assert_eq!(shown.text, "You: question\n\nAI (incomplete): half an ans");
        assert_eq!(shown.id, EntryId::Conversation(1));
        assert!(store.conversation(1).unwrap() == Some(talk));
    }

    #[test]
    fn messages_taken_back_are_gone_from_the_database() {
        let (_dir, _path, mut store) = open();
        let entry = ConversationEntry::default();
        let mut talk = record(5);
        entry.save(&mut store, &talk, SaveKind::Sent).unwrap();
        talk.messages.pop();
        entry.save(&mut store, &talk, SaveKind::Sent).unwrap();
        assert_eq!(rows(&store), 1);
    }

    #[test]
    fn a_deleted_conversation_comes_back_only_with_a_new_message() {
        let (_dir, _path, mut store) = open();
        let entry = ConversationEntry::default();
        entry.save(&mut store, &record(5), SaveKind::Sent).unwrap();
        let id = lock(&entry.id).unwrap();
        store.delete_conversation(id).unwrap();
        assert_eq!(rows(&store), 0);
        assert!(store.conversation(id).unwrap().is_none());

        entry
            .save(&mut store, &record(6), SaveKind::Update)
            .unwrap();
        assert_eq!(store.conversations(0).unwrap().entries, []);

        entry.save(&mut store, &record(7), SaveKind::Sent).unwrap();
        assert_eq!(store.conversations(0).unwrap().entries.len(), 1);
    }

    #[test]
    fn a_reopened_conversation_goes_on_in_the_same_entry() {
        let (_dir, _path, mut store) = open();
        let id = converse(&mut store, &record(5));
        ConversationEntry::saved(id)
            .save(&mut store, &record(6), SaveKind::Sent)
            .unwrap();
        let page = store.conversations(0).unwrap();
        assert_eq!(page.entries.len(), 1);
        assert_eq!(page.entries[0].id, EntryId::Conversation(id));
    }

    #[test]
    fn conversations_are_paged_by_their_last_message() {
        let (_dir, _path, mut store) = open();
        for active_ms in [3, 1, 2] {
            converse(&mut store, &record(active_ms));
        }
        for _ in 0..PAGE_SIZE {
            converse(&mut store, &record(0));
        }
        let page = store.conversations(0).unwrap();
        let times: Vec<_> = page.entries.iter().map(|one| one.created_ms).collect();
        assert_eq!(times[..4], [3, 2, 1, 0]);
        assert_eq!((page.entries.len(), page.pages), (20, 2));
        assert_eq!(store.conversations(9).unwrap().page, 1);
    }

    #[test]
    fn everything_is_one_list_by_time_across_pages() {
        let (_dir, _path, mut store) = open();
        for ms in 0..15 {
            add(&mut store, 2 * ms, "dictation", Status::Completed);
            converse(&mut store, &record(2 * ms + 1));
        }
        add(&mut store, 99, "live", Status::InProgress);
        let pages = [store.everything(0).unwrap(), store.everything(1).unwrap()];
        assert_eq!((pages[0].pages, pages[0].entries.len()), (2, 20));
        let times = pages.iter().flat_map(|page| &page.entries);
        let times: Vec<_> = times.map(|entry| entry.created_ms).collect();
        assert_eq!(times, (0..30).rev().collect::<Vec<_>>());
        let newest = &pages[0].entries[..2];
        assert!(matches!(newest[0].about, About::Conversation { .. }));
        assert_eq!(newest[1].about, About::Dictation(Status::Completed));
    }

    #[test]
    fn what_is_old_is_deleted_except_a_dictation_in_progress() {
        let (_dir, _path, mut store) = open();
        add(&mut store, 1, "live", Status::InProgress);
        for ms in [4, 5] {
            add(&mut store, ms, "dictation", Status::Completed);
            converse(&mut store, &record(ms));
        }
        assert!(store.delete_before(5).unwrap());
        assert!(!store.delete_before(5).unwrap());
        let left = store.everything(0).unwrap().entries;
        assert!(left.len() == 2 && left.iter().all(|entry| entry.created_ms == 5));
        assert!(store.has_dictation(1).unwrap());

        store.clear_conversations().unwrap();
        assert_eq!(rows(&store), 0);
        assert_eq!(store.dictations(0).unwrap().entries.len(), 1);
    }

    #[test]
    fn a_database_from_before_conversations_keeps_its_dictations() {
        let (_dir, path) = scratch();
        make_private(&path).unwrap();
        let mut conn = Connection::open(&path).unwrap();
        migrate(&mut conn, &MIGRATIONS[..1]).unwrap();
        conn.execute(
            "INSERT INTO dictations (created_ms, status, text) VALUES (1, 'completed', 'old')",
            [],
        )
        .unwrap();
        drop(conn);

        let mut store = Store::open(&path).unwrap();

        assert_eq!(texts(&store.dictations(0).unwrap()), ["old"]);
        converse(&mut store, &record(1));
    }

    fn translated(created_ms: i64, from: Option<&str>) -> Translated {
        Translated {
            created_ms,
            job: translation::Job {
                text: "Hello".into(),
                from: from.map(str::to_owned),
                to: "uk".into(),
            },
            result: "Привіт".into(),
        }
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
        assert_eq!(texts(&store.translations(0).unwrap()), both);
        let all = store.everything(0).unwrap();
        assert_eq!(texts(&all), [both[0], "said", both[1]]);
        assert_eq!(store.dictations(0).unwrap().entries.len(), 1);
        assert_eq!(store.conversations(0).unwrap().entries.len(), 0);
    }

    #[test]
    fn a_translation_that_goes_on_stays_one_entry_and_a_deleted_one_stays_away() {
        let (_dir, _path, mut store) = open();
        let entry = TranslationEntry::default();
        entry.save(&mut store, &translated(1, None)).unwrap();
        entry.save(&mut store, &translated(2, Some("en"))).unwrap();
        let page = store.translations(0).unwrap();
        assert_eq!(texts(&page), ["English: Hello\n\nUkrainian: Привіт"]);
        store.clear_translations().unwrap();
        entry.save(&mut store, &translated(3, None)).unwrap();
        assert_eq!(store.translations(0).unwrap().entries.len(), 0);
    }

    #[test]
    fn translations_can_be_deleted_one_by_one_by_age_and_together() {
        let (_dir, _path, mut store) = open();
        for created_ms in 1..=4 {
            store
                .add_translation(&translated(created_ms, None))
                .unwrap();
        }
        let left = |store: &Store| store.translations(0).unwrap().entries.len();
        let EntryId::Translation(id) = store.translations(0).unwrap().entries[0].id else {
            panic!("not a translation");
        };
        store.delete_translation(id).unwrap();
        assert_eq!(left(&store), 3);
        assert!(store.delete_before(3).unwrap());
        assert_eq!(left(&store), 1);
        store.clear_translations().unwrap();
        assert_eq!(left(&store), 0);
    }

    #[test]
    fn a_history_from_before_translations_keeps_its_entries() {
        let (_dir, path) = scratch();
        make_private(&path).unwrap();
        let mut conn = Connection::open(&path).unwrap();
        migrate(&mut conn, &MIGRATIONS[..2]).unwrap();
        conn.execute(
            "INSERT INTO dictations (created_ms, status, text) VALUES (1, 'completed', 'old')",
            [],
        )
        .unwrap();
        drop(conn);
        let store = Store::open(&path).unwrap();
        assert_eq!(texts(&store.everything(0).unwrap()), ["old"]);
    }

    #[test]
    fn ready_made_prompts_are_brought_up_to_date_unless_the_owner_changed_them() {
        let recorded = crate::shortcuts::parse("ctrl+shift+KeyA").unwrap();
        for (question, expected) in [
            ("ctrl+shift+KeyA".to_owned(), "ctrl+shift+KeyQ".to_owned()),
            (recorded.to_string(), recorded.to_string()),
        ] {
            let (_dir, path) = scratch();
            make_private(&path).unwrap();
            let mut settings = Settings::default();
            settings.prompts[0].shortcut = Some("ctrl+shift+KeyR".into());
            settings.prompts[1].shortcut = Some(question);
            settings.prompts[1].instructions = "Answer briefly and directly, in plain text.".into();
            let mut conn = Connection::open(&path).unwrap();
            migrate(&mut conn, &MIGRATIONS[..3]).unwrap();
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('settings', ?1)",
                [serde_json::to_string(&settings).unwrap()],
            )
            .unwrap();
            drop(conn);
            let prompts = Store::open(&path).unwrap().load_settings().unwrap().prompts;
            assert_eq!(prompts[0].shortcut.as_deref(), Some("ctrl+shift+KeyE"));
            assert_eq!(prompts[1].shortcut, Some(expected));
            assert_eq!(prompts[1].instructions, "Answer briefly and directly.");
        }
    }
}
