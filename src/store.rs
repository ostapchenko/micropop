//! History and settings in an `SQLite` database, and the thread that serves it.

mod entries;
mod history;
mod models;
mod schema;
mod settings;
mod worker;

use crate::debug::debug_name_only;
use std::error::Error;
use std::fmt;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use diesel::connection::SimpleConnection;
use diesel::migration::{MigrationSource, MigrationVersion};
use diesel::prelude::*;
use diesel::sqlite::Sqlite;
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};

pub use entries::{DictationEntry, PromptingEntry, TranslationEntry, epoch_ms};
pub use history::{About, Entry, EntryId, Kind, Page, Record, SaveKind, Translated};
pub use worker::StoreWorker;

/// Every step from an empty database to the newest one. Never edit a released one.
const MIGRATIONS: EmbeddedMigrations = embed_migrations!();

/// Why the database could not do its work.
///
/// No variant may carry dictated text or setting values.
#[derive(Debug)]
pub enum StoreError {
    /// The database folder or file could not be prepared.
    Io(io::Error),
    /// The database could not be opened.
    Open(ConnectionError),
    /// `SQLite` reported an error.
    Database(diesel::result::Error),
    /// The database could not be brought up to date.
    Migration(Box<dyn Error + Send + Sync>),
    /// The database is from a newer Micropop.
    UnknownVersion,
    /// An entry is of a kind or has a status this Micropop does not know.
    UnknownEntry,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "could not prepare the database file: {error}"),
            Self::Open(error) => write!(f, "the database could not be opened: {error}"),
            Self::Database(error) => write!(f, "the database failed: {error}"),
            Self::Migration(error) => {
                write!(f, "the database could not be brought up to date: {error}")
            }
            Self::UnknownVersion => f.write_str("the database is from a newer version of Micropop"),
            Self::UnknownEntry => f.write_str("a history entry could not be understood"),
        }
    }
}

impl Error for StoreError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Open(error) => Some(error),
            Self::Database(error) => Some(error),
            Self::Migration(error) => Some(&**error),
            Self::UnknownVersion | Self::UnknownEntry => None,
        }
    }
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<ConnectionError> for StoreError {
    fn from(error: ConnectionError) -> Self {
        Self::Open(error)
    }
}

impl From<diesel::result::Error> for StoreError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Database(error)
    }
}

impl From<Box<dyn Error + Send + Sync>> for StoreError {
    fn from(error: Box<dyn Error + Send + Sync>) -> Self {
        Self::Migration(error)
    }
}

/// The open database.
pub struct Store {
    conn: SqliteConnection,
}

debug_name_only!(Store);

impl Store {
    /// Opens or creates the database, readable only by this account, and brings it up to date.
    ///
    /// # Errors
    /// If the file cannot be prepared, read or brought up to date, or is from a newer version.
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        make_private(path)?;
        let mut conn = SqliteConnection::establish(&path.to_string_lossy())?;
        conn.batch_execute("PRAGMA secure_delete = ON; PRAGMA foreign_keys = ON;")?;
        bring_up_to_date(&mut conn, path, MIGRATIONS)?;
        let mut store = Self { conn };
        store.fail_unfinished()?;
        Ok(store)
    }
}

/// Applies the migrations the database has not had yet, all or none. What was there before is
/// copied first, and the copy is deleted when Micropop is opened the next time.
fn bring_up_to_date(
    conn: &mut SqliteConnection,
    path: &Path,
    migrations: impl MigrationSource<Sqlite>,
) -> Result<(), StoreError> {
    let all = migrations.migrations()?;
    let known: Vec<_> = all.iter().map(|one| one.name().version()).collect();
    let applied: Vec<MigrationVersion<'_>> = conn.applied_migrations()?;
    if applied.iter().any(|one| !known.contains(one)) {
        return Err(StoreError::UnknownVersion);
    }
    let copy = copy_of(path);
    if applied.len() == known.len() {
        if copy.exists() {
            fs::remove_file(copy)?;
        }
        return Ok(());
    }
    if !applied.is_empty() {
        // Nobody else uses the file, and it is as private as the original.
        fs::copy(path, copy)?;
    }
    conn.transaction::<_, StoreError, _>(|conn| {
        conn.run_pending_migrations(migrations)?;
        Ok(())
    })
}

fn copy_of(path: &Path) -> PathBuf {
    path.with_extension("before-update.sqlite")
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

#[cfg(test)]
mod tests {
    use diesel_migrations::FileBasedMigrations;
    use tempfile::TempDir;

    use super::*;
    use crate::dictation::Status;
    use crate::text::{Message, Role};
    use crate::translation;

    /// A temporary folder and the database path inside it, two levels down.
    pub(super) fn scratch() -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("Micropop")
            .join(crate::config::app::DATABASE);
        (dir, path)
    }

    pub(super) fn open() -> (TempDir, PathBuf, Store) {
        let (dir, path) = scratch();
        let store = Store::open(&path).unwrap();
        (dir, path, store)
    }

    pub(super) fn add(store: &mut Store, created_ms: i64, text: &str, status: Status) -> i64 {
        let id = store.create_dictation(created_ms, text).unwrap();
        store.update_dictation(id, text, status).unwrap();
        id
    }

    pub(super) fn texts(page: &Page) -> Vec<&str> {
        page.entries.iter().map(|e| e.text.as_str()).collect()
    }

    pub(super) fn message(role: Role, text: &str, complete: bool) -> Message {
        Message {
            role,
            text: text.into(),
            complete,
        }
    }

    /// A prompt last active at this moment, with one question and its answer.
    pub(super) fn record(active_ms: i64) -> Record {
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

    pub(super) fn prompt(store: &mut Store, record: &Record) -> i64 {
        store.write_prompting(None, record).unwrap()
    }

    pub(super) fn translated(created_ms: i64, from: Option<&str>) -> Translated {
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

    /// How many messages there are.
    pub(super) fn rows(store: &mut Store) -> i64 {
        let all = schema::history_messages::table.count();
        all.get_result(&mut store.conn).unwrap()
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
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
        let (_dir, path, mut store) = open();
        store
            .conn
            .batch_execute("BEGIN; INSERT INTO settings VALUES ('theme', 'dark')")
            .unwrap();
        assert_eq!(mode(&path.with_file_name("db.sqlite-journal")), 0o600);
    }

    /// Migrations in a folder, each a name and its steps.
    fn migrations(steps: &[(&str, &str)]) -> (TempDir, FileBasedMigrations) {
        let dir = tempfile::tempdir().unwrap();
        for (name, up) in steps {
            let folder = dir.path().join(name);
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("up.sql"), up).unwrap();
        }
        let source = FileBasedMigrations::from_path(dir.path()).unwrap();
        (dir, source)
    }

    const FIRST: (&str, &str) = (
        "1_notes",
        "CREATE TABLE notes (text TEXT); INSERT INTO notes VALUES ('old');",
    );
    const SECOND: (&str, &str) = ("2_more", "ALTER TABLE notes ADD COLUMN more TEXT;");

    /// Opens a database with these migrations, and says how many notes have the column `more`.
    fn update(path: &Path, steps: &[(&str, &str)]) -> Result<bool, StoreError> {
        let (_dir, source) = migrations(steps);
        make_private(path)?;
        let mut conn = SqliteConnection::establish(path.to_str().unwrap())?;
        bring_up_to_date(&mut conn, path, source)?;
        Ok(conn.batch_execute("SELECT more FROM notes").is_ok())
    }

    #[test]
    fn an_update_applies_what_is_missing_and_keeps_a_private_copy_until_the_next_start() {
        let (_dir, path) = scratch();
        assert!(!update(&path, &[FIRST]).unwrap());
        assert!(!copy_of(&path).exists(), "there was nothing to copy");
        let before = fs::read(&path).unwrap();

        assert!(update(&path, &[FIRST, SECOND]).unwrap());
        assert_eq!(fs::read(copy_of(&path)).unwrap(), before);
        assert_eq!(mode(&copy_of(&path)), 0o600);

        assert!(update(&path, &[FIRST, SECOND]).unwrap());
        assert!(!copy_of(&path).exists());
    }

    #[test]
    fn an_update_that_fails_changes_nothing() {
        let (_dir, path) = scratch();
        update(&path, &[FIRST]).unwrap();
        let broken = ("3_broken", "not sql;");
        let error = update(&path, &[FIRST, SECOND, broken]).unwrap_err();
        assert!(matches!(error, StoreError::Migration(_)), "{error:?}");
        assert!(!update(&path, &[FIRST]).unwrap());
    }

    #[test]
    fn a_database_from_a_newer_version_is_refused_and_left_unchanged() {
        let (_dir, path) = scratch();
        update(&path, &[FIRST, SECOND]).unwrap();
        let before = fs::read(&path).unwrap();
        let error = update(&path, &[FIRST]).unwrap_err();
        assert!(matches!(error, StoreError::UnknownVersion), "{error:?}");
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn every_migration_can_be_taken_back() {
        let (_dir, _path, mut store) = open();
        store.conn.revert_all_migrations(MIGRATIONS).unwrap();
        store.conn.run_pending_migrations(MIGRATIONS).unwrap();
        assert_eq!(
            store.load_settings().unwrap(),
            crate::settings::Settings::default()
        );
    }
}
