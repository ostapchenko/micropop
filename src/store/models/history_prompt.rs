use diesel::prelude::*;

use crate::store::schema::history_prompts;

/// What only a used prompt has.
#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = history_prompts, check_for_backend(diesel::sqlite::Sqlite))]
pub(in crate::store) struct HistoryPrompt {
    pub(in crate::store) entry_id: i64,
    pub(in crate::store) prompt_id: String,
    pub(in crate::store) title: String,
    pub(in crate::store) instructions: String,
}
