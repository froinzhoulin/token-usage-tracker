import { useMemo, useState } from 'react'

import type { TrendPoint } from '../api/client'
import { costNumber, displayCost, fmtTokens, localDateStr, type CurrencyContext } from '../utils/format'

type MetricKey = 'tokens' | 'cost' | 'calls'

interface CalendarHeatmapProps {
  /** 全量(不限日期范围, 已按来源筛选)的按日趋势数据 */
  data: TrendPoint[]
  cc: CurrencyContext
  /** 当前来源展示名(空串表示全部软件) */
  sourceTitle?: string
}

interface MonthBlock {
  year: number
  month: number // 1..12
  label: string
  /** 首日之前需要补齐的空格数(以周一为第一列: 0..6) */
  leadingBlanks: number
  days: {
    date: string // YYYY-MM-DD
    dayNum: number
    future: boolean
    isToday: boolean
    point: TrendPoint | null
    value: number
    level: 0 | 1 | 2 | 3 | 4
  }[]
  activeDays: number
}

const WEEKDAYS = ['一', '二', '三', '四', '五', '六', '日']

const METRIC_OPTIONS: { key: MetricKey; label: string }[] = [
  { key: 'tokens', label: 'Token' },
  { key: 'cost', label: '费用' },
  { key: 'calls', label: '次数' },
]

function pad2(n: number): string {
  return String(n).padStart(2, '0')
}

function metricValue(p: TrendPoint | null, metric: MetricKey, cc: CurrencyContext): number {
  if (!p) return 0
  if (metric === 'cost') return costNumber(p.cost_usd, cc)
  if (metric === 'calls') return p.record_count
  return p.total_tokens
}

/** 计算非零数值的 4 档分位阈值(避免单个极大值压扁其余日期颜色) */
function computeThresholds(values: number[]): [number, number, number] {
  const pos = values.filter((v) => v > 0).sort((a, b) => a - b)
  if (pos.length === 0) return [1, 2, 3]
  if (pos.length < 4) {
    const max = pos[pos.length - 1]
    return [max * 0.25, max * 0.5, max * 0.75]
  }
  const at = (q: number) => pos[Math.min(pos.length - 1, Math.floor((pos.length - 1) * q))]
  return [at(0.25), at(0.55), at(0.82)]
}

function toLevel(value: number, [t1, t2, t3]: [number, number, number]): 0 | 1 | 2 | 3 | 4 {
  if (value <= 0) return 0
  if (value <= t1) return 1
  if (value <= t2) return 2
  if (value <= t3) return 3
  return 4
}

export default function CalendarHeatmap({ data, cc, sourceTitle }: CalendarHeatmapProps) {
  const today = useMemo(() => new Date(), [])
  const todayStr = useMemo(() => localDateStr(today), [today])
  const currentYear = today.getFullYear()

  const [metric, setMetric] = useState<MetricKey>('tokens')
  /** 'recent1' | 'recent3' | 'recent6' | 'recent12' 或具体年份字符串如 '2026' */
  const [period, setPeriod] = useState<string>('recent12')
  const [hovered, setHovered] = useState<string | null>(null)
  const [pinned, setPinned] = useState<string | null>(null)

  const dataByDay = useMemo(() => {
    const map = new Map<string, TrendPoint>()
    for (const p of data) {
      map.set(p.day, p)
    }
    return map
  }, [data])

  // 可选年份(至少包含今年 + 数据中出现过的历史年份)
  const years = useMemo(() => {
    const set = new Set<number>([currentYear])
    for (const p of data) {
      const y = Number(p.day.slice(0, 4))
      if (y >= 2000 && y <= 2100) set.add(y)
    }
    return Array.from(set).sort((a, b) => b - a)
  }, [data, currentYear])

  // 计算要展示的月份列表
  const monthSpecs = useMemo(() => {
    const list: { year: number; month: number }[] = []
    if (period.startsWith('recent')) {
      const count = Math.max(1, Number(period.slice(6)) || 12)
      const endY = today.getFullYear()
      const endM = today.getMonth() // 0..11
      for (let offset = count - 1; offset >= 0; offset--) {
        const d = new Date(endY, endM - offset, 1)
        list.push({ year: d.getFullYear(), month: d.getMonth() + 1 })
      }
    } else {
      const y = Number(period) || currentYear
      for (let m = 1; m <= 12; m++) {
        list.push({ year: y, month: m })
      }
    }
    return list
  }, [period, today, currentYear])

  // 构建 12 个月的网格数据 + 统计摘要
  const { months, summary } = useMemo(() => {
    // 先收集可见范围内的所有值, 统一计算分位阈值
    const allValues: number[] = []
    const rawDays: {
      year: number
      month: number
      leadingBlanks: number
      items: { date: string; dayNum: number; future: boolean; isToday: boolean; point: TrendPoint | null; value: number }[]
    }[] = []

    for (const spec of monthSpecs) {
      const daysInMonth = new Date(spec.year, spec.month, 0).getDate()
      const firstDow = new Date(spec.year, spec.month - 1, 1).getDay() // 0=日..6=六
      const leadingBlanks = (firstDow + 6) % 7 // 转为周一=0..周日=6
      const items = []
      for (let d = 1; d <= daysInMonth; d++) {
        const date = `${spec.year}-${pad2(spec.month)}-${pad2(d)}`
        const point = dataByDay.get(date) ?? null
        const value = metricValue(point, metric, cc)
        if (value > 0) allValues.push(value)
        items.push({
          date,
          dayNum: d,
          future: date > todayStr,
          isToday: date === todayStr,
          point,
          value,
        })
      }
      rawDays.push({ year: spec.year, month: spec.month, leadingBlanks, items })
    }

    const thresholds = computeThresholds(allValues)
    let activeDays = 0
    let maxStreak = 0
    let runStreak = 0
    let peakDate: string | null = null
    let peakValue = 0

    const built: MonthBlock[] = rawDays.map((m) => {
      let monthActive = 0
      const days = m.items.map((it) => {
        const level = toLevel(it.value, thresholds)
        if (!it.future) {
          if (it.value > 0) {
            activeDays++
            monthActive++
            runStreak++
            if (runStreak > maxStreak) maxStreak = runStreak
            if (it.value > peakValue) {
              peakValue = it.value
              peakDate = it.date
            }
          } else {
            runStreak = 0
          }
        }
        return { ...it, level }
      })
      const showYear = period.startsWith('recent') && (m.month === 1 || m === rawDays[0])
      return {
        year: m.year,
        month: m.month,
        label: showYear ? `${m.year}年${m.month}月` : `${m.month}月`,
        leadingBlanks: m.leadingBlanks,
        days,
        activeDays: monthActive,
      }
    })

    // 计算截至今天(或昨天)的当前连续使用天数
    let currentStreak = 0
    const cursor = new Date(today.getFullYear(), today.getMonth(), today.getDate())
    // 若今天还没记录, 允许从昨天起算连续天数
    if (metricValue(dataByDay.get(localDateStr(cursor)) ?? null, metric, cc) <= 0) {
      cursor.setDate(cursor.getDate() - 1)
    }
    while (currentStreak < 3660) {
      const k = localDateStr(cursor)
      if (metricValue(dataByDay.get(k) ?? null, metric, cc) > 0) {
        currentStreak++
        cursor.setDate(cursor.getDate() - 1)
      } else {
        break
      }
    }

    return {
      months: built,
      summary: { activeDays, maxStreak, currentStreak, peakDate, peakValue },
    }
  }, [monthSpecs, dataByDay, metric, cc, todayStr, today, period])

  const inspectDate = hovered ?? pinned
  const inspectPoint = inspectDate ? (dataByDay.get(inspectDate) ?? null) : null

  return (
    <div className="panel heatmap-panel">
      <div className="panel-head">
        <div className="heatmap-title-wrap">
          <h3>
            使用日历点状图
            {sourceTitle && <span className="rank-head-meta">（{sourceTitle}）</span>}
          </h3>
          <div className="heatmap-summary">
            <span>
              活跃 <strong>{summary.activeDays}</strong> 天
            </span>
            <span>
              最长连续 <strong>{summary.maxStreak}</strong> 天
            </span>
            <span>
              当前连续 <strong>{summary.currentStreak}</strong> 天
            </span>
            {summary.peakDate && (
              <span>
                峰值 <strong>{summary.peakDate}</strong>
              </span>
            )}
          </div>
        </div>
        <div className="panel-tools">
          <select
            className="heatmap-select"
            value={period}
            onChange={(e) => setPeriod(e.target.value)}
            title="切换月份跨度或年份"
          >
            <option value="recent1">近 1 个月</option>
            <option value="recent3">近 3 个月</option>
            <option value="recent6">近 6 个月</option>
            <option value="recent12">近 12 个月</option>
            {years.map((y) => (
              <option key={y} value={String(y)}>
                {y} 年
              </option>
            ))}
          </select>
          <div className="seg seg-sm">
            {METRIC_OPTIONS.map((m) => (
              <button
                key={m.key}
                className={`seg-btn ${metric === m.key ? 'active' : ''}`}
                onClick={() => setMetric(m.key)}
              >
                {m.label}
              </button>
            ))}
          </div>
        </div>
      </div>

      {/* 按月分块点阵 */}
      <div
        className={`cal-months-grid${months.length <= 3 ? ` cols-${months.length}` : ''}`}
      >
        {months.map((m) => (
          <div className="cal-month-card" key={`${m.year}-${m.month}`}>
            <div className="cal-month-head">
              <span className="cal-month-name">{m.label}</span>
              <span className="cal-month-count">{m.activeDays > 0 ? `${m.activeDays}天` : ''}</span>
            </div>
            <div className="cal-weekdays">
              {WEEKDAYS.map((w) => (
                <span key={w}>{w}</span>
              ))}
            </div>
            <div className="cal-days-grid">
              {Array.from({ length: m.leadingBlanks }, (_, i) => (
                <span key={`b-${i}`} className="cal-dot blank" />
              ))}
              {m.days.map((d) => {
                const isSelected = pinned === d.date
                const tip = d.point
                  ? `${d.date}\n总 Token: ${fmtTokens(d.point.total_tokens)} (输入 ${fmtTokens(d.point.prompt_tokens)} / 输出 ${fmtTokens(d.point.completion_tokens)})\n费用: ${displayCost(d.point.cost_usd, cc)}\n调用: ${d.point.record_count} 次`
                  : `${d.date} · 无使用记录`
                return (
                  <button
                    key={d.date}
                    type="button"
                    className={`cal-dot lv-${d.level}${d.future ? ' future' : ''}${d.isToday ? ' today' : ''}${isSelected ? ' selected' : ''}`}
                    title={tip}
                    aria-label={tip}
                    onMouseEnter={() => setHovered(d.date)}
                    onMouseLeave={() => setHovered((cur) => (cur === d.date ? null : cur))}
                    onClick={() => setPinned((cur) => (cur === d.date ? null : d.date))}
                  />
                )
              })}
            </div>
          </div>
        ))}
      </div>

      {/* 底部：日期详情条 + 颜色图例 */}
      <div className="cal-footer">
        <div className="cal-detail">
          {inspectDate ? (
            inspectPoint ? (
              <>
                <strong>{inspectDate}</strong>
                <span>总计 {fmtTokens(inspectPoint.total_tokens)} Token</span>
                <span className="muted">
                  （输入 {fmtTokens(inspectPoint.prompt_tokens)} · 输出 {fmtTokens(inspectPoint.completion_tokens)}
                  {inspectPoint.cached_tokens > 0 && ` · 缓存 ${fmtTokens(inspectPoint.cached_tokens)}`}）
                </span>
                <span>费用 {displayCost(inspectPoint.cost_usd, cc)}</span>
                <span>{inspectPoint.record_count} 次调用</span>
              </>
            ) : (
              <>
                <strong>{inspectDate}</strong>
                <span className="muted">当天无使用记录</span>
              </>
            )
          ) : (
            <span className="muted">悬停或点击任意日期圆点查看当天详细用量（颜色越深用量越高）</span>
          )}
        </div>
        <div className="cal-legend">
          <span>少</span>
          <span className="cal-dot lv-0 legend-dot" />
          <span className="cal-dot lv-1 legend-dot" />
          <span className="cal-dot lv-2 legend-dot" />
          <span className="cal-dot lv-3 legend-dot" />
          <span className="cal-dot lv-4 legend-dot" />
          <span>多</span>
        </div>
      </div>
    </div>
  )
}
