//! Account linking and owned-library sync.

use crate::{DiscoveredGame, PlatformId, Result};
use serde::{Deserialize, Serialize};

/// Trust tier of an integration (see the Phase 1 capability matrix).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Documented API used as intended.
    Official,
    /// Undocumented endpoints; disabled unless the user explicitly opts in.
    Unofficial,
}

/// Credentials supplied by the user when linking. Passed straight to the
/// connector for validation and then to the keychain; never persisted elsewhere.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LinkRequest {
    /// SteamID64 plus the user's own Steam Web API key.
    SteamWebApi { steam_id: String, api_key: String },
    /// The authorization code (or the whole JSON) shown by Epic after browser login.
    EpicAuthCode { code: String },
}

/// What a successful link produces.
#[derive(Debug, Clone)]
pub struct LinkedAccount {
    pub account_id: String,
    pub display_name: Option<String>,
    /// Stored in the OS keychain only.
    pub secret: String,
}

#[derive(Debug, Default)]
pub struct OwnedSync {
    pub games: Vec<DiscoveredGame>,
    /// Some services rotate credentials (refresh tokens) on every use.
    pub new_secret: Option<String>,
}

/// A platform integration that can link an account and list owned games.
/// Network-bound, so async (unlike local discovery).
#[async_trait::async_trait]
pub trait AccountConnector: Send + Sync + 'static {
    fn platform(&self) -> PlatformId;
    fn tier(&self) -> Tier;
    /// Validate credentials against the service.
    async fn link(&self, request: LinkRequest) -> Result<LinkedAccount>;
    /// Fetch every owned game. Returned games are reconciled as "owned"
    /// (installed state still comes from the local scan).
    async fn fetch_owned(&self, account_id: &str, secret: &str) -> Result<OwnedSync>;
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountView {
    pub id: i64,
    pub platform: PlatformId,
    pub account_id: String,
    pub display_name: Option<String>,
    pub linked_at: i64,
    pub last_sync: Option<i64>,
    pub last_error: Option<String>,
    pub owned_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountSyncReport {
    pub platform: PlatformId,
    pub account_id: String,
    pub owned: usize,
    pub error: Option<String>,
}
