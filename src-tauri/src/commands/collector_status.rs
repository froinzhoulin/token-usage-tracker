use serde::Serialize;

/// 前端查询 collector 运行状态
#[derive(Serialize)]
pub struct CollectorStatus {
    pub port: u16,
    pub started: bool,
    pub error: Option<String>,
    pub base_url: String,
}

#[tauri::command]
pub fn collector_status(
    gw: tauri::State<'_, crate::gateway::GatewayManager>,
) -> CollectorStatus {
    let st = gw.status();
    CollectorStatus {
        port: st.port,
        started: st.running,
        error: st.error,
        base_url: st.base_url,
    }
}
