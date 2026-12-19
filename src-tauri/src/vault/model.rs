//! 解锁后的数据模型（v1 仅用于建库/解锁读写，尚未提供条目 CRUD）。

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

pub const SCHEMA_VERSION: u16 = 1;
pub const DEFAULT_AUTO_LOCK_SECS: u64 = 300;
pub const DEFAULT_CLIPBOARD_CLEAR_SECS: u64 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Website,
    Server,
    Database,
    Other,
}

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct CustomField {
    pub key: String,
    pub value: String,
    pub secret: bool,
}

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct Entry {
    pub id: String,
    #[zeroize(skip)]
    pub category: Category,
    pub title: String,
    pub favorite: bool,
    pub tags: Vec<String>,
    pub notes: String,
    pub password: String,
    pub custom_fields: Vec<CustomField>,

    // website
    pub url: Option<String>,
    pub username: Option<String>,

    // server
    pub host: Option<String>,
    pub port: Option<u16>,
    pub protocol: Option<String>,
    pub auth_type: Option<String>,
    pub private_key_ref: Option<String>,

    // database
    pub engine: Option<String>,
    pub database: Option<String>,

    pub created_at: i64,
    pub updated_at: i64,
    pub password_updated_at: i64,
    pub last_used_at: i64,
}

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct Tag {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct Settings {
    /// 0 表示永不自动锁定
    pub auto_lock_secs: u64,
    pub clipboard_clear_secs: u64,
    pub lock_on_minimize: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_lock_secs: DEFAULT_AUTO_LOCK_SECS,
            clipboard_clear_secs: DEFAULT_CLIPBOARD_CLEAR_SECS,
            lock_on_minimize: false,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct VaultDoc {
    pub schema_version: u16,
    pub vault_id: String,
    pub name: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub settings: Settings,
    pub tags: Vec<Tag>,
    pub entries: Vec<Entry>,
}

impl VaultDoc {
    pub fn new(name: String, vault_id: &[u8; 16], auto_lock_secs: u64) -> Self {
        let now = crate::vault::format::now_ms();
        Self {
            schema_version: SCHEMA_VERSION,
            vault_id: hex(vault_id),
            name,
            created_at: now,
            updated_at: now,
            settings: Settings {
                auto_lock_secs,
                ..Settings::default()
            },
            tags: Vec::new(),
            entries: Vec::new(),
        }
    }
}

pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}
