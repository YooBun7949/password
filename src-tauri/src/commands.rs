//! Tauri 命令：建库、解锁、锁定、状态、活动上报、条目 CRUD、剪贴板。

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;

use tauri::{AppHandle, Manager, State};
use zeroize::Zeroizing;

use crate::vault::format::{self, Header};
use crate::vault::kdf::KdfParams;
use crate::vault::model::{
    Category, CustomField, Entry, VaultDoc, DEFAULT_AUTO_LOCK_SECS, DEFAULT_CLIPBOARD_CLEAR_SECS,
};
use crate::vault::session::{
    self, PendingUpgrade, StatusPayload, VaultSession, VaultState,
};
use crate::vault::{clipboard, crypto, kdf, store, Result as VaultResult, VaultError};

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
    ciborium::from_reader(plain.as_slice()).map_err(|_| VaultError::DecryptFailed)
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
}

fn preview(notes: &str) -> String {
    let trimmed = notes.trim();
    let mut out: String = trimmed.chars().take(60).collect();
    if trimmed.chars().count() > 60 {
        out.push('…');
    }
    out
}

fn to_view(entry: &Entry) -> EntryView {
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
    }
}

fn to_detail(entry: &Entry) -> EntryDetail {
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
            .map(to_view)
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
        session
            .doc
            .entries
            .iter()
            .find(|e| e.id == id)
            .map(to_detail)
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
                entry.updated_at = now;
            }
            None => {
                session.doc.entries.push(Entry {
                    id: uuid::Uuid::new_v4().to_string(),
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
