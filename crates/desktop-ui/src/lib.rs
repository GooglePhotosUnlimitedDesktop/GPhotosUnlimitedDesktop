//! Photon Harbor's window. Everything it shows comes from [`application`];
//! nothing here talks to the network or decides what is safe to delete.

rust_i18n::i18n!("locales", fallback = "en");

pub mod background;
pub mod catalog;
pub mod field;
pub mod grid;
pub mod icons;
pub mod instance;
pub mod material;
pub mod pages;
pub mod services;
pub mod session;
pub mod shell;
pub mod text;
pub mod theme;
pub mod widgets;
