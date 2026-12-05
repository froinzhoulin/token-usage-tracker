use serde::Deserialize;
use tauri::State;

use crate::db::Db;
use crate::domain::price::{self, ModelPriceView};

#[tauri::command]
pub fn list_prices(db: State<'_, Db>) -> Result<Vec<ModelPriceView>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    price::list_all(&conn).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
pub struct CustomPrice {
    pub provider_code: String,
    pub provider_name: String,
    pub model_name: String,
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    pub cached_input_per_mtok: Option<f64>,
}

#[tauri::command]
pub fn upsert_custom_price(db: State<'_, Db>, p: CustomPrice) -> Result<i64, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    price::upsert_custom(
        &conn,
        &p.provider_code,
        &p.provider_name,
        &p.model_name,
        p.input_per_mtok,
        p.output_per_mtok,
        p.cached_input_per_mtok,
    )
    .map_err(|e| e.to_string())
}

/// 为缺失费用(computed 缺失)的记录批量重算, 返回更新条数。
#[tauri::command]
pub fn recompute_missing_costs(db: State<'_, Db>) -> Result<i64, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    crate::domain::records::recompute_missing(&conn).map_err(|e| e.to_string())
}

/// 从远程 JSON URL 手动同步最新模型价格表（离线优先，仅用户点击触发）。
/// 支持两种 JSON 格式：直接数组 `[{...}]` 或 `{ "prices": [{...}] }`。
#[tauri::command]
pub async fn sync_prices_from_url(db: State<'_, Db>, url: String) -> Result<i64, String> {
    let trimmed = url.trim().to_string();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err("价格源 URL 必须以 http:// 或 https:// 开头".into());
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(&trimmed)
        .header("User-Agent", format!("token-usage-tracker/{}", env!("CARGO_PKG_VERSION")))
        .send()
        .await
        .map_err(|e| format!("拉取价格源失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("价格源返回 HTTP {}", resp.status().as_u16()));
    }
    let body = resp.text().await.map_err(|e| format!("读取响应失败: {e}"))?;
    let val: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("价格源 JSON 解析失败: {e}"))?;
    let arr = val
        .as_array()
        .or_else(|| val.get("prices").and_then(|v| v.as_array()))
        .ok_or_else(|| "JSON 顶层需为数组或包含 prices 数组".to_string())?;

    let mut parsed = Vec::new();
    for item in arr {
        if let Ok(cp) = serde_json::from_value::<CustomPrice>(item.clone()) {
            if !cp.model_name.trim().is_empty()
                && cp.input_per_mtok.is_finite()
                && cp.output_per_mtok.is_finite()
            {
                parsed.push(cp);
            }
        }
    }
    if parsed.is_empty() {
        return Err("未在价格源中找到任何有效价格条目".into());
    }

    let conn = db.lock().map_err(|e| e.to_string())?;
    let mut updated = 0i64;
    for cp in parsed {
        let p_code = if cp.provider_code.trim().is_empty() {
            "custom"
        } else {
            cp.provider_code.trim()
        };
        let p_name = if cp.provider_name.trim().is_empty() {
            p_code
        } else {
            cp.provider_name.trim()
        };
        price::upsert_custom(
            &conn,
            p_code,
            p_name,
            cp.model_name.trim(),
            cp.input_per_mtok,
            cp.output_per_mtok,
            cp.cached_input_per_mtok,
        )
        .map_err(|e| e.to_string())?;
        updated += 1;
    }
    Ok(updated)
}
