import { useEffect, useMemo, useState } from 'react'
import type { EChartsOption } from 'echarts'
import { CheckCircle2, CircleDashed, Radio, X } from 'lucide-react'

import {
  getHourlyTrend,
  getSessionTimeline,
  listRecords,
  type AntigravityWatcherInfo,
  type ClaudeCodeWatcherInfo,
  type CodexWatcherInfo,
  type CollectorStatusInfo,
  type DoubaoWatcherInfo,
  type HermesWatcherInfo,
  type HourTrendPoint,
  type IdeWatcherInfo,
  type MimoWatcherInfo,
  type RecordFilter,
  type SessionStat,
  type SessionTurnPoint,
  type UsageRecord,
  type WorkBuddyWatcherInfo,
  type ZcodeWatcherInfo,
} from '../api/client'
import { glassTooltip, vLinear } from '../utils/chartTheme'
import {
  displayCost,
  fmtDate,
  fmtTokens,
  sourceLabel,
  sourceShort,
  type CurrencyContext,
} from '../utils/format'
import { useIsDark } from '../utils/theme'
import Chart from './Chart'

export interface ChannelStatuses {
  status: CollectorStatusInfo | null
  ccStatus: ClaudeCodeWatcherInfo | null
  cxStatus: CodexWatcherInfo | null
  wbStatus: WorkBuddyWatcherInfo | null
  hmStatus: HermesWatcherInfo | null
  miStatus: MimoWatcherInfo | null
  zcStatus: ZcodeWatcherInfo | null
  dbStatus: DoubaoWatcherInfo | null
  agStatus: AntigravityWatcherInfo | null
  qdStatus: IdeWatcherInfo | null
  trStatus: IdeWatcherInfo | null
  cuStatus: IdeWatcherInfo | null
}

export type DrawerState =
  | null
  | { kind: 'day'; day: string; baseFilter: RecordFilter }
  | { kind: 'session'; session: SessionStat }
  | { kind: 'channels' }

export default function DrilldownDrawer({
  drawer,
  cc,
  channels,
  onClose,
}: {
  drawer: DrawerState
  cc: CurrencyContext
  channels: ChannelStatuses
  onClose: () => void
}) {
  const isDark = useIsDark()
  const textColor = isDark ? '#8b9bb4' : '#64748b'
  const splitColor = isDark ? 'rgba(255, 255, 255, 0.07)' : 'rgba(15, 23, 42, 0.07)'

  const [dayHourly, setDayHourly] = useState<HourTrendPoint[]>([])
  const [dayRecords, setDayRecords] = useState<UsageRecord[]>([])
  const [sessionTurns, setSessionTurns] = useState<SessionTurnPoint[]>([])
  const [loading, setLoading] = useState(false)

  useEffect(() => {
    if (!drawer) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [drawer, onClose])

  useEffect(() => {
    if (!drawer) return
    let cancelled = false
    if (drawer.kind === 'day') {
      setLoading(true)
      const f: RecordFilter = { ...drawer.baseFilter, from: drawer.day, to: drawer.day }
      Promise.all([getHourlyTrend(f), listRecords(f, 0, 30)])
        .then(([h, r]) => {
          if (cancelled) return
          setDayHourly(h)
          setDayRecords(r.rows)
        })
        .finally(() => !cancelled && setLoading(false))
    } else if (drawer.kind === 'session') {
      setLoading(true)
      getSessionTimeline(drawer.session.session_id, drawer.session.source)
        .then((pts) => {
          if (!cancelled) setSessionTurns(pts)
        })
        .finally(() => !cancelled && setLoading(false))
    }
    return () => {
      cancelled = true
    }
  }, [drawer])

  const dayHourlyOpt = useMemo<EChartsOption>(() => {
    return {
      tooltip: {
        ...glassTooltip(isDark),
        trigger: 'axis',
        valueFormatter: (v) => fmtTokens(Number(v)),
      },
      grid: { left: 56, right: 16, top: 20, bottom: 26 },
      xAxis: {
        type: 'category',
        data: dayHourly.map((p) => `${Number(p.hour.slice(11))}:00`),
        axisLabel: { interval: 3, color: textColor },
        axisLine: { show: false },
        axisTick: { show: false },
      },
      yAxis: {
        type: 'value',
        axisLabel: { color: textColor },
        splitLine: { lineStyle: { color: splitColor, type: 'dashed' } },
      },
      series: [
        {
          name: 'Token',
          type: 'bar',
          data: dayHourly.map((p) => p.total_tokens),
          itemStyle: {
            color: vLinear('#6366f1', 'rgba(99, 102, 241, 0.28)'),
            borderRadius: [5, 5, 0, 0],
          },
          barMaxWidth: 16,
        },
      ],
    }
  }, [dayHourly, isDark, textColor, splitColor])

  const sessionChartOpt = useMemo<EChartsOption>(() => {
    return {
      tooltip: {
        ...glassTooltip(isDark),
        trigger: 'axis',
        valueFormatter: (v) => fmtTokens(Number(v)),
      },
      legend: { data: ['未缓存输入', '缓存命中', '输出'], textStyle: { color: textColor, fontSize: 12 } },
      grid: { left: 60, right: 16, top: 32, bottom: 28 },
      xAxis: {
        type: 'category',
        data: sessionTurns.map((t) => `#${t.step}`),
        axisLabel: { color: textColor },
        axisLine: { show: false },
      },
      yAxis: {
        type: 'value',
        axisLabel: { color: textColor },
        splitLine: { lineStyle: { color: splitColor, type: 'dashed' } },
      },
      series: [
        {
          name: '未缓存输入',
          type: 'line',
          stack: 'ctx',
          smooth: true,
          areaStyle: { opacity: 0.25 },
          data: sessionTurns.map((t) => Math.max(0, t.prompt_tokens - Math.min(t.cached_tokens, t.prompt_tokens))),
          itemStyle: { color: '#6366f1' },
        },
        {
          name: '缓存命中',
          type: 'line',
          stack: 'ctx',
          smooth: true,
          areaStyle: { opacity: 0.25 },
          data: sessionTurns.map((t) => Math.min(t.cached_tokens, t.prompt_tokens)),
          itemStyle: { color: '#10b981' },
        },
        {
          name: '输出',
          type: 'line',
          stack: 'ctx',
          smooth: true,
          areaStyle: { opacity: 0.25 },
          data: sessionTurns.map((t) => t.completion_tokens),
          itemStyle: { color: '#f59e0b' },
        },
      ],
    }
  }, [sessionTurns, isDark, textColor, splitColor])

  if (!drawer) return null

  const title =
    drawer.kind === 'day'
      ? `单日剖析 · ${drawer.day}`
      : drawer.kind === 'session'
        ? `会话上下文膨胀 · ${sourceLabel(drawer.session.source)}`
        : '自动检测通道与本地代理状态'

  return (
    <div className="drawer-backdrop" onClick={onClose}>
      <div className="drawer-panel" onClick={(e) => e.stopPropagation()}>
        <div className="drawer-head">
          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            {drawer.kind === 'channels' && <Radio size={17} style={{ color: 'var(--accent-fg)' }} />}
            <h3>{title}</h3>
          </div>
          <button className="btn small" onClick={onClose} title="关闭 (Esc)">
            <X size={14} />
            关闭
          </button>
        </div>

        <div className="drawer-body">
          {drawer.kind === 'day' && (
            <>
              <div>
                <div className="muted" style={{ fontSize: 12, marginBottom: 6 }}>
                  {drawer.day} 按小时 Token 分布
                </div>
                {loading ? (
                  <div className="skeleton" style={{ height: 210 }} />
                ) : (
                  <Chart option={dayHourlyOpt} height={210} />
                )}
              </div>

              <div>
                <div className="muted" style={{ fontSize: 12, marginBottom: 6 }}>
                  当日明细（最新 {dayRecords.length} 条）
                </div>
                {dayRecords.length === 0 ? (
                  <p className="muted">该日无匹配记录</p>
                ) : (
                  <div className="table-wrap">
                    <table className="data-table recent-table">
                      <thead>
                        <tr>
                          <th>时间</th>
                          <th>模型</th>
                          <th className="num">Token</th>
                          <th className="num">费用</th>
                          <th>来源</th>
                        </tr>
                      </thead>
                      <tbody>
                        {dayRecords.map((r) => (
                          <tr key={r.id}>
                            <td className="num">{fmtDate(r.recorded_at).slice(11)}</td>
                            <td>{r.model_name || '-'}</td>
                            <td className="num">
                              ↑{fmtTokens(r.prompt_tokens)} ↓{fmtTokens(r.completion_tokens)}
                            </td>
                            <td className="num">{displayCost(r.cost_usd, cc)}</td>
                            <td>
                              <span className="tag">{sourceShort(r.source)}</span>
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                )}
              </div>
            </>
          )}

          {drawer.kind === 'session' && (
            <>
              <div className="savings-banner">
                <div className="savings-box">
                  <div className="stat-label">会话总 Token</div>
                  <div className="savings-val">{fmtTokens(drawer.session.total_tokens)}</div>
                  <div className="stat-hint">{drawer.session.turns} 轮调用</div>
                </div>
                <div className="savings-box">
                  <div className="stat-label">单轮峰值上下文</div>
                  <div className="savings-val">{fmtTokens(drawer.session.max_single_prompt)}</div>
                  <div className="stat-hint">
                    {drawer.session.max_single_prompt >= 100_000
                      ? '偏高，建议适时新开会话'
                      : '上下文控制良好'}
                  </div>
                </div>
                <div className="savings-box">
                  <div className="stat-label">会话估算费用</div>
                  <div className="savings-val">{displayCost(drawer.session.cost_usd, cc)}</div>
                  <div className="stat-hint">{drawer.session.model_name}</div>
                </div>
              </div>

              <div>
                <div className="muted" style={{ fontSize: 12, marginBottom: 6 }}>
                  会话 ID: <code>{drawer.session.session_id}</code>
                  {drawer.session.project && (
                    <>
                      {' '}
                      · 项目: <code>{drawer.session.project}</code>
                    </>
                  )}
                </div>
                {loading ? (
                  <div className="skeleton" style={{ height: 240 }} />
                ) : sessionTurns.length === 0 ? (
                  <p className="muted">未找到逐轮记录</p>
                ) : (
                  <Chart option={sessionChartOpt} height={240} />
                )}
              </div>

              {sessionTurns.length > 0 && (
                <div>
                  <div className="muted" style={{ fontSize: 12, marginBottom: 6 }}>
                    逐轮明细（共 {sessionTurns.length} 轮）
                  </div>
                  <div className="table-wrap">
                    <table className="data-table recent-table">
                      <thead>
                        <tr>
                          <th>轮次</th>
                          <th>时间</th>
                          <th className="num">输入</th>
                          <th className="num">缓存</th>
                          <th className="num">输出</th>
                          <th className="num">费用</th>
                        </tr>
                      </thead>
                      <tbody>
                        {sessionTurns.map((t) => (
                          <tr key={t.step}>
                            <td className="num">#{t.step}</td>
                            <td className="num">{fmtDate(t.recorded_at)}</td>
                            <td className="num">{fmtTokens(t.prompt_tokens)}</td>
                            <td className="num">{fmtTokens(t.cached_tokens)}</td>
                            <td className="num">{fmtTokens(t.completion_tokens)}</td>
                            <td className="num">{displayCost(t.cost_usd, cc)}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                </div>
              )}
            </>
          )}

          {drawer.kind === 'channels' && <ChannelsDetail channels={channels} />}
        </div>
      </div>
    </div>
  )
}

function ChannelsDetail({ channels }: { channels: ChannelStatuses }) {
  const {
    status,
    ccStatus,
    cxStatus,
    wbStatus,
    hmStatus,
    miStatus,
    zcStatus,
    dbStatus,
    agStatus,
    qdStatus,
    trStatus,
    cuStatus,
  } = channels

  const monitoring = !!status?.started
  const rows: { name: string; ok: boolean; detail: string }[] = [
    {
      name: '本地代理 / HTTP 上报',
      ok: monitoring,
      detail: monitoring
        ? `${status?.base_url}（自动转发与解析 OpenAI 兼容 usage）`
        : status?.error || '未启动',
    },
    {
      name: 'Claude Code',
      ok: !!ccStatus?.started,
      detail: ccStatus?.started
        ? `${ccStatus.claude_home}\\projects\\**\\*.jsonl`
        : ccStatus?.error || '未检测到',
    },
    {
      name: 'Codex',
      ok: !!cxStatus?.started,
      detail: cxStatus?.started
        ? `${cxStatus.codex_home}\\sessions\\**\\rollout-*.jsonl`
        : cxStatus?.error || '未检测到',
    },
    {
      name: 'WorkBuddy',
      ok: !!wbStatus?.started,
      detail: wbStatus?.started
        ? `${wbStatus.workbuddy_home}\\projects\\**\\*.jsonl`
        : wbStatus?.error || '未检测到',
    },
    {
      name: 'Hermes Agent',
      ok: !!(hmStatus?.started && !hmStatus?.error),
      detail:
        hmStatus?.started && !hmStatus?.error
          ? `${hmStatus.state_db}（累计计数取增量）`
          : hmStatus?.error || '未检测到（免安装版可在设置页指定目录）',
    },
    {
      name: 'MiMo Code',
      ok: !!(miStatus?.started && !miStatus?.error),
      detail:
        miStatus?.started && !miStatus?.error
          ? miStatus.db_path
          : miStatus?.error || '未检测到',
    },
    {
      name: 'ZCode',
      ok: !!(zcStatus?.started && !zcStatus?.error),
      detail:
        zcStatus?.started && !zcStatus?.error
          ? zcStatus.db_path
          : zcStatus?.error || '未检测到',
    },
    {
      name: '豆包 / 火山方舟',
      ok: !!(dbStatus?.started && !dbStatus?.error),
      detail:
        dbStatus?.started && !dbStatus?.error
          ? dbStatus.mode === 'agent'
            ? `${dbStatus.doubao_home}（已发现 ${dbStatus.agent_sessions} 个 Agent 会话）`
            : dbStatus.doubao_home || `${status?.base_url ?? 'http://127.0.0.1:8765'}/doubao`
          : dbStatus?.error || '未检测到',
    },
    {
      name: 'Antigravity',
      ok: !!(agStatus?.started && !agStatus?.error),
      detail:
        agStatus?.started && !agStatus?.error
          ? `${agStatus.home}\\brain（${agStatus.transcript_count} 个会话）`
          : agStatus?.error || '未检测到',
    },
    {
      name: 'Qoder',
      ok: !!(qdStatus?.started && !qdStatus?.error),
      detail:
        qdStatus?.started && !qdStatus?.error
          ? qdStatus.db_path || qdStatus.home
          : qdStatus?.error || '未检测到',
    },
    {
      name: 'Cursor',
      ok: !!(cuStatus?.started && !cuStatus?.error),
      detail:
        cuStatus?.started && !cuStatus?.error
          ? cuStatus.db_path || cuStatus.home
          : cuStatus?.error || '未检测到',
    },
    {
      name: 'Trae',
      ok: !!(trStatus?.started && !trStatus?.error),
      detail:
        trStatus?.started && !trStatus?.error
          ? `${trStatus.db_path || trStatus.home}（内置库加密，BYOK 可走本地代理）`
          : trStatus?.error || '未检测到',
    },
  ]

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
      <div className="muted" style={{ fontSize: 12.5 }}>
        零配置增量读取本机客户端用量文件，每 3 秒扫描一次，重启不会重复计数。
      </div>
      {rows.map((r) => (
        <div
          key={r.name}
          style={{
            padding: '11px 14px',
            borderRadius: 11,
            border: '1px solid var(--border)',
            background: 'var(--bg-subtle)',
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
            <strong>{r.name}</strong>
            <span
              className={r.ok ? 'ok-text' : 'warn-text'}
              style={{ fontSize: 12, display: 'inline-flex', alignItems: 'center', gap: 4, fontWeight: 500 }}
            >
              {r.ok ? <CheckCircle2 size={13} /> : <CircleDashed size={13} />}
              {r.ok ? '运行中' : '未就绪'}
            </span>
          </div>
          <div
            className="muted mono"
            style={{ fontSize: 11.5, marginTop: 4, wordBreak: 'break-all' }}
          >
            {r.detail}
          </div>
        </div>
      ))}
    </div>
  )
}
