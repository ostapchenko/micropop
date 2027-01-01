use diesel::prelude::*;

use crate::store::schema::settings;

/// One choice made in Settings.
#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = settings, check_for_backend(diesel::sqlite::Sqlite))]
pub(in crate::store) struct Setting {
    pub(in crate::store) key: String,
    pub(in crate::store) value: String,
}
