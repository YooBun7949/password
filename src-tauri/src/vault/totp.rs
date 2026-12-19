//! TOTP（RFC 6238）：解析 otpauth URI / 纯 Base32 密钥，并按当前时间取 6 位码。
//!
//! 只做纯计算，不联网、不落盘；密钥始终留在加密库内，日志不打印任何密钥内容。

use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Sha256, Sha512};
use zeroize::Zeroizing;

use crate::vault::model::{Totp, TotpAlgorithm};

type HmacSha256 = Hmac<Sha256>;
type HmacSha512 = Hmac<Sha512>;

pub const DEFAULT_PERIOD: u32 = 30;
pub const DEFAULT_DIGITS: u8 = 6;

/// 解析用户输入：完整 otpauth URI 或纯 Base32 密钥
pub fn parse_input(input: &str) -> Result<Totp, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("TOTP 密钥不能为空".to_string());
    }
    if text.to_ascii_lowercase().starts_with("otpauth://") {
        parse_uri(text)
    } else {
        let secret = normalize_base32(text)?;
        Ok(Totp {
            secret,
            digits: DEFAULT_DIGITS,
            period: DEFAULT_PERIOD,
            algorithm: TotpAlgorithm::Sha1,
            issuer: None,
            account: None,
        })
    }
}

fn normalize_base32(raw: &str) -> Result<String, String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '=')
        .collect::<String>()
        .to_ascii_uppercase();
    if cleaned.len() < 8 {
        return Err("TOTP 密钥太短，至少需要 8 位 Base32 字符".to_string());
    }
    if !cleaned
        .bytes()
        .all(|b| b.is_ascii_uppercase() || (b'2'..=b'7').contains(&b))
    {
        return Err("TOTP 密钥不是合法的 Base32 字符串".to_string());
    }
    Ok(cleaned)
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_uri(uri: &str) -> Result<Totp, String> {
    let lower = uri.to_ascii_lowercase();
    if !lower.starts_with("otpauth://totp/") {
        return Err("只支持 otpauth://totp/ 类型的 TOTP 链接".to_string());
    }
    let rest = &uri["otpauth://totp/".len()..];
    let (label_raw, query_raw) = match rest.split_once('?') {
        Some((label, query)) => (label, query),
        None => (rest, ""),
    };
    let label = percent_decode(label_raw);

    let mut secret = String::new();
    let mut issuer: Option<String> = None;
    let mut digits = DEFAULT_DIGITS;
    let mut period = DEFAULT_PERIOD;
    let mut algorithm = TotpAlgorithm::Sha1;

    for pair in query_raw.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = match pair.split_once('=') {
            Some((k, v)) => (k.to_ascii_lowercase(), percent_decode(v)),
            None => continue,
        };
        match key.as_str() {
            "secret" => secret = value,
            "issuer" => {
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    issuer = Some(trimmed.to_string());
                }
            }
            "digits" => {
                let parsed = value.trim().parse::<u8>().unwrap_or(DEFAULT_DIGITS as u8);
                digits = if (6..=8).contains(&parsed) {
                    parsed
                } else {
                    DEFAULT_DIGITS
                };
            }
            "period" => {
                let parsed = value.trim().parse::<u32>().unwrap_or(DEFAULT_PERIOD);
                period = if (10..=600).contains(&parsed) {
                    parsed
                } else {
                    DEFAULT_PERIOD
                };
            }
            "algorithm" => {
                algorithm = match value.trim().to_ascii_uppercase().as_str() {
                    "SHA256" => TotpAlgorithm::Sha256,
                    "SHA512" => TotpAlgorithm::Sha512,
                    _ => TotpAlgorithm::Sha1,
                }
            }
            _ => {}
        }
    }

    if secret.is_empty() {
        return Err("链接里缺少 secret 参数".to_string());
    }
    let secret = normalize_base32(&secret)?;

    // 标签形如 "GitHub:alice@example.com"
    let (label_issuer, account) = match label.split_once(':') {
        Some((left, right)) => (Some(left.trim().to_string()), Some(right.trim().to_string())),
        None => (None, Some(label.trim().to_string())),
    };
    let issuer = issuer.or_else(|| {
        label_issuer
            .clone()
            .filter(|value| !value.is_empty())
    });

    Ok(Totp {
        secret,
        digits,
        period,
        algorithm,
        issuer,
        account: account.filter(|value| !value.is_empty()),
    })
}

/// Base32（RFC 4648，无填充）解码
fn base32_decode(raw: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let cleaned: Vec<u8> = raw
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=' && *b != b'-')
        .map(|b| b.to_ascii_uppercase())
        .collect();

    let mut out = Zeroizing::new(Vec::with_capacity(cleaned.len() * 5 / 8));
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for byte in cleaned {
        let value = ALPHABET
            .iter()
            .position(|item| *item == byte)
            .ok_or_else(|| "TOTP 密钥不是合法的 Base32 字符串".to_string())?
            as u32;
        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    if out.len() < 8 {
        return Err("TOTP 密钥解码后长度不足".to_string());
    }
    Ok(out)
}

fn hmac_sha1(key: &[u8], message: &[u8]) -> Zeroizing<[u8; 20]> {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..20].copy_from_slice(sha1(key).as_ref());
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Zeroizing::new(Vec::with_capacity(64 + message.len()));
    let mut outer = Zeroizing::new(Vec::with_capacity(64 + 20));
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= block[i];
        opad[i] ^= block[i];
    }
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(message);
    let inner_hash = sha1(&inner);
    outer.extend_from_slice(&opad);
    outer.extend_from_slice(inner_hash.as_ref());
    sha1(&outer)
}

/// SHA-1（FIPS 180-1）。仅用于 TOTP 的 HMAC 运算，不用于任何口令或密钥派生。
fn sha1(data: &[u8]) -> Zeroizing<[u8; 20]> {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut message = Vec::with_capacity(data.len() + 72);
    message.extend_from_slice(data);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());

    for chunk in message.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut digest = Zeroizing::new([0u8; 20]);
    for (i, value) in h.iter().enumerate() {
        digest[i * 4..i * 4 + 4].copy_from_slice(&value.to_be_bytes());
    }
    digest
}

fn hmac_digest(totp: &Totp, key: &[u8], message: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    let digest = match totp.algorithm {
        TotpAlgorithm::Sha1 => return Ok(Zeroizing::new(hmac_sha1(key, message).to_vec())),
        TotpAlgorithm::Sha256 => {
            let mut mac = HmacSha256::new_from_slice(key).map_err(|_| "TOTP 计算失败".to_string())?;
            mac.update(message);
            mac.finalize().into_bytes().to_vec()
        }
        TotpAlgorithm::Sha512 => {
            let mut mac = HmacSha512::new_from_slice(key).map_err(|_| "TOTP 计算失败".to_string())?;
            mac.update(message);
            mac.finalize().into_bytes().to_vec()
        }
    };
    Ok(Zeroizing::new(digest))
}

/// 计算指定时间片（UNIX 秒）的动态码
pub fn code_at(totp: &Totp, unix_secs: u64) -> Result<String, String> {
    let key = base32_decode(&totp.secret)?;
    let period = if totp.period == 0 {
        DEFAULT_PERIOD
    } else {
        totp.period
    };
    let digits = if (6..=8).contains(&totp.digits) {
        totp.digits
    } else {
        DEFAULT_DIGITS
    };
    let counter = unix_secs / period as u64;
    let digest = hmac_digest(totp, key.as_slice(), &counter.to_be_bytes())?;
    let offset = (digest[digest.len() - 1] & 0x0f) as usize;
    let binary = ((digest[offset] as u32 & 0x7f) << 24)
        | ((digest[offset + 1] as u32) << 16)
        | ((digest[offset + 2] as u32) << 8)
        | (digest[offset + 3] as u32);
    let modulo = 10u32.pow(digits as u32);
    let value = binary % modulo;
    Ok(format!("{:0width$}", value, width = digits as usize))
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 当前码 + 当前时间片剩余秒数
pub fn now_code(totp: &Totp) -> Result<(String, u32), String> {
    let now = now_secs();
    let period = if totp.period == 0 {
        DEFAULT_PERIOD
    } else {
        totp.period
    };
    let code = code_at(totp, now)?;
    let remaining = period - (now % period as u64) as u32;
    Ok((code, remaining))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base32_encode(data: &[u8]) -> String {
        const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
        let mut out = String::new();
        let mut buffer: u32 = 0;
        let mut bits: u32 = 0;
        for byte in data {
            buffer = (buffer << 8) | *byte as u32;
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                out.push(ALPHABET[((buffer >> bits) & 0x1f) as usize] as char);
            }
        }
        if bits > 0 {
            out.push(ALPHABET[((buffer << (5 - bits)) & 0x1f) as usize] as char);
        }
        out
    }

    fn totp_for(secret: &[u8], algorithm: TotpAlgorithm) -> Totp {
        Totp {
            secret: base32_encode(secret),
            digits: 8,
            period: 30,
            algorithm,
            issuer: None,
            account: None,
        }
    }

    #[test]
    fn sha1_known_vector() {
        let digest = sha1(b"abc");
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn rfc6238_vectors() {
        let sha1 = totp_for(b"12345678901234567890", TotpAlgorithm::Sha1);
        for (time, expected) in [(59u64, "94287082"), (1111111109, "07081804"), (1234567890, "89005924")]
        {
            assert_eq!(code_at(&sha1, time).unwrap(), expected);
        }
        let sha256 = totp_for(b"12345678901234567890123456789012", TotpAlgorithm::Sha256);
        assert_eq!(code_at(&sha256, 59).unwrap(), "46119246");
        let sha512 = totp_for(
            b"1234567890123456789012345678901234567890123456789012345678901234",
            TotpAlgorithm::Sha512,
        );
        assert_eq!(code_at(&sha512, 59).unwrap(), "90693936");
    }

    #[test]
    fn parse_otpauth_uri() {
        let totp = parse_input(
            "otpauth://totp/GitHub:alice%40example.com?secret=JBSWY3DPEHPK3PXP&issuer=GitHub&period=60&digits=6",
        )
        .unwrap();
        assert_eq!(totp.secret, "JBSWY3DPEHPK3PXP");
        assert_eq!(totp.period, 60);
        assert_eq!(totp.issuer.as_deref(), Some("GitHub"));
        assert_eq!(totp.account.as_deref(), Some("alice@example.com"));
    }

    #[test]
    fn parse_plain_base32() {
        let totp = parse_input("jbsw y3dp ehpk 3pxp").unwrap();
        assert_eq!(totp.secret, "JBSWY3DPEHPK3PXP");
        assert_eq!(totp.digits, 6);
        assert_eq!(totp.period, 30);
    }
}
