//! Who the app is, and where it keeps its files.

/// The bundle ID.
pub(crate) const ID: &str = "com.ostapchen.micropop";

/// The folder for everything Micropop saves, inside the home folder.
pub(crate) const DATA_FOLDER: &str = "Library/Application Support/Micropop";

/// The database with History and the settings, in that folder.
pub(crate) const DATABASE: &str = "db.sqlite";

/// The file that is locked while Micropop runs, in that folder.
pub(crate) const LOCK: &str = "running.lock";

/// The author's website, without `https://`.
pub(crate) const WEBSITE: &str = "ostapchen.com";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundle_and_the_reset_script_are_about_this_app() {
        let bundle = include_str!("../../packaging/Info.plist");
        assert!(bundle.contains(&format!("<string>{ID}</string>")));
        let reset = include_str!("../../scripts/reset.sh");
        assert!(reset.contains(&format!("service={ID}\n")));
        assert!(reset.contains(&format!("folder=\"$HOME/{DATA_FOLDER}\"\n")));
    }
}
