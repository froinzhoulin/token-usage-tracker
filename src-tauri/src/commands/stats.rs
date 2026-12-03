use serde::{Deserialize, Serialize};
use tauri::State;

use crate::db::Db;
use crate::domain::records::RecordFilter;
use crate::domain::stats::{
    self, CostSourceBucket, DistBucket, FlowLink, Overview, SessionStat, SessionTurnPoint,
    TrendPoint,
};

#[tauri::command]
pub fn usage_overview(db: State<'_, Db>, filter: RecordFilter) -> Result<Overview, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    stats::overview(&conn, &filter).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn usage_trend(db: State<'_, Db>, filter: RecordFilter) -> Result<Vec<TrendPoint>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    stats::trend(&conn, &filter).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
pub struct DistQuery {
    #[serde(flatten)]
    pub filter: RecordFilter,
    pub dimension: String,
    pub limit: Option<i64>,
}

#[tauri::command]
pub fn usage_distribution(db: State<'_, Db>, q: DistQuery) -> Result<Vec<DistBucket>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    stats::distribution(&conn, &q.filter, &q.dimension, q.limit.unwrap_or(10))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn known_models(db: State<'_, Db>) -> Result<Vec<String>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    stats::known_models(&conn).map_err(|e| e.to_string())
}

/// 汇总返回(看板一次拉全: overview + trend + distributions)
#[derive(Debug, Serialize)]
pub struct DashboardData {
    pub overview: Overview,
    pub trend: Vec<TrendPoint>,
    pub by_model: Vec<DistBucket>,
    pub by_provider: Vec<DistBucket>,
    pub by_project: Vec<DistBucket>,
    /// 按采集来源(软件)拆分: dsh / claude_code / proxy / collector / manual
    pub by_source: Vec<DistBucket>,
    /// 历史全部来源(不限日期)。标签栏据此始终完整展示, 避免跨天后
    /// "今日"无数据的软件连标签一起消失。
    pub sources_all: Vec<String>,
    pub known_models: Vec<String>,
    pub known_projects: Vec<String>,
}

#[tauri::command]
pub fn dashboard(db: State<'_, Db>, filter: RecordFilter) -> Result<DashboardData, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    Ok(DashboardData {
        overview: stats::overview(&conn, &filter).map_err(|e| e.to_string())?,
        trend: stats::trend(&conn, &filter).map_err(|e| e.to_string())?,
        by_model: stats::distribution(&conn, &filter, "model_name", 30)
            .map_err(|e| e.to_string())?,
        by_provider: stats::distribution(&conn, &filter, "provider_code", 30)
            .map_err(|e| e.to_string())?,
        by_project: stats::distribution(&conn, &filter, "project", 30)
            .map_err(|e| e.to_string())?,
        by_source: stats::source_breakdown(&conn, &filter).map_err(|e| e.to_string())?,
        sources_all: stats::all_sources(&conn).map_err(|e| e.to_string())?,
        known_models: stats::known_models(&conn).map_err(|e| e.to_string())?,
        known_projects: stats::known_projects(&conn).map_err(|e| e.to_string())?,
    })
}

/// 深度分析聚合包(环比、上周期趋势、缓存省钱、口径构成、流向桑基、高耗会话)
#[derive(Debug, Serialize)]
pub struct AnalyticsInsights {
    pub previous_overview: Option<Overview>,
    pub previous_trend: Vec<TrendPoint>,
    pub cache_savings_usd: f64,
    pub cost_sources: Vec<CostSourceBucket>,
    pub flow_links: Vec<FlowLink>,
    pub top_sessions: Vec<SessionStat>,
}

#[tauri::command]
pub fn analytics_insights(
    db: State<'_, Db>,
    filter: RecordFilter,
) -> Result<AnalyticsInsights, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    Ok(AnalyticsInsights {
        previous_overview: stats::previous_period_overview(&conn, &filter)
            .map_err(|e| e.to_string())?,
        previous_trend: stats::previous_period_trend(&conn, &filter).map_err(|e| e.to_string())?,
        cache_savings_usd: stats::cache_savings_usd(&conn, &filter).map_err(|e| e.to_string())?,
        cost_sources: stats::cost_source_breakdown(&conn, &filter).map_err(|e| e.to_string())?,
        flow_links: stats::flow_links(&conn, &filter, 40).map_err(|e| e.to_string())?,
        top_sessions: stats::top_sessions(&conn, &filter, 20).map_err(|e| e.to_string())?,
    })
}

#[tauri::command]
pub fn session_timeline(
    db: State<'_, Db>,
    session_id: String,
    source: Option<String>,
) -> Result<Vec<SessionTurnPoint>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    stats::session_timeline(&conn, &session_id, source.as_deref()).map_err(|e| e.to_string())
}

/// 今日小时级用量(自动检测关注"今天 0-23 点"曲线)
#[tauri::command]
pub fn usage_hourly_trend(
    db: State<'_, Db>,
    filter: RecordFilter,
) -> Result<Vec<stats::HourTrendPoint>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    stats::hourly_trend(&conn, &filter).map_err(|e| e.to_string())
}
