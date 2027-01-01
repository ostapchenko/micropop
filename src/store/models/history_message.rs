use diesel::prelude::*;

use crate::store::schema::history_messages;

/// One message of a used prompt.
#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = history_messages, check_for_backend(diesel::sqlite::Sqlite))]
pub(in crate::store) struct HistoryMessage {
    pub(in crate::store) entry_id: i64,
    pub(in crate::store) position: i64,
    pub(in crate::store) role: String,
    pub(in crate::store) text: String,
    pub(in crate::store) complete: bool,
}
