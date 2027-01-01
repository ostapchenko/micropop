//! Builds the app again when a migration was added, as they are part of it.

fn main() {
    println!("cargo:rerun-if-changed=migrations");
}
