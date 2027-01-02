pub mod ahead;
pub mod app;
pub mod app_dictionary;
pub mod app_history;
pub mod app_home;
pub mod app_insights;
pub mod app_scroller;
pub mod app_settings;
pub mod app_sync;
pub mod audio;
pub mod card;
pub mod cleaner;
pub mod clipboard;
pub mod dates;
pub mod device;
pub mod engine;
pub mod failed_audio;
mod focus;
pub mod hotkey;
pub mod i18n;
pub mod live;
pub mod media;
pub mod mic;
pub mod net;
pub mod overlay;
pub mod overlay_x11;
pub mod paths;
pub mod provider_test;
mod reset;
pub mod retention;
pub mod runtime;

/// Single source for the app version (Cargo.toml package
/// version): settings UI, `--version`, log lines all use this.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
mod diagnostics;
mod provider_contract;
pub mod service;
pub mod settings;
pub mod share;
pub mod sound;
pub mod store;
pub mod stt;
#[path = "../../../shared/textnorm.rs"]
pub mod textnorm;
mod tls;
pub mod transcribe;
pub mod viz;

mod private_fs;
