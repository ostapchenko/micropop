use diesel::prelude::*;

use crate::store::schema::history_entries;

/// What every entry of History has.
#[derive(Queryable, Selectable)]
#[diesel(table_name = history_entries, check_for_backend(diesel::sqlite::Sqlite))]
pub(in crate::store) struct HistoryEntry {
    pub(in crate::store) id: i64,
    pub(in crate::store) created_at: i64,
    pub(in crate::store) active_at: i64,
}

/// An entry that has no number yet.
#[derive(Insertable)]
#[diesel(table_name = history_entries)]
pub(in crate::store) struct NewHistoryEntry {
    pub(in crate::store) kind: &'static str,
    pub(in crate::store) created_at: i64,
    pub(in crate::store) active_at: i64,
}
