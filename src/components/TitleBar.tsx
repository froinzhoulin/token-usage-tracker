import { useEffect, useState } from 'react'
import { getCurrentWindow } from '@tauri-apps/api/window'
import {
  Copy,
  Database,
  Minus,
  Monitor,
  Moon,
  Palette,
  Square,
  Sun,
  X,
  Zap,
} from 'lucide-react'

import { inTauri, type HealthInfo } from '../api/client'
import { type AccentTheme, type ThemeMode } from '../utils/theme'

const ACCENT_ORDER: { key: AccentTheme; label: string; color: string }[] = [
  { key: 'indigo', label: '星云蓝紫', color: '#6366f1' },
  { key: 'emerald', label: '极光青翠', color: '#10b981' },
  { key: 'violet', label: '紫晶幻彩', color: '#a855f7' },
]

interface TitleBarProps {
  health: HealthInfo | null
  themeMode: ThemeMode
  onCycleTheme: () => void
  accent: AccentTheme
  onChangeAccent: (a: AccentTheme) => void
}

export default function TitleBar({
  health,
  themeMode,
  onCycleTheme,
  accent,
  onChangeAccent,
}: TitleBarProps) {
  const isDesktop = inTauri()
  const [maximized, setMaximized] = useState(false)

  useEffect(() => {
    if (!isDesktop) return
    const win = getCurrentWindow()
    win.isMaximized().then(setMaximized).catch(() => {})
    let unlisten: (() => void) | undefined
    win
      .onResized(() => {
        win.isMaximized().then(setMaximized).catch(() => {})
      })
      .then((fn) => {
        unlisten = fn
      })
      .catch(() => {})
    return () => {
      unlisten?.()
    }
  }, [isDesktop])

  const handleMinimize = () => {
    if (!isDesktop) return
    getCurrentWindow().minimize().catch(() => {})
  }

  const handleToggleMaximize = () => {
    if (!isDesktop) return
    const win = getCurrentWindow()
    win
      .toggleMaximize()
      .then(() => win.isMaximized().then(setMaximized))
      .catch(() => {})
  }

  const handleClose = () => {
    if (!isDesktop) return
    getCurrentWindow().close().catch(() => {})
  }

  const cycleAccent = () => {
    const idx = ACCENT_ORDER.findIndex((a) => a.key === accent)
    const next = ACCENT_ORDER[(idx + 1) % ACCENT_ORDER.length].key
    onChangeAccent(next)
  }

  const accentInfo = ACCENT_ORDER.find((a) => a.key === accent) ?? ACCENT_ORDER[0]
  const themeLabel =
    themeMode === 'dark' ? '深色模式' : themeMode === 'light' ? '浅色模式' : '跟随系统'

  return (
    <header
      className="titlebar"
      data-tauri-drag-region
      onDoubleClick={(e) => {
        if ((e.target as HTMLElement).closest('button')) return
        handleToggleMaximize()
      }}
    >
      <div className="titlebar-left" data-tauri-drag-region>
        <div className="brand-mark" data-tauri-drag-region>
          <Zap size={13} strokeWidth={2.4} />
        </div>
        <span className="titlebar-appname" data-tauri-drag-region>
          Token Usage Tracker
        </span>
        <span className="titlebar-ver" title={health?.db_path ?? ''} data-tauri-drag-region>
          v{health?.app_version ?? __APP_VERSION__}
          {!isDesktop && ' · Web 预览'}
        </span>
      </div>

      <div className="titlebar-center" data-tauri-drag-region>
        <div className="titlebar-pill" data-tauri-drag-region>
          <span className="live-dot" />
          <Database size={12} strokeWidth={2} />
          <span data-tauri-drag-region>100% 本地 SQLite · 零数据上传</span>
        </div>
      </div>

      <div className="titlebar-right">
        <button
          type="button"
          className="win-btn"
          onClick={cycleAccent}
          title={`切换微光主色（当前：${accentInfo.label}）`}
        >
          <Palette size={14} strokeWidth={1.9} style={{ color: accentInfo.color }} />
        </button>

        <button
          type="button"
          className="win-btn"
          onClick={onCycleTheme}
          title={`切换明暗外观（当前：${themeLabel}）`}
        >
          {themeMode === 'dark' ? (
            <Moon size={14} strokeWidth={1.9} />
          ) : themeMode === 'light' ? (
            <Sun size={14} strokeWidth={1.9} />
          ) : (
            <Monitor size={14} strokeWidth={1.9} />
          )}
        </button>

        {isDesktop && (
          <>
            <button type="button" className="win-btn" onClick={handleMinimize} title="最小化">
              <Minus size={14} strokeWidth={1.9} />
            </button>
            <button
              type="button"
              className="win-btn"
              onClick={handleToggleMaximize}
              title={maximized ? '向下还原' : '最大化'}
            >
              {maximized ? <Copy size={12} strokeWidth={1.9} /> : <Square size={12} strokeWidth={1.9} />}
            </button>
            <button type="button" className="win-btn close" onClick={handleClose} title="关闭">
              <X size={15} strokeWidth={1.9} />
            </button>
          </>
        )}
      </div>
    </header>
  )
}
