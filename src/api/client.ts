/**
 * Tauri IPC 封装 + 与 Rust 命令类型镜像。
 * 浏览器(vite dev)下自动降级 mock, 便于独立调试 UI。
 */

import { invoke } from '@tauri-apps/api/core'
import { open, save } from '@tauri-apps/plugin-dialog'

// ---------------- 基础类型 ----------------

export interface HealthInfo {
  app_version: string
  db_path: string | null
  db_ready: boolean
  db_version: number
  message: string
}

export interface RecordFilter {
  from?: string
  to?: string
  /** 采集来源(软件): dsh | claude_code | codex | workbuddy | hermes | mimo | zcode | proxy | collector | manual */
  source?: string
  provider_code?: string
  model_name?: string
  project?: string
  tag?: string
  session_keyword?: string
}

export interface UsageRecord {
  id: number
  recorded_at: string
  source: string
  provider_code: string | null
  model_name: string | null
  session_id: string | null
  request_id: string | null
  prompt_tokens: number | null
  completion_tokens: number | null
  cached_tokens: number | null
  total_tokens: number | null
  cost_usd: number | null
  cost_source: string | null
  project: string | null
  tags: string | null
  note: string | null
}

export interface NewRecord {
  recorded_at: string
  source: string
  provider_code?: string | null
  model_name?: string | null
  session_id?: string | null
  request_id?: string | null
  prompt_tokens?: number | null
  completion_tokens?: number | null
  cached_tokens?: number | null
  cost_usd?: number | null
  cost_source?: string | null
  project?: string | null
  tags?: string[] | null
  note?: string | null
}

export interface RecordPatch {
  recorded_at?: string
  provider_code?: string | null
  model_name?: string | null
  session_id?: string | null
  project?: string | null
  tags?: string[] | null
  note?: string | null
  prompt_tokens?: number | null
  completion_tokens?: number | null
  cached_tokens?: number | null
  cost_usd?: number | null
  recompute_cost: boolean
}

export interface PageResult {
  rows: UsageRecord[]
  total: number
  page: number
  page_size: number
}

export interface Overview {
  record_count: number
  prompt_tokens: number
  completion_tokens: number
  cached_tokens: number
  total_tokens: number
  cost_usd: number | null
  day_count: number
  model_count: number
  provider_count: number
}

export interface TrendPoint {
  day: string
  prompt_tokens: number
  completion_tokens: number
  cached_tokens: number
  total_tokens: number
  cost_usd: number | null
  record_count: number
}

export interface HourTrendPoint {
  hour: string // 2026-09-08T14
  total_tokens: number
  cost_usd: number | null
  record_count: number
}

export interface DistBucket {
  key: string
  prompt_tokens: number
  completion_tokens: number
  cached_tokens: number
  total_tokens: number
  cost_usd: number | null
  record_count: number
}

export interface DashboardData {
  overview: Overview
  trend: TrendPoint[]
  by_model: DistBucket[]
  by_provider: DistBucket[]
  by_project: DistBucket[]
  /** 按采集来源(软件)拆分; 忽略 filter.source 自身, 便于标签栏显示各家用量 */
  by_source: DistBucket[]
  /** 历史全部来源(不限日期); 标签栏据此保持完整, 不随时间段变化 */
  sources_all: string[]
  known_models: string[]
  known_projects: string[]
}

export interface CostSourceBucket {
  cost_source: string
  record_count: number
  total_tokens: number
  cost_usd: number | null
}

export interface FlowLink {
  source_app: string
  provider: string
  model: string
  total_tokens: number
  cost_usd: number | null
  record_count: number
}

export interface SessionStat {
  session_id: string
  source: string
  model_name: string
  project: string
  turns: number
  prompt_tokens: number
  completion_tokens: number
  cached_tokens: number
  total_tokens: number
  max_single_prompt: number
  cost_usd: number | null
  first_at: string
  last_at: string
}

export interface SessionTurnPoint {
  step: number
  recorded_at: string
  model_name: string
  prompt_tokens: number
  completion_tokens: number
  cached_tokens: number
  cost_usd: number | null
}

export interface AnalyticsInsights {
  previous_overview: Overview | null
  previous_trend: TrendPoint[]
  cache_savings_usd: number
  cost_sources: CostSourceBucket[]
  flow_links: FlowLink[]
  top_sessions: SessionStat[]
}

export interface ModelPrice {
  model_id: number
  provider_code: string
  provider_name: string
  model_name: string
  input_per_mtok: number
  output_per_mtok: number
  cached_input_per_mtok: number | null
  source: string
}

export interface SettingsView {
  display_currency: string
  usd_cny_rate: number
  collector_upstream: string
  /** Hermes Agent 数据目录; 留空 = 自动探测(含运行中的免安装版) */
  hermes_home: string
  /** 月度预算(USD 口径; null = 未设置) */
  monthly_budget_usd: number | null
  /** 日预算(USD 口径; null = 未设置) */
  daily_budget_usd: number | null
  /** 界面主题: system | light | dark */
  theme: 'system' | 'light' | 'dark'
  /** 关闭窗口时最小化到系统托盘（默认 true） */
  close_to_tray?: boolean
  /** 开机自动启动（用户自主开启，默认 false） */
  autostart_enabled?: boolean
  /** 开启预算/Failover 桌面通知预警（默认 true） */
  notify_enabled?: boolean
}

export interface CsvPreview {
  headers: string[]
  sample_rows: string[][]
  total_preview_rows: number
}

export interface ImportResult {
  total_rows: number
  ok_rows: number
  failed_rows: number
  skipped_rows: number
  batch_id: number | null
  errors: string[]
}

export interface ColumnMapping {
  map: Record<string, string>
  batch_source?: string | null
}

export interface ExportPayload {
  file_name: string
  content: string
  rows: number
}

// ---------------- 环境判断与调用底座 ----------------

export const inTauri = (): boolean =>
  typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window

/** invoke 的浏览器降级包装: browser 模式直接返回 mock 值 */
async function call<R>(cmd: string, args: unknown, mock: () => R): Promise<R> {
  if (!inTauri()) {
    console.info(`[mock] ${cmd}`, args)
    return mock()
  }
  return invoke<R>(cmd, args as never)
}

// ---------------- 命令封装 ----------------

export const getHealth = (): Promise<HealthInfo> =>
  call('health', {}, () => ({
    app_version: `${__APP_VERSION__} (browser preview)`,
    db_path: null,
    db_ready: false,
    db_version: 0,
    message: 'Browser preview: Tauri backend not connected',
  }))

export interface CollectorStatusInfo {
  port: number
  started: boolean
  error: string | null
  base_url: string
}

export const collectorStatus = (): Promise<CollectorStatusInfo> =>
  call('collector_status', {}, () => ({
    port: 8765,
    started: false,
    error: null,
    base_url: 'http://127.0.0.1:8765',
  }))

export interface ClaudeCodeWatcherInfo {
  claude_home: string
  started: boolean
  error: string | null
}

export interface CodexWatcherInfo {
  codex_home: string
  started: boolean
  error: string | null
}

export interface WorkBuddyWatcherInfo {
  workbuddy_home: string
  started: boolean
  error: string | null
}

export interface HermesWatcherInfo {
  hermes_home: string
  /** 主库路径(多 profile 时还会扫描 profiles/<name>/state.db) */
  state_db: string
  started: boolean
  error: string | null
}

export interface MimoWatcherInfo {
  mimo_home: string
  db_path: string
  started: boolean
  error: string | null
}

export interface ZcodeWatcherInfo {
  zcode_home: string
  db_path: string
  started: boolean
  error: string | null
}

export interface DoubaoWatcherInfo {
  doubao_home: string
  desktop_detected: boolean
  agent_sessions: number
  started: boolean
  mode: string
  error: string | null
}

export const doubaoStatus = (): Promise<DoubaoWatcherInfo> =>
  call('doubao_status', {}, () => ({
    doubao_home: '',
    desktop_detected: false,
    agent_sessions: 0,
    started: false,
    mode: 'none',
    error: 'Browser preview: Tauri backend not connected',
  }))

export interface AntigravityWatcherInfo {
  home: string
  transcript_count: number
  started: boolean
  error: string | null
}

export interface IdeWatcherInfo {
  home: string
  db_path: string
  started: boolean
  error: string | null
}

export const antigravityStatus = (): Promise<AntigravityWatcherInfo> =>
  call('antigravity_status', {}, () => ({
    home: '',
    transcript_count: 0,
    started: false,
    error: 'Browser preview: Tauri backend not connected',
  }))

export const qoderStatus = (): Promise<IdeWatcherInfo> =>
  call('qoder_status', {}, () => ({
    home: '',
    db_path: '',
    started: false,
    error: 'Browser preview: Tauri backend not connected',
  }))

export const traeStatus = (): Promise<IdeWatcherInfo> =>
  call('trae_status', {}, () => ({
    home: '',
    db_path: '',
    started: false,
    error: 'Browser preview: Tauri backend not connected',
  }))

export const cursorStatus = (): Promise<IdeWatcherInfo> =>
  call('cursor_status', {}, () => ({
    home: '',
    db_path: '',
    started: false,
    error: 'Browser preview: Tauri backend not connected',
  }))

export const mimoStatus = (): Promise<MimoWatcherInfo> =>
  call('mimo_status', {}, () => ({
    mimo_home: '',
    db_path: '',
    started: false,
    error: 'Browser preview: Tauri backend not connected',
  }))

export const zcodeStatus = (): Promise<ZcodeWatcherInfo> =>
  call('zcode_status', {}, () => ({
    zcode_home: '',
    db_path: '',
    started: false,
    error: 'Browser preview: Tauri backend not connected',
  }))

export const hermesStatus = (): Promise<HermesWatcherInfo> =>
  call('hermes_status', {}, () => ({
    hermes_home: '',
    state_db: '',
    started: false,
    error: 'Browser preview: Tauri backend not connected',
  }))

export const workbuddyStatus = (): Promise<WorkBuddyWatcherInfo> =>
  call('workbuddy_status', {}, () => ({
    workbuddy_home: '',
    started: false,
    error: 'Browser preview: Tauri backend not connected',
  }))

export const codexStatus = (): Promise<CodexWatcherInfo> =>
  call('codex_status', {}, () => ({
    codex_home: '',
    started: false,
    error: 'Browser preview: Tauri backend not connected',
  }))

export const claudeCodeStatus = (): Promise<ClaudeCodeWatcherInfo> =>
  call('claude_code_status', {}, () => ({
    claude_home: '',
    started: false,
    error: 'Browser preview: Tauri backend not connected',
  }))

export const listRecords = (
  filter: RecordFilter,
  page: number,
  pageSize: number,
): Promise<PageResult> =>
  call(
    'list_records',
    // 后端 PageQuery 用 #[serde(flatten)] 承接 RecordFilter: 过滤字段必须平铺在 q 顶层。
    // 若包成 { q: { filter, ... } }, serde 会把嵌套的 filter 当未知字段静默丢弃(筛选失效)。
    { q: { ...filter, page, page_size: pageSize } },
    () => ({ rows: [], total: 0, page, page_size: pageSize }),
  )

export const addRecord = (rec: NewRecord): Promise<number> =>
  call('add_record', { rec }, () => 1)

export const updateRecord = (id: number, patch: RecordPatch): Promise<boolean> =>
  call('update_record', { id, patch }, () => true)

export const deleteRecord = (id: number): Promise<boolean> =>
  call('delete_record', { id }, () => true)

export const getDashboard = (filter: RecordFilter): Promise<DashboardData> =>
  call('dashboard', { filter }, () => emptyDashboard())

export const getAnalyticsInsights = (filter: RecordFilter): Promise<AnalyticsInsights> =>
  call('analytics_insights', { filter }, () => emptyAnalyticsInsights())

export const getSessionTimeline = (
  session_id: string,
  source?: string | null,
): Promise<SessionTurnPoint[]> =>
  call('session_timeline', { sessionId: session_id, source: source ?? null }, () => [])

export const getDailyTrend = (filter: RecordFilter): Promise<TrendPoint[]> =>
  call('usage_trend', { filter }, () => [])

export const getHourlyTrend = (filter: RecordFilter): Promise<HourTrendPoint[]> =>
  call('usage_hourly_trend', { filter }, () => [])

const emptyDashboard = (): DashboardData => ({
  overview: {
    record_count: 0,
    prompt_tokens: 0,
    completion_tokens: 0,
    cached_tokens: 0,
    total_tokens: 0,
    cost_usd: null,
    day_count: 0,
    model_count: 0,
    provider_count: 0,
  },
  trend: [],
  by_model: [],
  by_provider: [],
  by_project: [],
  by_source: [],
  sources_all: [],
  known_models: [],
  known_projects: [],
})

const emptyAnalyticsInsights = (): AnalyticsInsights => ({
  previous_overview: null,
  previous_trend: [],
  cache_savings_usd: 0,
  cost_sources: [],
  flow_links: [],
  top_sessions: [],
})

export const listPrices = (): Promise<ModelPrice[]> =>
  call('list_prices', {}, () => [])

export const upsertCustomPrice = (p: {
  provider_code: string
  provider_name: string
  model_name: string
  input_per_mtok: number
  output_per_mtok: number
  cached_input_per_mtok?: number | null
}): Promise<number> => call('upsert_custom_price', { p }, () => 1)

export const recomputeMissingCosts = (): Promise<number> =>
  call('recompute_missing_costs', {}, () => 0)

export const getSettings = (): Promise<SettingsView> =>
  call('get_settings', {}, () => ({
    display_currency: 'CNY',
    usd_cny_rate: 7.1,
    collector_upstream: 'https://api.deepseek.com',
    hermes_home: '',
    monthly_budget_usd: null,
    daily_budget_usd: null,
    theme: 'system',
    close_to_tray: true,
    autostart_enabled: false,
    notify_enabled: true,
  }))

export const setSettings = (s: SettingsView): Promise<void> =>
  call('set_settings', { s }, () => undefined)

export const sendTestNotification = (): Promise<void> =>
  call('send_test_notification', {}, () => undefined)

export interface UpdateCheckResult {
  current_version: string
  latest_version: string | null
  has_update: boolean
  release_url: string | null
  notes: string | null
  message: string
}

export const checkAppUpdate = (repo: string): Promise<UpdateCheckResult> =>
  call('check_app_update', { repo }, () => ({
    current_version: __APP_VERSION__,
    latest_version: null,
    has_update: false,
    release_url: null,
    notes: null,
    message: '浏览器预览模式',
  }))

export const syncPricesFromUrl = (url: string): Promise<number> =>
  call('sync_prices_from_url', { url }, () => 0)

export interface AgentConfigStatus {
  target: string
  label: string
  path: string
  exists: boolean
  has_backup: boolean
  /** 当前配置里的模型名（未接入网关时为空） */
  model: string | null
  /** 当前 Base URL 是否指向本机网关 */
  connected: boolean
  base_url: string | null
}

export interface AgentApplyInput {
  target: 'claude_code' | 'codex' | 'opencode' | 'hermes'
  base_url: string
  api_key: string
  model: string
}

export interface AgentApplyResult {
  target: string
  path: string
  backup_path: string | null
  message: string
}

export const agentConfigStatus = (): Promise<AgentConfigStatus[]> =>
  call('agent_config_status', {}, () => [])

export const agentApplyConfig = (input: AgentApplyInput): Promise<AgentApplyResult> =>
  call('agent_apply_config', { input }, () => {
    throw new Error('preview mode')
  })

export const agentRollbackConfig = (target: string): Promise<string> =>
  call('agent_rollback_config', { target }, () => 'preview mode')

/** 只改模型，不动 Key 与 Base URL —— 用于「点一下就换模型」 */
export const agentSetModel = (target: string, model: string): Promise<string> =>
  call('agent_set_model', { target, model }, () => 'preview mode')

export const previewCsv = (path: string, limit = 15): Promise<CsvPreview> =>
  call('preview_csv', { path, limit }, () => ({
    headers: [],
    sample_rows: [],
    total_preview_rows: 0,
  }))

export const importCsv = (
  path: string,
  mapping: ColumnMapping,
  file_name: string,
): Promise<ImportResult> =>
  // Tauri 命令默认按 camelCase 取参(见 tauri-macros ArgumentCase::Camel),
  // 后端形参 file_name 对应的 key 是 fileName, 传 snake_case 会报 missing required key。
  call('import_csv', { path, mapping, fileName: file_name }, () => ({
    total_rows: 0,
    ok_rows: 0,
    failed_rows: 0,
    skipped_rows: 0,
    batch_id: null,
    errors: [],
  }))

export const exportData = (
  filter: RecordFilter,
  format: 'csv' | 'json',
): Promise<ExportPayload> =>
  call('export_data', { q: { filter, format } }, () => ({
    file_name: `export.${format}`,
    content: '',
    rows: 0,
  }))

export const writeTextFile = (path: string, content: string): Promise<void> =>
  call('write_text_file', { path, content }, () => undefined)

export const writeBinaryFile = (path: string, bytes: number[]): Promise<void> =>
  call('write_binary_file', { path, bytes }, () => undefined)

export const backupDb = (dest: string): Promise<void> =>
  call('backup_db', { destPath: dest }, () => undefined)

export const restoreDb = (src: string): Promise<number> =>
  call('restore_db', { srcPath: src }, () => 0)

// ---------------- 文件对话框封装 ----------------

export async function pickImportFile(): Promise<string | null> {
  if (!inTauri()) {
    throw new Error('浏览器预览模式不支持选择本地文件，请运行 tauri dev')
  }
  const picked = await open({
    multiple: false,
    directory: false,
    filters: [
      { name: '数据文件', extensions: ['csv', 'json', 'ndjson', 'txt'] },
      { name: '所有文件', extensions: ['*'] },
    ],
  })
  return typeof picked === 'string' ? picked : null
}

export async function pickSavePath(
  defaultName: string,
  extensions: string[],
): Promise<string | null> {
  if (!inTauri()) {
    throw new Error('浏览器预览模式不支持保存本地文件，请运行 tauri dev')
  }
  const picked = await save({
    defaultPath: defaultName,
    filters: [
      { name: '导出文件', extensions },
      { name: '所有文件', extensions: ['*'] },
    ],
  })
  return typeof picked === 'string' ? picked : null
}

export async function pickOpenPath(
  extensions: string[],
  label = '选择文件',
): Promise<string | null> {
  if (!inTauri()) {
    throw new Error('浏览器预览模式不支持选择本地文件，请运行 tauri dev')
  }
  const picked = await open({
    multiple: false,
    directory: false,
    filters: [{ name: label, extensions }, { name: '所有文件', extensions: ['*'] }],
  })
  return typeof picked === 'string' ? picked : null
}

/** 选择目录(如 Hermes 数据目录)。 */
export async function pickDirectory(title = '选择目录'): Promise<string | null> {
  if (!inTauri()) {
    throw new Error('浏览器预览模式不支持选择本地文件，请运行 tauri dev')
  }
  const picked = await open({ multiple: false, directory: true, title })
  return typeof picked === 'string' ? picked : null
}

// ---------------- v2.0 反向代理网关类型与 IPC ----------------

export type GatewayProtocol = 'openai' | 'anthropic' | 'gemini'

export interface GatewayStatusInfo {
  running: boolean
  enabled: boolean
  bind_addr: string
  port: number
  base_url: string
  error: string | null
}

export interface GatewayConfigView {
  enabled: boolean
  port: number
  bind_addr: string
  capture_payload: boolean
  log_retention_days: number
  log_max_rows: number
  global_rpm: number
  budget_action: 'warn' | 'block' | string
  collector_upstream: string
}

export interface GatewayMetricsInfo {
  total_requests_24h: number
  success_requests_24h: number
  error_requests_24h: number
  avg_ttft_ms_24h: number | null
  avg_total_ms_24h: number | null
  total_tokens_24h: number
  total_cost_usd_24h: number
}

export interface ProxyChannel {
  id: number
  name: string
  slug: string
  protocol: GatewayProtocol | string
  base_url: string
  has_api_key: boolean
  key_hint: string | null
  provider_code: string | null
  priority: number
  weight: number
  enabled: boolean
  timeout_secs: number
  extra_headers_json: string | null
  models: string[]
  created_at: string
  updated_at: string
}

export interface ProxyChannelInput {
  id?: number | null
  name: string
  slug: string
  protocol: GatewayProtocol | string
  base_url: string
  api_key?: string | null
  provider_code?: string | null
  priority?: number
  weight?: number
  enabled?: boolean
  timeout_secs?: number
  extra_headers_json?: string | null
  models?: string[]
}

export interface ChannelPingResult {
  ok: boolean
  status_code: number | null
  latency_ms: number
  message: string
  models: string[]
}

export interface ChannelBalanceResult {
  ok: boolean
  supported: boolean
  balance_text: string | null
  currency: string | null
  message: string
}

export interface ProxyRoute {
  id: number
  name: string
  match_type: 'prefix' | 'model_exact' | 'model_glob' | string
  match_pattern: string
  target_channel_id: number
  fallback_channel_ids: number[]
  rewrite_model: string | null
  priority: number
  enabled: boolean
  lb_strategy?: 'failover' | 'weighted' | string
  created_at: string
  updated_at: string
}

export interface GroupMember {
  id: number
  group_id: number
  channel_id: number
  channel_name: string
  model: string
  position: number
}

export interface ProxyGroup {
  id: number
  name: string
  slug: string
  description: string | null
  enabled: boolean
  members: GroupMember[]
  created_at: string
  updated_at: string
}

export interface GroupMemberInput {
  channel_id: number
  model: string
}

export interface ProxyGroupInput {
  id?: number | null
  name: string
  slug: string
  description?: string | null
  enabled?: boolean
  members: GroupMemberInput[]
}

export interface ProxyRouteInput {
  id?: number | null
  name: string
  match_type: 'prefix' | 'model_exact' | 'model_glob' | string
  match_pattern: string
  target_channel_id: number
  fallback_channel_ids?: number[]
  rewrite_model?: string | null
  priority?: number
  enabled?: boolean
  lb_strategy?: 'failover' | 'weighted' | string
}

export interface ProxyVirtualKey {
  id: number
  name: string
  key_prefix: string
  source_tag: string
  project: string | null
  enabled: boolean
  rpm_limit: number | null
  daily_budget_usd: number | null
  monthly_budget_usd: number | null
  budget_action: 'warn' | 'block' | string
  allowed_models?: string[]
  allowed_channel_ids?: number[]
  created_at: string
  last_used_at: string | null
}

export interface ProxyVirtualKeyInput {
  id?: number | null
  name: string
  source_tag?: string | null
  project?: string | null
  enabled?: boolean
  rpm_limit?: number | null
  daily_budget_usd?: number | null
  monthly_budget_usd?: number | null
  budget_action?: 'warn' | 'block' | string
  allowed_models?: string[] | null
  allowed_channel_ids?: number[] | null
}

export interface ChannelHealthStat {
  channel_id: number | null
  channel_name: string
  total_requests: number
  success_requests: number
  success_rate: number
  failover_count: number
  avg_ttft_ms: number | null
  avg_total_ms: number | null
  total_tokens: number
  total_cost_usd: number
  cost_per_mtok_usd: number | null
}

export interface CreatedVirtualKey {
  key: ProxyVirtualKey
  plain_key: string
}

export interface ProxyRequestLog {
  id: number
  request_id: string
  recorded_at: string
  virtual_key_id: number | null
  virtual_key_name: string | null
  client_protocol: string
  upstream_protocol: string
  translated: boolean
  channel_id: number | null
  channel_name: string | null
  requested_model: string | null
  actual_model: string | null
  status_code: number
  is_stream: boolean
  ttft_ms: number | null
  total_ms: number
  prompt_tokens: number | null
  completion_tokens: number | null
  cached_tokens: number | null
  cost_usd: number | null
  error_message: string | null
  failover_trace: string[]
  /** 选路来源：rule / group / prefix / builtin / auto / default / rejected */
  route_code: string | null
  /** 选路原因：怎么路由的、亲和有没有命中、实际由谁回答 */
  route_reason: string | null
  req_body: string | null
  resp_body: string | null
}

export const gatewayStatus = (): Promise<GatewayStatusInfo> =>
  call('gateway_status', undefined, () => ({
    running: false,
    enabled: true,
    bind_addr: '127.0.0.1',
    port: 8765,
    base_url: 'http://127.0.0.1:8765',
    error: '浏览器预览模式',
  }))

export const gatewayGetConfig = (): Promise<GatewayConfigView> =>
  call('gateway_get_config', undefined, () => ({
    enabled: true,
    port: 8765,
    bind_addr: '127.0.0.1',
    capture_payload: false,
    log_retention_days: 7,
    log_max_rows: 5000,
    global_rpm: 0,
    budget_action: 'warn',
    collector_upstream: 'https://api.deepseek.com',
  }))

export const gatewaySaveConfig = (config: GatewayConfigView): Promise<GatewayStatusInfo> =>
  call('gateway_save_config', { config }, () => ({
    running: config.enabled,
    enabled: config.enabled,
    bind_addr: config.bind_addr,
    port: config.port,
    base_url: `http://127.0.0.1:${config.port}`,
    error: null,
  }))

export const gatewayReload = (): Promise<GatewayStatusInfo> =>
  call('gateway_reload', undefined, () => ({
    running: true,
    enabled: true,
    bind_addr: '127.0.0.1',
    port: 8765,
    base_url: 'http://127.0.0.1:8765',
    error: null,
  }))

export const gatewayMetrics = (): Promise<GatewayMetricsInfo> =>
  call('gateway_metrics', undefined, () => ({
    total_requests_24h: 0,
    success_requests_24h: 0,
    error_requests_24h: 0,
    avg_ttft_ms_24h: null,
    avg_total_ms_24h: null,
    total_tokens_24h: 0,
    total_cost_usd_24h: 0,
  }))

export const gatewayChannelHealth = (hours = 24): Promise<ChannelHealthStat[]> =>
  call('gateway_channel_health', { hours }, () => [])

export const gatewayListChannels = (): Promise<ProxyChannel[]> =>
  call('gateway_list_channels', undefined, () => [])

export const gatewayUpsertChannel = (input: ProxyChannelInput): Promise<ProxyChannel> =>
  call('gateway_upsert_channel', { input }, () => {
    throw new Error('preview mode')
  })

export const gatewayDeleteChannel = (id: number): Promise<void> =>
  call('gateway_delete_channel', { id }, () => undefined)

export const gatewayPingChannel = (id: number): Promise<ChannelPingResult> =>
  call('gateway_ping_channel', { id }, () => ({
    ok: false,
    status_code: null,
    latency_ms: 0,
    message: '浏览器预览模式',
    models: [],
  }))

export const gatewayCheckBalance = (id: number): Promise<ChannelBalanceResult> =>
  call('gateway_check_balance', { id }, () => ({
    ok: false,
    supported: false,
    balance_text: null,
    currency: null,
    message: '浏览器预览模式',
  }))

export const gatewayListRoutes = (): Promise<ProxyRoute[]> =>
  call('gateway_list_routes', undefined, () => [])

export const gatewayUpsertRoute = (input: ProxyRouteInput): Promise<ProxyRoute> =>
  call('gateway_upsert_route', { input }, () => {
    throw new Error('preview mode')
  })

export const gatewayDeleteRoute = (id: number): Promise<void> =>
  call('gateway_delete_route', { id }, () => undefined)

export const gatewayListGroups = (): Promise<ProxyGroup[]> =>
  call('gateway_list_groups', undefined, () => [])

export const gatewayUpsertGroup = (input: ProxyGroupInput): Promise<ProxyGroup> =>
  call('gateway_upsert_group', { input }, () => {
    throw new Error('preview mode')
  })

export const gatewayDeleteGroup = (id: number): Promise<void> =>
  call('gateway_delete_group', { id }, () => undefined)

/** 只拉取上游模型列表，不写库 —— 供「导入模型」勾选用 */
export const gatewayFetchChannelModels = (id: number): Promise<ChannelPingResult> =>
  call('gateway_fetch_channel_models', { id }, () => ({
    ok: false,
    status_code: null,
    latency_ms: 0,
    message: '浏览器预览模式',
    models: [],
  }))

export const gatewayListVirtualKeys = (): Promise<ProxyVirtualKey[]> =>
  call('gateway_list_virtual_keys', undefined, () => [])

export const gatewayCreateVirtualKey = (
  input: ProxyVirtualKeyInput,
): Promise<CreatedVirtualKey> =>
  call('gateway_create_virtual_key', { input }, () => {
    throw new Error('preview mode')
  })

export const gatewayUpdateVirtualKey = (
  input: ProxyVirtualKeyInput,
): Promise<ProxyVirtualKey> =>
  call('gateway_update_virtual_key', { input }, () => {
    throw new Error('preview mode')
  })

export const gatewayDeleteVirtualKey = (id: number): Promise<void> =>
  call('gateway_delete_virtual_key', { id }, () => undefined)

export const gatewayListLogs = (params?: {
  limit?: number
  statusFilter?: string
  channelId?: number
}): Promise<ProxyRequestLog[]> =>
  call(
    'gateway_list_logs',
    {
      limit: params?.limit ?? 100,
      statusFilter: params?.statusFilter ?? null,
      channelId: params?.channelId ?? null,
    },
    () => [],
  )

export const gatewayGetLogDetail = (id: number): Promise<ProxyRequestLog | null> =>
  call('gateway_get_log_detail', { id }, () => null)

export const gatewayClearLogs = (): Promise<number> =>
  call('gateway_clear_logs', undefined, () => 0)
