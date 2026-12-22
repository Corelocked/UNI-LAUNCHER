use super::settings::keys;
use super::{Library, reconcile};
use crate::account::{AccountSyncReport, AccountView, LinkRequest, Tier};
use crate::secrets::keys::account as secret_key;
use crate::util::unix_now;
use crate::{Error, PlatformId, Result};
use rusqlite::{OptionalExtension, params};

impl Library {
    pub async fn accounts(&self) -> Result<Vec<AccountView>> {
        self.with_db(|conn| {
            let mut stmt = conn.prepare(
                "SELECT a.id, a.platform, a.account_id, a.display_name, a.linked_at, a.last_sync, a.last_error,
                        (SELECT COUNT(*) FROM game_sources s WHERE s.platform = a.platform AND s.owned = 1)
                 FROM accounts a ORDER BY a.platform",
            )?;
            let mut rows = stmt.query([])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                out.push(AccountView {
                    id: r.get(0)?,
                    platform: r.get::<_, String>(1)?.parse()?,
                    account_id: r.get(2)?,
                    display_name: r.get(3)?,
                    linked_at: r.get(4)?,
                    last_sync: r.get(5)?,
                    last_error: r.get(6)?,
                    owned_count: r.get(7)?,
                });
            }
            Ok(out)
        })
        .await
    }

    /// Unofficial integrations only run when the user has opted in for that platform.
    pub async fn unofficial_allowed(&self, platform: PlatformId) -> bool {
        self.setting(&keys::unofficial_enabled(platform), false).await
    }

    /// Validate credentials with the service, store the secret in the OS
    /// keychain and record the account. Then sync its library.
    pub async fn link_account(&self, platform: PlatformId, request: LinkRequest) -> Result<AccountSyncReport> {
        let connector = self
            .account_connector(platform)
            .cloned()
            .ok_or_else(|| Error::Unsupported(format!("{platform} has no account integration")))?;
        if connector.tier() == Tier::Unofficial && !self.unofficial_allowed(platform).await {
            return Err(Error::Unsupported(format!(
                "{platform} linking uses unofficial endpoints; enable it in Settings → Accounts first"
            )));
        }
        let linked = connector.link(request).await?;
        let key = secret_key(platform, &linked.account_id);
        let secret = linked.secret.clone();
        let store_key = key.clone();
        self.with_secrets(move |s| s.set(&store_key, &secret)).await?;

        let account_id = linked.account_id.clone();
        let display_name = linked.display_name.clone();
        self.with_db(move |conn| {
            conn.execute(
                "INSERT INTO accounts (platform, account_id, display_name, secret_ref, linked_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(platform, account_id) DO UPDATE SET
                    display_name = excluded.display_name, secret_ref = excluded.secret_ref, last_error = NULL",
                params![platform.as_str(), account_id, display_name, key, unix_now()],
            )?;
            Ok(())
        })
        .await?;
        let id = self.account_row_id(platform, linked.account_id).await?;
        self.sync_account(id).await
    }

    /// Remove the account, its keychain secret, and the "owned" flag from its games.
    pub async fn unlink_account(&self, id: i64) -> Result<()> {
        let (platform, secret_ref) = self
            .with_db(move |conn| {
                conn.query_row("SELECT platform, secret_ref FROM accounts WHERE id = ?1", [id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .optional()?
                .ok_or_else(|| Error::NotFound(format!("account {id}")))
            })
            .await?;
        self.with_secrets(move |s| s.delete(&secret_ref)).await?;
        self.with_db(move |conn| {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM accounts WHERE id = ?1", [id])?;
            tx.execute("UPDATE game_sources SET owned = 0 WHERE platform = ?1", [&platform])?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// Sync every linked account. Failures are recorded per account, never fatal.
    pub async fn sync_accounts(&self) -> Result<Vec<AccountSyncReport>> {
        let ids: Vec<i64> = self
            .with_db(|conn| {
                let mut stmt = conn.prepare("SELECT id FROM accounts")?;
                let rows = stmt.query_map([], |r| r.get(0))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .await?;
        let mut reports = Vec::with_capacity(ids.len());
        for id in ids {
            reports.push(self.sync_account(id).await?);
        }
        Ok(reports)
    }

    async fn account_row_id(&self, platform: PlatformId, account_id: String) -> Result<i64> {
        self.with_db(move |conn| {
            Ok(conn.query_row(
                "SELECT id FROM accounts WHERE platform = ?1 AND account_id = ?2",
                params![platform.as_str(), account_id],
                |r| r.get(0),
            )?)
        })
        .await
    }

    pub async fn sync_account(&self, id: i64) -> Result<AccountSyncReport> {
        let (platform, account_id, secret_ref) = self
            .with_db(move |conn| {
                conn.query_row("SELECT platform, account_id, secret_ref FROM accounts WHERE id = ?1", [id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
                })
                .optional()?
                .ok_or_else(|| Error::NotFound(format!("account {id}")))
            })
            .await?;
        let platform: PlatformId = platform.parse()?;
        let mut report = AccountSyncReport { platform, account_id: account_id.clone(), owned: 0, error: None };

        let result = self.fetch_and_reconcile(platform, &account_id, &secret_ref).await;
        let error = match result {
            Ok(n) => {
                report.owned = n;
                None
            }
            Err(e) => {
                tracing::warn!(%platform, "account sync failed: {e}");
                Some(e.to_string())
            }
        };
        report.error = error.clone();
        self.with_db(move |conn| {
            if error.is_none() {
                conn.execute(
                    "UPDATE accounts SET last_sync = ?1, last_error = NULL WHERE id = ?2",
                    params![unix_now(), id],
                )?;
            } else {
                conn.execute("UPDATE accounts SET last_error = ?1 WHERE id = ?2", params![error, id])?;
            }
            Ok(())
        })
        .await?;
        Ok(report)
    }

    async fn fetch_and_reconcile(&self, platform: PlatformId, account_id: &str, secret_ref: &str) -> Result<usize> {
        let connector = self
            .account_connector(platform)
            .cloned()
            .ok_or_else(|| Error::Unsupported(format!("{platform} has no account integration")))?;
        if connector.tier() == Tier::Unofficial && !self.unofficial_allowed(platform).await {
            return Err(Error::Unsupported(format!("{platform} unofficial integration is turned off")));
        }
        let key = secret_ref.to_string();
        let secret = self
            .with_secrets(move |s| s.get(&key))
            .await?
            .ok_or_else(|| Error::Secret("credential missing from the OS keychain; link the account again".into()))?;

        let sync = connector.fetch_owned(account_id, &secret).await?;
        if let Some(new_secret) = sync.new_secret {
            let key = secret_ref.to_string();
            self.with_secrets(move |s| s.set(&key, &new_secret)).await?;
        }
        let count = sync.games.len();
        let games = sync.games;
        self.with_db(move |conn| {
            let tx = conn.transaction()?;
            reconcile::owned(&tx, platform, &games, unix_now())?;
            tx.commit()?;
            Ok(())
        })
        .await?;
        Ok(count)
    }
}
