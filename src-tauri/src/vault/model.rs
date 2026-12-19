//! 解锁后的数据模型。
//!
//! v2 在 v1 的基础上新增三个加密分区：TOTP 密钥、密码历史、附件。
//! 所有新增字段都带 `#[serde(default)]`，因此 v1 载荷可以直接反序列化；
//! 反过来 v1 客户端读 v2 文件会因版本号更高而拒绝，不会误解数据。

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

pub const SCHEMA_VERSION: u16 = 2;
pub const DEFAULT_AUTO_LOCK_SECS: u64 = 300;
pub const DEFAULT_CLIPBOARD_CLEAR_SECS: u64 = 30;
/// 每条条目默认保留的旧密码条数
pub const PASSWORD_HISTORY_LIMIT: usize = 5;
/// 单个附件上限 10 MiB
pub const ATTACHMENT_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// 整库附件总量上限（载荷上限 64 MiB，留出文档本身的余量）
pub const ATTACHMENTS_TOTAL_MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Website,
    Server,
    Database,
    Other,
}

/// TOTP 摘要算法。otpauth URI 里出现 SHA256/SHA512 时按对应算法计算。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TotpAlgorithm {
    #[default]
    Sha1,
    Sha256,
    Sha512,
}

fn default_digits() -> u8 {
    6
}

fn default_period() -> u32 {
    30
}

/// 条目的 TOTP 配置：`secret` 一律归一化为无空格大写 Base32
#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct Totp {
    pub secret: String,
    #[serde(default = "default_digits")]
    #[zeroize(skip)]
    pub digits: u8,
    #[serde(default = "default_period")]
    #[zeroize(skip)]
    pub period: u32,
    #[serde(default)]
    #[zeroize(skip)]
    pub algorithm: TotpAlgorithm,
    #[serde(default)]
    pub issuer: Option<String>,
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct PasswordHistory {
    pub password: String,
    pub changed_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    File,
    #[serde(alias = "privatekey")]
    PrivateKey,
}

/// 附件：加密后随库一起落盘，明文只在解锁期间存在于内存
#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct Attachment {
    pub id: String,
    pub entry_id: String,
    pub name: String,
    #[zeroize(skip)]
    pub kind: AttachmentKind,
    #[serde(default)]
    pub mime: Option<String>,
    #[zeroize(skip)]
    pub size: u64,
    pub sha256: String,
    pub data: Vec<u8>,
    #[zeroize(skip)]
    pub created_at: i64,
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

    // v2 新增分区
    #[serde(default)]
    pub totp: Option<Totp>,
    #[serde(default)]
    pub password_history: Vec<PasswordHistory>,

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
    /// v2 附件分区（v1 载荷里没有这个键，反序列化为空）
    #[serde(default)]
    pub attachments: Vec<Attachment>,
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
            attachments: Vec::new(),
        }
    }

    /// 把文档里新增的 v2 字段补齐（v1 载荷读入后调用）
    pub fn migrate_in_place(&mut self) {
        self.schema_version = SCHEMA_VERSION;
    }

    pub fn attachment_bytes(&self) -> u64 {
        self.attachments.iter().map(|a| a.size).sum()
    }
}

pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}
