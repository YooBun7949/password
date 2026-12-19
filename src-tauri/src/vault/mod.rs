//! 密码库加密核心：文件格式、KDF、AEAD、落盘与会话。

pub mod clipboard;
pub mod crypto;
pub mod format;
pub mod kdf;
pub mod model;
pub mod session;
pub mod store;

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
