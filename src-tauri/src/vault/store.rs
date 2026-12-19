//! 落盘：读取校验 + 原子写入（tmp → fsync → .bak → rename）。

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::vault::format::{Header, HEADER_LEN, TAG_LEN};
use crate::vault::{Result, VaultError};

pub struct VaultFile {
    pub header: Header,
    pub ciphertext: Vec<u8>,
    pub header_bytes: [u8; HEADER_LEN],
}

pub fn read(path: &Path) -> Result<VaultFile> {
    if !path.exists() {
        return Err(VaultError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "密码库文件不存在",
        )));
    }
    let bytes = fs::read(path)?;
    if bytes.len() < HEADER_LEN + TAG_LEN {
        return Err(VaultError::Corrupt("文件长度不足"));
    }
    let header = Header::parse(&bytes[..HEADER_LEN])?;
    let expected = HEADER_LEN as u64 + header.payload_len + TAG_LEN as u64;
    if bytes.len() as u64 != expected {
        return Err(VaultError::Corrupt("长度与文件头不一致"));
    }
    let mut header_bytes = [0u8; HEADER_LEN];
    header_bytes.copy_from_slice(&bytes[..HEADER_LEN]);

    Ok(VaultFile {
        header,
        ciphertext: bytes[HEADER_LEN..].to_vec(),
        header_bytes,
    })
}

fn sibling(path: &Path, ext: &str) -> PathBuf {
    path.with_extension(ext)
}

/// 先备份旧文件为 `xxx.vault.bak`（同样走 tmp+rename），再原子替换目标文件。
pub fn write_atomic(path: &Path, header_bytes: &[u8; HEADER_LEN], ciphertext: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let tmp = sibling(path, "vault.tmp");
    {
        let mut file = File::create(&tmp)?;
        file.write_all(header_bytes)?;
        file.write_all(ciphertext)?;
        file.sync_all()?;
    }

    if path.exists() {
        let bak = sibling(path, "vault.bak");
        let bak_tmp = sibling(path, "vault.bak.tmp");
        fs::copy(path, &bak_tmp)?;
        File::open(&bak_tmp)?.sync_all()?;
        fs::rename(&bak_tmp, &bak)?;
    }

    fs::rename(&tmp, path)?;
    Ok(())
}
