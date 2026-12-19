//! `.vault` 文件头：116 字节固定布局，整体作为 AEAD 的 AAD。
//!
//! v2 起布局保持不变，版本号用于标记「载荷里带了附件/TOTP/密码历史分区」；
//! v1 文件全部字段语义一致，因此可以直接按 v2 的读取路径解析，再在下次保存时升级。
//!
//! 布局（偏移 / 长度 / 字段）：
//!   0   / 4  / magic "MVLT"
//!   4   / 2  / format_version (u16 BE)
//!   6   / 1  / kdf_id
//!   7   / 1  / aead_id
//!   8   / 4  / m_cost_kib (u32 BE)
//!   12  / 4  / t_cost (u32 BE)
//!   16  / 1  / p_cost
//!   17  / 1  / flags
//!   18  / 2  / reserved
//!   20  / 16 / vault_id
//!   36  / 32 / salt
//!   68  / 24 / nonce
//!   92  / 8  / payload_len (u64 BE)
//!   100 / 8  / serial (u64 BE)
//!   108 / 8  / updated_at_ms (i64 BE)

use crate::vault::{Result, VaultError};

pub const MAGIC: [u8; 4] = *b"MVLT";
/// 当前写出的格式版本
pub const FORMAT_VERSION: u16 = 2;
/// 仍可读取的最旧格式版本（v1 只读兼容，保存时平滑迁移到 v2）
pub const MIN_FORMAT_VERSION: u16 = 1;
pub const HEADER_LEN: usize = 116;
pub const TAG_LEN: usize = 16;
pub const SALT_LEN: usize = 32;
pub const NONCE_LEN: usize = 24;
pub const VAULT_ID_LEN: usize = 16;
pub const MAX_PAYLOAD_LEN: u64 = 64 * 1024 * 1024;

pub const KDF_ARGON2ID: u8 = 1;
pub const AEAD_XCHACHA20_POLY1305: u8 = 1;

#[derive(Clone)]
pub struct Header {
    pub format_version: u16,
    pub kdf_id: u8,
    pub aead_id: u8,
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u8,
    pub flags: u8,
    pub vault_id: [u8; VAULT_ID_LEN],
    pub salt: [u8; SALT_LEN],
    pub nonce: [u8; NONCE_LEN],
    pub payload_len: u64,
    pub serial: u64,
    pub updated_at_ms: i64,
}

impl Header {
    /// 旧格式（v1）需要在下一次保存时升级为当前版本
    pub fn needs_format_upgrade(&self) -> bool {
        self.format_version < FORMAT_VERSION
    }

    pub fn new(salt: [u8; SALT_LEN], vault_id: [u8; VAULT_ID_LEN], m: u32, t: u32, p: u8) -> Self {
        Self {
            format_version: FORMAT_VERSION,
            kdf_id: KDF_ARGON2ID,
            aead_id: AEAD_XCHACHA20_POLY1305,
            m_cost_kib: m,
            t_cost: t,
            p_cost: p,
            flags: 0,
            vault_id,
            salt,
            nonce: [0u8; NONCE_LEN],
            payload_len: 0,
            serial: 1,
            updated_at_ms: now_ms(),
        }
    }

    pub fn to_bytes(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[0..4].copy_from_slice(&MAGIC);
        out[4..6].copy_from_slice(&self.format_version.to_be_bytes());
        out[6] = self.kdf_id;
        out[7] = self.aead_id;
        out[8..12].copy_from_slice(&self.m_cost_kib.to_be_bytes());
        out[12..16].copy_from_slice(&self.t_cost.to_be_bytes());
        out[16] = self.p_cost;
        out[17] = self.flags;
        // out[18..20] reserved，保持 0
        out[20..36].copy_from_slice(&self.vault_id);
        out[36..68].copy_from_slice(&self.salt);
        out[68..92].copy_from_slice(&self.nonce);
        out[92..100].copy_from_slice(&self.payload_len.to_be_bytes());
        out[100..108].copy_from_slice(&self.serial.to_be_bytes());
        out[108..116].copy_from_slice(&self.updated_at_ms.to_be_bytes());
        out
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < HEADER_LEN {
            return Err(VaultError::Corrupt("文件头不完整"));
        }
        if bytes[0..4] != MAGIC {
            return Err(VaultError::BadMagic);
        }
        let format_version = u16::from_be_bytes([bytes[4], bytes[5]]);
        if format_version > FORMAT_VERSION {
            return Err(VaultError::UnsupportedVersion(format_version));
        }
        if format_version < MIN_FORMAT_VERSION {
            return Err(VaultError::Corrupt("格式版本非法"));
        }
        let kdf_id = bytes[6];
        if kdf_id != KDF_ARGON2ID {
            return Err(VaultError::UnsupportedAlgorithm);
        }
        let aead_id = bytes[7];
        if aead_id != AEAD_XCHACHA20_POLY1305 {
            return Err(VaultError::UnsupportedAlgorithm);
        }

        let payload_len = u64::from_be_bytes(bytes[92..100].try_into().expect("8 bytes"));
        if payload_len == 0 || payload_len > MAX_PAYLOAD_LEN {
            return Err(VaultError::Corrupt("载荷长度非法"));
        }

        // 防止被构造的参数导致资源耗尽（如 m_cost = 4 GiB）
        let m_cost_kib = u32::from_be_bytes(bytes[8..12].try_into().expect("4 bytes"));
        let t_cost = u32::from_be_bytes(bytes[12..16].try_into().expect("4 bytes"));
        let p_cost = bytes[16];
        if !(8 * 1024..=2 * 1024 * 1024).contains(&m_cost_kib)
            || !(1..=10).contains(&t_cost)
            || !(1..=16).contains(&p_cost)
        {
            return Err(VaultError::Corrupt("KDF 参数超出允许范围"));
        }

        let mut vault_id = [0u8; VAULT_ID_LEN];
        vault_id.copy_from_slice(&bytes[20..36]);
        let mut salt = [0u8; SALT_LEN];
        salt.copy_from_slice(&bytes[36..68]);
        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&bytes[68..92]);

        Ok(Self {
            format_version,
            kdf_id,
            aead_id,
            m_cost_kib,
            t_cost,
            p_cost,
            flags: bytes[17],
            vault_id,
            salt,
            nonce,
            payload_len,
            serial: u64::from_be_bytes(bytes[100..108].try_into().expect("8 bytes")),
            updated_at_ms: i64::from_be_bytes(bytes[108..116].try_into().expect("8 bytes")),
        })
    }
}

pub fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_millis() as i64,
        Err(_) => 0,
    }
}
