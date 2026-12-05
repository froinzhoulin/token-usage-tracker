import { useEffect, useMemo, useState } from 'react'
import {
  AlertTriangle,
  Bell,
  CheckCircle2,
  Coins,
  DatabaseBackup,
  Download,
  FolderOpen,
  Globe,
  HardDrive,
  Monitor,
  Moon,
  Palette,
  Power,
  RefreshCw,
  RotateCcw,
  Save,
  Sun,
  Wallet,
} from 'lucide-react'

import {
  backupDb,
  checkAppUpdate,
  exportData,
  getSettings,
  hermesStatus,
  listPrices,
  pickDirectory,
  pickOpenPath,
  pickSavePath,
  recomputeMissingCosts,
  restoreDb,
  sendTestNotification,
  setSettings,
  syncPricesFromUrl,
  upsertCustomPrice,
  writeTextFile,
  type HermesWatcherInfo,
  type ModelPrice,
  type SettingsView,
  type UpdateCheckResult,
} from '../api/client'
import { fmtCostNumber } from '../utils/format'
import { applyTheme, useAccent, type AccentTheme, type ThemeMode } from '../utils/theme'

const ACCENT_OPTIONS: { key: AccentTheme; label: string; color: string }[] = [
  { key: 'indigo', label: '星云蓝紫', color: '#6366f1' },
  { key: 'emerald', label: '极光青翠', color: '#10b981' },
  { key: 'violet', label: '紫晶幻彩', color: '#a855f7' },
]

export default function SettingsPage() {
  const [settings, setSettingsState] = useState<SettingsView>({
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
  })
  const [accent, setAccent] = useAccent()
  const [monthlyInput, setMonthlyInput] = useState('')
  const [dailyInput, setDailyInput] = useState('')
  const [prices, setPrices] = useState<ModelPrice[]>([])
  const [hmInfo, setHmInfo] = useState<HermesWatcherInfo | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [okMsg, setOkMsg] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [confirmRestore, setConfirmRestore] = useState(false)
  const [priceSyncUrl, setPriceSyncUrl] = useState('')
  const [syncingPrices, setSyncingPrices] = useState(false)
  const [updateRepo, setUpdateRepo] = useState('')
  const [checkingUpdate, setCheckingUpdate] = useState(false)
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null)

  // 自定义单价表单
  const [newPrice, setNewPrice] = useState({
    provider_code: '',
    provider_name: '',
    model_name: '',
    input: '',
    output: '',
    cached: '',
  })

  const cc = useMemo(
    () => ({
      display: (settings.display_currency as 'CNY' | 'USD') || 'CNY',
      usdCnyRate: settings.usd_cny_rate,
    }),
    [settings],
  )

  const flash = (msg: string, isErr = false) => {
    if (isErr) {
      setError(msg)
      setOkMsg(null)
    } else {
      setOkMsg(msg)
      setError(null)
    }
    window.setTimeout(() => {
      setError(null)
      setOkMsg(null)
    }, 4500)
  }

  useEffect(() => {
    getSettings()
      .then((s) => {
        setSettingsState(s)
        const rate = s.display_currency === 'USD' ? 1 : s.usd_cny_rate
        setMonthlyInput(s.monthly_budget_usd ? (s.monthly_budget_usd * rate).toFixed(2) : '')
        setDailyInput(s.daily_budget_usd ? (s.daily_budget_usd * rate).toFixed(2) : '')
      })
      .catch((e) => flash(String(e), true))
    listPrices().then(setPrices).catch((e) => flash(String(e), true))
    hermesStatus().then(setHmInfo).catch(() => {})
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  async function saveSettings(override?: Partial<SettingsView>) {
    try {
      const merged = { ...settings, ...override }
      const rate = merged.display_currency === 'USD' ? 1 : merged.usd_cny_rate || 7.1
      const mVal = Number(monthlyInput)
      const dVal = Number(dailyInput)
      const payload: SettingsView = {
        ...merged,
        monthly_budget_usd:
          monthlyInput.trim() && !Number.isNaN(mVal) && mVal > 0 ? mVal / rate : null,
        daily_budget_usd:
          dailyInput.trim() && !Number.isNaN(dVal) && dVal > 0 ? dVal / rate : null,
      }
      await setSettings(payload)
      setSettingsState(payload)
      applyTheme(payload.theme as ThemeMode)
      hermesStatus().then(setHmInfo).catch(() => {})
      flash('设置已保存并立即生效')
    } catch (e) {
      flash(String(e), true)
    }
  }

  async function browseHermesHome() {
    try {
      const dir = await pickDirectory('选择 Hermes 数据目录（含 state.db）')
      if (!dir) return
      setSettingsState((s) => ({ ...s, hermes_home: dir }))
    } catch (e) {
      flash(String(e), true)
    }
  }

  async function addCustomPrice() {
    const input = Number(newPrice.input)
    const output = Number(newPrice.output)
    if (!newPrice.model_name.trim()) {
      flash('请填写模型名', true)
      return
    }
    if (Number.isNaN(input) || Number.isNaN(output)) {
      flash('请输入合法的输入/输出单价', true)
      return
    }
    try {
      const providerCode = newPrice.provider_code.trim() || 'custom'
      await upsertCustomPrice({
        provider_code: providerCode,
        provider_name: newPrice.provider_name.trim() || providerCode,
        model_name: newPrice.model_name.trim(),
        input_per_mtok: input,
        output_per_mtok: output,
        cached_input_per_mtok: newPrice.cached.trim() ? Number(newPrice.cached) : null,
      })
      const ps = await listPrices()
      setPrices(ps)
      setNewPrice({ provider_code: '', provider_name: '', model_name: '', input: '', output: '', cached: '' })
      flash('自定义单价已保存')
    } catch (e) {
      flash(String(e), true)
    }
  }

  async function handleExport() {
    try {
      setBusy(true)
      const payload = await exportData({}, 'csv')
      const target = await pickSavePath(payload.file_name, ['csv'])
      if (!target) return
      await writeTextFile(target, payload.content)
      flash(`已导出 ${payload.rows} 条记录到 ${target}`)
    } catch (e) {
      flash(String(e), true)
    } finally {
      setBusy(false)
    }
  }

  async function handleBackup() {
    try {
      const target = await pickSavePath(`tracker-backup-${new Date().toISOString().slice(0, 10)}.db`, ['db'])
      if (!target) return
      await backupDb(target)
      flash(`备份完成: ${target}`)
    } catch (e) {
      flash(String(e), true)
    }
  }

  async function executeRestore() {
    setConfirmRestore(false)
    try {
      const src = await pickOpenPath(['db'], '备份文件')
      if (!src) return
      const n = await restoreDb(src)
      flash(`恢复成功，当前共 ${n} 条记录（即将刷新界面）`)
      window.setTimeout(() => window.location.reload(), 900)
    } catch (e) {
      flash(String(e), true)
    }
  }

  return (
    <div className="page">
      {okMsg && (
        <div className="toast-float ok">
          <CheckCircle2 size={15} />
          <span>{okMsg}</span>
        </div>
      )}
      {error && (
        <div className="toast-float err">
          <AlertTriangle size={15} />
          <span>{error}</span>
        </div>
      )}

      <div className="page-header">
        <div className="workbench-title-group">
          <h2>系统设置</h2>
          <span className="muted" style={{ fontSize: 12.5 }}>
            外观微光主题、系统托盘常驻、开机自启、桌面通知预警、预算水位与本地模型单价库管理
          </span>
        </div>
      </div>

      {/* ── 后台常驻、开机自启与桌面通知 ── */}
      <div className="panel" style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
        <div className="panel-head" style={{ marginBottom: 0 }}>
          <h3 style={{ display: 'inline-flex', alignItems: 'center', gap: 7 }}>
            <Power size={15} style={{ color: 'var(--accent-fg)' }} />
            后台常驻、开机自启与桌面通知
          </h3>
          <button
            type="button"
            className="btn ghost small"
            onClick={async () => {
              try {
                await sendTestNotification()
                flash('已派发测试通知，请查看右下角系统提示')
              } catch (e) {
                flash(String(e), true)
              }
            }}
          >
            <Bell size={13} />
            发送测试通知
          </button>
        </div>

        <div className="settings-grid" style={{ gridTemplateColumns: 'repeat(auto-fit, minmax(260px, 1fr))' }}>
          <label
            style={{
              display: 'flex',
              alignItems: 'flex-start',
              gap: 10,
              cursor: 'pointer',
              padding: '10px 12px',
              borderRadius: 10,
              border: '1px solid var(--border-subtle)',
              background: 'var(--bg-surface-2, rgba(255,255,255,0.02))',
            }}
          >
            <input
              type="checkbox"
              checked={settings.close_to_tray ?? true}
              onChange={(e) => saveSettings({ close_to_tray: e.target.checked })}
              style={{ marginTop: 3 }}
            />
            <div>
              <div style={{ fontWeight: 500, fontSize: 13 }}>关闭主窗口时最小化到系统托盘</div>
              <div className="muted" style={{ fontSize: 12, marginTop: 2 }}>
                推荐开启：保持本地反向代理网关与自动采集通道不断连，可从托盘右键彻底退出
              </div>
            </div>
          </label>

          <label
            style={{
              display: 'flex',
              alignItems: 'flex-start',
              gap: 10,
              cursor: 'pointer',
              padding: '10px 12px',
              borderRadius: 10,
              border: '1px solid var(--border-subtle)',
              background: 'var(--bg-surface-2, rgba(255,255,255,0.02))',
            }}
          >
            <input
              type="checkbox"
              checked={settings.autostart_enabled ?? false}
              onChange={(e) => saveSettings({ autostart_enabled: e.target.checked })}
              style={{ marginTop: 3 }}
            />
            <div>
              <div style={{ fontWeight: 500, fontSize: 13 }}>开机自动启动（静默驻留托盘）</div>
              <div className="muted" style={{ fontSize: 12, marginTop: 2 }}>
                默认关闭，按需开启；开机后静默启动代理网关，不打扰桌面（写入当前用户启动项）
              </div>
            </div>
          </label>

          <label
            style={{
              display: 'flex',
              alignItems: 'flex-start',
              gap: 10,
              cursor: 'pointer',
              padding: '10px 12px',
              borderRadius: 10,
              border: '1px solid var(--border-subtle)',
              background: 'var(--bg-surface-2, rgba(255,255,255,0.02))',
            }}
          >
            <input
              type="checkbox"
              checked={settings.notify_enabled ?? true}
              onChange={(e) => saveSettings({ notify_enabled: e.target.checked })}
              style={{ marginTop: 3 }}
            />
            <div>
              <div style={{ fontWeight: 500, fontSize: 13 }}>预算超限与 Failover 桌面通知</div>
              <div className="muted" style={{ fontSize: 12, marginTop: 2 }}>
                当触发预算告警/熔断或主渠道故障自动切换时推送原生通知（同类事件 5 分钟内防刷屏）
              </div>
            </div>
          </label>
        </div>
      </div>

      {/* ── 第一行 Bento：外观主题 & 预算币种 ── */}
      <div className="settings-grid">
        <div className="panel" style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
          <div className="panel-head" style={{ marginBottom: 0 }}>
            <h3 style={{ display: 'inline-flex', alignItems: 'center', gap: 7 }}>
              <Palette size={15} style={{ color: 'var(--accent-fg)' }} />
              外观与微光主色
            </h3>
          </div>

          <div className="theme-mode-cards">
            {(
              [
                { mode: 'system', label: '跟随系统', icon: <Monitor size={18} /> },
                { mode: 'light', label: '浅色毛玻璃', icon: <Sun size={18} /> },
                { mode: 'dark', label: '深色微光', icon: <Moon size={18} /> },
              ] as { mode: ThemeMode; label: string; icon: JSX.Element }[]
            ).map((item) => (
              <button
                key={item.mode}
                type="button"
                className={`theme-mode-card ${settings.theme === item.mode ? 'active' : ''}`}
                onClick={() => {
                  applyTheme(item.mode)
                  saveSettings({ theme: item.mode })
                }}
              >
                {item.icon}
                <span>{item.label}</span>
              </button>
            ))}
          </div>

          <div>
            <div className="muted" style={{ fontSize: 12, marginBottom: 8 }}>
              环境光晕配色（即时生效）
            </div>
            <div className="accent-swatch-row">
              {ACCENT_OPTIONS.map((opt) => (
                <button
                  key={opt.key}
                  type="button"
                  className={`accent-chip ${accent === opt.key ? 'active' : ''}`}
                  onClick={() => setAccent(opt.key)}
                >
                  <span className="swatch-dot" style={{ background: opt.color }} />
                  <span>{opt.label}</span>
                </button>
              ))}
            </div>
          </div>
        </div>

        <div className="panel" style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <div className="panel-head" style={{ marginBottom: 0 }}>
            <h3 style={{ display: 'inline-flex', alignItems: 'center', gap: 7 }}>
              <Wallet size={15} style={{ color: 'var(--accent-fg)' }} />
              币种与预算水位预警
            </h3>
            <button className="btn primary small" onClick={() => saveSettings()}>
              <Save size={13} />
              保存
            </button>
          </div>

          <div className="form-grid" style={{ gridTemplateColumns: '1fr 1fr' }}>
            <div className="form-field">
              <label>展示币种</label>
              <select
                value={settings.display_currency}
                onChange={(e) => setSettingsState({ ...settings, display_currency: e.target.value })}
              >
                <option value="CNY">人民币 (CNY ¥)</option>
                <option value="USD">美元 (USD $)</option>
              </select>
            </div>
            {settings.display_currency === 'CNY' && (
              <div className="form-field">
                <label>汇率（1 USD = ? CNY）</label>
                <input
                  type="number"
                  step="0.01"
                  value={settings.usd_cny_rate}
                  onChange={(e) =>
                    setSettingsState({ ...settings, usd_cny_rate: Number(e.target.value) || 7.1 })
                  }
                />
              </div>
            )}
            <div className="form-field">
              <label>月度预算（{settings.display_currency}）</label>
              <input
                type="number"
                min="0"
                step="1"
                placeholder="留空不限制"
                value={monthlyInput}
                onChange={(e) => setMonthlyInput(e.target.value)}
              />
            </div>
            <div className="form-field">
              <label>日度预算（{settings.display_currency}）</label>
              <input
                type="number"
                min="0"
                step="0.5"
                placeholder="留空不限制"
                value={dailyInput}
                onChange={(e) => setDailyInput(e.target.value)}
              />
            </div>
          </div>
          <div className="muted" style={{ fontSize: 12 }}>
            参考换算：{fmtCostNumber(100, cc)} ≈ 100 USD · 设置预算后仪表盘将展示实时水位条与月底预测预警。
          </div>
        </div>
      </div>

      {/* ── 第二行 Bento：透明代理上游 & Hermes 目录 ── */}
      <div className="panel-grid">
        <div className="panel">
          <div className="panel-head">
            <h3 style={{ display: 'inline-flex', alignItems: 'center', gap: 7 }}>
              <Globe size={15} style={{ color: 'var(--accent-fg)' }} />
              透明代理默认上游
            </h3>
            <button className="btn primary small" onClick={() => saveSettings()}>
              <Save size={13} />
              保存
            </button>
          </div>
          <div className="row">
            <input
              className="wide-input"
              value={settings.collector_upstream}
              onChange={(e) => setSettingsState({ ...settings, collector_upstream: e.target.value })}
              placeholder="https://api.deepseek.com"
            />
          </div>
          <div className="row" style={{ marginTop: 10, gap: 6 }}>
            <span className="muted" style={{ fontSize: 12 }}>快捷预设：</span>
            {[
              { label: 'DeepSeek', url: 'https://api.deepseek.com' },
              { label: '豆包 Ark', url: 'https://ark.cn-beijing.volces.com/api/v3' },
              { label: 'Kimi', url: 'https://api.moonshot.cn/v1' },
              { label: '智谱 GLM', url: 'https://open.bigmodel.cn/api/paas/v4' },
            ].map((preset) => (
              <button
                key={preset.label}
                type="button"
                className="src-chip"
                onClick={() => setSettingsState({ ...settings, collector_upstream: preset.url })}
              >
                {preset.label}
              </button>
            ))}
          </div>
          <p className="muted" style={{ marginTop: 10, marginBottom: 0, fontSize: 12 }}>
            本地代理收到通用请求时将转发至此地址，保存后立即生效。豆包独立路由固定指向 <code>/doubao</code>。
          </p>
        </div>

        <div className="panel">
          <div className="panel-head">
            <h3 style={{ display: 'inline-flex', alignItems: 'center', gap: 7 }}>
              <FolderOpen size={15} style={{ color: 'var(--accent-fg)' }} />
              Hermes Agent 数据目录
            </h3>
            <div className="row" style={{ gap: 6 }}>
              <button className="btn small" onClick={browseHermesHome}>
                <FolderOpen size={13} />
                浏览…
              </button>
              <button className="btn primary small" onClick={() => saveSettings()}>
                <Save size={13} />
                保存
              </button>
            </div>
          </div>
          <div className="row">
            <input
              className="wide-input"
              value={settings.hermes_home}
              onChange={(e) => setSettingsState({ ...settings, hermes_home: e.target.value })}
              placeholder="留空 = 自动探测（%LOCALAPPDATA%\hermes 或 ~/.hermes）"
            />
          </div>
          <p className="muted" style={{ marginTop: 10, marginBottom: 6, fontSize: 12 }}>
            免安装版在运行时会自动识别；若希望离线时也持续检测，可在此固化目录或 <code>state.db</code> 路径。
          </p>
          {hmInfo && (
            <div
              className={hmInfo.started && !hmInfo.error ? 'ok-text' : 'warn-text'}
              style={{ fontSize: 12, display: 'flex', alignItems: 'center', gap: 6 }}
            >
              {hmInfo.started && !hmInfo.error ? <CheckCircle2 size={13} /> : <AlertTriangle size={13} />}
              <span className="mono" style={{ wordBreak: 'break-all' }}>
                {hmInfo.state_db || '未定位到 state.db'}
                {hmInfo.error ? ` · ${hmInfo.error}` : ''}
              </span>
            </div>
          )}
        </div>
      </div>

      {/* ── 价格库同步与版本更新检查 ── */}
      <div className="panel-grid">
        <div className="panel">
          <div className="panel-head">
            <h3 style={{ display: 'inline-flex', alignItems: 'center', gap: 7 }}>
              <Coins size={15} style={{ color: 'var(--accent-fg)' }} />
              价格库一键同步更新
            </h3>
            <button
              className="btn primary small"
              disabled={syncingPrices}
              onClick={async () => {
                if (!priceSyncUrl.trim()) {
                  flash('请先填写价格源 JSON URL', true)
                  return
                }
                setSyncingPrices(true)
                try {
                  const n = await syncPricesFromUrl(priceSyncUrl.trim())
                  const next = await listPrices()
                  setPrices(next)
                  flash(`价格库同步完成，共更新 ${n} 条模型单价`)
                } catch (e) {
                  flash(String(e), true)
                } finally {
                  setSyncingPrices(false)
                }
              }}
            >
              <RefreshCw size={13} />
              {syncingPrices ? '同步中...' : '立即同步'}
            </button>
          </div>
          <div className="row">
            <input
              className="wide-input"
              value={priceSyncUrl}
              onChange={(e) => setPriceSyncUrl(e.target.value)}
              placeholder="输入远程价格表 JSON URL（离线优先，仅点击时联网拉取）"
            />
          </div>
          <p className="muted" style={{ marginTop: 8, marginBottom: 0, fontSize: 12 }}>
            支持 JSON 数组或 <code>{"{ \"prices\": [...] }"}</code>（字段：<code>provider_code</code>、<code>model_name</code>、<code>input_per_mtok</code>、<code>output_per_mtok</code>、<code>cached_input_per_mtok</code>）。
          </p>
        </div>

        <div className="panel">
          <div className="panel-head">
            <h3 style={{ display: 'inline-flex', alignItems: 'center', gap: 7 }}>
              <Download size={15} style={{ color: 'var(--accent-fg)' }} />
              应用版本更新检查（当前 v{__APP_VERSION__}）
            </h3>
            <button
              className="btn small"
              disabled={checkingUpdate}
              onClick={async () => {
                if (!updateRepo.trim()) {
                  flash('请输入 GitHub 仓库（如 owner/repo）或 Releases API URL', true)
                  return
                }
                setCheckingUpdate(true)
                try {
                  const res = await checkAppUpdate(updateRepo.trim())
                  setUpdateInfo(res)
                  flash(res.message)
                } catch (e) {
                  flash(String(e), true)
                } finally {
                  setCheckingUpdate(false)
                }
              }}
            >
              <RefreshCw size={13} />
              {checkingUpdate ? '检查中...' : '检查新版本'}
            </button>
          </div>
          <div className="row">
            <input
              className="wide-input"
              value={updateRepo}
              onChange={(e) => setUpdateRepo(e.target.value)}
              placeholder="GitHub 仓库（如 yourname/token-usage-tracker）"
            />
          </div>
          {updateInfo && (
            <div style={{ marginTop: 8, fontSize: 12 }}>
              <span className={updateInfo.has_update ? 'warn-text' : 'ok-text'}>
                {updateInfo.message}
              </span>
              {updateInfo.release_url && (
                <a
                  href={updateInfo.release_url}
                  target="_blank"
                  rel="noreferrer"
                  style={{ marginLeft: 8, color: 'var(--accent-fg)' }}
                >
                  查看发布页 ↗
                </a>
              )}
            </div>
          )}
        </div>
      </div>

      {/* ── 模型单价库 ── */}
      <div className="panel">
        <div className="panel-head">
          <div>
            <h3 style={{ display: 'inline-flex', alignItems: 'center', gap: 7 }}>
              <Coins size={15} style={{ color: 'var(--accent-fg)' }} />
              模型单价库（USD / 百万 Token）
            </h3>
            <span className="muted" style={{ fontSize: 12 }}>
              官方账单金额优先；单价库用于自动估算无账单记录的费用，支持新增或覆盖自定义模型
            </span>
          </div>
          <button
            className="btn small"
            disabled={busy}
            onClick={async () => {
              try {
                setBusy(true)
                const n = await recomputeMissingCosts()
                flash(n > 0 ? `已为 ${n} 条缺失费用的历史记录补算费用` : '所有匹配模型的记录均已有费用')
              } catch (e) {
                flash(String(e), true)
              } finally {
                setBusy(false)
              }
            }}
          >
            <RefreshCw size={13} />
            一键补算历史缺失费用
          </button>
        </div>

        <div className="table-wrap" style={{ maxHeight: 320, overflowY: 'auto' }}>
          <table className="data-table">
            <thead>
              <tr>
                <th>厂商</th>
                <th>模型</th>
                <th className="num">输入 $/M</th>
                <th className="num">输出 $/M</th>
                <th className="num">缓存输入 $/M</th>
                <th>来源</th>
              </tr>
            </thead>
            <tbody>
              {prices.map((p) => (
                <tr key={`${p.model_id}-${p.source}`}>
                  <td>{p.provider_name}</td>
                  <td className="mono">{p.model_name}</td>
                  <td className="num">{p.input_per_mtok}</td>
                  <td className="num">{p.output_per_mtok}</td>
                  <td className="num">{p.cached_input_per_mtok ?? '-'}</td>
                  <td>
                    <span className={`tag ${p.source === 'custom' ? 'tag-project' : ''}`}>
                      {p.source === 'custom' ? '自定义' : '内置'}
                    </span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>

        <div style={{ marginTop: 16 }}>
          <div style={{ fontWeight: 600, fontSize: 13, marginBottom: 8 }}>新增 / 覆盖自定义单价</div>
          <div className="form-grid">
            <input
              placeholder="厂商代码 (如 moonshot)"
              value={newPrice.provider_code}
              onChange={(e) => setNewPrice({ ...newPrice, provider_code: e.target.value })}
            />
            <input
              placeholder="厂商名 (可选)"
              value={newPrice.provider_name}
              onChange={(e) => setNewPrice({ ...newPrice, provider_name: e.target.value })}
            />
            <input
              placeholder="模型名 *"
              value={newPrice.model_name}
              onChange={(e) => setNewPrice({ ...newPrice, model_name: e.target.value })}
            />
            <input
              placeholder="输入 $/M *"
              type="number"
              value={newPrice.input}
              onChange={(e) => setNewPrice({ ...newPrice, input: e.target.value })}
            />
            <input
              placeholder="输出 $/M *"
              type="number"
              value={newPrice.output}
              onChange={(e) => setNewPrice({ ...newPrice, output: e.target.value })}
            />
            <input
              placeholder="缓存输入 $/M"
              type="number"
              value={newPrice.cached}
              onChange={(e) => setNewPrice({ ...newPrice, cached: e.target.value })}
            />
            <button className="btn primary" onClick={addCustomPrice}>
              <Save size={13} />
              保存单价
            </button>
          </div>
        </div>
      </div>

      {/* ── 数据维护与本地备份 ── */}
      <div className="panel">
        <div className="panel-head">
          <h3 style={{ display: 'inline-flex', alignItems: 'center', gap: 7 }}>
            <HardDrive size={15} style={{ color: 'var(--accent-fg)' }} />
            本地数据维护与备份
          </h3>
        </div>
        <div className="row" style={{ gap: 10 }}>
          <button className="btn" disabled={busy} onClick={handleExport}>
            <Download size={14} />
            导出全部明细 CSV
          </button>
          <button className="btn" onClick={handleBackup}>
            <DatabaseBackup size={14} />
            备份 SQLite 数据库
          </button>
          {confirmRestore ? (
            <div className="row" style={{ gap: 6 }}>
              <span className="warn-text" style={{ fontSize: 12.5 }}>
                恢复将覆盖当前全部本地记录，确认继续？
              </span>
              <button
                className="btn small danger"
                style={{ background: 'var(--error-bg)', fontWeight: 600 }}
                onClick={executeRestore}
              >
                确认选择备份文件
              </button>
              <button className="btn small" onClick={() => setConfirmRestore(false)}>
                取消
              </button>
            </div>
          ) : (
            <button className="btn danger" onClick={() => setConfirmRestore(true)}>
              <RotateCcw size={14} />
              从备份恢复…
            </button>
          )}
        </div>
      </div>
    </div>
  )
}
