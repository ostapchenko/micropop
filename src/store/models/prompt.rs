use diesel::prelude::*;

use crate::store::schema::prompts;

/// A prompt to choose from.
#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = prompts, check_for_backend(diesel::sqlite::Sqlite))]
pub(in crate::store) struct PromptRow {
    pub(in crate::store) id: String,
    pub(in crate::store) position: i64,
    pub(in crate::store) name: String,
    pub(in crate::store) instructions: String,
    pub(in crate::store) shortcut: Option<String>,
}
