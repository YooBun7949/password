//! Tauri 命令：建库、解锁、锁定、状态、活动上报、条目 CRUD、剪贴板。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;

use tauri::{AppHandle, Manager, State};
use zeroize::Zeroizing;

use crate::vault::format::{self, Header};
use crate::vault::kdf::KdfParams;
use crate::vault::model::{
    Attachment, AttachmentKind, Category, CustomField, Entry, PasswordHistory, VaultDoc,
    ATTACHMENTS_TOTAL_MAX_BYTES, ATTACHMENT_MAX_BYTES, DEFAULT_AUTO_LOCK_SECS,
    DEFAULT_CLIPBOARD_CLEAR_SECS, PASSWORD_HISTORY_LIMIT,
};
use crate::vault::session::{
    self, PendingUpgrade, StatusPayload, VaultSession, VaultState,
};
use crate::vault::{
    clipboard, crypto, kdf, store, totp as totp_util, Result as VaultResult, VaultError,
};

// ---------------------------------------------------------------- 建库/解锁

fn seal(
    doc: &VaultDoc,
    key: &[u8; 32],
    header: &mut Header,
) -> VaultResult<([u8; format::HEADER_LEN], Vec<u8>)> {
    let mut payload = Vec::new();
    ciborium::into_writer(doc, &mut payload).map_err(|_| VaultError::Codec)?;
    let payload = Zeroizing::new(payload);

    header.nonce = crypto::random_array::<24>()?;
    header.payload_len = payload.len() as u64;
    let header_bytes = header.to_bytes();
    let ciphertext = crypto::encrypt(key, &header.nonce, &header_bytes, payload.as_slice())?;
    Ok((header_bytes, ciphertext))
}

fn open(file: &store::VaultFile, key: &[u8; 32]) -> VaultResult<VaultDoc> {
    let plain = Zeroizing::new(crypto::decrypt(
        key,
        &file.header.nonce,
        &file.header_bytes,
        &file.ciphertext,
    )?);
    // v1 载荷没有 v2 的附件/TOTP/历史字段，serde default 会补空；这里再统一标记版本
    let mut doc: VaultDoc =
        ciborium::from_reader(plain.as_slice()).map_err(|_| VaultError::DecryptFailed)?;
    doc.migrate_in_place();
    Ok(doc)
}

#[allow(clippy::too_many_arguments)]
fn install_session(
    app: &AppHandle,
    path: &Path,
    header: &Header,
    key: Zeroizing<[u8; 32]>,
    doc: VaultDoc,
    pending: Option<PendingUpgrade>,
) -> VaultResult<StatusPayload> {
    let state = app.state::<VaultState>();
    state.epoch.fetch_add(1, Ordering::SeqCst);

    let name = doc.name.clone();
    let auto_lock_secs = if doc.settings.auto_lock_secs == 0 {
        0
    } else {
        doc.settings.auto_lock_secs
    };
    let serial = header.serial;

    {
        let mut guard = state.session.lock().expect("session mutex poisoned");
        *guard = Some(VaultSession {
            path: path.to_path_buf(),
            name: name.clone(),
            header: header.clone(),
            key,
            doc,
            serial,
            auto_lock_secs,
            last_activity: Instant::now(),
            pending,
        });
    }
    session::remember_last(app, &path.to_string_lossy(), &name);
    Ok(session::status(&state))
}

fn default_name(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "我的密码库".to_string())
}

#[tauri::command]
pub async fn create_vault(
    app: AppHandle,
    path: String,
    password: String,
    name: Option<String>,
    auto_lock_secs: Option<u64>,
) -> Result<StatusPayload, String> {
    let result = tauri::async_runtime::spawn_blocking(move || -> VaultResult<StatusPayload> {
        let password = Zeroizing::new(password);
        if password.is_empty() {
            return Err(VaultError::EmptyPassword);
        }

        let target = PathBuf::from(&path);
        if target.exists() {
            return Err(VaultError::Corrupt("目标文件已存在，请换一个位置"));
        }

        let salt = crypto::random_array::<32>()?;
        let vault_id = crypto::random_array::<16>()?;
        let params = KdfParams::POLICY;
        let measured = kdf::measure_policy_ms(password.as_bytes(), &salt, &vault_id)?;
        eprintln!(
            "[vault] KDF 固定参数 m_cost={} KiB, t_cost={}, p_cost={}, 本机实测单次派生={} ms",
            params.m_cost_kib, params.t_cost, params.p_cost, measured
        );
        let key = kdf::derive_enc_key(password.as_bytes(), &salt, &vault_id, &params)?;

        let vault_name = name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| default_name(&target));
        let doc = VaultDoc::new(
            vault_name,
            &vault_id,
            auto_lock_secs.unwrap_or(DEFAULT_AUTO_LOCK_SECS),
        );

        let mut header = Header::new(
            salt,
            vault_id,
            params.m_cost_kib,
            params.t_cost,
            params.p_cost,
        );
        let (header_bytes, ciphertext) = seal(&doc, &key, &mut header)?;
        store::write_atomic(&target, &header_bytes, &ciphertext)?;

        install_session(&app, &target, &header, key, doc, None)
    })
    .await;

    match result {
        Ok(Ok(status)) => Ok(status),
        Ok(Err(err)) => Err(err.to_string()),
        Err(err) => Err(format!("内部错误：{err}")),
    }
}

#[tauri::command]
pub async fn unlock_vault(
    app: AppHandle,
    path: String,
    password: String,
) -> Result<StatusPayload, String> {
    let result = tauri::async_runtime::spawn_blocking(move || -> VaultResult<StatusPayload> {
        let password = Zeroizing::new(password);
        if password.is_empty() {
            return Err(VaultError::EmptyPassword);
        }

        let target = PathBuf::from(&path);
        let file = store::read(&target)?;

        let params = KdfParams {
            m_cost_kib: file.header.m_cost_kib,
            t_cost: file.header.t_cost,
            p_cost: file.header.p_cost,
        };
        let key = kdf::derive_enc_key(
            password.as_bytes(),
            &file.header.salt,
            &file.header.vault_id,
            &params,
        )?;

        // 解密失败与载荷解析失败统一为「主密码错误或文件已损坏」，绝不改写原文件
        let doc = open(&file, &key)?;

        // 旧参数 → 解锁时就按当前策略预派生好新密钥，保存时切换（升级写回）
        let mut pending = None;
        if params.needs_upgrade() {
            let new_salt = crypto::random_array::<32>()?;
            let new_key = kdf::derive_enc_key(
                password.as_bytes(),
                &new_salt,
                &file.header.vault_id,
                &KdfParams::POLICY,
            )?;
            eprintln!(
                "[vault] 检测到旧 KDF 参数 m={} t={} p={}，下次保存将升级为 m={} t={} p={}",
                params.m_cost_kib,
                params.t_cost,
                params.p_cost,
                KdfParams::POLICY.m_cost_kib,
                KdfParams::POLICY.t_cost,
                KdfParams::POLICY.p_cost
            );
            pending = Some(PendingUpgrade {
                key: new_key,
                salt: new_salt,
                params: KdfParams::POLICY,
            });
        }

        install_session(&app, &target, &file.header, key, doc, pending)
    })
    .await;

    match result {
        Ok(Ok(status)) => Ok(status),
        Ok(Err(err)) => Err(err.to_string()),
        Err(err) => Err(format!("内部错误：{err}")),
    }
}

// ---------------------------------------------------------------- 保存链路

/// 读取已有库（内存中）→ 重新加密 → tmp+fsync+.bak+原子 rename → serial 递增
fn persist(session: &mut VaultSession) -> VaultResult<()> {
    // 若有待升级的 KDF 参数，本次保存切换到新盐/新密钥
    if let Some(pending) = session.pending.take() {
        session.key = pending.key;
        session.header.salt = pending.salt;
        session.header.m_cost_kib = pending.params.m_cost_kib;
        session.header.t_cost = pending.params.t_cost;
        session.header.p_cost = pending.params.p_cost;
    }

    session.serial = session.serial.saturating_add(1);
    session.header.serial = session.serial;
    // v1 读入的库在下一次保存时平移升级到 v2（写入更高版本号 + 新分区）
    if session.header.needs_format_upgrade() {
        eprintln!(
            "[vault] 旧格式 v{} 已升级为 v{}（附件/TOTP/密码历史分区就绪）",
            session.header.format_version,
            format::FORMAT_VERSION
        );
        session.header.format_version = format::FORMAT_VERSION;
    }
    session.doc.migrate_in_place();
    let now = format::now_ms();
    session.header.updated_at_ms = now;
    session.doc.updated_at = now;

    let mut buf = Vec::new();
    ciborium::into_writer(&session.doc, &mut buf).map_err(|_| VaultError::Codec)?;
    let payload = Zeroizing::new(buf);

    session.header.nonce = crypto::random_array::<24>()?;
    session.header.payload_len = payload.len() as u64;
    let header_bytes = session.header.to_bytes();
    let ciphertext = crypto::encrypt(
        &session.key,
        &session.header.nonce,
        &header_bytes,
        payload.as_slice(),
    )?;

    store::write_atomic(&session.path, &header_bytes, &ciphertext)?;
    eprintln!("[vault] 已保存 serial={} bytes={}", session.serial, payload.len());
    Ok(())
}

fn with_session<T>(
    state: &VaultState,
    f: impl FnOnce(&mut VaultSession) -> VaultResult<T>,
) -> Result<T, String> {
    let mut guard = state
        .session
        .lock()
        .map_err(|_| "会话状态异常".to_string())?;
    let session = guard
        .as_mut()
        .ok_or_else(|| VaultError::Locked.to_string())?;
    // 在途请求作废：锁定后 epoch 会变化，这里读取一次用于返回给前端
    f(session).map_err(|err| err.to_string())
}

// ---------------------------------------------------------------- 条目视图

#[derive(serde::Serialize)]
pub struct EntryView {
    pub id: String,
    pub category: Category,
    pub title: String,
    pub username: Option<String>,
    pub url: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub notes_preview: String,
    pub updated_at: i64,
    pub has_totp: bool,
    pub attachment_count: usize,
}

#[derive(serde::Serialize)]
pub struct TotpView {
    pub secret: String,
    pub digits: u8,
    pub period: u32,
    pub algorithm: String,
    pub issuer: Option<String>,
    pub account: Option<String>,
}

#[derive(serde::Serialize)]
pub struct EntryDetail {
    pub id: String,
    pub category: Category,
    pub title: String,
    pub username: Option<String>,
    pub password: String,
    pub notes: String,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub url: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub protocol: Option<String>,
    pub auth_type: Option<String>,
    pub engine: Option<String>,
    pub database: Option<String>,
    pub custom_fields: Vec<CustomField>,
    pub totp: Option<TotpView>,
    pub attachment_count: usize,
    pub password_history_len: usize,
}

#[derive(serde::Deserialize)]
pub struct EntryInput {
    pub id: Option<String>,
    pub category: Category,
    pub title: String,
    pub username: Option<String>,
    pub password: String,
    pub notes: String,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub url: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub protocol: Option<String>,
    pub auth_type: Option<String>,
    pub engine: Option<String>,
    pub database: Option<String>,
    pub custom_fields: Vec<CustomField>,
    /// 原始输入：otpauth URI 或纯 Base32；空字符串表示移除
    #[serde(default)]
    pub totp: Option<String>,
}

fn preview(notes: &str) -> String {
    let trimmed = notes.trim();
    let mut out: String = trimmed.chars().take(60).collect();
    if trimmed.chars().count() > 60 {
        out.push('…');
    }
    out
}

fn to_view(entry: &Entry, attachment_count: usize) -> EntryView {
    EntryView {
        id: entry.id.clone(),
        category: entry.category,
        title: entry.title.clone(),
        username: entry.username.clone(),
        url: entry.url.clone(),
        host: entry.host.clone(),
        port: entry.port,
        tags: entry.tags.clone(),
        favorite: entry.favorite,
        notes_preview: preview(&entry.notes),
        updated_at: entry.updated_at,
        has_totp: entry.totp.is_some(),
        attachment_count,
    }
}

fn totp_view(totp: &crate::vault::model::Totp) -> TotpView {
    TotpView {
        secret: totp.secret.clone(),
        digits: totp.digits,
        period: totp.period,
        algorithm: match totp.algorithm {
            crate::vault::model::TotpAlgorithm::Sha1 => "sha1".to_string(),
            crate::vault::model::TotpAlgorithm::Sha256 => "sha256".to_string(),
            crate::vault::model::TotpAlgorithm::Sha512 => "sha512".to_string(),
        },
        issuer: totp.issuer.clone(),
        account: totp.account.clone(),
    }
}

fn to_detail(entry: &Entry, attachment_count: usize) -> EntryDetail {
    EntryDetail {
        id: entry.id.clone(),
        category: entry.category,
        title: entry.title.clone(),
        username: entry.username.clone(),
        password: entry.password.clone(),
        notes: entry.notes.clone(),
        tags: entry.tags.clone(),
        favorite: entry.favorite,
        url: entry.url.clone(),
        host: entry.host.clone(),
        port: entry.port,
        protocol: entry.protocol.clone(),
        auth_type: entry.auth_type.clone(),
        engine: entry.engine.clone(),
        database: entry.database.clone(),
        custom_fields: entry.custom_fields.clone(),
        totp: entry.totp.as_ref().map(totp_view),
        attachment_count,
        password_history_len: entry.password_history.len(),
    }
}

fn category_key(category: Category) -> &'static str {
    match category {
        Category::Website => "website",
        Category::Server => "server",
        Category::Database => "database",
        Category::Other => "other",
    }
}

#[tauri::command]
pub fn search_entries(
    state: State<'_, VaultState>,
    query: Option<String>,
    category: Option<String>,
    tag: Option<String>,
    favorite_only: Option<bool>,
) -> Result<Vec<EntryView>, String> {
    with_session(&state, |session| {
        let needle = query.unwrap_or_default().trim().to_lowercase();
        let category_filter = category.filter(|c| !c.is_empty() && c != "all");
        let tag_filter = tag.filter(|t| !t.is_empty() && t != "all");
        let favorite_only = favorite_only.unwrap_or(false);

        let mut views: Vec<EntryView> = session
            .doc
            .entries
            .iter()
            .filter(|entry| {
                if favorite_only && !entry.favorite {
                    return false;
                }
                if let Some(want) = &category_filter {
                    if category_key(entry.category) != want.as_str() {
                        return false;
                    }
                }
                if let Some(want) = &tag_filter {
                    if !entry.tags.iter().any(|t| t == want) {
                        return false;
                    }
                }
                if needle.is_empty() {
                    return true;
                }
                let mut haystack = String::new();
                haystack.push_str(&entry.title);
                haystack.push('\u{1}');
                if let Some(username) = &entry.username {
                    haystack.push_str(username);
                }
                haystack.push('\u{1}');
                if let Some(url) = &entry.url {
                    haystack.push_str(url);
                }
                if let Some(host) = &entry.host {
                    haystack.push('\u{1}');
                    haystack.push_str(host);
                }
                for tag in &entry.tags {
                    haystack.push('\u{1}');
                    haystack.push_str(tag);
                }
                haystack.push('\u{1}');
                haystack.push_str(&entry.notes);
                haystack.to_lowercase().contains(&needle)
            })
            .map(|entry| {
                let count = session
                    .doc
                    .attachments
                    .iter()
                    .filter(|a| a.entry_id == entry.id)
                    .count();
                to_view(entry, count)
            })
            .collect();

        views.sort_by(|a, b| {
            b.favorite
                .cmp(&a.favorite)
                .then(b.updated_at.cmp(&a.updated_at))
                .then(a.title.cmp(&b.title))
        });
        Ok(views)
    })
}

#[tauri::command]
pub fn all_tags(state: State<'_, VaultState>) -> Result<Vec<String>, String> {
    with_session(&state, |session| {
        let mut tags: Vec<String> = session
            .doc
            .entries
            .iter()
            .flat_map(|e| e.tags.iter().cloned())
            .collect();
        tags.sort();
        tags.dedup();
        Ok(tags)
    })
}

#[tauri::command]
pub fn get_entry(state: State<'_, VaultState>, id: String) -> Result<EntryDetail, String> {
    with_session(&state, |session| {
        let count = session
            .doc
            .attachments
            .iter()
            .filter(|a| a.entry_id == id)
            .count();
        session
            .doc
            .entries
            .iter()
            .find(|e| e.id == id)
            .map(|entry| to_detail(entry, count))
            .ok_or(VaultError::Corrupt("条目不存在"))
    })
}

#[tauri::command]
pub fn reveal_entry_password(state: State<'_, VaultState>, id: String) -> Result<String, String> {
    with_session(&state, |session| {
        session
            .doc
            .entries
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.password.clone())
            .ok_or(VaultError::Corrupt("条目不存在"))
    })
}

#[tauri::command]
pub fn save_entry(
    state: State<'_, VaultState>,
    input: EntryInput,
) -> Result<StatusPayload, String> {
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err("标题不能为空".to_string());
    }

    // 先解析 TOTP，保证格式错误时不会写入半截数据
    let totp_input = input.totp.clone().unwrap_or_default();
    let totp_value = if totp_input.trim().is_empty() {
        None
    } else {
        Some(totp_util::parse_input(&totp_input).map_err(|e| format!("TOTP：{e}"))?)
    };

    {
        let mut guard = state.session.lock().map_err(|_| "会话状态异常".to_string())?;
        let session = guard.as_mut().ok_or(VaultError::Locked).map_err(|e| e.to_string())?;
        let now = format::now_ms();
        let mut tags: Vec<String> = input
            .tags
            .iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        tags.sort();
        tags.dedup();

        let existing = input
            .id
            .as_ref()
            .and_then(|id| session.doc.entries.iter_mut().find(|entry| &entry.id == id));

        match existing {
            Some(entry) => {
                if entry.password != input.password {
                    // 旧密码进历史（默认保留最近 5 条），空密码不记录
                    if !entry.password.is_empty() {
                        let changed_at = if entry.password_updated_at > 0 {
                            entry.password_updated_at
                        } else {
                            entry.updated_at
                        };
                        entry.password_history.insert(
                            0,
                            PasswordHistory {
                                password: std::mem::take(&mut entry.password),
                                changed_at,
                            },
                        );
                        entry
                            .password_history
                            .truncate(PASSWORD_HISTORY_LIMIT);
                    }
                    entry.password_updated_at = now;
                }
                entry.category = input.category;
                entry.title = title;
                entry.username = input.username.filter(|s| !s.trim().is_empty());
                entry.password = input.password;
                entry.notes = input.notes;
                entry.tags = tags;
                entry.favorite = input.favorite;
                entry.url = input.url.filter(|s| !s.trim().is_empty());
                entry.host = input.host.filter(|s| !s.trim().is_empty());
                entry.port = input.port;
                entry.protocol = input.protocol.filter(|s| !s.trim().is_empty());
                entry.auth_type = input.auth_type.filter(|s| !s.trim().is_empty());
                entry.engine = input.engine.filter(|s| !s.trim().is_empty());
                entry.database = input.database.filter(|s| !s.trim().is_empty());
                entry.custom_fields = input.custom_fields;
                entry.totp = totp_value;
                entry.updated_at = now;
            }
            None => {
                session.doc.entries.push(Entry {
                    // 保留调用方给出的 id：撤销删除时用它把条目按原 id 放回
                    id: input
                        .id
                        .clone()
                        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                    category: input.category,
                    title,
                    favorite: input.favorite,
                    tags,
                    notes: input.notes,
                    password: input.password,
                    custom_fields: input.custom_fields,
                    url: input.url.filter(|s| !s.trim().is_empty()),
                    username: input.username.filter(|s| !s.trim().is_empty()),
                    host: input.host.filter(|s| !s.trim().is_empty()),
                    port: input.port,
                    protocol: input.protocol.filter(|s| !s.trim().is_empty()),
                    auth_type: input.auth_type.filter(|s| !s.trim().is_empty()),
                    private_key_ref: None,
                    engine: input.engine.filter(|s| !s.trim().is_empty()),
                    database: input.database.filter(|s| !s.trim().is_empty()),
                    totp: totp_value,
                    password_history: Vec::new(),
                    created_at: now,
                    updated_at: now,
                    password_updated_at: now,
                    last_used_at: 0,
                });
            }
        }

        persist(session).map_err(|e| e.to_string())?;
    }

    Ok(session::status(&state))
}

#[tauri::command]
pub fn delete_entry(state: State<'_, VaultState>, id: String) -> Result<StatusPayload, String> {
    {
        let mut guard = state.session.lock().map_err(|_| "会话状态异常".to_string())?;
        let session = guard.as_mut().ok_or(VaultError::Locked).map_err(|e| e.to_string())?;
        let before = session.doc.entries.len();
        session.doc.entries.retain(|entry| entry.id != id);
        if session.doc.entries.len() == before {
            return Err("条目不存在".to_string());
        }
        persist(session).map_err(|e| e.to_string())?;
    }
    Ok(session::status(&state))
}

#[tauri::command]
pub fn set_favorite(
    state: State<'_, VaultState>,
    id: String,
    favorite: bool,
) -> Result<StatusPayload, String> {
    {
        let mut guard = state.session.lock().map_err(|_| "会话状态异常".to_string())?;
        let session = guard.as_mut().ok_or(VaultError::Locked).map_err(|e| e.to_string())?;
        let entry = session
            .doc
            .entries
            .iter_mut()
            .find(|entry| entry.id == id)
            .ok_or_else(|| "条目不存在".to_string())?;
        entry.favorite = favorite;
        entry.updated_at = format::now_ms();
        persist(session).map_err(|e| e.to_string())?;
    }
    Ok(session::status(&state))
}

// ---------------------------------------------------------------- TOTP

#[derive(serde::Serialize)]
pub struct TotpCode {
    pub code: String,
    pub period: u32,
    pub remaining: u32,
    pub issuer: Option<String>,
    pub account: Option<String>,
}

#[tauri::command]
pub fn totp_code(state: State<'_, VaultState>, id: String) -> Result<TotpCode, String> {
    with_session(&state, |session| {
        let entry = session
            .doc
            .entries
            .iter()
            .find(|e| e.id == id)
            .ok_or(VaultError::Corrupt("条目不存在"))?;
        let totp = entry
            .totp
            .as_ref()
            .ok_or(VaultError::Corrupt("该条目未配置 TOTP"))?;
        let (code, remaining) =
            totp_util::now_code(totp).map_err(|_| VaultError::Corrupt("TOTP 密钥无效"))?;
        Ok(TotpCode {
            code,
            period: if totp.period == 0 { 30 } else { totp.period },
            remaining,
            issuer: totp.issuer.clone(),
            account: totp.account.clone(),
        })
    })
}

// ---------------------------------------------------------------- 密码历史/重复检测

#[derive(serde::Serialize)]
pub struct HistoryView {
    pub password: String,
    pub changed_at: i64,
}

#[tauri::command]
pub fn entry_password_history(
    state: State<'_, VaultState>,
    id: String,
) -> Result<Vec<HistoryView>, String> {
    with_session(&state, |session| {
        let entry = session
            .doc
            .entries
            .iter()
            .find(|e| e.id == id)
            .ok_or(VaultError::Corrupt("条目不存在"))?;
        Ok(entry
            .password_history
            .iter()
            .map(|item| HistoryView {
                password: item.password.clone(),
                changed_at: item.changed_at,
            })
            .collect())
    })
}

#[derive(serde::Serialize)]
pub struct DuplicateGroup {
    pub label: String,
    pub entries: Vec<DuplicateEntry>,
}

#[derive(serde::Serialize)]
pub struct DuplicateEntry {
    pub id: String,
    pub title: String,
    pub category: Category,
    pub username: Option<String>,
}

/// 重复密码检测：按密码摘要分组，只返回条目名与分类，不返回明文也不返回摘要
#[tauri::command]
pub fn duplicate_passwords(state: State<'_, VaultState>) -> Result<Vec<DuplicateGroup>, String> {
    with_session(&state, |session| {
        use std::collections::HashMap;
        let mut buckets: HashMap<[u8; 32], Vec<&Entry>> = HashMap::new();
        for entry in &session.doc.entries {
            if entry.password.is_empty() {
                continue;
            }
            let mut hasher = sha2::Sha256::new();
            use sha2::Digest;
            hasher.update(entry.password.as_bytes());
            let digest: [u8; 32] = hasher.finalize().into();
            buckets.entry(digest).or_default().push(entry);
        }

        let mut groups: Vec<DuplicateGroup> = buckets
            .into_values()
            .filter(|list| list.len() > 1)
            .map(|list| {
                let title = list[0].title.clone();
                let mut entries: Vec<DuplicateEntry> = list
                    .iter()
                    .map(|entry| DuplicateEntry {
                        id: entry.id.clone(),
                        title: entry.title.clone(),
                        category: entry.category,
                        username: entry.username.clone(),
                    })
                    .collect();
                entries.sort_by(|a, b| a.title.cmp(&b.title));
                DuplicateGroup {
                    label: format!("与「{title}」相同"),
                    entries,
                }
            })
            .collect();
        groups.sort_by(|a, b| b.entries.len().cmp(&a.entries.len()));
        Ok(groups)
    })
}

// ---------------------------------------------------------------- 附件

#[derive(serde::Serialize)]
pub struct AttachmentMeta {
    pub id: String,
    pub entry_id: String,
    pub name: String,
    pub kind: AttachmentKind,
    pub size: u64,
    pub sha256: String,
    pub created_at: i64,
}

fn attachment_meta(attachment: &Attachment) -> AttachmentMeta {
    AttachmentMeta {
        id: attachment.id.clone(),
        entry_id: attachment.entry_id.clone(),
        name: attachment.name.clone(),
        kind: attachment.kind,
        size: attachment.size,
        sha256: attachment.sha256.clone(),
        created_at: attachment.created_at,
    }
}

#[tauri::command]
pub fn list_attachments(
    state: State<'_, VaultState>,
    entry_id: String,
) -> Result<Vec<AttachmentMeta>, String> {
    with_session(&state, |session| {
        Ok(session
            .doc
            .attachments
            .iter()
            .filter(|a| a.entry_id == entry_id)
            .map(attachment_meta)
            .collect())
    })
}

/// 添加附件：读入文件（≤10 MiB）→ 记摘要 → 随库加密落盘
#[tauri::command]
pub async fn add_attachment(
    state: State<'_, VaultState>,
    entry_id: String,
    source: String,
    kind: Option<String>,
) -> Result<StatusPayload, String> {
    let source_path = PathBuf::from(&source);
    let data = tauri::async_runtime::spawn_blocking(move || -> Result<(Vec<u8>, String), String> {
        let metadata = std::fs::metadata(&source_path).map_err(|e| format!("读取文件失败：{e}"))?;
        if !metadata.is_file() {
            return Err("只能添加普通文件".to_string());
        }
        if metadata.len() > ATTACHMENT_MAX_BYTES {
            return Err(format!(
                "单个附件不能超过 {} MiB",
                ATTACHMENT_MAX_BYTES / 1024 / 1024
            ));
        }
        let bytes = std::fs::read(&source_path).map_err(|e| format!("读取文件失败：{e}"))?;
        let name = source_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "附件".to_string());
        Ok((bytes, name))
    })
    .await
    .map_err(|err| format!("内部错误：{err}"))??;

    let (bytes, file_name) = data;
    let size = bytes.len() as u64;

    {
        let mut guard = state.session.lock().map_err(|_| "会话状态异常".to_string())?;
        let session = guard
            .as_mut()
            .ok_or(VaultError::Locked)
            .map_err(|e| e.to_string())?;

        if !session.doc.entries.iter().any(|e| e.id == entry_id) {
            return Err("条目不存在".to_string());
        }
        if session.doc.attachment_bytes() + size > ATTACHMENTS_TOTAL_MAX_BYTES {
            return Err(format!(
                "库内附件总量不能超过 {} MiB",
                ATTACHMENTS_TOTAL_MAX_BYTES / 1024 / 1024
            ));
        }

        use sha2::Digest;
        let mut hasher = sha2::Sha256::new();
        hasher.update(&bytes);
        let sha256: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();

        let id = uuid::Uuid::new_v4().to_string();
        let kind = match kind.as_deref() {
            Some("private_key") => AttachmentKind::PrivateKey,
            _ => AttachmentKind::File,
        };
        let now = format::now_ms();
        session.doc.attachments.push(Attachment {
            id: id.clone(),
            entry_id: entry_id.clone(),
            name: file_name,
            kind,
            mime: None,
            size,
            sha256,
            data: bytes,
            created_at: now,
        });

        // 私钥类型的附件同时记到条目上（文件名 + 类型）
        if matches!(kind, AttachmentKind::PrivateKey) {
            if let Some(entry) = session.doc.entries.iter_mut().find(|e| e.id == entry_id) {
                entry.private_key_ref = Some(id);
                entry.auth_type = Some("private_key".to_string());
            }
        }

        persist(session).map_err(|e| e.to_string())?;
        eprintln!("[vault] 附件已加密写入 entry={entry_id} bytes={size}");
    }
    Ok(session::status(&state))
}

/// 导出附件到指定位置（tmp + rename，失败不留半个文件）
#[tauri::command]
pub async fn export_attachment(
    state: State<'_, VaultState>,
    id: String,
    dest: String,
) -> Result<u64, String> {
    let (name, bytes) = with_session(&state, |session| {
        let attachment = session
            .doc
            .attachments
            .iter()
            .find(|a| a.id == id)
            .ok_or(VaultError::Corrupt("附件不存在"))?;
        Ok((attachment.name.clone(), attachment.data.clone()))
    })?;

    let target = PathBuf::from(&dest);
    let written = tauri::async_runtime::spawn_blocking(move || -> Result<u64, String> {
        if let Some(parent) = target.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let tmp = target.with_extension("attach.tmp");
        let result = (|| -> std::io::Result<()> {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()
        })();
        if let Err(err) = result {
            let _ = std::fs::remove_file(&tmp);
            return Err(err.to_string());
        }
        if let Err(err) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(err.to_string());
        }
        Ok(bytes_len(&target))
    })
    .await
    .map_err(|err| format!("内部错误：{err}"))??;

    eprintln!("[vault] 附件已导出 name={name} bytes={written}");
    Ok(written)
}

fn bytes_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

#[tauri::command]
pub fn delete_attachment(
    state: State<'_, VaultState>,
    id: String,
) -> Result<StatusPayload, String> {
    {
        let mut guard = state.session.lock().map_err(|_| "会话状态异常".to_string())?;
        let session = guard
            .as_mut()
            .ok_or(VaultError::Locked)
            .map_err(|e| e.to_string())?;
        let before = session.doc.attachments.len();
        let entry_id = session
            .doc
            .attachments
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.entry_id.clone());
        session.doc.attachments.retain(|a| a.id != id);
        if session.doc.attachments.len() == before {
            return Err("附件不存在".to_string());
        }
        if let Some(entry_id) = entry_id {
            if let Some(entry) = session.doc.entries.iter_mut().find(|e| e.id == entry_id) {
                if entry.private_key_ref.as_deref() == Some(id.as_str()) {
                    entry.private_key_ref = None;
                }
            }
        }
        persist(session).map_err(|e| e.to_string())?;
    }
    Ok(session::status(&state))
}

// ---------------------------------------------------------------- 多库

#[derive(serde::Serialize)]
pub struct RecentVault {
    pub path: String,
    pub name: String,
    pub exists: bool,
}

#[tauri::command]
pub fn recent_vaults(app: AppHandle) -> Vec<RecentVault> {
    let (_, list) = session::recent_snapshot(&app);
    list.into_iter()
        .map(|item| RecentVault {
            exists: Path::new(&item.path).is_file(),
            path: item.path,
            name: item.name,
        })
        .collect()
}

#[tauri::command]
pub fn forget_vault(app: AppHandle, path: String) -> Vec<RecentVault> {
    session::forget(&app, &path);
    recent_vaults(app)
}

/// 关闭当前库：锁定并清掉「上次使用」，回到库列表
#[tauri::command]
pub fn close_vault(app: AppHandle) -> StatusPayload {
    session::lock(&app, "close");
    session::clear_last(&app);
    let state = app.state::<VaultState>();
    session::status(&state)
}

// ---------------------------------------------------------------- 应用设置

#[tauri::command]
pub fn app_settings(app: AppHandle) -> crate::vault::appconfig::AppSettings {
    crate::vault::appconfig::snapshot(&app)
}

#[tauri::command]
pub fn set_minimize_to_tray(
    app: AppHandle,
    value: bool,
) -> crate::vault::appconfig::AppSettings {
    crate::vault::appconfig::set_minimize_to_tray(&app, value)
}

#[tauri::command]
pub fn set_lock_on_hide(app: AppHandle, value: bool) -> crate::vault::appconfig::AppSettings {
    crate::vault::appconfig::set_lock_on_hide(&app, value)
}

/// 开机自启的真实状态（直接读注册表，避免「设置里关了但注册表还在」）
#[tauri::command]
pub fn autostart_enabled(app: AppHandle) -> bool {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
pub fn set_autostart(app: AppHandle, enabled: bool) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    let manager = app.autolaunch();
    let result = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };
    result.map_err(|err| format!("设置开机自启失败：{err}"))?;
    manager.is_enabled().map_err(|err| err.to_string())
}

// ---------------------------------------------------------------- 本机库扫描

#[tauri::command]
pub fn scan_preset_roots() -> Vec<String> {
    crate::vault::scan::preset_roots()
}

#[tauri::command]
pub fn start_vault_scan(
    app: AppHandle,
    roots: Vec<String>,
    control: State<'_, crate::vault::scan::ScanControl>,
) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    if control.running.swap(true, Ordering::SeqCst) {
        return Err("已有扫描在进行中".to_string());
    }
    control.cancel.store(false, Ordering::SeqCst);

    let app_handle = app.clone();
    let roots: Vec<String> = roots
        .into_iter()
        .map(|root| root.trim().to_string())
        .filter(|root| !root.is_empty())
        .collect();
    if roots.is_empty() {
        control.running.store(false, Ordering::SeqCst);
        return Err("没有可扫描的目录".to_string());
    }

    std::thread::spawn(move || {
        use tauri::Emitter;
        let control = app_handle.state::<crate::vault::scan::ScanControl>();
        let done = crate::vault::scan::run(roots, &control.cancel, |progress| {
            let _ = app_handle.emit("scan:progress", progress.clone());
        });
        control.running.store(false, Ordering::SeqCst);
        let _ = app_handle.emit("scan:done", done);
    });
    Ok(())
}

#[tauri::command]
pub fn cancel_vault_scan(control: State<'_, crate::vault::scan::ScanControl>) {
    use std::sync::atomic::Ordering;
    control.cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub fn reveal_in_explorer(path: String) -> Result<(), String> {
    crate::vault::scan::reveal_in_explorer(&path)
}

// ---------------------------------------------------------------- 备份导出/导入

/// 导出当前库的加密备份：直接复制已加密的 `.vault` 字节，不产生明文、不改变格式
#[tauri::command]
pub async fn export_backup(state: State<'_, VaultState>, dest: String) -> Result<u64, String> {
    let source = {
        let guard = state.session.lock().map_err(|_| "会话状态异常".to_string())?;
        let session = guard.as_ref().ok_or_else(|| VaultError::Locked.to_string())?;
        session.path.clone()
    };

    let target = PathBuf::from(&dest);
    if target == source {
        return Err("备份位置不能与当前库文件相同".to_string());
    }

    let result = tauri::async_runtime::spawn_blocking(move || -> Result<u64, String> {
        let bytes = std::fs::read(&source).map_err(|e| e.to_string())?;
        if let Some(parent) = target.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        // 备份同样走 tmp + fsync + rename，避免留下半个文件
        let tmp = target.with_extension("vault.tmp");
        let written = (|| -> std::io::Result<()> {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()
        })();
        if let Err(err) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(err.to_string());
        }
        if let Err(err) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(err.to_string());
        }
        Ok(bytes.len() as u64)
    })
    .await;

    match result {
        Ok(inner) => inner,
        Err(err) => Err(format!("内部错误：{err}")),
    }
}

/// 导入加密备份：校验格式 → 校验主密码 → 原样写入目标位置 → 直接解锁该库
#[tauri::command]
pub async fn import_backup(
    app: AppHandle,
    source: String,
    dest: String,
    password: String,
) -> Result<StatusPayload, String> {
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<StatusPayload, String> {
        let password = Zeroizing::new(password);
        if password.is_empty() {
            return Err(VaultError::EmptyPassword.to_string());
        }

        let src = PathBuf::from(&source);
        let target = PathBuf::from(&dest);
        if target.exists() {
            return Err("目标位置已存在文件，请换一个位置".to_string());
        }

        // ① 格式校验：magic / 版本 / 算法 / 长度 / KDF 参数范围
        let file = store::read(&src).map_err(|e| e.to_string())?;
        let params = KdfParams {
            m_cost_kib: file.header.m_cost_kib,
            t_cost: file.header.t_cost,
            p_cost: file.header.p_cost,
        };

        // ② 主密码校验：派生密钥并解密整库，失败即「主密码错误或文件已损坏」
        let key = kdf::derive_enc_key(
            password.as_bytes(),
            &file.header.salt,
            &file.header.vault_id,
            &params,
        )
        .map_err(|e| e.to_string())?;
        let doc = open(&file, &key).map_err(|e| e.to_string())?;

        // ③ 原样写入加密字节（不重新打包、不产生明文）
        store::write_atomic(&target, &file.header_bytes, &file.ciphertext)
            .map_err(|e| e.to_string())?;

        // ④ 以导入的库直接建立会话（旧 KDF 参数仍走升级写回）
        let mut pending = None;
        if params.needs_upgrade() {
            let new_salt = crypto::random_array::<32>().map_err(|e| e.to_string())?;
            let new_key = kdf::derive_enc_key(
                password.as_bytes(),
                &new_salt,
                &file.header.vault_id,
                &KdfParams::POLICY,
            )
            .map_err(|e| e.to_string())?;
            pending = Some(PendingUpgrade {
                key: new_key,
                salt: new_salt,
                params: KdfParams::POLICY,
            });
        }

        install_session(&app, &target, &file.header, key, doc, pending).map_err(|e| e.to_string())
    })
    .await;

    match result {
        Ok(inner) => inner,
        Err(err) => Err(format!("内部错误：{err}")),
    }
}

/// 修改主密码：校验旧密码 → 新盐派生新密钥 → 整库重加密 → 原子替换
#[tauri::command]
pub async fn change_master_password(
    app: AppHandle,
    old_password: String,
    new_password: String,
) -> Result<StatusPayload, String> {
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<StatusPayload, String> {
        let old = Zeroizing::new(old_password);
        let new = Zeroizing::new(new_password);
        if old.is_empty() {
            return Err(VaultError::EmptyPassword.to_string());
        }
        if new.chars().count() < 8 {
            return Err("新主密码至少 8 位字符".to_string());
        }

        let state = app.state::<VaultState>();
        let mut guard = state.session.lock().map_err(|_| "会话状态异常".to_string())?;
        let session = guard.as_mut().ok_or_else(|| VaultError::Locked.to_string())?;

        // ① 旧密码校验：按当前文件头参数派生，并实际解密磁盘上的库
        let params = KdfParams {
            m_cost_kib: session.header.m_cost_kib,
            t_cost: session.header.t_cost,
            p_cost: session.header.p_cost,
        };
        let old_key = kdf::derive_enc_key(
            old.as_bytes(),
            &session.header.salt,
            &session.header.vault_id,
            &params,
        )
        .map_err(|e| e.to_string())?;
        let current = store::read(&session.path).map_err(|e| e.to_string())?;
        open(&current, &old_key).map_err(|e| e.to_string())?;

        // ② 新盐 + 新密钥（固定 64 MiB 策略）
        let new_salt = crypto::random_array::<32>().map_err(|e| e.to_string())?;
        let new_key = kdf::derive_enc_key(
            new.as_bytes(),
            &new_salt,
            &session.header.vault_id,
            &KdfParams::POLICY,
        )
        .map_err(|e| e.to_string())?;

        // ③ 用新密钥重加密内存中的整库；写盘成功后才切换会话状态
        session.doc.updated_at = format::now_ms();
        let mut payload = Vec::new();
        ciborium::into_writer(&session.doc, &mut payload)
            .map_err(|_| VaultError::Codec.to_string())?;
        let payload = Zeroizing::new(payload);

        let mut header = session.header.clone();
        header.salt = new_salt;
        header.m_cost_kib = KdfParams::POLICY.m_cost_kib;
        header.t_cost = KdfParams::POLICY.t_cost;
        header.p_cost = KdfParams::POLICY.p_cost;
        header.serial = session.serial.saturating_add(1);
        header.nonce = crypto::random_array::<24>().map_err(|e| e.to_string())?;
        header.payload_len = payload.len() as u64;
        header.updated_at_ms = format::now_ms();
        let header_bytes = header.to_bytes();
        let ciphertext =
            crypto::encrypt(&new_key, &header.nonce, &header_bytes, payload.as_slice())
                .map_err(|e| e.to_string())?;
        store::write_atomic(&session.path, &header_bytes, &ciphertext)
            .map_err(|e| e.to_string())?;

        // ④ 落盘成功后才提交新密钥/文件头；任一步失败，原文件与旧会话仍可用
        session.key = new_key;
        session.serial = header.serial;
        session.header = header;
        session.pending = None;
        eprintln!("[vault] 主密码已更换 serial={}", session.serial);

        drop(guard);
        Ok(session::status(&state))
    })
    .await;

    match result {
        Ok(inner) => inner,
        Err(err) => Err(format!("内部错误：{err}")),
    }
}

// ---------------------------------------------------------------- 剪贴板

fn clipboard_clear_secs(state: &VaultState) -> u64 {
    let guard = state.session.lock().expect("session mutex poisoned");
    guard
        .as_ref()
        .map(|s| s.doc.settings.clipboard_clear_secs)
        .unwrap_or(DEFAULT_CLIPBOARD_CLEAR_SECS)
}

/// 统一剪贴板通道：生成器的「复制」与条目密码复制都走这里
#[tauri::command]
pub fn copy_secret(app: AppHandle, state: State<'_, VaultState>, text: String) -> Result<(), String> {
    if text.is_empty() {
        return Err("没有可复制的内容".to_string());
    }
    let clear_secs = clipboard_clear_secs(&state);
    clipboard::copy_secret(&app, &text, clear_secs)
}

#[tauri::command]
pub fn copy_entry_password(
    app: AppHandle,
    state: State<'_, VaultState>,
    id: String,
) -> Result<(), String> {
    let password = with_session(&state, |session| {
        session
            .doc
            .entries
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.password.clone())
            .ok_or(VaultError::Corrupt("条目不存在"))
    })?;
    if password.is_empty() {
        return Err("该条目没有密码".to_string());
    }
    let clear_secs = clipboard_clear_secs(&state);
    clipboard::copy_secret(&app, &password, clear_secs)
}

// ---------------------------------------------------------------- 会话

#[tauri::command]
pub fn lock_vault(app: AppHandle, reason: Option<String>) -> bool {
    session::lock(&app, reason.as_deref().unwrap_or("manual"))
}

#[tauri::command]
pub fn vault_status(state: State<'_, VaultState>) -> StatusPayload {
    session::status(&state)
}

#[tauri::command]
pub fn touch_activity(state: State<'_, VaultState>) {
    session::touch(&state);
}
