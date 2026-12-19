//! Argon2id 主密码派生 + HKDF-SHA256 域分离。

use std::time::Instant;

use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::vault::{Result, VaultError};

/// 设计基线：64 MiB / 3 轮 / 4 线程（RFC 9106 第二推荐档）
pub const MIN_M_COST_KIB: u32 = 64 * 1024;
pub const MAX_M_COST_KIB: u32 = 256 * 1024;
pub const T_COST: u32 = 3;
pub const P_COST: u8 = 4;
/// 校准目标耗时（毫秒）
pub const TARGET_MS: u128 = 500;

const INFO: &[u8] = b"mvlt/v1/enc";

#[derive(Clone, Copy, Debug)]
pub struct KdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u8,
}

impl KdfParams {
    pub const BASELINE: Self = Self {
        m_cost_kib: MIN_M_COST_KIB,
        t_cost: T_COST,
        p_cost: P_COST,
    };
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

pub struct Calibration {
    pub params: KdfParams,
    /// 用最终参数实测的派生耗时（毫秒）
    pub measured_ms: u128,
}

/// 以 64 MiB/3/4 为基线实测一次，按线性比例调整 m_cost 至约 500ms。
/// m_cost 下限固定为设计基线 64 MiB（不会为了迁就慢机器降到不安全区间），上限 256 MiB。
pub fn calibrate(
    password: &[u8],
    salt: &[u8; 32],
    vault_id: &[u8; 16],
) -> Result<Calibration> {
    let started = Instant::now();
    let _ = derive_enc_key(password, salt, vault_id, &KdfParams::BASELINE)?;
    let base_ms = started.elapsed().as_millis().max(1);

    let scaled = (MIN_M_COST_KIB as u128)
        .saturating_mul(TARGET_MS)
        .checked_div(base_ms)
        .unwrap_or(MIN_M_COST_KIB as u128);
    let mut m = scaled.clamp(MIN_M_COST_KIB as u128, MAX_M_COST_KIB as u128) as u32;
    // 对齐到 1 MiB，避免出现奇怪的参数
    m = (m / 1024).max(1) * 1024;

    let params = KdfParams {
        m_cost_kib: m,
        t_cost: T_COST,
        p_cost: P_COST,
    };

    let started = Instant::now();
    let _ = derive_enc_key(password, salt, vault_id, &params)?;
    Ok(Calibration {
        params,
        measured_ms: started.elapsed().as_millis(),
    })
}
