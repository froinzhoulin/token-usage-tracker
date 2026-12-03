import { useEffect, useState } from 'react'
import {
  getHealth,
  getSettings,
  inTauri,
  setSettings,
  type HealthInfo,
  type SettingsView,
} from './api/client'
import Dashboard, { type AnalyticsView } from './pages/Dashboard'
import Records from './pages/Records'
import CollectPage from './pages/CollectPage'
import SettingsPage from './pages/Settings'
import { applyTheme, getStoredTheme, type ThemeMode } from './utils/theme'
import './styles/global.css'

type MainTab = 'analytics' | 'records' | 'collect' | 'settings'

const ANALYTICS_NAV: { key: AnalyticsView; label: string; icon: string }[] = [
  { key: 'overview', label: '总览仪表盘', icon: '◈' },
  { key: 'cost', label: '成本与效率', icon: '◎' },
  { key: 'sessions', label: '会话与项目', icon: '◫' },
  { key: 'patterns', label: '时间与习惯', icon: '◷' },
]

const MANAGE_NAV: { key: Exclude<MainTab, 'analytics'>; label: string; icon: string }[] = [
  { key: 'records', label: '用量明细', icon: '☰' },
  { key: 'collect', label: '采集与上报', icon: '⇄' },
  { key: 'settings', label: '系统设置', icon: '⚙' },
]

const THEME_CYCLE: { mode: ThemeMode; label: string; icon: string }[] = [
  { mode: 'system', label: '跟随系统', icon: '◐' },
  { mode: 'light', label: '浅色模式', icon: '☀' },
  { mode: 'dark', label: '深色模式', icon: '☾' },
]

export default function App() {
  const [tab, setTab] = useState<MainTab>('analytics')
  const [analyticsView, setAnalyticsView] = useState<AnalyticsView>('overview')
  const [health, setHealth] = useState<HealthInfo | null>(null)
  const [themeMode, setThemeMode] = useState<ThemeMode>(() => getStoredTheme())
  const [settingsCache, setSettingsCache] = useState<SettingsView | null>(null)

  useEffect(() => {
    applyTheme(themeMode)
  }, [themeMode])

  useEffect(() => {
    getHealth()
      .then(setHealth)
      .catch(() => {})
    getSettings()
      .then((s) => {
        setSettingsCache(s)
        if (s.theme === 'light' || s.theme === 'dark' || s.theme === 'system') {
          setThemeMode(s.theme)
          applyTheme(s.theme)
        }
      })
      .catch(() => {})
  }, [])

  function cycleTheme() {
    const idx = THEME_CYCLE.findIndex((t) => t.mode === themeMode)
    const next = THEME_CYCLE[(idx + 1) % THEME_CYCLE.length].mode
    setThemeMode(next)
    applyTheme(next)
    if (settingsCache) {
      const updated = { ...settingsCache, theme: next }
      setSettingsCache(updated)
      setSettings(updated).catch(() => {})
    }
  }

  const themeInfo = THEME_CYCLE.find((t) => t.mode === themeMode) ?? THEME_CYCLE[0]

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="sidebar-brand">
          <div className="brand-mark">T</div>
          <div className="brand-text">
            <div className="brand-title">Token Tracker</div>
            <div className="brand-ver" title={health?.db_path ?? ''}>
              v{health?.app_version ?? '1.0.0'}
              {!inTauri() && ' · 预览'}
            </div>
          </div>
        </div>

        <nav className="sidebar-nav">
          <div className="sidebar-group-label">数据分析</div>
          {ANALYTICS_NAV.map((item) => {
            const active = tab === 'analytics' && analyticsView === item.key
            return (
              <button
                key={item.key}
                className={`side-btn ${active ? 'active' : ''}`}
                onClick={() => {
                  setTab('analytics')
                  setAnalyticsView(item.key)
                }}
              >
                <span className="side-ico">{item.icon}</span>
                <span>{item.label}</span>
              </button>
            )
          })}

          <div className="sidebar-group-label" style={{ marginTop: 14 }}>
            数据与管理
          </div>
          {MANAGE_NAV.map((item) => (
            <button
              key={item.key}
              className={`side-btn ${tab === item.key ? 'active' : ''}`}
              onClick={() => setTab(item.key)}
            >
              <span className="side-ico">{item.icon}</span>
              <span>{item.label}</span>
            </button>
          ))}
        </nav>

        <div className="sidebar-foot">
          <button
            className="theme-toggle-btn"
            onClick={cycleTheme}
            title="点击切换界面主题（跟随系统 / 浅色 / 深色）"
          >
            <span className="side-ico">{themeInfo.icon}</span>
            <span>{themeInfo.label}</span>
          </button>
          <div className="sidebar-privacy">100% 本地 SQLite · 零上传</div>
        </div>
      </aside>

      <div className="main-area">
        <main className="content">
          {tab === 'analytics' && (
            <Dashboard
              view={analyticsView}
              onChangeView={setAnalyticsView}
              onOpenSettings={() => setTab('settings')}
            />
          )}
          {tab === 'records' && <Records />}
          {tab === 'collect' && <CollectPage />}
          {tab === 'settings' && <SettingsPage />}
        </main>

        {health && !health.db_ready && inTauri() && (
          <footer className="warn-bar">后端未就绪: {health.message}</footer>
        )}
      </div>
    </div>
  )
}
