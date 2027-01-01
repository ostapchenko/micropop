//! The fixed values of the app, one file for each area. They are built in, and the same on every
//! Mac. What the owner chooses is in [`crate::settings`].
//!
//! Only values that someone may want to change, or that several parts need, belong here. Sizes of
//! views and the details of a protocol stay beside the code that uses them.

pub(crate) mod ai;
pub(crate) mod app;
pub(crate) mod behavior;
pub(crate) mod deepgram;
pub(crate) mod defaults;
pub(crate) mod keychain;
