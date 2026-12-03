import { useEffect, useMemo, useState } from 'react'
import { Copy, Download, FileText, Image as ImageIcon, X } from 'lucide-react'

import {
  getAnalyticsInsights,
  getDashboard,
  getHourlyTrend,
  inTauri,
  pickSavePath,
  writeBinaryFile,
  writeTextFile,
  type AnalyticsInsights,
  type DashboardData,
  type HourTrendPoint,
  type RecordFilter,
  type TrendPoint,
} from '../api/client'
import {
  daysAgoLocal,
  displayCost,
  fmtTokens,
  localDateStr,
  sourceLabel,
  todayLocal,
  type CurrencyContext,
} from '../utils/format'

type PresetKey = 'current' | 'week' | 'month' | '30d'
type CardTheme = 'dark' | 'light'

interface ReportData {
  dash: DashboardData
  insights: AnalyticsInsights
  hourly: HourTrendPoint[]
  label: string
  from?: string
  to?: string
}

export default function ReportModal({
  open,
  baseFilter,
  currentLabel,
  dailyAll,
  cc,
  onClose,
}: {
  open: boolean
  baseFilter: RecordFilter
  currentLabel: string
  dailyAll: TrendPoint[]
  cc: CurrencyContext
  onClose: () => void
}) {
  const [preset, setPreset] = useState<PresetKey>('week')
  const [cardTheme, setCardTheme] = useState<CardTheme>('dark')
  const [data, setData] = useState<ReportData | null>(null)
  const [loading, setLoading] = useState(false)
  const [toast, setToast] = useState<string | null>(null)
  const [showMd, setShowMd] = useState(false)

  useEffect(() => {
    if (!open) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [open, onClose])

  useEffect(() => {
    if (!open) return
    let cancelled = false
    const f: RecordFilter = {}
    if (baseFilter.source) f.source = baseFilter.source
    if (baseFilter.model_name) f.model_name = baseFilter.model_name
    if (baseFilter.project) f.project = baseFilter.project

    let label = currentLabel
    if (preset === 'current') {
      if (baseFilter.from) f.from = baseFilter.from
      if (baseFilter.to) f.to = baseFilter.to
      label = currentLabel
    } else if (preset === 'week') {
      f.from = daysAgoLocal(6)
      f.to = todayLocal()
      label = `AI 用量周报（${f.from} ~ ${f.to}）`
    } else if (preset === 'month') {
      const now = new Date()
      f.from = localDateStr(new Date(now.getFullYear(), now.getMonth(), 1))
      f.to = todayLocal()
      label = `AI 用量月报（${now.getFullYear()}年${now.getMonth() + 1}月）`
    } else {
      f.from = daysAgoLocal(29)
      f.to = todayLocal()
      label = `近 30 天用量复盘（${f.from} ~ ${f.to}）`
    }

    setLoading(true)
    Promise.all([getDashboard(f), getAnalyticsInsights(f), getHourlyTrend(f)])
      .then(([dash, insights, hourly]) => {
        if (cancelled) return
        setData({ dash, insights, hourly, label, from: f.from, to: f.to })
      })
      .finally(() => !cancelled && setLoading(false))

    return () => {
      cancelled = true
    }
  }, [open, preset, baseFilter, currentLabel])

  const summary = useMemo(() => {
    if (!data) return null
    const o = data.dash.overview
    const prev = data.insights.previous_overview
    const prompt = o.prompt_tokens
    const cached = Math.min(o.cached_tokens, prompt)
    const cacheRate = prompt > 0 ? (cached / prompt) * 100 : 0
    const tokenDelta =
      prev && prev.total_tokens > 0 ? ((o.total_tokens - prev.total_tokens) / prev.total_tokens) * 100 : null

    const topTools = [...data.dash.by_source]
      .filter((s) => s.total_tokens > 0)
      .sort((a, b) => b.total_tokens - a.total_tokens)
      .slice(0, 4)

    const topModels = [...data.dash.by_model]
      .filter((m) => m.total_tokens > 0)
      .sort((a, b) => b.total_tokens - a.total_tokens)
      .slice(0, 4)

    const realProjects = [...data.dash.by_project]
      .filter((p) => p.key !== '(未标注)' && p.total_tokens > 0)
      .sort((a, b) => (b.cost_usd ?? 0) - (a.cost_usd ?? 0) || b.total_tokens - a.total_tokens)
    const topProject = realProjects[0] ?? null

    // 最长连续活跃天数(历史全量 + 报告期内)
    const calcStreak = (days: string[]) => {
      const uniq = Array.from(new Set(days)).sort()
      let best = 0
      let cur = 0
      let prevTs = 0
      for (const d of uniq) {
        const ts = new Date(`${d}T12:00:00`).getTime()
        if (prevTs && Math.round((ts - prevTs) / 86_400_000) === 1) {
          cur += 1
        } else {
          cur = 1
        }
        if (cur > best) best = cur
        prevTs = ts
      }
      return best
    }
    const periodStreak = calcStreak(data.dash.trend.filter((t) => t.total_tokens > 0).map((t) => t.day))
    const allTimeStreak = calcStreak(dailyAll.filter((t) => t.total_tokens > 0).map((t) => t.day))

    // 最晚活跃时段(优先 00:00~04:59 深夜修仙，其次 23:00~05:00)
    const activeHours = new Set<number>()
    for (const h of data.hourly) {
      if (h.total_tokens > 0 && h.hour.length >= 13) {
        const hr = Number(h.hour.slice(11, 13))
        if (!Number.isNaN(hr)) activeHours.add(hr)
      }
    }
    // 将 0~4 点视为前一日深夜 24~28 点，找“最晚”的一个小时
    let latestScore = -1
    let latestHour: number | null = null
    for (const hr of activeHours) {
      const score = hr < 5 ? hr + 24 : hr
      if (score > latestScore) {
        latestScore = score
        latestHour = hr
      }
    }
    const latestText =
      latestHour === null
        ? '暂无时段记录'
        : `${String(latestHour).padStart(2, '0')}:00 - ${String((latestHour + 1) % 24).padStart(2, '0')}:00`
    const latestTag =
      latestHour === null
        ? ''
        : latestHour < 5
          ? '深夜修仙档'
          : latestHour >= 22
            ? '夜猫冲刺档'
            : '规律日间档'

    const topSession = data.insights.top_sessions[0] ?? null

    return {
      o,
      cacheRate,
      savedUsd: data.insights.cache_savings_usd,
      tokenDelta,
      topTools,
      topModels,
      topProject,
      periodStreak,
      allTimeStreak,
      latestText,
      latestTag,
      topSession,
    }
  }, [data, dailyAll])

  const markdownText = useMemo(() => {
    if (!data || !summary) return ''
    const { o } = summary
    const lines: string[] = [
      `# ${data.label}`,
      '',
      `> 生成时间：${new Date().toLocaleString()} · 由 Token Usage Tracker 本地生成`,
      '',
      '## 核心概览',
      `- **总 Token**：\`${fmtTokens(o.total_tokens)}\`（输入 ${fmtTokens(o.prompt_tokens)} / 缓存 ${fmtTokens(o.cached_tokens)} / 输出 ${fmtTokens(o.completion_tokens)}）${
        summary.tokenDelta !== null
          ? ` · 环比 ${summary.tokenDelta >= 0 ? '+' : ''}${summary.tokenDelta.toFixed(1)}%`
          : ''
      }`,
      `- **估算总费用**：\`${displayCost(o.cost_usd, cc)}\`（共 ${o.record_count} 次调用，活跃 ${o.day_count} 天）`,
      `- **缓存效率**：命中率 \`${summary.cacheRate.toFixed(1)}%\`，估算已节省 \`${displayCost(summary.savedUsd, cc)}\``,
      `- **最常用工具**：${summary.topTools[0] ? `${sourceLabel(summary.topTools[0].key)}（${fmtTokens(summary.topTools[0].total_tokens)} Tokens）` : '暂无'}`,
      `- **最烧钱项目**：${summary.topProject ? `${shortName(summary.topProject.key)}（${displayCost(summary.topProject.cost_usd, cc)} / ${fmtTokens(summary.topProject.total_tokens)} Tokens）` : '未标注项目'}`,
      `- **最长连续活跃**：本期连续 \`${summary.periodStreak}\` 天（历史最长 \`${summary.allTimeStreak}\` 天）`,
      `- **最晚写代码时段**：\`${summary.latestText}\`${summary.latestTag ? `（${summary.latestTag}）` : ''}`,
    ]
    if (summary.topTools.length > 0) {
      lines.push('', '## 工具用量分布')
      for (const t of summary.topTools) {
        const pct = o.total_tokens > 0 ? ((t.total_tokens / o.total_tokens) * 100).toFixed(1) : '0.0'
        lines.push(`- **${sourceLabel(t.key)}**：${fmtTokens(t.total_tokens)} Tokens（${pct}%）· ${displayCost(t.cost_usd, cc)}`)
      }
    }
    if (summary.topModels.length > 0) {
      lines.push('', '## 主力模型 Top 4')
      for (const m of summary.topModels) {
        const pct = o.total_tokens > 0 ? ((m.total_tokens / o.total_tokens) * 100).toFixed(1) : '0.0'
        lines.push(`- **${m.key}**：${fmtTokens(m.total_tokens)} Tokens（${pct}%）· ${displayCost(m.cost_usd, cc)}`)
      }
    }
    if (summary.topSession) {
      lines.push(
        '',
        '## 单会话最高消耗',
        `- 来源 \`${sourceLabel(summary.topSession.source)}\` · 模型 \`${summary.topSession.model_name}\` · ${summary.topSession.turns} 轮 · 共 ${fmtTokens(summary.topSession.total_tokens)} Tokens（单轮峰值输入 ${fmtTokens(summary.topSession.max_single_prompt)}）`,
      )
    }
    return lines.join('\n')
  }, [data, summary, cc])

  const showToast = (msg: string) => {
    setToast(msg)
    window.setTimeout(() => setToast(null), 3500)
  }

  async function handleCopyMd() {
    try {
      await navigator.clipboard.writeText(markdownText)
      showToast('已复制 Markdown 报告到剪贴板')
    } catch {
      setShowMd(true)
      showToast('请从下方文本框手动复制')
    }
  }

  async function handleSaveMd() {
    if (!markdownText) return
    const fileName = `token-report-${todayLocal()}.md`
    try {
      if (inTauri()) {
        const path = await pickSavePath(fileName, ['md', 'txt'])
        if (!path) return
        await writeTextFile(path, markdownText)
        showToast(`已保存 Markdown 至 ${path}`)
      } else {
        const blob = new Blob([markdownText], { type: 'text/markdown;charset=utf-8' })
        const url = URL.createObjectURL(blob)
        const a = document.createElement('a')
        a.href = url
        a.download = fileName
        a.click()
        URL.revokeObjectURL(url)
        showToast('已下载 Markdown 文件')
      }
    } catch (e) {
      showToast(`导出失败: ${String(e)}`)
    }
  }

  async function handleExportPng() {
    if (!data || !summary) return
    try {
      const bytes = await renderReportCanvasPng(data, summary, cc, cardTheme)
      const fileName = `token-report-${todayLocal()}.png`
      if (inTauri()) {
        const path = await pickSavePath(fileName, ['png'])
        if (!path) return
        await writeBinaryFile(path, Array.from(bytes))
        showToast(`已导出高清长图至 ${path}`)
      } else {
        const copy = new Uint8Array(bytes.byteLength)
        copy.set(bytes)
        const blob = new Blob([copy], { type: 'image/png' })
        const url = URL.createObjectURL(blob)
        const a = document.createElement('a')
        a.href = url
        a.download = fileName
        a.click()
        URL.revokeObjectURL(url)
        showToast('已下载高清 PNG 长图')
      }
    } catch (e) {
      showToast(`导出 PNG 失败: ${String(e)}`)
    }
  }

  if (!open) return null

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal-panel report-modal" onClick={(e) => e.stopPropagation()}>
        <div className="drawer-head">
          <div className="row" style={{ gap: 10 }}>
            <h3>生成用量复盘报告</h3>
            <div className="seg seg-sm">
              {(
                [
                  { k: 'week', l: '周报 (近7天)' },
                  { k: 'month', l: '月报 (本月)' },
                  { k: '30d', l: '近30天' },
                  { k: 'current', l: '当前筛选' },
                ] as { k: PresetKey; l: string }[]
              ).map((p) => (
                <button
                  key={p.k}
                  className={`seg-btn ${preset === p.k ? 'active' : ''}`}
                  onClick={() => setPreset(p.k)}
                >
                  {p.l}
                </button>
              ))}
            </div>
          </div>
          <button className="btn small" onClick={onClose}>
            <X size={14} />
            关闭
          </button>
        </div>

        <div className="report-modal-body">
          {/* 操作栏 */}
          <div className="row" style={{ justifyContent: 'space-between' }}>
            <div className="seg seg-sm">
              <button
                className={`seg-btn ${cardTheme === 'dark' ? 'active' : ''}`}
                onClick={() => setCardTheme('dark')}
              >
                暗夜极客卡
              </button>
              <button
                className={`seg-btn ${cardTheme === 'light' ? 'active' : ''}`}
                onClick={() => setCardTheme('light')}
              >
                清爽白卡
              </button>
            </div>
            <div className="row" style={{ gap: 8 }}>
              <button className="btn small" onClick={() => setShowMd((v) => !v)}>
                <FileText size={13} />
                {showMd ? '看卡片预览' : '看 Markdown'}
              </button>
              <button className="btn small" onClick={handleCopyMd} disabled={!summary}>
                <Copy size={13} />
                复制 Markdown
              </button>
              <button className="btn small" onClick={handleSaveMd} disabled={!summary}>
                <Download size={13} />
                保存 .md
              </button>
              <button className="btn primary small" onClick={handleExportPng} disabled={!summary}>
                <ImageIcon size={13} />
                导出高清 PNG 长图
              </button>
            </div>
          </div>

          {toast && <div className="ok-box">{toast}</div>}
          {loading && <p className="muted">正在汇总报告数据…</p>}

          {!loading && data && summary && !showMd && (
            <div className={`report-card-preview ${cardTheme}`}>
              <div className="rc-head">
                <div>
                  <div className="rc-badge">TOKEN USAGE TRACKER · 本地复盘报告</div>
                  <h2 className="rc-title">{data.label}</h2>
                </div>
                {summary.tokenDelta !== null && (
                  <span className="rc-delta">
                    环比 {summary.tokenDelta >= 0 ? '▲' : '▼'} {Math.abs(summary.tokenDelta).toFixed(1)}%
                  </span>
                )}
              </div>

              <div className="rc-kpi-grid">
                <div className="rc-kpi">
                  <div className="rc-kpi-label">总 Token 消耗</div>
                  <div className="rc-kpi-val">{fmtTokens(summary.o.total_tokens)}</div>
                  <div className="rc-kpi-sub">{summary.o.record_count} 次调用 · 活跃 {summary.o.day_count} 天</div>
                </div>
                <div className="rc-kpi">
                  <div className="rc-kpi-label">估算总花费</div>
                  <div className="rc-kpi-val rc-accent">{displayCost(summary.o.cost_usd, cc)}</div>
                  <div className="rc-kpi-sub">覆盖 {summary.o.model_count} 款模型</div>
                </div>
                <div className="rc-kpi">
                  <div className="rc-kpi-label">缓存命中省钱</div>
                  <div className="rc-kpi-val rc-ok">{displayCost(summary.savedUsd, cc)}</div>
                  <div className="rc-kpi-sub">命中率 {summary.cacheRate.toFixed(1)}%</div>
                </div>
              </div>

              <div className="rc-highlights">
                <div className="rc-hl-item">
                  <span className="rc-hl-label">最常用工具</span>
                  <strong>
                    {summary.topTools[0] ? sourceLabel(summary.topTools[0].key) : '暂无'}
                  </strong>
                </div>
                <div className="rc-hl-item">
                  <span className="rc-hl-label">最烧钱项目</span>
                  <strong>
                    {summary.topProject
                      ? `${shortName(summary.topProject.key)} (${displayCost(summary.topProject.cost_usd, cc)})`
                      : '未标注项目'}
                  </strong>
                </div>
                <div className="rc-hl-item">
                  <span className="rc-hl-label">最长连续活跃</span>
                  <strong>
                    {summary.periodStreak} 天（历史最高 {summary.allTimeStreak} 天）
                  </strong>
                </div>
                <div className="rc-hl-item">
                  <span className="rc-hl-label">最晚写代码时段</span>
                  <strong>
                    {summary.latestText} {summary.latestTag && `· ${summary.latestTag}`}
                  </strong>
                </div>
              </div>

              {summary.topTools.length > 0 && (
                <div className="rc-section">
                  <div className="rc-sec-title">工具用量 Top 4</div>
                  {summary.topTools.map((t) => {
                    const pct =
                      summary.o.total_tokens > 0
                        ? (t.total_tokens / summary.o.total_tokens) * 100
                        : 0
                    return (
                      <div className="rc-bar-row" key={t.key}>
                        <div className="rc-bar-head">
                          <span>{sourceLabel(t.key)}</span>
                          <span>
                            {fmtTokens(t.total_tokens)} ({pct.toFixed(1)}%) · {displayCost(t.cost_usd, cc)}
                          </span>
                        </div>
                        <div className="rc-bar-bg">
                          <div className="rc-bar-fill" style={{ width: `${Math.max(pct, 2)}%` }} />
                        </div>
                      </div>
                    )
                  })}
                </div>
              )}

              {summary.topModels.length > 0 && (
                <div className="rc-section">
                  <div className="rc-sec-title">主力模型 Top 4</div>
                  {summary.topModels.map((m) => {
                    const pct =
                      summary.o.total_tokens > 0
                        ? (m.total_tokens / summary.o.total_tokens) * 100
                        : 0
                    return (
                      <div className="rc-bar-row" key={m.key}>
                        <div className="rc-bar-head">
                          <span>{m.key}</span>
                          <span>
                            {fmtTokens(m.total_tokens)} ({pct.toFixed(1)}%) · {displayCost(m.cost_usd, cc)}
                          </span>
                        </div>
                        <div className="rc-bar-bg">
                          <div
                            className="rc-bar-fill rc-bar-fill-2"
                            style={{ width: `${Math.max(pct, 2)}%` }}
                          />
                        </div>
                      </div>
                    )
                  })}
                </div>
              )}

              <div className="rc-foot">
                <span>100% 本地统计 · 零数据上传</span>
                <span>生成于 {todayLocal()}</span>
              </div>
            </div>
          )}

          {!loading && showMd && (
            <textarea
              className="report-md-box"
              readOnly
              value={markdownText}
              rows={18}
            />
          )}
        </div>
      </div>
    </div>
  )
}

function shortName(raw: string): string {
  const cleaned = raw.replace(/[\\/]+$/, '')
  const parts = cleaned.split(/[\\/]/).filter(Boolean)
  if (parts.length <= 2) return cleaned || raw
  return `…/${parts.slice(-2).join('/')}`
}

/** 纯 Canvas 2D 渲染 2x 高清报告长图 PNG(零外部依赖) */
async function renderReportCanvasPng(
  data: ReportData,
  summary: {
    o: DashboardData['overview']
    cacheRate: number
    savedUsd: number
    tokenDelta: number | null
    topTools: DashboardData['by_source']
    topModels: DashboardData['by_model']
    topProject: DashboardData['by_project'][number] | null
    periodStreak: number
    allTimeStreak: number
    latestText: string
    latestTag: string
  },
  cc: CurrencyContext,
  theme: CardTheme,
): Promise<Uint8Array> {
  const W = 820
  const toolH = summary.topTools.length > 0 ? 44 + summary.topTools.length * 42 : 0
  const modelH = summary.topModels.length > 0 ? 44 + summary.topModels.length * 42 : 0
  const H = 480 + toolH + modelH + 54
  const dpr = 2

  const canvas = document.createElement('canvas')
  canvas.width = W * dpr
  canvas.height = H * dpr
  const ctx = canvas.getContext('2d')
  if (!ctx) throw new Error('Canvas 不可用')
  ctx.scale(dpr, dpr)

  const dark = theme === 'dark'
  const fg = dark ? '#f1f5f9' : '#0f172a'
  const muted = dark ? '#94a3b8' : '#64748b'
  const cardBg = dark ? 'rgba(30, 41, 59, 0.78)' : '#f8fafc'
  const border = dark ? 'rgba(148, 163, 184, 0.18)' : '#e2e8f0'
  const accent = dark ? '#60a5fa' : '#2563eb'
  const ok = dark ? '#4ade80' : '#16a34a'
  const fontBase = '"Segoe UI", "Microsoft YaHei", system-ui, sans-serif'

  // 背景渐变
  const grad = ctx.createLinearGradient(0, 0, W, H)
  if (dark) {
    grad.addColorStop(0, '#0b1120')
    grad.addColorStop(0.55, '#111827')
    grad.addColorStop(1, '#1e1b4b')
  } else {
    grad.addColorStop(0, '#ffffff')
    grad.addColorStop(1, '#eef2ff')
  }
  ctx.fillStyle = grad
  ctx.fillRect(0, 0, W, H)

  const roundRect = (x: number, y: number, w: number, h: number, r: number) => {
    ctx.beginPath()
    ctx.moveTo(x + r, y)
    ctx.arcTo(x + w, y, x + w, y + h, r)
    ctx.arcTo(x + w, y + h, x, y + h, r)
    ctx.arcTo(x, y + h, x, y, r)
    ctx.arcTo(x, y, x + w, y, r)
    ctx.closePath()
  }

  let y = 38
  // Header
  ctx.fillStyle = accent
  ctx.font = `600 12px ${fontBase}`
  ctx.fillText('TOKEN USAGE TRACKER · 本地复盘报告', 40, y)
  y += 30
  ctx.fillStyle = fg
  ctx.font = `700 24px ${fontBase}`
  ctx.fillText(data.label, 40, y)

  if (summary.tokenDelta !== null) {
    const tag = `环比 ${summary.tokenDelta >= 0 ? '▲' : '▼'} ${Math.abs(summary.tokenDelta).toFixed(1)}%`
    ctx.font = `600 13px ${fontBase}`
    const tw = ctx.measureText(tag).width + 20
    roundRect(W - 40 - tw, y - 20, tw, 26, 13)
    ctx.fillStyle = dark ? 'rgba(96, 165, 250, 0.18)' : '#dbeafe'
    ctx.fill()
    ctx.fillStyle = accent
    ctx.fillText(tag, W - 40 - tw + 10, y - 3)
  }

  y += 28
  // 3 KPI Cards
  const kpiW = (W - 80 - 24) / 3
  const kpis = [
    {
      label: '总 Token 消耗',
      val: fmtTokens(summary.o.total_tokens),
      sub: `${summary.o.record_count} 次调用 · 活跃 ${summary.o.day_count} 天`,
      color: fg,
    },
    {
      label: '估算总花费',
      val: displayCost(summary.o.cost_usd, cc),
      sub: `覆盖 ${summary.o.model_count} 款模型`,
      color: accent,
    },
    {
      label: '缓存命中省钱',
      val: displayCost(summary.savedUsd, cc),
      sub: `命中率 ${summary.cacheRate.toFixed(1)}%`,
      color: ok,
    },
  ]
  kpis.forEach((k, idx) => {
    const x = 40 + idx * (kpiW + 12)
    roundRect(x, y, kpiW, 102, 12)
    ctx.fillStyle = cardBg
    ctx.fill()
    ctx.strokeStyle = border
    ctx.lineWidth = 1
    ctx.stroke()

    ctx.fillStyle = muted
    ctx.font = `500 12px ${fontBase}`
    ctx.fillText(k.label, x + 16, y + 26)

    ctx.fillStyle = k.color
    ctx.font = `700 24px ${fontBase}`
    ctx.fillText(k.val, x + 16, y + 60)

    ctx.fillStyle = muted
    ctx.font = `400 12px ${fontBase}`
    ctx.fillText(k.sub, x + 16, y + 84)
  })

  y += 122
  // 4 Highlight items (2x2)
  const hlW = (W - 80 - 12) / 2
  const highlights = [
    {
      label: '最常用工具',
      val: summary.topTools[0] ? sourceLabel(summary.topTools[0].key) : '暂无',
    },
    {
      label: '最烧钱项目',
      val: summary.topProject
        ? `${shortName(summary.topProject.key)} (${displayCost(summary.topProject.cost_usd, cc)})`
        : '未标注项目',
    },
    {
      label: '最长连续活跃',
      val: `本期 ${summary.periodStreak} 天（历史最高 ${summary.allTimeStreak} 天）`,
    },
    {
      label: '最晚写代码时段',
      val: `${summary.latestText}${summary.latestTag ? ` · ${summary.latestTag}` : ''}`,
    },
  ]
  highlights.forEach((h, idx) => {
    const col = idx % 2
    const row = Math.floor(idx / 2)
    const x = 40 + col * (hlW + 12)
    const hy = y + row * 68
    roundRect(x, hy, hlW, 56, 10)
    ctx.fillStyle = cardBg
    ctx.fill()
    ctx.strokeStyle = border
    ctx.stroke()

    ctx.fillStyle = muted
    ctx.font = `500 11.5px ${fontBase}`
    ctx.fillText(h.label, x + 14, hy + 20)

    ctx.fillStyle = fg
    ctx.font = `600 14px ${fontBase}`
    ctx.fillText(h.val.slice(0, 34), x + 14, hy + 42)
  })

  y += 156

  const drawBarSection = (
    title: string,
    items: { name: string; tokens: number; costUsd: number | null }[],
    barColor: string,
  ) => {
    if (items.length === 0) return
    ctx.fillStyle = fg
    ctx.font = `700 14px ${fontBase}`
    ctx.fillText(title, 40, y)
    y += 18
    for (const item of items) {
      const pct = summary.o.total_tokens > 0 ? (item.tokens / summary.o.total_tokens) * 100 : 0
      ctx.fillStyle = fg
      ctx.font = `500 13px ${fontBase}`
      ctx.fillText(item.name.slice(0, 32), 40, y + 14)

      const rightText = `${fmtTokens(item.tokens)} (${pct.toFixed(1)}%) · ${displayCost(item.costUsd, cc)}`
      ctx.fillStyle = muted
      ctx.font = `500 12px ${fontBase}`
      const rw = ctx.measureText(rightText).width
      ctx.fillText(rightText, W - 40 - rw, y + 14)

      roundRect(40, y + 22, W - 80, 8, 4)
      ctx.fillStyle = dark ? 'rgba(148, 163, 184, 0.16)' : '#e2e8f0'
      ctx.fill()

      const fw = Math.max(8, ((W - 80) * pct) / 100)
      roundRect(40, y + 22, fw, 8, 4)
      ctx.fillStyle = barColor
      ctx.fill()

      y += 42
    }
    y += 12
  }

  drawBarSection(
    '工具用量 Top 4',
    summary.topTools.map((t) => ({
      name: sourceLabel(t.key),
      tokens: t.total_tokens,
      costUsd: t.cost_usd,
    })),
    '#3b82f6',
  )

  drawBarSection(
    '主力模型 Top 4',
    summary.topModels.map((m) => ({
      name: m.key,
      tokens: m.total_tokens,
      costUsd: m.cost_usd,
    })),
    '#10b981',
  )

  // Footer
  ctx.fillStyle = muted
  ctx.font = `400 12px ${fontBase}`
  ctx.fillText('100% 本地统计 · 零数据上传', 40, H - 24)
  const dateStr = `生成于 ${todayLocal()}`
  const dw = ctx.measureText(dateStr).width
  ctx.fillText(dateStr, W - 40 - dw, H - 24)

  const blob: Blob = await new Promise((resolve, reject) => {
    canvas.toBlob((b) => (b ? resolve(b) : reject(new Error('PNG 编码失败'))), 'image/png')
  })
  const buf = await blob.arrayBuffer()
  return new Uint8Array(buf)
}
