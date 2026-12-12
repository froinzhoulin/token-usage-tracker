//! 反向代理网关 Tauri IPC 命令集合。

use tauri::State;

use crate::db::Db;
use crate::gateway::store::{
    self, ChannelHealthStat, CreatedVirtualKey, GatewayConfig, GatewayMetrics, ProxyChannel,
    ProxyChannelInput, ProxyGroup, ProxyGroupInput, ProxyRequestLog, ProxyRoute, ProxyRouteInput,
    ProxyVirtualKey, ProxyVirtualKeyInput,
};
use crate::gateway::{ChannelBalanceResult, ChannelPingResult, GatewayManager, GatewayStatus};

#[tauri::command]
pub fn gateway_status(gw: State<'_, GatewayManager>) -> GatewayStatus {
    gw.status()
}

#[tauri::command]
pub fn gateway_get_config(db: State<'_, Db>) -> Result<GatewayConfig, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    Ok(store::load_config(&conn))
}

#[tauri::command]
pub fn gateway_save_config(
    db: State<'_, Db>,
    gw: State<'_, GatewayManager>,
    config: GatewayConfig,
) -> Result<GatewayStatus, String> {
    {
        let conn = db.lock().map_err(|e| e.to_string())?;
        store::save_config(&conn, &config)?;
    }
    gw.reload()
}

#[tauri::command]
pub fn gateway_reload(gw: State<'_, GatewayManager>) -> Result<GatewayStatus, String> {
    gw.reload()
}

#[tauri::command]
pub fn gateway_metrics(db: State<'_, Db>) -> Result<GatewayMetrics, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::metrics_24h(&conn)
}

#[tauri::command]
pub fn gateway_channel_health(
    db: State<'_, Db>,
    hours: Option<i64>,
) -> Result<Vec<ChannelHealthStat>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::channel_health_stats(&conn, hours.unwrap_or(24))
}

// --- 上游渠道 ---

#[tauri::command]
pub fn gateway_list_channels(db: State<'_, Db>) -> Result<Vec<ProxyChannel>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::list_channels(&conn)
}

#[tauri::command]
pub fn gateway_upsert_channel(
    db: State<'_, Db>,
    input: ProxyChannelInput,
) -> Result<ProxyChannel, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::upsert_channel(&conn, input)
}

#[tauri::command]
pub fn gateway_delete_channel(db: State<'_, Db>, id: i64) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::delete_channel(&conn, id)
}

#[tauri::command]
pub async fn gateway_ping_channel(
    gw: State<'_, GatewayManager>,
    id: i64,
) -> Result<ChannelPingResult, String> {
    gw.ping_channel_async(id).await
}

#[tauri::command]
pub async fn gateway_check_balance(
    gw: State<'_, GatewayManager>,
    id: i64,
) -> Result<ChannelBalanceResult, String> {
    gw.check_channel_balance_async(id).await
}

// --- 路由规则 ---

#[tauri::command]
pub fn gateway_list_routes(db: State<'_, Db>) -> Result<Vec<ProxyRoute>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::list_routes(&conn)
}

#[tauri::command]
pub fn gateway_upsert_route(
    db: State<'_, Db>,
    input: ProxyRouteInput,
) -> Result<ProxyRoute, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::upsert_route(&conn, input)
}

#[tauri::command]
pub fn gateway_delete_route(db: State<'_, Db>, id: i64) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::delete_route(&conn, id)
}

// --- 路由组 ---

#[tauri::command]
pub fn gateway_list_groups(db: State<'_, Db>) -> Result<Vec<ProxyGroup>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::list_groups(&conn)
}

#[tauri::command]
pub fn gateway_upsert_group(db: State<'_, Db>, input: ProxyGroupInput) -> Result<ProxyGroup, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::upsert_group(&conn, input)
}

#[tauri::command]
pub fn gateway_delete_group(db: State<'_, Db>, id: i64) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::delete_group(&conn, id)
}

/// 只拉取上游模型列表，不写库 —— 供「导入模型」界面勾选用。
#[tauri::command]
pub async fn gateway_fetch_channel_models(
    gw: State<'_, GatewayManager>,
    id: i64,
) -> Result<ChannelPingResult, String> {
    gw.fetch_channel_models_async(id).await
}

// --- 虚拟 Key ---

#[tauri::command]
pub fn gateway_list_virtual_keys(db: State<'_, Db>) -> Result<Vec<ProxyVirtualKey>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::list_virtual_keys(&conn)
}

#[tauri::command]
pub fn gateway_create_virtual_key(
    db: State<'_, Db>,
    input: ProxyVirtualKeyInput,
) -> Result<CreatedVirtualKey, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::create_virtual_key(&conn, input)
}

#[tauri::command]
pub fn gateway_update_virtual_key(
    db: State<'_, Db>,
    input: ProxyVirtualKeyInput,
) -> Result<ProxyVirtualKey, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::update_virtual_key(&conn, input)
}

#[tauri::command]
pub fn gateway_delete_virtual_key(db: State<'_, Db>, id: i64) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::delete_virtual_key(&conn, id)
}

// --- 实时请求日志 ---

#[tauri::command]
pub fn gateway_list_logs(
    db: State<'_, Db>,
    limit: Option<i64>,
    status_filter: Option<String>,
    channel_id: Option<i64>,
) -> Result<Vec<ProxyRequestLog>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::list_request_logs(
        &conn,
        limit.unwrap_or(100),
        status_filter.as_deref(),
        channel_id,
        false,
    )
}

#[tauri::command]
pub fn gateway_get_log_detail(
    db: State<'_, Db>,
    id: i64,
) -> Result<Option<ProxyRequestLog>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::get_request_log_detail(&conn, id)
}

#[tauri::command]
pub fn gateway_clear_logs(db: State<'_, Db>) -> Result<usize, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    store::clear_request_logs(&conn)
}
