//! Steam account linking (Tier 1, official Web API).
//!
//! Identity: the SteamID64 of an account signed in to the local Steam client
//! (`config/loginusers.vdf`), or one the user types in.
//! Credential: the user's own Steam Web API key
//! (<https://steamcommunity.com/dev/apikey>), stored in the OS keychain.
//! With their own key, `GetOwnedGames` returns the full library and playtime
//! even when the profile is private.

use crate::{NON_GAME_APPIDS, art_hints, find_steam_root, vdf};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use ugl_core::account::{AccountConnector, LinkRequest, LinkedAccount, OwnedSync, Tier};
use ugl_core::{DiscoveredGame, Error, LaunchSpec, PlatformId, Result};

const API: &str = "https://api.steampowered.com";

/// An account that has signed in to Steam on this PC.
#[derive(Debug, Clone, Serialize)]
pub struct LocalSteamAccount {
    pub steam_id: String,
    pub persona_name: Option<String>,
    pub most_recent: bool,
}

/// Accounts from the local client's `loginusers.vdf`, most recent first.
pub fn local_accounts() -> Vec<LocalSteamAccount> {
    let Some(root) = find_steam_root() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(root.join("config").join("loginusers.vdf")) else {
        return Vec::new();
    };
    let Ok(doc) = vdf::parse(&text) else {
        return Vec::new();
    };
    let mut out: Vec<LocalSteamAccount> = doc
        .get("users")
        .map(|u| u.entries())
        .unwrap_or_default()
        .iter()
        .filter(|(id, _)| valid_steam_id(id))
        .map(|(id, user)| LocalSteamAccount {
            steam_id: id.clone(),
            persona_name: user.str("PersonaName").map(str::to_owned),
            most_recent: user.str("MostRecent") == Some("1"),
        })
        .collect();
    out.sort_by_key(|a| !a.most_recent);
    out
}

fn valid_steam_id(id: &str) -> bool {
    id.len() == 17 && id.starts_with("7656119") && id.bytes().all(|b| b.is_ascii_digit())
}

fn valid_api_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

pub struct SteamAccount {
    http: reqwest::Client,
    root: Option<PathBuf>,
}

impl SteamAccount {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http, root: find_steam_root() }
    }

    async fn owned_games(&self, steam_id: &str, key: &str) -> Result<Vec<OwnedGame>> {
        let resp = self
            .http
            .get(format!("{API}/IPlayerService/GetOwnedGames/v1/"))
            .query(&[
                ("key", key),
                ("steamid", steam_id),
                ("include_appinfo", "1"),
                ("include_played_free_games", "1"),
                ("format", "json"),
            ])
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        match resp.status().as_u16() {
            200 => {}
            401 | 403 => {
                return Err(Error::Remote { service: "Steam", detail: "the Web API key was rejected".into() });
            }
            429 => {
                return Err(Error::Remote { service: "Steam", detail: "rate limited; try again later".into() });
            }
            code => {
                return Err(Error::Remote { service: "Steam", detail: format!("HTTP {code}") });
            }
        }
        let body: OwnedGamesResponse = resp.json().await.map_err(|e| Error::Http(e.to_string()))?;
        body.response.games.ok_or_else(|| Error::Remote {
            service: "Steam",
            detail: "no game list returned. Use the Web API key of this same account, \
                     or make the profile's game details public"
                .into(),
        })
    }

    async fn persona_name(&self, steam_id: &str, key: &str) -> Option<String> {
        let resp = self
            .http
            .get(format!("{API}/ISteamUser/GetPlayerSummaries/v2/"))
            .query(&[("key", key), ("steamids", steam_id)])
            .send()
            .await
            .ok()?;
        let body: SummariesResponse = resp.json().await.ok()?;
        body.response.players.into_iter().next().map(|p| p.personaname)
    }
}

#[async_trait::async_trait]
impl AccountConnector for SteamAccount {
    fn platform(&self) -> PlatformId {
        PlatformId::Steam
    }

    fn tier(&self) -> Tier {
        Tier::Official
    }

    async fn link(&self, request: LinkRequest) -> Result<LinkedAccount> {
        let LinkRequest::SteamWebApi { steam_id, api_key } = request else {
            return Err(Error::Unsupported("Steam links with a SteamID and Web API key".into()));
        };
        let (steam_id, api_key) = (steam_id.trim().to_string(), api_key.trim().to_string());
        if !valid_steam_id(&steam_id) {
            return Err(Error::parse("SteamID", "expected a 17-digit SteamID64 starting with 7656119"));
        }
        if !valid_api_key(&api_key) {
            return Err(Error::parse("Steam Web API key", "expected 32 hexadecimal characters"));
        }
        // Validate before storing anything.
        self.owned_games(&steam_id, &api_key).await?;
        let display_name = self.persona_name(&steam_id, &api_key).await;
        Ok(LinkedAccount { account_id: steam_id, display_name, secret: api_key })
    }

    async fn fetch_owned(&self, account_id: &str, secret: &str) -> Result<OwnedSync> {
        let games = self
            .owned_games(account_id, secret)
            .await?
            .into_iter()
            .filter(|g| !NON_GAME_APPIDS.contains(&g.appid))
            .map(|g| {
                let appid = g.appid;
                let title = g.name.filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Steam app {appid}"));
                let mut game = DiscoveredGame::new(
                    appid.to_string(),
                    title,
                    LaunchSpec::Uri { uri: format!("steam://rungameid/{appid}") },
                );
                game.install = Some(LaunchSpec::Uri { uri: format!("steam://install/{appid}") });
                game.playtime_secs = g.playtime_forever.filter(|&m| m > 0).map(|m| m * 60);
                game.last_played = g.rtime_last_played.filter(|&t| t > 0);
                game.art = art_hints(self.root.as_deref(), appid);
                game
            })
            .collect();
        Ok(OwnedSync { games, new_secret: None })
    }
}

#[derive(Deserialize)]
struct OwnedGamesResponse {
    response: OwnedGamesInner,
}

#[derive(Deserialize)]
struct OwnedGamesInner {
    games: Option<Vec<OwnedGame>>,
}

#[derive(Deserialize)]
struct OwnedGame {
    appid: u32,
    name: Option<String>,
    /// Minutes.
    playtime_forever: Option<i64>,
    rtime_last_played: Option<i64>,
}

#[derive(Deserialize)]
struct SummariesResponse {
    response: SummariesInner,
}

#[derive(Deserialize)]
struct SummariesInner {
    #[serde(default)]
    players: Vec<Player>,
}

#[derive(Deserialize)]
struct Player {
    personaname: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_inputs() {
        assert!(valid_steam_id("76561198000000000"));
        assert!(!valid_steam_id("7656119800000000"));
        assert!(!valid_steam_id("12345678901234567"));
        assert!(valid_api_key("0123456789ABCDEF0123456789abcdef"));
        assert!(!valid_api_key("not-a-key"));
    }

    #[test]
    fn parses_owned_games() {
        let body: OwnedGamesResponse = serde_json::from_str(
            r#"{"response":{"game_count":1,"games":[{"appid":730,"name":"Counter-Strike 2","playtime_forever":125,"rtime_last_played":1797419940}]}}"#,
        )
        .unwrap();
        let g = &body.response.games.unwrap()[0];
        assert_eq!((g.appid, g.playtime_forever), (730, Some(125)));
        let private: OwnedGamesResponse = serde_json::from_str(r#"{"response":{}}"#).unwrap();
        assert!(private.response.games.is_none());
    }
}
