import { RefreshCw, ShieldAlert } from 'lucide-react'

import { gatewayChannelHealth } from '../../api/client'
import { fmtTokens } from '../../utils/format'
import { useGateway } from './GatewayContext'

/** 网关总览：24h KPI · 监听与风控配置 · 渠道性能体检 */
export default function OverviewSection() {
  const {
    metrics,
    config,
    setConfig,
    healthStats,
    setHealthStats,
    savingCfg,
    saveConfig,
  } = useGateway()

  const successRate =
    !metrics || metrics.total_requests_24h === 0
      ? '—'
      : `${((metrics.success_requests_24h / metrics.total_requests_24h) * 100).toFixed(1)}%`

  return (
    <div className="gw-stack">
      {/* 24h KPI */}
      <div className="gw-kpi-grid">
        <div className="card gw-kpi">
          <div className="muted" style={{ fontSize: 12 }}>近 24 小时请求 / 成功率</div>
          <div className="gw-kpi-val tabular-nums">
            {fmtTokens(metrics?.total_requests_24h ?? 0)}
            <span className="gw-kpi-sub">{successRate}</span>
          </div>
          <div className="muted" style={{ fontSize: 12 }}>
            成功 {metrics?.success_requests_24h ?? 0} · 异常 {metrics?.error_requests_24h ?? 0}
          </div>
        </div>
        <div className="card gw-kpi">
          <div className="muted" style={{ fontSize: 12 }}>平均首字延迟 (TTFT)</div>
          <div className="gw-kpi-val tabular-nums">
            {metrics?.avg_ttft_ms_24h != null ? `${Math.round(metrics.avg_ttft_ms_24h)} ms` : '—'}
          </div>
          <div className="muted" style={{ fontSize: 12 }}>
            平均总耗时 {metrics?.avg_total_ms_24h != null ? `${Math.round(metrics.avg_total_ms_24h)} ms` : '—'}
          </div>
        </div>
        <div className="card gw-kpi">
          <div className="muted" style={{ fontSize: 12 }}>24h 代理 Token 吞吐</div>
          <div className="gw-kpi-val tabular-nums">
            {fmtTokens(metrics?.total_tokens_24h ?? 0)}
          </div>
          <div className="muted" style={{ fontSize: 12 }}>已自动写入主账本与看板</div>
        </div>
        <div className="card gw-kpi">
          <div className="muted" style={{ fontSize: 12 }}>24h 代理估算费用</div>
          <div className="gw-kpi-val tabular-nums">
            ${(metrics?.total_cost_usd_24h ?? 0).toFixed(4)}
          </div>
          <div className="muted" style={{ fontSize: 12 }}>按本地价格库实时估算</div>
        </div>
      </div>

      {/* 网关运行配置 */}
      {config && (
        <div className="card">
          <div className="card-head">
            <div>
              <h3>监听与风控设置</h3>
              <p className="muted" style={{ fontSize: 12 }}>
                修改端口或绑定地址后点击「保存并热重载」立即生效，无需重启应用
              </p>
            </div>
            <button
              className="btn-primary"
              disabled={savingCfg}
              onClick={() => saveConfig()}
            >
              {savingCfg ? '保存中...' : '保存并热重载'}
            </button>
          </div>

          <div className="gw-form-grid">
            <label className="gw-field">
              <span>监听端口</span>
              <input
                type="number"
                min={1024}
                max={65535}
                value={config.port}
                onChange={(e) => setConfig({ ...config, port: Number(e.target.value) || 8765 })}
              />
            </label>

            <label className="gw-field">
              <span>监听范围（网络边界）</span>
              <select
                value={config.bind_addr}
                onChange={(e) => setConfig({ ...config, bind_addr: e.target.value })}
              >
                <option value="127.0.0.1">仅本机回环 (127.0.0.1 · 支持免 Key 透传)</option>
                <option value="0.0.0.0">局域网共享 (0.0.0.0 · 强制虚拟 Key 鉴权)</option>
              </select>
            </label>

            <label className="gw-field">
              <span>全局 RPM 限流 (0 = 不限)</span>
              <input
                type="number"
                min={0}
                value={config.global_rpm}
                onChange={(e) =>
                  setConfig({ ...config, global_rpm: Math.max(0, Number(e.target.value) || 0) })
                }
              />
            </label>

            <label className="gw-field">
              <span>全局超预算动作</span>
              <select
                value={config.budget_action}
                onChange={(e) => setConfig({ ...config, budget_action: e.target.value })}
              >
                <option value="warn">仅告警放行 (warn)</option>
                <option value="block">触发熔断拦截返回 429 (block)</option>
              </select>
            </label>

            <label className="gw-field">
              <span>日志保留天数</span>
              <input
                type="number"
                min={1}
                max={365}
                value={config.log_retention_days}
                onChange={(e) =>
                  setConfig({
                    ...config,
                    log_retention_days: Math.max(1, Number(e.target.value) || 7),
                  })
                }
              />
            </label>

            <label className="gw-field gw-checkbox-field">
              <input
                type="checkbox"
                checked={config.capture_payload}
                onChange={(e) => setConfig({ ...config, capture_payload: e.target.checked })}
              />
              <div>
                <div style={{ fontWeight: 500 }}>开启请求/响应正文抓包（可选调试）</div>
                <div className="muted" style={{ fontSize: 12 }}>
                  默认关闭仅存元数据；开启后自动脱敏请求头并按保留天数清理
                </div>
              </div>
            </label>
          </div>

          {config.bind_addr === '0.0.0.0' && (
            <div className="gw-alert-banner">
              <ShieldAlert size={16} />
              <span>
                已启用局域网共享（0.0.0.0）：所有外部请求均<strong>必须</strong>携带在「虚拟 Key」页签发的
                <code>sk-tut-...</code> 令牌，匿名或原始上游 Key 请求将被自动拦截 (HTTP 401)。
              </span>
            </div>
          )}
        </div>
      )}

      {/* 渠道性能体检面板（速度 × 稳定性 × 价格） */}
      <div className="card">
        <div className="card-head">
          <div>
            <h3>渠道性能体检（近 24h · 速度 × 稳定性 × 价格）</h3>
            <p className="muted" style={{ fontSize: 12 }}>
              横向对比各上游渠道的首字延迟 (TTFT)、成功率、Failover 次数与百万 Token 均价，辅助优化路由与权重
            </p>
          </div>
          <button
            className="btn-ghost"
            onClick={() => gatewayChannelHealth(24).then(setHealthStats).catch(() => {})}
          >
            <RefreshCw size={13} />
            <span>刷新体检</span>
          </button>
        </div>
        {healthStats.length === 0 ? (
          <div className="muted" style={{ fontSize: 12, padding: '8px 0' }}>
            近 24 小时暂无代理流量；通过网关发起几次调用后这里将自动生成各渠道性能对比。
          </div>
        ) : (
          <div style={{ overflowX: 'auto' }}>
            <table className="data-table">
              <thead>
                <tr>
                  <th>上游渠道</th>
                  <th>请求数</th>
                  <th>成功率</th>
                  <th>平均 TTFT</th>
                  <th>平均总耗时</th>
                  <th>Failover</th>
                  <th>吞吐 Token</th>
                  <th>估算费用</th>
                  <th>均价 / 1M</th>
                </tr>
              </thead>
              <tbody>
                {healthStats.map((row) => (
                  <tr key={`${row.channel_id ?? 'x'}-${row.channel_name}`}>
                    <td><strong>{row.channel_name}</strong></td>
                    <td className="mono tabular-nums">{row.total_requests}</td>
                    <td
                      className="mono tabular-nums"
                      style={{
                        color:
                          row.success_rate >= 98
                            ? 'var(--ok, #10b981)'
                            : row.success_rate >= 90
                              ? 'var(--warn, #f59e0b)'
                              : 'var(--danger, #ef4444)',
                      }}
                    >
                      {row.success_rate.toFixed(1)}%
                    </td>
                    <td className="mono tabular-nums">
                      {row.avg_ttft_ms != null ? `${Math.round(row.avg_ttft_ms)} ms` : '—'}
                    </td>
                    <td className="mono tabular-nums">
                      {row.avg_total_ms != null ? `${Math.round(row.avg_total_ms)} ms` : '—'}
                    </td>
                    <td className="mono tabular-nums">{row.failover_count}</td>
                    <td className="mono tabular-nums">{fmtTokens(row.total_tokens)}</td>
                    <td className="mono tabular-nums">${row.total_cost_usd.toFixed(4)}</td>
                    <td className="mono tabular-nums">
                      {row.cost_per_mtok_usd != null ? `$${row.cost_per_mtok_usd.toFixed(3)}` : '—'}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
    </div>
  )
}
