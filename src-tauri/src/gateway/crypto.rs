//! 本地密钥加密、虚拟 Key 生成与脱敏工具。
//!
//! - 上游渠道 API Key 使用 AES-256-GCM 加密后存入 SQLite，数据库不存明文；
//! - 主密钥（32 字节随机值）存放在应用数据目录下的 `gateway.key`（仅当前用户可读）；
//! - 本地虚拟 Key 格式为 `sk-tut-<32位随机十六进制>`，库内仅存 SHA-256 哈希。

use std::path::Path;
use std::sync::OnceLock;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::RngCore;
use sha2::{Digest, Sha256};

static MASTER_KEY: OnceLock<[u8; 32]> = OnceLock::new();

/// 初始化（或加载）32 字节本地主密钥。幂等调用，首次生效。
pub fn init_master_key(data_dir: &Path) -> Result<(), String> {
    if MASTER_KEY.get().is_some() {
        return Ok(());
    }
    let key_path = data_dir.join("gateway.key");
    let key = if key_path.is_file() {
        let raw = std::fs::read(&key_path).map_err(|e| format!("读取主密钥失败: {e}"))?;
        if raw.len() == 32 {
            let mut arr = [0u8; 32];
            arr.copy_from_slice(&raw);
            arr
        } else {
            generate_and_save_key(&key_path)?
        }
    } else {
        generate_and_save_key(&key_path)?
    };
    let _ = MASTER_KEY.set(key);
    Ok(())
}

fn generate_and_save_key(key_path: &Path) -> Result<[u8; 32], String> {
    let mut key = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut key);
    if let Some(parent) = key_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(key_path, &key).map_err(|e| format!("写入主密钥失败: {e}"))?;
    Ok(key)
}

fn master_key() -> [u8; 32] {
    *MASTER_KEY.get_or_init(|| {
        // 单元测试等未显式 init 场景下使用进程内临时随机密钥
        let mut key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key);
        key
    })
}

/// 加密明文 API Key，返回 `v1:<base64(nonce12 + ciphertext)>`。
pub fn encrypt_secret(plaintext: &str) -> Result<String, String> {
    let key = master_key();
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| format!("cipher init: {e}"))?;
    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ct = cipher
        .encrypt(nonce, plaintext.as_bytes())
        .map_err(|e| format!("加密失败: {e}"))?;
    let mut combined = Vec::with_capacity(12 + ct.len());
    combined.extend_from_slice(&nonce_bytes);
    combined.extend_from_slice(&ct);
    Ok(format!("v1:{}", B64.encode(combined)))
}

/// 解密 `v1:<base64>` 密文。
pub fn decrypt_secret(encoded: &str) -> Result<String, String> {
    let rest = encoded
        .strip_prefix("v1:")
        .ok_or_else(|| "未知的密文格式".to_string())?;
    let combined = B64
        .decode(rest)
        .map_err(|e| format!("密文 Base64 解码失败: {e}"))?;
    if combined.len() <= 12 {
        return Err("密文长度异常".to_string());
    }
    let (nonce_bytes, ct) = combined.split_at(12);
    let key = master_key();
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| format!("cipher init: {e}"))?;
    let pt = cipher
        .decrypt(Nonce::from_slice(nonce_bytes), ct)
        .map_err(|_| "解密失败（主密钥不匹配或数据损坏）".to_string())?;
    String::from_utf8(pt).map_err(|e| format!("明文 UTF-8 异常: {e}"))
}

/// 生成脱敏提示，如 `sk-1234...abcd`。
pub fn mask_secret(secret: &str) -> String {
    let s = secret.trim();
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let head: String = chars.iter().take(6).collect();
    let tail: String = chars.iter().rev().take(4).rev().collect();
    format!("{head}...{tail}")
}

/// 生成一把新的本地虚拟 Key（明文、SHA-256 哈希、展示前缀）。
pub fn generate_virtual_key() -> (String, String, String) {
    let mut bytes = [0u8; 18];
    rand::thread_rng().fill_bytes(&mut bytes);
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let plain = format!("sk-tut-{hex}");
    let hash = sha256_hex(&plain);
    let prefix = format!("sk-tut-{}...{}", &hex[..6], &hex[hex.len() - 4..]);
    (plain, hash, prefix)
}

/// 计算 SHA-256 十六进制摘要。
pub fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// 生成随机请求 ID（用于代理日志与去重）。
pub fn generate_request_id() -> String {
    let mut bytes = [0u8; 10];
    rand::thread_rng().fill_bytes(&mut bytes);
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("gw-{hex}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_decrypt_roundtrip() {
        let secret = "sk-deepseek-test-1234567890abcdef";
        let enc = encrypt_secret(secret).unwrap();
        assert!(enc.starts_with("v1:"));
        assert!(!enc.contains("deepseek"));
        let dec = decrypt_secret(&enc).unwrap();
        assert_eq!(dec, secret);
        assert_eq!(mask_secret(secret), "sk-dee...cdef");
    }

    #[test]
    fn virtual_key_format_and_hash() {
        let (plain, hash, prefix) = generate_virtual_key();
        assert!(plain.starts_with("sk-tut-"));
        assert_eq!(hash.len(), 64);
        assert_eq!(sha256_hex(&plain), hash);
        assert!(prefix.starts_with("sk-tut-"));
    }
}
