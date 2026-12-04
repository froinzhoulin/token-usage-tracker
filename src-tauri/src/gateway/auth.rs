//! 混合鉴权模块：
//! - 优先识别本地签发的虚拟 Key (`sk-tut-...`)，验证启用状态并记录最近使用时间；
//! - 局域网监听模式 (`0.0.0.0`) 下强制要求有效虚拟 Key，拒绝匿名或未注册透传 Key；
//! - 本机回环 (`127.0.0.1`) 下若未携带虚拟 Key，允许透明透传客户端自带的上游 Key。

use axum::http::HeaderMap;
use rusqlite::Connection;

use super::store::{self, ProxyVirtualKey};

#[derive(Debug, Clone)]
pub enum AuthContext {
    /// 命中本地虚拟 Key（可关联来源/项目/独立限流与预算）
    VirtualKey(ProxyVirtualKey),
    /// 本地透明透传模式（携带客户端原始 Key，可能为 None）
    Passthrough(Option<String>),
}

impl AuthContext {
    pub fn virtual_key(&self) -> Option<&ProxyVirtualKey> {
        match self {
            AuthContext::VirtualKey(k) => Some(k),
            AuthContext::Passthrough(_) => None,
        }
    }

    pub fn client_raw_key(&self) -> Option<&str> {
        match self {
            AuthContext::VirtualKey(_) => None,
            AuthContext::Passthrough(k) => k.as_deref(),
        }
    }
}

/// 从请求头或查询参数中提取客户端传入的 API Key。
pub fn extract_client_token(headers: &HeaderMap, query: Option<&str>) -> Option<String> {
    if let Some(auth) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        let trimmed = auth.trim();
        if let Some(rest) = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
        {
            let tok = rest.trim();
            if !tok.is_empty() {
                return Some(tok.to_string());
            }
        } else if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    for name in ["x-api-key", "x-goog-api-key"] {
        if let Some(v) = headers.get(name).and_then(|v| v.to_str().ok()) {
            let tok = v.trim();
            if !tok.is_empty() {
                return Some(tok.to_string());
            }
        }
    }
    if let Some(q) = query {
        for pair in q.split('&') {
            if let Some(val) = pair.strip_prefix("key=") {
                let tok = val.trim();
                if !tok.is_empty() {
                    return Some(tok.to_string());
                }
            }
        }
    }
    None
}

/// 执行混合鉴权。返回 Ok(AuthContext) 或 Err((status_code, message))。
pub fn authenticate(
    conn: &Connection,
    bind_addr: &str,
    headers: &HeaderMap,
    query: Option<&str>,
) -> Result<AuthContext, (u16, String)> {
    let token = extract_client_token(headers, query);
    let is_lan = bind_addr.trim() == "0.0.0.0";

    if let Some(ref tok) = token {
        if tok.starts_with("sk-tut-") {
            let found = store::find_virtual_key_by_plain(conn, tok)
                .map_err(|e| (500, format!("鉴权查询失败: {e}")))?;
            return match found {
                Some(vk) if vk.enabled => {
                    store::touch_virtual_key_used(conn, vk.id);
                    Ok(AuthContext::VirtualKey(vk))
                }
                Some(_) => Err((403, "该本地虚拟 Key 已被禁用".into())),
                None => Err((401, "无效的本地虚拟 Key".into())),
            };
        }
    }

    if is_lan {
        return Err((
            401,
            "局域网共享模式已开启，必须使用有效的本地虚拟 Key（sk-tut-...）".into(),
        ));
    }

    Ok(AuthContext::Passthrough(token))
}
