//! Argon2id 主密码派生 + HKDF-SHA256 域分离。
//!
//! 参数策略固定为 64 MiB / 3 轮 / 4 线程，不再按机器性能上调：
//! 新建库与后续保存都写这组参数；已存在的库按 header 里的旧参数读取。

use std::time::Instant;

use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::vault::{Result, VaultError};

/// 固定内存开销（KiB），即 64 MiB
pub const M_COST_KIB: u32 = 64 * 1024;
pub const T_COST: u32 = 3;
pub const P_COST: u8 = 4;

const INFO: &[u8] = b"mvlt/v1/enc";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u8,
}

impl KdfParams {
    pub const POLICY: Self = Self {
        m_cost_kib: M_COST_KIB,
        t_cost: T_COST,
        p_cost: P_COST,
    };

    /// 已存在的库是否需要在下一次保存时按当前策略重写（升级写回）
    pub fn needs_upgrade(&self) -> bool {
        *self != Self::POLICY
    }
}

fn argon2(params: &KdfParams) -> Result<Argon2<'static>> {
    let p = Params::new(
        params.m_cost_kib,
        params.t_cost,
        params.p_cost as u32,
        Some(32),
    )
    .map_err(|_| VaultError::UnsupportedAlgorithm)?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, p))
}

/// 派生最终用于 AEAD 的 32 字节密钥（master_key 派生后立即清零）
pub fn derive_enc_key(
    password: &[u8],
    salt: &[u8; 32],
    vault_id: &[u8; 16],
    params: &KdfParams,
) -> Result<Zeroizing<[u8; 32]>> {
    let mut master = Zeroizing::new([0u8; 32]);
    argon2(params)?
        .hash_password_into(password, salt, master.as_mut())
        .map_err(|_| VaultError::UnsupportedAlgorithm)?;

    let hk = Hkdf::<Sha256>::new(Some(vault_id), master.as_ref());
    let mut enc_key = Zeroizing::new([0u8; 32]);
    hk.expand(INFO, enc_key.as_mut())
        .map_err(|_| VaultError::UnsupportedAlgorithm)?;
    Ok(enc_key)
}

/// 用固定策略参数实测一次派生耗时（毫秒），仅用于日志/报告
pub fn measure_policy_ms(password: &[u8], salt: &[u8; 32], vault_id: &[u8; 16]) -> Result<u128> {
    let started = Instant::now();
    let _ = derive_enc_key(password, salt, vault_id, &KdfParams::POLICY)?;
    Ok(started.elapsed().as_millis())
}
