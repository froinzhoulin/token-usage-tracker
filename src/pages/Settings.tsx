import { useEffect, useMemo, useState } from 'react'

import {
  backupDb,
  exportData,
  getSettings,
  hermesStatus,
  listPrices,
  pickDirectory,
  pickOpenPath,
  pickSavePath,
  recomputeMissingCosts,
  restoreDb,
  setSettings,
  upsertCustomPrice,
  writeTextFile,
  type HermesWatcherInfo,
  type ModelPrice,
  type SettingsView,
} from '../api/client'
import { fmtCostNumber } from '../utils/format'
import { applyTheme, type ThemeMode } from '../utils/theme'

export default function SettingsPage() {
  const [settings, setSettingsState] = useState<SettingsView>({
    display_currency: 'CNY',
    usd_cny_rate: 7.1,
    collector_upstream: 'https://api.deepseek.com',
    hermes_home: '',
    monthly_budget_usd: null,
    daily_budget_usd: null,
    theme: 'system',
  })
  const [monthlyInput, setMonthlyInput] = useState('')
  const [dailyInput, setDailyInput] = useState('')
  const [prices, setPrices] = useState<ModelPrice[]>([])
  const [hmInfo, setHmInfo] = useState<HermesWatcherInfo | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [okMsg, setOkMsg] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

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
    }, 5000)
  }

  useEffect(() => {
    getSettings()
      .then((s) => {
        setSettingsState(s)
        const rate = s.display_currency === 'USD' ? 1 : s.usd_cny_rate
        setMonthlyInput(
          s.monthly_budget_usd ? (s.monthly_budget_usd * rate).toFixed(2) : '',
        )
        setDailyInput(
          s.daily_budget_usd ? (s.daily_budget_usd * rate).toFixed(2) : '',
        )
      })
      .catch((e) => flash(String(e), true))
    listPrices().then(setPrices).catch((e) => flash(String(e), true))
    hermesStatus().then(setHmInfo).catch(() => {})
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  async function saveSettings() {
    try {
      const rate = settings.display_currency === 'USD' ? 1 : settings.usd_cny_rate || 7.1
      const mVal = Number(monthlyInput)
      const dVal = Number(dailyInput)
      const payload: SettingsView = {
        ...settings,
        monthly_budget_usd:
          monthlyInput.trim() && !Number.isNaN(mVal) && mVal > 0 ? mVal / rate : null,
        daily_budget_usd:
          dailyInput.trim() && !Number.isNaN(dVal) && dVal > 0 ? dVal / rate : null,
      }
      await setSettings(payload)
      setSettingsState(payload)
      applyTheme(payload.theme as ThemeMode)
      // 保存后立刻回读生效状态: Hermes 检测器每轮都重新读设置, 无需重启
      hermesStatus().then(setHmInfo).catch(() => {})
      flash('设置已保存')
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
      flash(`已导出 ${payload.rows} 条到 ${target}`)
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

  async function handleRestore() {
    if (!window.confirm('恢复将用备份文件覆盖当前全部数据，确认继续？')) return
    try {
      const src = await pickOpenPath(['db'], '备份文件')
      if (!src) return
      const n = await restoreDb(src)
      flash(`恢复成功，当前共 ${n} 条记录（建议重启应用刷新）`)
      window.setTimeout(() => window.location.reload(), 800)
    } catch (e) {
      flash(String(e), true)
    }
  }

  return (
    <div className="page">
      <div className="page-header">
        <h2>设置</h2>
      </div>

      {error && <div className="error-box">{error}</div>}
      {okMsg && <div className="ok-box">{okMsg}</div>}

      <div className="panel">
        <h3>透明代理上游（自动检测转发目标）</h3>
        <div className="row">
          <input
            className="wide-input"
            value={settings.collector_upstream}
            onChange={(e) => setSettingsState({ ...settings, collector_upstream: e.target.value })}
            placeholder="https://api.deepseek.com"
          />
          <button className="btn primary" onClick={saveSettings}>
            保存设置
          </button>
        </div>
        <div className="row" style={{ marginTop: 8 }}>
          <span className="muted" style={{ fontSize: 12 }}>快捷预设：</span>
          {[
            { label: 'DeepSeek', url: 'https://api.deepseek.com' },
            { label: '豆包 (火山方舟)', url: 'https://ark.cn-beijing.volces.com/api/v3' },
            { label: 'Kimi (月之暗面)', url: 'https://api.moonshot.cn/v1' },
            { label: '智谱 GLM', url: 'https://open.bigmodel.cn/api/paas/v4' },
          ].map((preset) => (
            <button
              key={preset.label}
              type="button"
              className="btn small"
              onClick={() => setSettingsState({ ...settings, collector_upstream: preset.url })}
            >
              {preset.label}
            </button>
          ))}
        </div>
        <p className="muted" style={{ marginTop: 6 }}>
          代理会把「上报」页所示地址收到的 /chat/completions 或 /responses 请求转发到这里，保存后立即生效。
          若只想单独代理豆包而不改默认上游，可直接把客户端 <code>base_url</code> 指向{' '}
          <code>http://127.0.0.1:8765/doubao</code>。
        </p>
      </div>

      <div className="panel">
        <h3>Hermes Agent 数据目录（可选）</h3>
        <div className="row">
          <input
            className="wide-input"
            value={settings.hermes_home}
            onChange={(e) => setSettingsState({ ...settings, hermes_home: e.target.value })}
            placeholder="留空 = 自动探测（%LOCALAPPDATA%\hermes 或 ~/.hermes）"
          />
          <button className="btn" onClick={browseHermesHome}>
            浏览…
          </button>
          <button className="btn primary" onClick={saveSettings}>
            保存设置
          </button>
        </div>
        <p className="muted" style={{ marginTop: 6 }}>
          Hermes 的会话与用量存在 <code>state.db</code>（SQLite）。自动探测顺序：
          <code>HERMES_HOME</code> → <code>%LOCALAPPDATA%\hermes</code> / <code>~/.hermes</code>
          （含各命名 profile）→ <strong>从正在运行的 Hermes 进程反推免安装目录</strong>。
          免安装（portable）版在 Hermes 运行时会被自动识别；若希望 Hermes 没开时也持续检测，
          在这里固化路径即可（填免安装根目录、<code>…\data\hermes-home</code> 或 <code>state.db</code> 都行）。
          保存后无需重启、约 3 秒内生效；留空则恢复自动探测。
        </p>
        {hmInfo && (
          <p className={hmInfo.started && !hmInfo.error ? 'ok-text' : 'warn-text'}>
            {hmInfo.started && !hmInfo.error ? '✓' : '⚠'} 当前：
            {hmInfo.state_db ? <code>{hmInfo.state_db}</code> : '未定位到 state.db'}
            {hmInfo.error ? ` · ${hmInfo.error}` : ''}
          </p>
        )}
      </div>

      <div className="panel">
        <h3>预算水位与外观主题</h3>
        <div className="row" style={{ gap: 14 }}>
          <label>
            月度预算（{settings.display_currency}）
            <input
              type="number"
              min="0"
              step="1"
              placeholder="留空不限制"
              value={monthlyInput}
              onChange={(e) => setMonthlyInput(e.target.value)}
              style={{ width: 120, marginLeft: 6 }}
            />
          </label>
          <label>
            日预算（{settings.display_currency}）
            <input
              type="number"
              min="0"
              step="0.5"
              placeholder="留空不限制"
              value={dailyInput}
              onChange={(e) => setDailyInput(e.target.value)}
              style={{ width: 120, marginLeft: 6 }}
            />
          </label>
          <label>
            界面主题
            <select
              value={settings.theme}
              onChange={(e) => {
                const next = e.target.value as ThemeMode
                setSettingsState({ ...settings, theme: next })
                applyTheme(next)
              }}
              style={{ marginLeft: 6 }}
            >
              <option value="system">跟随系统</option>
              <option value="light">浅色模式</option>
              <option value="dark">深色模式</option>
            </select>
          </label>
          <button className="btn primary" onClick={saveSettings}>
            保存设置
          </button>
        </div>
        <p className="muted" style={{ marginTop: 6 }}>
          设置月度或日度预算后，「总览仪表盘」会显示实时消耗水位条与月底预计花费预警。
        </p>
      </div>

      <div className="panel">
        <h3>展示币种</h3>
        <div className="row">
          <select
            value={settings.display_currency}
            onChange={(e) => setSettingsState({ ...settings, display_currency: e.target.value })}
          >
            <option value="CNY">人民币 (CNY)</option>
            <option value="USD">美元 (USD)</option>
          </select>
          {settings.display_currency === 'CNY' && (
            <label>
              1 USD =
              <input
                type="number"
                step="0.01"
                value={settings.usd_cny_rate}
                onChange={(e) =>
                  setSettingsState({ ...settings, usd_cny_rate: Number(e.target.value) || 7.1 })
                }
              />
              CNY
            </label>
          )}
          <button className="btn primary" onClick={saveSettings}>
            保存设置
          </button>
        </div>
      </div>

      <div className="panel">
        <div className="panel-head">
          <h3>模型单价库（USD / 百万 Token）</h3>
          <button
            className="btn"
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
            一键补算历史缺失费用
          </button>
        </div>
        <p className="muted">
          内置价格快照基于 2026-09 公开定价，可能随厂商调整；为“估算”费用所用，官方账单金额优先。可新增/覆盖自定义模型。
        </p>
        <table className="data-table price-table">
          <thead>
            <tr>
              <th>厂商</th>
              <th>模型</th>
              <th>输入 $/M</th>
              <th>输出 $/M</th>
              <th>缓存输入 $/M</th>
              <th>来源</th>
            </tr>
          </thead>
          <tbody>
            {prices.map((p) => (
              <tr key={`${p.model_id}-${p.source}`}>
                <td>{p.provider_name}</td>
                <td>{p.model_name}</td>
                <td className="num">{p.input_per_mtok}</td>
                <td className="num">{p.output_per_mtok}</td>
                <td className="num">{p.cached_input_per_mtok ?? '-'}</td>
                <td>{p.source === 'custom' ? '自定义' : '内置'}</td>
              </tr>
            ))}
          </tbody>
        </table>

        <h4 style={{ marginTop: 16 }}>新增 / 覆盖自定义单价</h4>
        <div className="form-grid">
          <input
            placeholder="厂商代码(如 moonshot)"
            value={newPrice.provider_code}
            onChange={(e) => setNewPrice({ ...newPrice, provider_code: e.target.value })}
          />
          <input
            placeholder="厂商名(可选)"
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
            保存单价
          </button>
        </div>
      </div>

      <div className="panel">
        <h3>数据维护</h3>
        <div className="row" style={{ gap: 8 }}>
          <button className="btn" disabled={busy} onClick={handleExport}>
            导出全部明细 CSV
          </button>
          <button className="btn" onClick={handleBackup}>
            备份数据库
          </button>
          <button className="btn danger" onClick={handleRestore}>
            从备份恢复…
          </button>
        </div>
        <p className="muted" style={{ marginTop: 8 }}>
          金额换算参考：{fmtCostNumber(100, cc)} ≈ 100 USD · 总Token单位换算使用 K/M 缩写。
        </p>
      </div>
    </div>
  )
}
