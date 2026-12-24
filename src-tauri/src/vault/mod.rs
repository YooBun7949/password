//! 密码库加密核心：文件格式、KDF、AEAD、落盘与会话。

pub mod appconfig;
pub mod autostart;
pub mod cleanup;
pub mod clipboard;
pub mod crypto;
pub mod format;
pub mod kdf;
pub mod model;
pub mod scan;
pub mod session;
pub mod store;
pub mod totp;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("不是密码库文件")]
    BadMagic,
    #[error("文件由更新版本创建，请升级应用")]
    UnsupportedVersion(u16),
    #[error("不支持的加密参数")]
    UnsupportedAlgorithm,
    #[error("主密码错误或文件已损坏")]
    DecryptFailed,
    #[error("密码库文件已损坏：{0}")]
    Corrupt(&'static str),
    #[error("文件读写失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("数据编码失败")]
    Codec,
    #[error("密码不能为空")]
    EmptyPassword,
    #[error("没有已解锁的密码库")]
    Locked,
    #[error("系统随机数不可用")]
    Random,
}

pub type Result<T> = std::result::Result<T, VaultError>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::format::{Header, FORMAT_VERSION, HEADER_LEN};
    use crate::vault::model::{Category, CustomField, Entry, VaultDoc};

    fn seal(doc: &VaultDoc, key: &[u8; 32], header: &mut Header) -> ([u8; HEADER_LEN], Vec<u8>) {
        let mut payload = Vec::new();
        ciborium::into_writer(doc, &mut payload).expect("encode");
        header.nonce = crypto::random_array::<24>().expect("nonce");
        header.payload_len = payload.len() as u64;
        let header_bytes = header.to_bytes();
        let ciphertext = crypto::encrypt(key, &header.nonce, &header_bytes, &payload).expect("seal");
        (header_bytes, ciphertext)
    }

    fn open_doc(path: &std::path::Path, key: &[u8; 32]) -> VaultDoc {
        let file = store::read(path).expect("read");
        let plain = crypto::decrypt(key, &file.header.nonce, &file.header_bytes, &file.ciphertext)
            .expect("decrypt");
        ciborium::from_reader(plain.as_slice()).expect("decode")
    }

    fn sample_doc(vault_id: &[u8; 16]) -> VaultDoc {
        let mut doc = VaultDoc::new("旧参数库".to_string(), vault_id, 300);
        let now = format::now_ms();
        doc.entries.push(Entry {
            id: "entry-1".to_string(),
            category: Category::Website,
            title: "示例站点".to_string(),
            favorite: true,
            tags: vec!["测试".to_string()],
            notes: "迁移校验用".to_string(),
            password: "Old-Passw0rd!".to_string(),
            custom_fields: vec![CustomField {
                key: "pin".to_string(),
                value: "1234".to_string(),
                secret: true,
            }],
            url: Some("https://example.com".to_string()),
            username: Some("alice".to_string()),
            host: None,
            port: None,
            protocol: None,
            auth_type: None,
            private_key_ref: None,
            engine: None,
            database: None,
            totp: None,
            password_history: Vec::new(),
            created_at: now,
            updated_at: now,
            password_updated_at: now,
            last_used_at: 0,
        });
        doc
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mvlt-test-{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    /// 测试夹具的主密码：优先读环境变量 `PV_FIXTURE_PASSWORD`，否则随机生成。
    /// 仓库里不保存任何固定口令，夹具也只写到 `%TEMP%`。
    fn fixture_password() -> Vec<u8> {
        match std::env::var("PV_FIXTURE_PASSWORD") {
            Ok(value) if !value.is_empty() => value.into_bytes(),
            _ => crypto::random_array::<24>()
                .expect("random")
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
                .into_bytes(),
        }
    }

    /// 造一个 19 MiB 旧参数的 v1 库，验证「读得动 → 提示升级 → 保存后 header 变 64 MiB 且数据完好」
    #[test]
    fn v1_old_kdf_upgrade_roundtrip() {
        let dir = temp_dir("upgrade");
        let path = dir.join("old.vault");

        let salt = crypto::random_array::<32>().expect("salt");
        let vault_id = crypto::random_array::<16>().expect("vault id");
        let old_params = kdf::KdfParams {
            m_cost_kib: 19 * 1024,
            t_cost: 2,
            p_cost: 1,
        };
        let password = fixture_password();
        let old_key = kdf::derive_enc_key(&password, &salt, &vault_id, &old_params).expect("kdf");

        let doc = sample_doc(&vault_id);
        let mut header = Header::new(
            salt,
            vault_id,
            old_params.m_cost_kib,
            old_params.t_cost,
            old_params.p_cost,
        );
        header.format_version = 1;
        let (header_bytes, ciphertext) = seal(&doc, &old_key, &mut header);
        store::write_atomic(&path, &header_bytes, &ciphertext).expect("write old vault");

        // 留一份给端到端验证用（TEMP 下的测试夹具，验证结束后删除）
        let fixture = std::env::temp_dir().join("mvlt-old-19mib.vault");
        let _ = std::fs::copy(&path, &fixture);

        // ① 旧库能正常读出，且被识别为需要升级
        let file = store::read(&path).expect("read old");
        assert_eq!(file.header.format_version, 1);
        assert_eq!(file.header.m_cost_kib, 19 * 1024);
        assert!(file.header.needs_format_upgrade());
        let params = kdf::KdfParams {
            m_cost_kib: file.header.m_cost_kib,
            t_cost: file.header.t_cost,
            p_cost: file.header.p_cost,
        };
        assert!(params.needs_upgrade());

        // ② 用旧参数解锁，数据完好
        let key = kdf::derive_enc_key(&password, &file.header.salt, &file.header.vault_id, &params)
            .expect("derive old");
        let loaded = open_doc(&path, &key);
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].password, "Old-Passw0rd!");

        // ③ 保存时按当前策略重写：header 变 v2 + 64 MiB，数据仍然完好
        let new_salt = crypto::random_array::<32>().expect("new salt");
        let new_key = kdf::derive_enc_key(
            &password,
            &new_salt,
            &file.header.vault_id,
            &kdf::KdfParams::POLICY,
        )
        .expect("derive new");
        let mut new_header = file.header.clone();
        new_header.format_version = FORMAT_VERSION;
        new_header.salt = new_salt;
        new_header.m_cost_kib = kdf::KdfParams::POLICY.m_cost_kib;
        new_header.t_cost = kdf::KdfParams::POLICY.t_cost;
        new_header.p_cost = kdf::KdfParams::POLICY.p_cost;
        new_header.serial += 1;
        let (new_header_bytes, new_ciphertext) = seal(&loaded, &new_key, &mut new_header);
        store::write_atomic(&path, &new_header_bytes, &new_ciphertext).expect("rewrite");

        let upgraded = store::read(&path).expect("read upgraded");
        assert_eq!(upgraded.header.format_version, FORMAT_VERSION);
        assert_eq!(upgraded.header.m_cost_kib, 64 * 1024);
        assert_eq!(upgraded.header.t_cost, 3);
        assert_eq!(upgraded.header.p_cost, 4);
        assert_eq!(upgraded.header.serial, 2);

        let reopened = open_doc(&path, &new_key);
        assert_eq!(reopened.entries.len(), 1);
        assert_eq!(reopened.entries[0].title, "示例站点");
        assert_eq!(reopened.entries[0].password, "Old-Passw0rd!");
        assert_eq!(reopened.entries[0].custom_fields[0].value, "1234");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 版本高于当前支持版本的文件必须直接拒绝
    #[test]
    fn reject_newer_format_version() {
        let mut bytes = [0u8; HEADER_LEN];
        bytes[0..4].copy_from_slice(&format::MAGIC);
        bytes[4..6].copy_from_slice(&(FORMAT_VERSION + 1).to_be_bytes());
        bytes[6] = format::KDF_ARGON2ID;
        bytes[7] = format::AEAD_XCHACHA20_POLY1305;
        bytes[8..12].copy_from_slice(&(64u32 * 1024).to_be_bytes());
        bytes[12..16].copy_from_slice(&3u32.to_be_bytes());
        bytes[16] = 4;
        bytes[92..100].copy_from_slice(&1u64.to_be_bytes());

        match Header::parse(&bytes) {
            Err(VaultError::UnsupportedVersion(version)) => {
                assert_eq!(version, FORMAT_VERSION + 1)
            }
            other => panic!("应当拒绝更高版本，实际：{:?}", other.map(|h| h.format_version)),
        }
    }

    /// 写入失败时原文件必须保持不变（模拟迁移/保存中断）
    #[test]
    fn failed_write_keeps_original() {
        let dir = temp_dir("atomic");
        let path = dir.join("keep.vault");
        let original = b"original-content".to_vec();
        std::fs::write(&path, &original).expect("seed");

        // 把临时文件路径占成目录，让 File::create 失败
        let tmp = path.with_extension("vault.tmp");
        std::fs::create_dir_all(&tmp).expect("block tmp");

        let header_bytes = [0u8; HEADER_LEN];
        let result = store::write_atomic(&path, &header_bytes, b"new-content");
        assert!(result.is_err(), "写入应当失败");
        assert_eq!(std::fs::read(&path).expect("read back"), original);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 生成 1000 条条目的性能夹具库（默认忽略，仅手动执行）：
    /// cargo test --lib seed_perf_vault -- --ignored
    #[test]
    #[ignore]
    fn seed_perf_vault() {
        let path = std::env::temp_dir().join("perf-1000.vault");
        let _ = std::fs::remove_file(&path);

        let salt = crypto::random_array::<32>().expect("salt");
        let vault_id = crypto::random_array::<16>().expect("vault id");
        let password = fixture_password();
        let key = kdf::derive_enc_key(&password, &salt, &vault_id, &kdf::KdfParams::POLICY)
            .expect("derive");

        let mut doc = VaultDoc::new("性能夹具库".to_string(), &vault_id, 300);
        let now = format::now_ms();
        let sites = ["github.com", "mail.example.com", "bank.example.cn", "shop.example.net"];
        for index in 0..1000u32 {
            let site = sites[index as usize % sites.len()];
            doc.entries.push(Entry {
                id: format!("perf-{index:04}"),
                category: match index % 4 {
                    0 => Category::Website,
                    1 => Category::Server,
                    2 => Category::Database,
                    _ => Category::Other,
                },
                title: format!("条目 {index:04} {site}"),
                favorite: index % 17 == 0,
                tags: vec![format!("分组{}", index % 10)],
                notes: format!("性能测试用条目 {index}"),
                password: format!("Perf-{index:04}-P@ssw0rd"),
                custom_fields: Vec::new(),
                url: Some(format!("https://{site}")),
                username: Some(format!("user{index:04}")),
                host: None,
                port: None,
                protocol: None,
                auth_type: None,
                private_key_ref: None,
                engine: None,
                database: None,
                totp: None,
                password_history: Vec::new(),
                created_at: now,
                updated_at: now,
                password_updated_at: now,
                last_used_at: 0,
            });
        }

        let mut header = Header::new(
            salt,
            vault_id,
            kdf::KdfParams::POLICY.m_cost_kib,
            kdf::KdfParams::POLICY.t_cost,
            kdf::KdfParams::POLICY.p_cost,
        );
        let (header_bytes, ciphertext) = seal(&doc, &key, &mut header);
        store::write_atomic(&path, &header_bytes, &ciphertext).expect("write fixture");
        eprintln!(
            "[perf] 夹具已写入 {}（{} 条，{} 字节），本次夹具口令：{}",
            path.display(),
            doc.entries.len(),
            std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
            String::from_utf8_lossy(&password)
        );
    }
}
