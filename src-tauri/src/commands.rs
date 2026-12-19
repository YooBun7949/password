//! Tauri 命令：建库、解锁、锁定、状态、活动上报。

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;

use tauri::{AppHandle, Manager, State};
use zeroize::Zeroizing;

use crate::vault::format::Header;
use crate::vault::model::{VaultDoc, DEFAULT_AUTO_LOCK_SECS};
use crate::vault::session::{self, StatusPayload, VaultSession, VaultState};
use crate::vault::{crypto, kdf, store, Result as VaultResult, VaultError};

fn seal(
    doc: &VaultDoc,
    key: &[u8; 32],
    header: &mut Header,
) -> VaultResult<( [u8; crate::vault::format::HEADER_LEN], Vec<u8>)> {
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

fn install_session(
    app: &AppHandle,
    path: &Path,
    header: &Header,
    key: Zeroizing<[u8; 32]>,
    doc: VaultDoc,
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

        // 建库时按本机实测校准 KDF 参数（目标约 500ms）
        let salt = crypto::random_array::<32>()?;
        let vault_id = crypto::random_array::<16>()?;
        let calibration = kdf::calibrate(password.as_bytes(), &salt, &vault_id)?;
        eprintln!(
            "[vault] KDF 校准: m_cost={} KiB, t_cost={}, p_cost={}, 实测派生耗时={} ms",
            calibration.params.m_cost_kib,
            calibration.params.t_cost,
            calibration.params.p_cost,
            calibration.measured_ms
        );
        let key = kdf::derive_enc_key(password.as_bytes(), &salt, &vault_id, &calibration.params)?;

        let vault_name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| default_name(&target));
        let doc = VaultDoc::new(
            vault_name,
            &vault_id,
            auto_lock_secs.unwrap_or(DEFAULT_AUTO_LOCK_SECS),
        );

        let mut header = Header::new(
            salt,
            vault_id,
            calibration.params.m_cost_kib,
            calibration.params.t_cost,
            calibration.params.p_cost,
        );
        let (header_bytes, ciphertext) = seal(&doc, &key, &mut header)?;
        store::write_atomic(&target, &header_bytes, &ciphertext)?;

        install_session(&app, &target, &header, key, doc)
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

        let params = kdf::KdfParams {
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
        install_session(&app, &target, &file.header, key, doc)
    })
    .await;

    match result {
        Ok(Ok(status)) => Ok(status),
        Ok(Err(err)) => Err(err.to_string()),
        Err(err) => Err(format!("内部错误：{err}")),
    }
}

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
