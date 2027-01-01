//! How long things take, and how many there can be.

use std::time::Duration;

/// How long listening goes on without new words.
pub(crate) const IDLE_LIMIT: Duration = Duration::from_secs(120);
/// How long the last words may take.
pub(crate) const LAST_WORDS_LIMIT: Duration = Duration::from_secs(2);
/// The shortest time between two saves of text that is still arriving.
pub(crate) const SAVE_INTERVAL: Duration = Duration::from_secs(1);

/// How long each typed character gets before the next, so that a remote computer keeps up.
pub(crate) const TYPE_DELAY: Duration = Duration::from_millis(10);

/// How long the owner has to stop typing before the text is translated.
pub(crate) const PAUSE: Duration = Duration::from_millis(700);
/// How many languages can be offered for translating.
pub(crate) const MOST_LANGUAGES: usize = 10;
/// It takes two to translate.
pub(crate) const FEWEST_LANGUAGES: usize = 2;

/// How many entries a History page holds.
pub(crate) const PAGE_SIZE: u32 = 20;
/// How often old entries of History are looked for. Timers stand still while the Mac sleeps, so
/// once a day could take a week.
pub(crate) const PURGE_INTERVAL: Duration = Duration::from_hours(1);
