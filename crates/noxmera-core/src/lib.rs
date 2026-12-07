//! Launcher services used by the native GPUI interface.

pub mod accounts;
pub mod activity;
#[cfg(feature = "network")]
pub mod auth;
pub mod cache;
#[cfg(feature = "network")]
pub mod command_history;
pub mod content;
#[cfg(feature = "network")]
pub mod crash_analysis;
pub mod disk_usage;
#[cfg(feature = "mods")]
pub mod extras_settings;

#[cfg(feature = "network")]
pub mod catalog;
#[cfg(feature = "network")]
pub mod game;
#[cfg(feature = "network")]
pub mod global;
pub mod icons;
pub mod instance_import;
pub mod instance_options;
pub mod instances;
#[cfg(feature = "network")]
pub mod java;
pub mod launcher_settings;
#[cfg(feature = "mods")]
pub mod litematica_settings;
#[cfg(feature = "network")]
pub mod live_sync;
#[cfg(feature = "network")]
pub mod loaders;
pub mod memory;
#[cfg(feature = "network")]
pub mod minecraft;
pub mod minecraft_settings;
#[cfg(feature = "network")]
pub mod mod_catalog;
#[cfg(feature = "mods")]
mod mod_settings;
#[cfg(feature = "mods")]
pub mod mods;
#[cfg(feature = "network")]
pub mod network;
pub mod paths;
#[cfg(feature = "network")]
pub mod personal_sync;
pub mod playtime;
#[cfg(feature = "mods")]
pub mod recipe_settings;
pub mod search;
pub mod shortcuts;
#[cfg(feature = "network")]
pub mod skins;
#[cfg(feature = "mods")]
pub mod sodium_extra_settings;
#[cfg(feature = "mods")]
pub mod sodium_settings;
pub mod storage;
#[cfg(feature = "mods")]
pub mod sync_transfer;
pub mod trash;
#[cfg(feature = "network")]
pub mod updater;
#[cfg(feature = "network")]
pub mod world_backups;
#[cfg(feature = "network")]
pub mod worlds;
#[cfg(feature = "mods")]
pub mod xaero_settings;

pub use instances::{Instance, InstanceDocument, InstancePage, InstanceSettings, InstanceStore};
pub use paths::LauncherPaths;

#[cfg(feature = "network")]
mod instance_files;
#[cfg(feature = "mods")]
pub mod schematics;
#[cfg(feature = "network")]
pub mod screenshots;
#[cfg(feature = "network")]
pub mod servers;
