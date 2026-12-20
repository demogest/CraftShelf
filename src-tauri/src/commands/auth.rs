use crate::core::storage::CasStorage;
use crate::core::task_manager::{TaskHandle, TaskStatus};
use crate::core::version_installer::DownloadContext;
use crate::core::yggdrasil_auth::{self, YggdrasilProfile, YggdrasilServerMetadata};
use crate::core::{auth_crypto, authlib_injector, game_launcher, ms_auth};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    AccountRecord, AccountSummary, DeviceCodeStartInfo, MsAuthConfigStatus, StoredAccount,
};
use crate::AppState;
use std::future::{poll_fn, Future};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::Poll;
use tauri::{AppHandle, Listener, State};

const MS_LOGIN: &str = "ms-login";

struct LoginListener<'a>(&'a AppHandle, tauri::EventId);
impl Drop for LoginListener<'_> {
    fn drop(&mut self) {
        self.0.unlisten(self.1);
    }
}

// ms_auth emits "profile" immediately before the final profile request and
// persists the account within that same future. Gate its next poll before
// profile completion, and stop polling token exchanges while paused.
async fn drive_login<T>(
    task: &TaskHandle,
    profile: &AtomicBool,
    login: impl Future<Output = AppResult<T>>,
) -> AppResult<T> {
    let mut login = std::pin::pin!(login);
    let mut committing = false;
    loop {
        task.wait_if_paused().await?;
        if !committing && profile.load(Ordering::Acquire) {
            match task.try_set_status(TaskStatus::Committing, None) {
                Err(AppError::InvalidInput(_)) if task.is_paused() => continue,
                result => result?,
            }
            committing = true;
        }
        let result = poll_fn(|cx| {
            if task.is_cancelled()
                || task.is_paused()
                || (!committing && profile.load(Ordering::Acquire))
            {
                return Poll::Ready(None);
            }
            login.as_mut().poll(cx).map(Some)
        })
        .await;
        if let Some(result) = result {
            return result;
        }
    }
}

fn stored_account(rec: &AccountRecord, active_id: Option<&str>) -> StoredAccount {
    let mut summary = ms_auth::account_to_summary(rec, active_id);
    if rec.account_type == "yggdrasil" {
        summary.token_status = if rec
            .mc_access_token_enc
            .as_deref()
            .is_some_and(auth_crypto::can_decrypt)
            && rec
                .client_token_enc
                .as_deref()
                .is_some_and(auth_crypto::can_decrypt)
        {
            "needs_refresh"
        } else {
            "relogin_required"
        }
        .into();
    }
    StoredAccount {
        summary,
        auth_server_url: rec.auth_server_url.clone(),
        auth_server_name: rec.auth_server_name.clone(),
    }
}

fn build_summaries(state: &AppState) -> AppResult<Vec<StoredAccount>> {
    if state.storage.ensure_writable().is_ok() {
        state.db.ensure_default_offline_account()?;
    }
    let active_id = state.db.get_active_account_id()?;
    let records = state.db.list_account_records()?;
    Ok(records
        .iter()
        .map(|rec| stored_account(rec, active_id.as_deref()))
        .collect())
}

#[tauri::command]
pub fn list_accounts(state: State<'_, AppState>) -> AppResult<Vec<StoredAccount>> {
    build_summaries(&state)
}

#[tauri::command]
pub fn set_active_account(
    state: State<'_, AppState>,
    account_id: String,
) -> AppResult<Vec<StoredAccount>> {
    state.storage.ensure_writable()?;
    let id = account_id.trim();
    if let Some(rec) = state.db.get_account_record(id)? {
        if rec.account_type == "microsoft" {
            ms_auth::ensure_ms_auth_enabled()?;
        }
    }
    state.db.set_active_account(id)?;
    build_summaries(&state)
}

#[tauri::command]
pub fn create_offline_account(
    state: State<'_, AppState>,
    username: String,
) -> AppResult<AccountSummary> {
    let created = state.db.create_offline_account(&username)?;
    state.db.set_active_account(&created.id)?;
    let active_id = state.db.get_active_account_id()?;
    Ok(ms_auth::account_to_summary(&created, active_id.as_deref()))
}

#[tauri::command]
pub fn update_offline_account(
    state: State<'_, AppState>,
    account_id: String,
    username: String,
) -> AppResult<AccountSummary> {
    let updated = state
        .db
        .update_offline_account(account_id.trim(), &username)?;
    let active_id = state.db.get_active_account_id()?;
    Ok(ms_auth::account_to_summary(&updated, active_id.as_deref()))
}

#[tauri::command]
pub fn delete_account(
    state: State<'_, AppState>,
    account_id: String,
) -> AppResult<Vec<StoredAccount>> {
    state.storage.ensure_writable()?;
    if let Some(removed) = state.db.delete_account(account_id.trim())? {
        if removed.account_type == "microsoft" {
            state.storage.remove_avatar(&removed.uuid);
            if let Some(enc) = removed.ms_refresh_token_enc.as_deref() {
                let _ = crate::core::auth_crypto::delete_secret(enc);
            }
            if let Some(enc) = removed.mc_access_token_enc.as_deref() {
                let _ = crate::core::auth_crypto::delete_secret(enc);
            }
        }
    }
    build_summaries(&state)
}

#[tauri::command]
pub fn get_ms_auth_config(state: State<'_, AppState>) -> AppResult<MsAuthConfigStatus> {
    ms_auth::get_config_status(&state.db)
}

#[tauri::command]
pub fn set_ms_auth_client_id(
    state: State<'_, AppState>,
    client_id: Option<String>,
) -> AppResult<MsAuthConfigStatus> {
    match client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let normalized = ms_auth::validate_client_id_format(raw)?;
            state.db.set_ms_auth_client_id(Some(&normalized))?;
        }
        None => {
            state.db.set_ms_auth_client_id(None)?;
        }
    }
    ms_auth::get_config_status(&state.db)
}

#[tauri::command]
pub async fn start_microsoft_login(state: State<'_, AppState>) -> AppResult<DeviceCodeStartInfo> {
    ms_auth::start_device_code_login(&state.db).await
}

#[tauri::command]
pub async fn poll_microsoft_login(
    app: AppHandle,
    state: State<'_, AppState>,
    device_code: String,
    interval: u64,
    expires_in: u64,
) -> AppResult<AccountSummary> {
    let task = super::versions::start_task(
        &state.task_manager,
        Some(app.clone()),
        MS_LOGIN,
        "微软正版登录".into(),
        MS_LOGIN,
    )?;
    let profile = Arc::new(AtomicBool::new(false));
    let reached_profile = profile.clone();
    let progress = task.clone();
    let _listener = LoginListener(
        &app,
        app.listen("ms-auth-stage", move |event| {
            if let Ok(stage) =
                serde_json::from_str::<crate::models::MsAuthStageEvent>(event.payload())
            {
                let current = match stage.stage.as_str() {
                    "polling" => 5,
                    "xbl" => 25,
                    "xsts" => 45,
                    "minecraft" => 65,
                    "profile" => {
                        reached_profile.store(true, Ordering::Release);
                        85
                    }
                    "done" => 100,
                    _ => return,
                };
                progress.set_progress(current, 100, stage.label, Some(stage.stage), None, None);
            }
        }),
    );
    let login = ms_auth::poll_and_complete_login(
        &app,
        &state.db,
        &state.storage,
        task.cancel_flag(),
        device_code.trim(),
        interval,
        expires_in,
    );
    let result = drive_login(&task, &profile, login).await;
    super::versions::finish_task(&task, result, "微软正版账号登录成功")
}

#[tauri::command]
pub fn cancel_microsoft_login(state: State<'_, AppState>) -> AppResult<bool> {
    state.task_manager.cancel_by_exclusive_key(MS_LOGIN)
}

#[tauri::command]
pub async fn refresh_microsoft_account(
    state: State<'_, AppState>,
    account_id: String,
) -> AppResult<AccountSummary> {
    ms_auth::refresh_microsoft_account(&state.db, &state.storage, account_id.trim()).await
}

#[tauri::command]
pub async fn discover_yggdrasil_server(
    state: State<'_, AppState>,
    raw_url: String,
) -> AppResult<YggdrasilServerMetadata> {
    state.storage.ensure_writable()?;
    yggdrasil_auth::discover_and_fetch_metadata(&raw_url, true).await
}

#[derive(serde::Serialize)]
#[serde(untagged)]
pub enum ExternalLogin {
    Choose {
        #[serde(rename = "availableProfiles")]
        available_profiles: Vec<YggdrasilProfile>,
    },
    LoggedIn(Box<StoredAccount>),
}

#[tauri::command]
pub async fn login_yggdrasil_account(
    state: State<'_, AppState>,
    api_root: String,
    server_name: String,
    prefetched_meta_b64: Option<String>,
    email_or_username: String,
    password: String,
    selected_profile_id: Option<String>,
) -> AppResult<ExternalLogin> {
    state.storage.ensure_writable()?;
    // Never forward credentials to a different ALI destination after confirmation.
    let root = yggdrasil_auth::normalize_api_url(&api_root)?;
    let server = yggdrasil_auth::get_cached_metadata(&root)
        .filter(|s| {
            s.api_root == root
                && s.server_name == server_name
                && prefetched_meta_b64
                    .as_ref()
                    .is_none_or(|meta| meta == &s.prefetched_meta_b64)
        })
        .ok_or_else(|| AppError::InvalidInput("认证服务器信息已过期或变更，请重新探测".into()))?;
    login_external(
        &state.db,
        &state.storage,
        &server,
        &email_or_username,
        &password,
        selected_profile_id.as_deref(),
    )
    .await
}

async fn login_external(
    db: &Database,
    storage: &CasStorage,
    server: &YggdrasilServerMetadata,
    username: &str,
    password: &str,
    selected_id: Option<&str>,
) -> AppResult<ExternalLogin> {
    storage.ensure_writable()?;
    let mut session = yggdrasil_auth::authenticate(&server.api_root, username, password, None)
        .await
        .map_err(|_| AppError::Other("外置登录失败，请检查账号、密码和认证服务器连接".into()))?;
    let access = session
        .decrypt_access_token()
        .map_err(|_| AppError::Other("无法读取外置登录凭证".into()))?;
    if session
        .available_profiles
        .iter()
        .chain(&session.selected_profile)
        .any(|p| p.exposes_secret(password) || p.exposes_secret(&access))
    {
        return Err(AppError::Other("认证服务器返回了不安全的角色信息".into()));
    }
    let profiles = &session.available_profiles;
    let target = match selected_id {
        None if profiles.len() > 1 => {
            return Ok(ExternalLogin::Choose {
                available_profiles: session.available_profiles,
            })
        }
        Some(id) => {
            let id = ms_auth::strip_uuid_dashes(id)?;
            profiles
                .iter()
                .find(|p| p.id == id)
                .ok_or_else(|| AppError::InvalidInput("所选角色已不可用，请重新登录".into()))?
        }
        None => session
            .selected_profile
            .as_ref()
            .or_else(|| profiles.first())
            .ok_or_else(|| AppError::Other("此账号没有可用角色，请先在皮肤站创建角色".into()))?,
    };
    if session
        .selected_profile
        .as_ref()
        .is_none_or(|p| p.id != target.id)
    {
        storage.ensure_writable()?;
        let bound = yggdrasil_auth::refresh(
            &server.api_root,
            &access,
            &session.client_token,
            Some(target),
        )
        .await
        .map_err(|_| AppError::Other("绑定角色失败，请重新登录并选择角色".into()))?;
        let bound_access = bound
            .decrypt_access_token()
            .map_err(|_| AppError::Other("无法读取外置登录凭证".into()))?;
        if bound.selected_profile.as_ref() != Some(target) || target.exposes_secret(&bound_access) {
            return Err(AppError::Other(
                "认证服务器未确认所选角色，请重新登录".into(),
            ));
        }
        session = bound;
    }
    let _guard = storage.begin_write()?;
    let account = db.upsert_yggdrasil_account(
        &session,
        &server.server_name,
        Some(&server.prefetched_meta_b64),
    )?;
    Ok(ExternalLogin::LoggedIn(Box::new(stored_account(
        &account,
        Some(&account.id),
    ))))
}

#[tauri::command]
pub async fn refresh_yggdrasil_account(
    state: State<'_, AppState>,
    account_id: String,
) -> AppResult<StoredAccount> {
    state.storage.ensure_writable()?;
    let account =
        game_launcher::ensure_yggdrasil_session(&state.db, &state.storage, account_id.trim())
            .await?;
    let mut result = stored_account(&account, state.db.get_active_account_id()?.as_deref());
    result.summary.token_status = "valid".into();
    Ok(result)
}

#[tauri::command]
pub async fn ensure_authlib_injector_ready(
    state: State<'_, AppState>,
) -> AppResult<authlib_injector::InstalledAuthlibMeta> {
    state.storage.ensure_writable()?;
    let ctx = DownloadContext::standalone(state.download_scheduler.clone(), Arc::default());
    game_launcher::ensure_injector(&ctx, &state.db, &state.storage).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};

    #[test]
    fn login_honors_pause_cancel_and_protects_profile_commit() -> AppResult<()> {
        let manager = crate::core::task_manager::TaskManager::new();
        let start = || {
            crate::commands::versions::start_task(&manager, None, MS_LOGIN, "登录".into(), MS_LOGIN)
        };
        let task = start()?;
        let profile = AtomicBool::new(false);
        manager.pause_task(task.task_id())?;
        tauri::async_runtime::block_on(async {
            let mut login = std::pin::pin!(drive_login::<()>(&task, &profile, async {
                panic!("paused login was polled")
            }));
            assert!(futures_util::poll!(login.as_mut()).is_pending());
            assert!(manager.cancel_by_exclusive_key(MS_LOGIN)?);
            assert!(matches!(login.await, Err(AppError::Cancelled(_))));
            Ok::<(), AppError>(())
        })?;
        let task = start()?;
        let mut first = true;
        let result = tauri::async_runtime::block_on(drive_login(
            &task,
            &profile,
            poll_fn(|cx| {
                if first {
                    first = false;
                    profile.store(true, Ordering::Release);
                    cx.waker().wake_by_ref();
                    return Poll::Pending;
                }
                assert_eq!(
                    manager.get_task(task.task_id()).unwrap().status,
                    TaskStatus::Committing
                );
                assert!(manager.cancel_by_exclusive_key(MS_LOGIN).is_err());
                Poll::Ready(Ok(()))
            }),
        ));
        task.finish_result(&result, "登录完成");
        result
    }

    #[test]
    fn yggdrasil_selection_rotation_and_cleanup() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let storage = CasStorage::new(dir.path())?;
        let db = Database::open(&storage.db_path())?;
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/", listener.local_addr()?);
        let server = yggdrasil_auth::parse_server_metadata(
            &url,
            r#"{"meta":{"serverName":"Skin"}}"#,
            "now",
        )?;
        let profile_id = "123456781234123412341234567890ab";
        let worker = std::thread::spawn(move || {
            let profiles = r#"{"accessToken":"access-first","clientToken":"client-first","availableProfiles":[{"id":"123456781234123412341234567890ab","name":"Alex"},{"id":"123456781234123412341234567890ac","name":"Player123"}]}"#;
            let bound = r#"{"accessToken":"access-bound","clientToken":"client-bound","selectedProfile":{"id":"123456781234123412341234567890ab","name":"Alex"}}"#;
            let renewed = r#"{"accessToken":"access-new","clientToken":"client-new","selectedProfile":{"id":"123456781234123412341234567890ab","name":"Alex2"}}"#;
            for (endpoint, status, body) in [
                ("authenticate", "200 OK", profiles),
                ("authenticate", "200 OK", profiles),
                ("refresh", "200 OK", bound),
                ("validate", "403 Forbidden", ""),
                ("refresh", "200 OK", renewed),
                ("validate", "204 No Content", ""),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut headers = reader
                    .by_ref()
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|s| !s.is_empty());
                assert!(headers
                    .next()
                    .unwrap()
                    .starts_with(&format!("POST /authserver/{endpoint} ")));
                let mut len = 0;
                for header in headers {
                    if let Some(value) = header.to_lowercase().strip_prefix("content-length: ") {
                        len = value.parse().unwrap();
                    }
                }
                let mut bytes = vec![0; len];
                reader.read_exact(&mut bytes).unwrap();
                let request: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                if body == bound {
                    assert_eq!(request["selectedProfile"]["id"], profile_id);
                }
                if body == renewed {
                    assert_eq!(request["accessToken"], "access-bound");
                    assert_eq!(request["clientToken"], "client-bound");
                    assert!(request.get("selectedProfile").is_none());
                }
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        tauri::async_runtime::block_on(async {
            let login = |id| login_external(&db, &storage, &server, "email", "secret-password", id);
            let choices = serde_json::to_value(
                login_external(&db, &storage, &server, "email", "123", None).await?,
            )?;
            assert_eq!(choices["availableProfiles"].as_array().unwrap().len(), 2);
            assert!(db.list_account_records()?.is_empty());
            let summary = serde_json::to_value(login(Some(profile_id)).await?)?;
            assert_eq!(summary["authServerName"], "Skin");
            assert_eq!(summary["authServerUrl"], url);
            assert_eq!(summary["accountType"], "yggdrasil");
            assert_eq!(summary["isActive"], true);
            for response in [choices, summary] {
                let json = response.to_string();
                for secret in [
                    "secret-password",
                    "access-first",
                    "access-bound",
                    "client-first",
                    "client-bound",
                ] {
                    assert!(!json.contains(secret));
                }
            }
            let account = db.get_active_account()?.unwrap();
            let p = dir.path();
            let jar = p.join("authlib-injector.jar");
            std::fs::write(&jar, b"PK\x03\x04")?;
            let auth = game_launcher::LaunchAuthContext::yggdrasil(&account, &jar)?;
            let doc = serde_json::json!({"mainClass":"Main", "minecraftArguments":
                "--username ${auth_player_name} --session ${auth_session} --accessToken ${auth_access_token}"});
            let (_, args) = game_launcher::build_jvm_and_game_args_with_auth(
                &doc, p, p, "test", p, p, "cp", &auth, 2048, 512, 0, 0, "",
            )?;
            assert!(!args.join(" ").contains("secret-password"));
            assert!(args.ends_with(&["--accessToken".into(), "access-bound".into()]));
            let updated =
                game_launcher::ensure_yggdrasil_session(&db, &storage, &account.id).await?;
            let validated =
                game_launcher::ensure_yggdrasil_session(&db, &storage, &account.id).await?;
            assert_eq!(validated.mc_access_token_enc, updated.mc_access_token_enc);
            assert_eq!(updated.username, "Alex2");
            assert_eq!(
                updated.prefetched_meta_b64.as_ref(),
                Some(&server.prefetched_meta_b64)
            );
            for (value, expected) in [
                (updated.mc_access_token_enc, "access-new"),
                (updated.client_token_enc, "client-new"),
            ] {
                let enc = value.unwrap();
                assert_ne!(enc, expected);
                assert_eq!(auth_crypto::decrypt_secret(&enc).unwrap(), expected);
            }
            db.delete_account(&account.id)?;
            assert!(db.list_account_records()?.is_empty());
            assert!(db.get_active_account_id()?.is_none());
            storage.mark_migrated();
            assert!(login(None).await.is_err());
            Ok::<_, AppError>(())
        })?;
        worker.join().unwrap();
        Ok(())
    }
}
