//! Core of the Unified Game Launcher: domain models, the connector trait,
//! SQLite persistence, library reconciliation, fuzzy search and launching.

pub mod account;
pub mod connector;
pub mod db;
pub mod error;
pub mod launch;
pub mod library;
pub mod model;
pub mod paths;
pub mod platform;
pub mod search;
pub mod secrets;
pub mod util;

pub use connector::{Capabilities, ClientApp, Discovery, PlatformConnector, Support, WatchDir};
pub use error::{Error, Result};
pub use model::{ArtHints, ArtKind, ArtRef, DiscoveredGame, LaunchSpec, ProcessHints, UpdateState, UpdateStatus};
pub use platform::PlatformId;
