//! GPhotosUnlimitedDesktop's window. Everything it shows comes from [`application`];
//! nothing here talks to the network or decides what is safe to delete.

rust_i18n::i18n!("locales", fallback = "en");

/// The name of the program, the same as of its repository.
pub const NAME: &str = "GPhotosUnlimitedDesktop";

pub mod background;
pub mod catalog;
pub mod field;
pub mod former;
pub mod grid;
pub mod icons;
pub mod instance;
pub mod material;
pub mod pages;
pub mod services;
pub mod session;
pub mod shell;
pub mod sounds;
pub mod text;
pub mod theme;
pub mod updates;
pub mod widgets;
