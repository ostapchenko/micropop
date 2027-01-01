use diesel::prelude::*;

use crate::store::schema::history_dictations;

/// What only a dictation has.
#[derive(Queryable, Selectable, Insertable, AsChangeset)]
#[diesel(table_name = history_dictations, check_for_backend(diesel::sqlite::Sqlite), primary_key(entry_id))]
pub(in crate::store) struct HistoryDictation {
    pub(in crate::store) entry_id: i64,
    pub(in crate::store) status: String,
    pub(in crate::store) text: String,
}
