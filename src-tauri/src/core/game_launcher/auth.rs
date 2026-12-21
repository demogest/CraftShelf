use crate::core::version_installer::DownloadContext;
use crate::core::{auth_crypto, authlib_injector, ms_auth, storage::CasStorage, yggdrasil_auth};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::AccountRecord;
use std::path::Path;

/// Pure-Rust RFC 1321 MD5 implementation for standard Minecraft OfflinePlayer v3 UUIDs.
fn md5_digest(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];

    let mut msg = input.to_vec();
    let bit_len = (msg.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    for chunk in msg.chunks_exact(64) {
        let mut m = [0u32; 16];
        for (i, word) in m.iter_mut().enumerate() {
            let off = i * 4;
            *word =
                u32::from_le_bytes([chunk[off], chunk[off + 1], chunk[off + 2], chunk[off + 3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = if i < 16 {
                ((b & c) | ((!b) & d), i)
            } else if i < 32 {
                ((d & b) | ((!d) & c), (5 * i + 1) % 16)
            } else if i < 48 {
                (b ^ c ^ d, (3 * i + 5) % 16)
            } else {
                (c ^ (b | (!d)), (7 * i) % 16)
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

/// Deterministic Minecraft OfflinePlayer v3 UUID (matches Java `UUID.nameUUIDFromBytes("OfflinePlayer:" + name)`).
pub fn offline_player_uuid(player_name: &str) -> String {
    let mut hash = md5_digest(format!("OfflinePlayer:{player_name}").as_bytes());
    hash[6] = (hash[6] & 0x0f) | 0x30; // version 3
    hash[8] = (hash[8] & 0x3f) | 0x80; // RFC 4122 variant
    let h = hex::encode(hash);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

pub(crate) async fn ensure_injector(
    ctx: &DownloadContext,
    db: &Database,
    storage: &CasStorage,
) -> AppResult<authlib_injector::InstalledAuthlibMeta> {
    storage.ensure_writable()?;
    let _reservation = storage.reserve_install()?;
    let mirror = db.get_setting("download_mirror")?;
    let prefer_mirror = mirror.as_deref().unwrap_or("bmclapi") == "bmclapi";
    authlib_injector::ensure_authlib_injector(ctx, storage.data_dir(), prefer_mirror, false).await
}

fn external_secret(value: Option<&str>) -> AppResult<String> {
    value
        .and_then(|enc| auth_crypto::decrypt_secret(enc).ok())
        .filter(|value| !value.is_empty() && !value.chars().any(char::is_control))
        .ok_or_else(|| AppError::Other("无法读取外置登录凭证，请重新登录".into()))
}

fn external_root(account: &AccountRecord) -> AppResult<&str> {
    account
        .auth_server_url
        .as_deref()
        .filter(|_| account.account_type == "yggdrasil")
        .ok_or_else(|| AppError::InvalidInput("外置账号或认证服务器地址无效，请重新登录".into()))
}

pub(crate) async fn ensure_yggdrasil_session(
    db: &Database,
    storage: &CasStorage,
    id: &str,
) -> AppResult<AccountRecord> {
    storage.ensure_writable()?;
    let account = db
        .get_account_record(id)?
        .ok_or_else(|| AppError::NotFound("未找到外置账号".into()))?;
    let root = external_root(&account)?;
    let access = external_secret(account.mc_access_token_enc.as_deref())?;
    let client = external_secret(account.client_token_enc.as_deref())?;
    if yggdrasil_auth::validate(root, &access, &client)
        .await
        .map_err(|_| AppError::Other("无法校验外置登录凭证，请检查网络和认证服务器".into()))?
    {
        storage.ensure_writable()?;
        return Ok(account);
    }
    storage.ensure_writable()?;
    let renewed = yggdrasil_auth::refresh(root, &access, &client, None)
        .await
        .map_err(|_| AppError::Other("外置登录续期失败，请检查网络或重新登录".into()))?;
    let new_access = external_secret(Some(&renewed.access_token_enc))?;
    if renewed
        .selected_profile
        .as_ref()
        .is_some_and(|p| p.exposes_secret(&access) || p.exposes_secret(&new_access))
    {
        return Err(AppError::Other("认证服务器返回了不安全的角色信息".into()));
    }
    let _guard = storage.begin_write()?;
    db.update_yggdrasil_tokens(&account, &renewed)
}

pub(super) fn redact_game_line(line: &str, token: &str) -> String {
    if token.is_empty() {
        line.to_owned()
    } else {
        line.replace(token, "<redacted>")
    }
}

/// Resolved authentication payload passed into Minecraft JVM/game argument expansion.
#[derive(Clone)]
pub struct LaunchAuthContext {
    pub player_name: String,
    pub uuid_arg: String,
    pub access_token: String,
    pub auth_session: String,
    pub user_type: String,
    pub xuid: String,
    pub client_id: String,
    pub account_type: String,
    pub(super) agent_args: Vec<String>,
}

impl LaunchAuthContext {
    pub fn offline(player_name: impl Into<String>, player_uuid: impl Into<String>) -> Self {
        Self {
            player_name: player_name.into(),
            uuid_arg: player_uuid.into(),
            access_token: "0".to_string(),
            auth_session: "0".to_string(),
            user_type: "legacy".to_string(),
            xuid: "0".to_string(),
            client_id: "0".to_string(),
            account_type: "offline".to_string(),
            agent_args: Vec::new(),
        }
    }

    pub fn microsoft(
        player_name: impl Into<String>,
        uuid_hex: impl Into<String>,
        access_token: impl Into<String>,
        xuid: impl Into<String>,
        client_id: impl Into<String>,
    ) -> Self {
        let uuid_str = uuid_hex.into();
        let token_str = access_token.into();
        let auth_session = format!("token:{token_str}:{uuid_str}");
        Self {
            player_name: player_name.into(),
            uuid_arg: uuid_str,
            access_token: token_str,
            auth_session,
            user_type: "msa".to_string(),
            xuid: xuid.into(),
            client_id: client_id.into(),
            account_type: "microsoft".to_string(),
            agent_args: Vec::new(),
        }
    }

    pub(crate) fn yggdrasil(account: &AccountRecord, jar_path: &Path) -> AppResult<Self> {
        let api_root = external_root(account)?;
        let agent_args = authlib_injector::build_authlib_jvm_args(
            jar_path,
            api_root,
            account.prefetched_meta_b64.as_deref(),
        )?;
        let uuid_arg = ms_auth::strip_uuid_dashes(&account.uuid)?;
        let access_token = external_secret(account.mc_access_token_enc.as_deref())?;
        Ok(Self {
            player_name: account.username.clone(),
            auth_session: format!("token:{access_token}:{uuid_arg}"),
            uuid_arg,
            access_token,
            user_type: "mojang".into(),
            xuid: "0".into(),
            client_id: "0".into(),
            account_type: "yggdrasil".into(),
            agent_args,
        })
    }
}
