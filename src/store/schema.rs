//! The tables after the last migration, as Diesel sees them. Change them together.

diesel::table! {
    history_entries (id) {
        id -> BigInt,
        kind -> Text,
        created_at -> BigInt,
        active_at -> BigInt,
    }
}

diesel::table! {
    history_dictations (entry_id) {
        entry_id -> BigInt,
        status -> Text,
        text -> Text,
    }
}

diesel::table! {
    history_prompts (entry_id) {
        entry_id -> BigInt,
        prompt_id -> Text,
        title -> Text,
        instructions -> Text,
    }
}

diesel::table! {
    history_messages (entry_id, position) {
        entry_id -> BigInt,
        position -> BigInt,
        role -> Text,
        text -> Text,
        complete -> Bool,
    }
}

diesel::table! {
    history_translations (entry_id) {
        entry_id -> BigInt,
        from_language -> Nullable<Text>,
        to_language -> Text,
        text -> Text,
        result -> Text,
    }
}

diesel::table! {
    prompts (id) {
        id -> Text,
        position -> BigInt,
        name -> Text,
        instructions -> Text,
        shortcut -> Nullable<Text>,
    }
}

diesel::table! {
    settings (key) {
        key -> Text,
        value -> Text,
    }
}

diesel::joinable!(history_dictations -> history_entries (entry_id));
diesel::joinable!(history_prompts -> history_entries (entry_id));
diesel::joinable!(history_translations -> history_entries (entry_id));

diesel::allow_tables_to_appear_in_same_query!(
    history_entries,
    history_dictations,
    history_prompts,
    history_translations,
);
