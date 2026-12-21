use crate::core::auth_crypto;
use crate::core::yggdrasil_auth::{normalize_api_url, YggdrasilAuthResult};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::AccountRecord;
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use uuid::Uuid;

fn account_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AccountRecord> {
    Ok(AccountRecord {
        id: row.get("id")?,
        account_type: row.get("account_type")?,
        username: row.get("username")?,
        uuid: row.get("uuid")?,
        xuid: row.get("xuid")?,
        ms_refresh_token_enc: row.get("ms_refresh_token_enc")?,
        mc_access_token_enc: row.get("mc_access_token_enc")?,
        mc_token_expires_at: row.get("mc_token_expires_at")?,
        skin_url: row.get("skin_url")?,
        has_avatar: row.get("has_avatar")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        last_used_at: row.get("last_used_at")?,
        auth_server_url: row.get("auth_server_url")?,
        auth_server_name: row.get("auth_server_name")?,
        client_token_enc: row.get("client_token_enc")?,
        prefetched_meta_b64: row.get("prefetched_meta_b64")?,
    })
}

impl Database {
    /// Seed an initial offline account from legacy `settings.launch_player_name` if the
    /// `accounts` table is empty, ensuring seamless backward compatibility.
    pub fn ensure_default_offline_account(&self) -> AppResult<()> {
        let count: i64 = self.with_conn(|conn| {
            let c: i64 = conn.query_row("SELECT COUNT(1) FROM accounts", [], |r| r.get(0))?;
            Ok(c)
        })?;
        if count > 0 {
            return Ok(());
        }
        let legacy_name = self
            .get_setting("launch_player_name")?
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Player".to_string());
        let created = self.create_offline_account(&legacy_name)?;
        self.set_setting("active_account_id", Some(&created.id))?;
        Ok(())
    }

    pub fn get_active_account_id(&self) -> AppResult<Option<String>> {
        self.get_setting("active_account_id")
    }

    pub fn list_account_records(&self) -> AppResult<Vec<AccountRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT * FROM accounts
                 ORDER BY CASE WHEN account_type = 'microsoft' THEN 0 ELSE 1 END,
                          COALESCE(last_used_at, created_at) DESC,
                          created_at ASC",
            )?;
            let rows = stmt.query_map([], account_from_row)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn get_account_record(&self, account_id: &str) -> AppResult<Option<AccountRecord>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT * FROM accounts WHERE id = ?1",
                    [account_id],
                    account_from_row,
                )
                .optional()?)
        })
    }

    pub fn upsert_yggdrasil_account(
        &self,
        session: &YggdrasilAuthResult,
        server_name: &str,
        prefetched_meta_b64: Option<&str>,
    ) -> AppResult<AccountRecord> {
        let profile = session
            .selected_profile
            .as_ref()
            .ok_or_else(|| AppError::InvalidInput("请先选择角色".into()))?;
        let client_enc = auth_crypto::encrypt_secret(&session.client_token)?;
        let root = normalize_api_url(&session.api_root)?;
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let record = tx.query_row(
                "INSERT INTO accounts (id, account_type, username, uuid, auth_server_url, auth_server_name,
                    mc_access_token_enc, client_token_enc, prefetched_meta_b64, created_at, updated_at)
                 VALUES (?1, 'yggdrasil', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
                 ON CONFLICT(auth_server_url, uuid COLLATE NOCASE) WHERE account_type = 'yggdrasil'
                 DO UPDATE SET username=excluded.username, auth_server_name=excluded.auth_server_name,
                    mc_access_token_enc=excluded.mc_access_token_enc, client_token_enc=excluded.client_token_enc,
                    prefetched_meta_b64=excluded.prefetched_meta_b64, updated_at=excluded.updated_at
                 RETURNING *",
                params![Uuid::new_v4().to_string(), profile.name, profile.uuid_dashed, root,
                    server_name, session.access_token_enc, client_enc, prefetched_meta_b64, now],
                account_from_row,
            )?;
            tx.execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('active_account_id', ?1)", [&record.id])?;
            tx.commit()?;
            Ok(record)
        })
    }

    pub fn update_yggdrasil_tokens(
        &self,
        previous: &AccountRecord,
        session: &YggdrasilAuthResult,
    ) -> AppResult<AccountRecord> {
        let profile = session
            .selected_profile
            .as_ref()
            .filter(|p| p.uuid_dashed.eq_ignore_ascii_case(&previous.uuid))
            .ok_or_else(|| AppError::Other("服务器未返回原角色，请重新登录外置账号".into()))?;
        let client_enc = auth_crypto::encrypt_secret(&session.client_token)?;
        self.with_conn(|conn| {
            conn.query_row(
                "UPDATE accounts SET username=?1, mc_access_token_enc=?2, client_token_enc=?3, updated_at=?4
                 WHERE id=?5 AND account_type='yggdrasil' AND auth_server_url=?6 AND mc_access_token_enc=?7
                 RETURNING *",
                params![profile.name, session.access_token_enc, client_enc, Utc::now().to_rfc3339(),
                    previous.id, session.api_root, previous.mc_access_token_enc],
                account_from_row,
            ).optional()?.ok_or_else(|| AppError::Other("外置账号已被移除或更新，请重试".into()))
        })
    }

    pub fn get_active_account(&self) -> AppResult<Option<AccountRecord>> {
        if let Some(active_id) = self.get_active_account_id()? {
            if let Some(rec) = self.get_account_record(&active_id)? {
                return Ok(Some(rec));
            }
        }
        let all = self.list_account_records()?;
        if let Some(first) = all.into_iter().next() {
            let _ = self.set_setting("active_account_id", Some(&first.id));
            return Ok(Some(first));
        }
        Ok(None)
    }

    pub fn set_active_account(&self, account_id: &str) -> AppResult<AccountRecord> {
        let rec = self
            .get_account_record(account_id)?
            .ok_or_else(|| AppError::NotFound(format!("未找到账号: {account_id}")))?;
        self.set_setting("active_account_id", Some(&rec.id))?;
        if rec.account_type == "offline" {
            let _ = self.set_setting("launch_player_name", Some(&rec.username));
        }
        Ok(rec)
    }

    pub fn create_offline_account(&self, username: &str) -> AppResult<AccountRecord> {
        let clean = username.trim();
        if clean.is_empty() {
            return Err(AppError::InvalidInput("离线玩家名称不能为空".into()));
        }
        if clean.chars().count() > 32 {
            return Err(AppError::InvalidInput("玩家名称不能超过 32 个字符".into()));
        }
        let id = Uuid::new_v4().to_string();
        let uuid = crate::core::game_launcher::offline_player_uuid(clean);
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO accounts (
                    id, account_type, username, uuid, xuid,
                    ms_refresh_token_enc, mc_access_token_enc, mc_token_expires_at,
                    skin_url, has_avatar, created_at, updated_at, last_used_at
                ) VALUES (?1, 'offline', ?2, ?3, NULL, NULL, NULL, NULL, NULL, 0, ?4, ?4, NULL)",
                params![id, clean, uuid, now],
            )?;
            Ok(())
        })?;
        self.get_account_record(&id)?
            .ok_or_else(|| AppError::Other("创建离线账号后读取失败".into()))
    }

    pub fn update_offline_account(
        &self,
        account_id: &str,
        username: &str,
    ) -> AppResult<AccountRecord> {
        let clean = username.trim();
        if clean.is_empty() {
            return Err(AppError::InvalidInput("离线玩家名称不能为空".into()));
        }
        if clean.chars().count() > 32 {
            return Err(AppError::InvalidInput("玩家名称不能超过 32 个字符".into()));
        }
        let existing = self
            .get_account_record(account_id)?
            .ok_or_else(|| AppError::NotFound(format!("未找到账号: {account_id}")))?;
        if existing.account_type != "offline" {
            return Err(AppError::InvalidInput("仅离线账号支持本地修改名称".into()));
        }
        let uuid = crate::core::game_launcher::offline_player_uuid(clean);
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE accounts SET username = ?1, uuid = ?2, updated_at = ?3 WHERE id = ?4",
                params![clean, uuid, now, account_id],
            )?;
            Ok(())
        })?;
        if self.get_active_account_id()?.as_deref() == Some(account_id) {
            let _ = self.set_setting("launch_player_name", Some(clean));
        }
        self.get_account_record(account_id)?
            .ok_or_else(|| AppError::Other("更新离线账号后读取失败".into()))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_microsoft_account(
        &self,
        username: &str,
        uuid: &str,
        xuid: Option<&str>,
        ms_refresh_token_enc: &str,
        mc_access_token_enc: &str,
        mc_token_expires_at: &str,
        skin_url: Option<&str>,
        has_avatar: bool,
        set_active: bool,
    ) -> AppResult<AccountRecord> {
        let now = Utc::now().to_rfc3339();
        let new_id = Uuid::new_v4().to_string();
        let final_id = self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let existing_id: Option<String> = tx
                .query_row(
                    "SELECT id FROM accounts WHERE account_type = 'microsoft' AND LOWER(uuid) = LOWER(?1) LIMIT 1",
                    params![uuid],
                    |r| r.get(0),
                )
                .optional()?;

            let id = if let Some(eid) = existing_id {
                tx.execute(
                    "UPDATE accounts
                     SET username = ?1,
                         uuid = ?2,
                         xuid = ?3,
                         ms_refresh_token_enc = ?4,
                         mc_access_token_enc = ?5,
                         mc_token_expires_at = ?6,
                         skin_url = ?7,
                         has_avatar = CASE WHEN ?8 = 1 THEN 1 ELSE has_avatar END,
                         updated_at = ?9
                     WHERE id = ?10",
                    params![
                        username,
                        uuid,
                        xuid,
                        ms_refresh_token_enc,
                        mc_access_token_enc,
                        mc_token_expires_at,
                        skin_url,
                        if has_avatar { 1i64 } else { 0i64 },
                        now,
                        eid,
                    ],
                )?;
                eid
            } else {
                tx.execute(
                    "INSERT INTO accounts (
                        id, account_type, username, uuid, xuid,
                        ms_refresh_token_enc, mc_access_token_enc, mc_token_expires_at,
                        skin_url, has_avatar, created_at, updated_at, last_used_at
                    ) VALUES (?1, 'microsoft', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?10)",
                    params![
                        new_id,
                        username,
                        uuid,
                        xuid,
                        ms_refresh_token_enc,
                        mc_access_token_enc,
                        mc_token_expires_at,
                        skin_url,
                        if has_avatar { 1i64 } else { 0i64 },
                        now,
                    ],
                )?;
                new_id
            };
            tx.commit()?;
            Ok(id)
        })?;
        if set_active {
            self.set_setting("active_account_id", Some(&final_id))?;
        }
        self.get_account_record(&final_id)?
            .ok_or_else(|| AppError::Other("保存微软账号后读取失败".into()))
    }

    pub fn delete_account(&self, account_id: &str) -> AppResult<Option<AccountRecord>> {
        let deleted = self.get_account_record(account_id)?;
        let Some(rec) = deleted else {
            return Err(AppError::NotFound(format!("未找到账号: {account_id}")));
        };
        let was_active = self.get_active_account_id()?.as_deref() == Some(account_id);
        self.with_conn(|conn| {
            conn.execute("DELETE FROM accounts WHERE id = ?1", params![account_id])?;
            Ok(())
        })?;
        if was_active {
            let remaining = self.list_account_records()?;
            if let Some(next) = remaining.first() {
                self.set_setting("active_account_id", Some(&next.id))?;
                if next.account_type == "offline" {
                    let _ = self.set_setting("launch_player_name", Some(&next.username));
                }
            } else {
                self.set_setting("active_account_id", None)?;
            }
        }
        Ok(Some(rec))
    }

    pub fn touch_account_last_used(&self, account_id: &str) -> AppResult<()> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE accounts SET last_used_at = ?1 WHERE id = ?2",
                params![now, account_id],
            )?;
            Ok(())
        })
    }

    pub fn get_ms_auth_client_id(&self) -> AppResult<Option<String>> {
        Ok(self
            .get_setting("ms_auth_client_id")?
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()))
    }

    pub fn set_ms_auth_client_id(&self, client_id: Option<&str>) -> AppResult<()> {
        self.set_setting("ms_auth_client_id", client_id)
    }
}

#[cfg(test)]
#[test]
fn yggdrasil_upsert_scopes_uuid_to_server_and_rejects_stale_refresh() -> AppResult<()> {
    let db = Database::open(std::path::Path::new(":memory:"))?;
    let mut session = YggdrasilAuthResult {
        api_root: "https://one.example/".into(),
        access_token_enc: auth_crypto::encrypt_secret("first")?,
        client_token: "client".into(),
        selected_profile: Some(crate::core::yggdrasil_auth::YggdrasilProfile {
            id: "123456781234123412341234567890ab".into(),
            uuid_dashed: "12345678-1234-1234-1234-1234567890ab".into(),
            name: "Alex".into(),
        }),
        available_profiles: vec![],
        user_id: None,
    };
    let old = db.upsert_yggdrasil_account(&session, "One", None)?;
    session.access_token_enc = auth_crypto::encrypt_secret("second")?;
    let updated = db.upsert_yggdrasil_account(&session, "Renamed", Some("e30="))?;
    assert_eq!(old.id, updated.id);
    assert_eq!(updated.auth_server_name.as_deref(), Some("Renamed"));
    assert!(db.update_yggdrasil_tokens(&old, &session).is_err());
    session.api_root = "https://two.example/".into();
    let other = db.upsert_yggdrasil_account(&session, "Two", None)?;
    assert_ne!(other.id, updated.id);
    assert_eq!(db.list_account_records()?.len(), 2);
    db.delete_account(&other.id)?;
    assert_eq!(db.get_active_account_id()?, Some(updated.id));
    assert!(db.update_yggdrasil_tokens(&other, &session).is_err());
    Ok(())
}
