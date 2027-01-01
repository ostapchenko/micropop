use diesel::prelude::*;

use crate::store::schema::history_translations;

/// What only a translation has.
#[derive(Queryable, Selectable, Insertable, AsChangeset)]
#[diesel(table_name = history_translations, check_for_backend(diesel::sqlite::Sqlite), primary_key(entry_id), treat_none_as_null = true)]
pub(in crate::store) struct HistoryTranslation {
    pub(in crate::store) entry_id: i64,
    pub(in crate::store) from_language: Option<String>,
    pub(in crate::store) to_language: String,
    pub(in crate::store) text: String,
    pub(in crate::store) result: String,
}
