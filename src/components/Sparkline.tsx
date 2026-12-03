import { useId } from 'react'

/** 轻量级纯 SVG 渐变迷你趋势线(Sparkline), 带末端微光点 */
interface SparklineProps {
  values: number[]
  color?: string
}

export default function Sparkline({ values, color = '#6366f1' }: SparklineProps) {
  const gradId = useId()
  if (values.length < 2) return null

  const w = 148
  const h = 30
  const padX = 4
  const padY = 4
  const max = Math.max(...values, 1e-9)
  const min = Math.min(...values, 0)
  const span = Math.max(max - min, 1e-9)
  const stepX = (w - padX * 2) / (values.length - 1)

  const coords = values.map((v, i) => {
    const x = padX + i * stepX
    const y = h - padY - ((v - min) / span) * (h - padY * 2)
    return { x, y }
  })

  const polyline = coords.map((c) => `${c.x.toFixed(1)},${c.y.toFixed(1)}`).join(' ')
  const last = coords[coords.length - 1]
  const area = `${padX},${h - 1} ${polyline} ${last.x.toFixed(1)},${h - 1}`

  return (
    <svg
      className="sparkline-svg"
      viewBox={`0 0 ${w} ${h}`}
      preserveAspectRatio="none"
      aria-hidden="true"
    >
      <defs>
        <linearGradient id={gradId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor={color} stopOpacity={0.34} />
          <stop offset="100%" stopColor={color} stopOpacity={0.0} />
        </linearGradient>
      </defs>
      <polygon points={area} fill={`url(#${gradId})`} />
      <polyline
        points={polyline}
        fill="none"
        stroke={color}
        strokeWidth={1.85}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <circle cx={last.x} cy={last.y} r={2.6} fill={color} />
    </svg>
  )
}
