import { useCallback, useEffect, useState } from 'react'
import { Activity, Layers, RefreshCw, Trash2, X } from 'lucide-react'

import {
  gatewayClearLogs,
  gatewayGetLogDetail,
  gatewayListLogs,
  gatewayMetrics,
  type ProxyRequestLog,
} from '../../api/client'
import { fmtTokens } from '../../utils/format'
import { useGateway } from './GatewayContext'

/** 选路来源的短标签（详情里另有完整说明） */
const ROUTE_LABEL: Record<string, string> = {
  rule: '路由规则',
  group: '路由组',
  prefix: '渠道前缀',
  builtin: '内置前缀',
  auto: '自动匹配',
  default: '默认上游',
  rejected: '未进入路由',
}

/** 实时流量：请求流列表（3 秒自动刷新）与请求详情抽屉 */
export default function TrafficSection() {
  const {
    section,
    channels,
    baseUrl,
    setMetrics,
    notify,
  } = useGateway()

  const [logs, setLogs] = useState<ProxyRequestLog[]>([])
  const [logStatusFilter, setLogStatusFilter] = useState<string>('')
  const [logChannelFilter, setLogChannelFilter] = useState<string>('')
  const [autoRefreshLogs, setAutoRefreshLogs] = useState(true)
  const [selectedLog, setSelectedLog] = useState<ProxyRequestLog | null>(null)

  const loadLogs = useCallback(async () => {
    const rows = await gatewayListLogs({
      limit: 120,
      statusFilter: logStatusFilter || undefined,
      channelId: logChannelFilter ? Number(logChannelFilter) : undefined,
    }).catch(() => [])
    setLogs(rows)
  }, [logStatusFilter, logChannelFilter])

  useEffect(() => {
    loadLogs()
  }, [loadLogs])

  useEffect(() => {
    if (!autoRefreshLogs || section !== 'traffic') return
    const timer = window.setInterval(() => {
      loadLogs()
      gatewayMetrics().then(setMetrics).catch(() => {})
    }, 3000)
    return () => window.clearInterval(timer)
  }, [autoRefreshLogs, section, loadLogs, setMetrics])

  async function openLogDetail(row: ProxyRequestLog) {
    const detail = await gatewayGetLogDetail(row.id).catch(() => row)
    setSelectedLog(detail ?? row)
  }

  return (
    <div className="gw-stack">
      <div className="card">
        <div className="card-head">
          <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
            <h3>实时请求流</h3>
            <select
              value={logStatusFilter}
              onChange={(e) => setLogStatusFilter(e.target.value)}
              style={{ width: 'auto' }}
            >
              <option value="">全部状态</option>
              <option value="ok">成功 (2xx/3xx)</option>
              <option value="error">异常 (4xx/5xx)</option>
            </select>
            <select
              value={logChannelFilter}
              onChange={(e) => setLogChannelFilter(e.target.value)}
              style={{ width: 'auto' }}
            >
              <option value="">全部渠道</option>
              {channels.map((c) => (
                <option key={c.id} value={String(c.id)}>
                  {c.name}
                </option>
              ))}
            </select>
            <label style={{ display: 'inline-flex', alignItems: 'center', gap: 5, fontSize: 12 }}>
              <input
                type="checkbox"
                checked={autoRefreshLogs}
                onChange={(e) => setAutoRefreshLogs(e.target.checked)}
              />
              <span>3 秒自动刷新</span>
            </label>
          </div>
          <div style={{ display: 'flex', gap: 8 }}>
            <button className="btn-ghost" onClick={loadLogs}>
              <RefreshCw size={13} /> 刷新
            </button>
            <button
              className="btn-ghost"
              onClick={async () => {
                await gatewayClearLogs()
                await loadLogs()
                notify('ok', '代理日志已清空')
              }}
            >
              <Trash2 size={13} /> 清空
            </button>
          </div>
        </div>

        {logs.length === 0 ? (
          <div className="gw-empty">
            <Activity size={28} strokeWidth={1.5} />
            <p>暂无代理请求记录</p>
            <p className="muted" style={{ fontSize: 12 }}>
              将任意客户端指向 <code>{baseUrl}</code> 发起一次对话，这里会实时呈现状态、首字延迟与 Token 消耗
            </p>
          </div>
        ) : (
          <div style={{ overflowX: 'auto' }}>
            <table className="data-table">
              <thead>
                <tr>
                  <th>时间</th>
                  <th>状态</th>
                  <th>协议</th>
                  <th>模型</th>
                  <th>上游渠道</th>
                  <th>TTFT / 总耗时</th>
                  <th>Token</th>
                  <th>费用</th>
                </tr>
              </thead>
              <tbody>
                {logs.map((row) => (
                  <tr
                    key={row.id}
                    style={{ cursor: 'pointer' }}
                    onClick={() => openLogDetail(row)}
                  >
                    <td className="mono tabular-nums" style={{ fontSize: 12 }}>
                      {row.recorded_at.slice(11, 19)}
                    </td>
                    <td>
                      <span
                        className={`gw-status-code ${
                          row.status_code >= 200 && row.status_code < 400 ? 'ok' : 'err'
                        }`}
                      >
                        {row.status_code}
                      </span>
                    </td>
                    <td style={{ fontSize: 12 }}>
                      {row.translated ? (
                        <span className="gw-key-badge hosted">
                          {row.client_protocol} → {row.upstream_protocol}
                        </span>
                      ) : (
                        <span className="muted">{row.client_protocol}</span>
                      )}
                    </td>
                    <td className="mono" style={{ fontSize: 12 }}>
                      {row.actual_model || row.requested_model || '—'}
                      {row.requested_model &&
                        row.actual_model &&
                        row.requested_model !== row.actual_model && (
                          <span className="muted" style={{ marginLeft: 4 }}>
                            (原 {row.requested_model})
                          </span>
                        )}
                    </td>
                    <td style={{ fontSize: 12 }}>
                      {row.channel_name || '—'}
                      {row.route_code && (
                        <span
                          className="gw-key-badge passthrough"
                          style={{ marginLeft: 6 }}
                          title={row.route_reason ?? undefined}
                        >
                          {ROUTE_LABEL[row.route_code] ?? row.route_code}
                        </span>
                      )}
                      {row.failover_trace.length > 0 && (
                        <span className="gw-key-badge warn" style={{ marginLeft: 6 }}>
                          Failover
                        </span>
                      )}
                    </td>
                    <td className="mono tabular-nums" style={{ fontSize: 12 }}>
                      {row.ttft_ms != null ? `${row.ttft_ms}ms` : '—'} / {row.total_ms}ms
                    </td>
                    <td className="mono tabular-nums" style={{ fontSize: 12 }}>
                      {row.prompt_tokens != null || row.completion_tokens != null
                        ? `${fmtTokens(row.prompt_tokens ?? 0)} / ${fmtTokens(row.completion_tokens ?? 0)}`
                        : '—'}
                    </td>
                    <td className="mono tabular-nums" style={{ fontSize: 12 }}>
                      {row.cost_usd != null ? `$${row.cost_usd.toFixed(5)}` : '—'}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>

      {/* 流量详情侧滑抽屉 */}
      {selectedLog && (
        <div className="drawer-mask" onClick={() => setSelectedLog(null)}>
          <div className="drawer-panel" onClick={(e) => e.stopPropagation()}>
            <div className="drawer-head">
              <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <Layers size={16} />
                <strong>请求详情 · {selectedLog.request_id}</strong>
              </div>
              <button className="btn-ghost" onClick={() => setSelectedLog(null)}>
                <X size={15} />
              </button>
            </div>
            <div className="drawer-body">
              <div className="gw-detail-grid">
                <div>
                  <span className="muted">状态码：</span>
                  <strong>{selectedLog.status_code}</strong>
                </div>
                <div>
                  <span className="muted">流式：</span>
                  <strong>{selectedLog.is_stream ? 'SSE 流式' : '非流式'}</strong>
                </div>
                <div>
                  <span className="muted">协议链路：</span>
                  <strong>
                    {selectedLog.client_protocol} → {selectedLog.upstream_protocol}
                    {selectedLog.translated ? '（已自动互转）' : ''}
                  </strong>
                </div>
                <div>
                  <span className="muted">上游渠道：</span>
                  <strong>{selectedLog.channel_name || '—'}</strong>
                </div>
                <div>
                  <span className="muted">虚拟 Key：</span>
                  <strong>{selectedLog.virtual_key_name || '本地透传'}</strong>
                </div>
                <div>
                  <span className="muted">延迟：</span>
                  <strong>
                    TTFT {selectedLog.ttft_ms ?? '—'} ms · 总耗时 {selectedLog.total_ms} ms
                  </strong>
                </div>
              </div>

              {selectedLog.route_reason && (
                <div style={{ marginTop: 14 }}>
                  <div className="muted" style={{ fontSize: 12, marginBottom: 4 }}>
                    选路原因：
                  </div>
                  <pre className="gw-code">{selectedLog.route_reason}</pre>
                </div>
              )}

              {selectedLog.failover_trace.length > 0 && (
                <div style={{ marginTop: 14 }}>
                  <div className="muted" style={{ fontSize: 12, marginBottom: 4 }}>
                    Failover 故障切换轨迹：
                  </div>
                  <pre className="gw-code">{selectedLog.failover_trace.join('\n')}</pre>
                </div>
              )}

              {selectedLog.error_message && (
                <div style={{ marginTop: 14 }}>
                  <div className="muted" style={{ fontSize: 12, marginBottom: 4 }}>
                    错误 / 告警信息：
                  </div>
                  <pre className="gw-code">{selectedLog.error_message}</pre>
                </div>
              )}

              {selectedLog.req_body || selectedLog.resp_body ? (
                <>
                  {selectedLog.req_body && (
                    <div style={{ marginTop: 14 }}>
                      <div className="muted" style={{ fontSize: 12, marginBottom: 4 }}>
                        请求正文（抓包）：
                      </div>
                      <pre className="gw-code" style={{ maxHeight: 220, overflow: 'auto' }}>
                        {selectedLog.req_body}
                      </pre>
                    </div>
                  )}
                  {selectedLog.resp_body && (
                    <div style={{ marginTop: 14 }}>
                      <div className="muted" style={{ fontSize: 12, marginBottom: 4 }}>
                        响应正文（抓包）：
                      </div>
                      <pre className="gw-code" style={{ maxHeight: 260, overflow: 'auto' }}>
                        {selectedLog.resp_body}
                      </pre>
                    </div>
                  )}
                </>
              ) : (
                <p className="muted" style={{ fontSize: 12, marginTop: 16 }}>
                  当前未捕获正文内容（如需调试对话内容，可在「网关总览」开启“请求/响应正文抓包”开关）。
                </p>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  )
}
