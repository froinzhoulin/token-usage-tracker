import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  Check,
  ChevronLeft,
  ChevronRight,
  Download,
  Inbox,
  Pencil,
  RotateCcw,
  Search,
  Trash2,
  Upload,
  X,
} from 'lucide-react'

import {
  deleteRecord,
  getSettings,
  importCsv,
  listRecords,
  pickImportFile,
  pickSavePath,
  previewCsv,
  updateRecord,
  writeTextFile,
  type CsvPreview,
  type RecordFilter,
  type SettingsView,
  type UsageRecord,
} from '../api/client'
import { displayCost, fmtDate, fmtTokens, SOURCE_LABELS, sourceLabel } from '../utils/format'

const PAGE_SIZE = 25

interface EditDraft {
  recorded_at?: string
  provider_code?: string | null
  model_name?: string | null
  session_id?: string | null
  prompt_tokens?: number | null
  completion_tokens?: number | null
  cached_tokens?: number | null
  cost_usd?: number | null
  project?: string | null
  tags?: string[]
  note?: string | null
}

const emptyFilter = (): RecordFilter => ({})

export default function Records() {
  const [rows, setRows] = useState<UsageRecord[]>([])
  const [total, setTotal] = useState(0)
  const [page, setPage] = useState(0)
  const [filter, setFilter] = useState<RecordFilter>(emptyFilter())
  const [settings, setSettings] = useState<SettingsView>({
    display_currency: 'CNY',
    usd_cny_rate: 7.1,
    collector_upstream: 'https://api.deepseek.com',
    hermes_home: '',
    monthly_budget_usd: null,
    daily_budget_usd: null,
    theme: 'system',
  })
  const [error, setError] = useState<string | null>(null)
  const [loading, setLoading] = useState(true)
  const [editingId, setEditingId] = useState<number | null>(null)
  const [confirmDeleteId, setConfirmDeleteId] = useState<number | null>(null)
  const [draft, setDraft] = useState<EditDraft>({})
  const [costEdited, setCostEdited] = useState(false)
  const [okMsg, setOkMsg] = useState<string | null>(null)

  // CSV 导入弹窗状态
  const [showCsvModal, setShowCsvModal] = useState(false)
  const [csvPath, setCsvPath] = useState('')
  const [csvPreview, setCsvPreview] = useState<CsvPreview | null>(null)
  const [csvMap, setCsvMap] = useState<Record<string, string>>({})
  const [csvImporting, setCsvImporting] = useState(false)
  const [exportingBill, setExportingBill] = useState(false)

  const cc = useMemo(
    () => ({
      display: (settings.display_currency as 'CNY' | 'USD') || 'CNY',
      usdCnyRate: settings.usd_cny_rate,
    }),
    [settings],
  )

  const load = useCallback((f: RecordFilter, p: number) => {
    setLoading(true)
    setError(null)
    listRecords(f, p, PAGE_SIZE)
      .then((r) => {
        setRows(r.rows)
        setTotal(r.total)
        setPage(p)
        setLoading(false)
      })
      .catch((e) => {
        setError(String(e))
        setLoading(false)
      })
  }, [])

  useEffect(() => {
    getSettings().then(setSettings).catch(() => {})
    load(filter, 0)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const totalPages = Math.max(1, Math.ceil(total / PAGE_SIZE))

  function applyFilter() {
    setConfirmDeleteId(null)
    load(filter, 0)
  }

  function resetFilter() {
    const f = emptyFilter()
    setFilter(f)
    setConfirmDeleteId(null)
    load(f, 0)
  }

  async function confirmDelete(id: number) {
    try {
      await deleteRecord(id)
      setConfirmDeleteId(null)
      load(filter, page)
    } catch (e) {
      setError(String(e))
    }
  }

  function startEdit(r: UsageRecord) {
    setConfirmDeleteId(null)
    setEditingId(r.id)
    setCostEdited(false)
    setDraft({
      recorded_at: r.recorded_at,
      provider_code: r.provider_code,
      model_name: r.model_name,
      session_id: r.session_id,
      prompt_tokens: r.prompt_tokens,
      completion_tokens: r.completion_tokens,
      cached_tokens: r.cached_tokens,
      cost_usd: r.cost_usd,
      project: r.project,
      tags: tagsList(r.tags),
      note: r.note,
    })
  }

  async function saveEdit() {
    if (editingId === null) return
    const manualCost =
      costEdited &&
      draft.cost_usd !== null &&
      draft.cost_usd !== undefined &&
      !Number.isNaN(draft.cost_usd)
    try {
      await updateRecord(editingId, {
        recorded_at: draft.recorded_at || undefined,
        provider_code: draft.provider_code ?? null,
        model_name: draft.model_name ?? null,
        session_id: draft.session_id ?? null,
        project: draft.project ?? null,
        note: draft.note ?? null,
        tags: draft.tags,
        prompt_tokens: draft.prompt_tokens ?? null,
        completion_tokens: draft.completion_tokens ?? null,
        cached_tokens: draft.cached_tokens ?? null,
        cost_usd: manualCost ? draft.cost_usd : null,
        recompute_cost: !manualCost,
      })
      setEditingId(null)
      setCostEdited(false)
      load(filter, page)
    } catch (e) {
      setError(String(e))
    }
  }

  function parseTags(v: string): string[] {
    return v
      .split(/[,，;；]/)
      .map((s) => s.trim())
      .filter(Boolean)
  }

  async function openCsvImport() {
    setError(null)
    try {
      const path = await pickImportFile()
      if (!path) return
      const prev = await previewCsv(path, 10)
      setCsvPath(path)
      setCsvPreview(prev)
      // 自动猜测常见列名
      const guess: Record<string, string> = {}
      const matchCol = (candidates: string[]) =>
        prev.headers.find((h) => candidates.includes(h.trim().toLowerCase()))
      const mTime = matchCol(['recorded_at', 'time', 'timestamp', 'date', '时间'])
      const mModel = matchCol(['model_name', 'model', '模型'])
      const mProv = matchCol(['provider_code', 'provider', '厂商'])
      const mPrompt = matchCol(['prompt_tokens', 'input_tokens', 'prompt', '输入'])
      const mComp = matchCol(['completion_tokens', 'output_tokens', 'completion', '输出'])
      const mCached = matchCol(['cached_tokens', 'cache_read_tokens', 'cached', '缓存'])
      const mCost = matchCol(['cost_usd', 'cost', '费用'])
      const mProj = matchCol(['project', '项目'])
      if (mTime) guess.recorded_at = mTime
      if (mModel) guess.model_name = mModel
      if (mProv) guess.provider_code = mProv
      if (mPrompt) guess.prompt_tokens = mPrompt
      if (mComp) guess.completion_tokens = mComp
      if (mCached) guess.cached_tokens = mCached
      if (mCost) guess.cost_usd = mCost
      if (mProj) guess.project = mProj
      setCsvMap(guess)
      setShowCsvModal(true)
    } catch (e) {
      setError(String(e))
    }
  }

  async function runCsvImport() {
    if (!csvPath) return
    setCsvImporting(true)
    setError(null)
    try {
      const cleanMap: Record<string, string> = {}
      for (const [k, v] of Object.entries(csvMap)) {
        if (v) cleanMap[k] = v
      }
      const fileName = csvPath.split(/[\\/]/).pop() || 'import.csv'
      const res = await importCsv(csvPath, { map: cleanMap, batch_source: 'csv_import' }, fileName)
      setShowCsvModal(false)
      setOkMsg(`CSV 导入完成：新增 ${res.ok_rows} 条，跳过重复 ${res.skipped_rows} 条，错误 ${res.failed_rows} 条`)
      load(filter, 0)
    } catch (e) {
      setError(String(e))
    } finally {
      setCsvImporting(false)
    }
  }

  async function exportProjectStatement() {
    setExportingBill(true)
    setError(null)
    try {
      // 拉取当前筛选条件下的前 5000 条记录做项目 × 来源 × 模型账单汇总
      const res = await listRecords(filter, 0, 5000)
      const groups = new Map<
        string,
        {
          project: string
          source: string
          model: string
          calls: number
          prompt: number
          completion: number
          cached: number
          costUsd: number
        }
      >()
      for (const r of res.rows) {
        const project = r.project?.trim() || '(未标注项目)'
        const source = sourceLabel(r.source)
        const model = r.model_name?.trim() || '(未知模型)'
        const key = `${project}\t${source}\t${model}`
        const g = groups.get(key) ?? {
          project,
          source,
          model,
          calls: 0,
          prompt: 0,
          completion: 0,
          cached: 0,
          costUsd: 0,
        }
        g.calls += 1
        g.prompt += r.prompt_tokens ?? 0
        g.completion += r.completion_tokens ?? 0
        g.cached += r.cached_tokens ?? 0
        g.costUsd += r.cost_usd ?? 0
        groups.set(key, g)
      }
      const rate = settings.usd_cny_rate || 7.1
      const lines = [
        '项目,来源,模型,调用次数,输入Token,输出Token,缓存Token,总Token,费用(USD),费用(CNY)',
      ]
      let sumCalls = 0
      let sumPrompt = 0
      let sumComp = 0
      let sumCached = 0
      let sumUsd = 0
      const esc = (s: string) => `"${s.replace(/"/g, '""')}"`
      for (const g of Array.from(groups.values()).sort((a, b) => b.costUsd - a.costUsd)) {
        const tot = g.prompt + g.completion
        sumCalls += g.calls
        sumPrompt += g.prompt
        sumComp += g.completion
        sumCached += g.cached
        sumUsd += g.costUsd
        lines.push(
          [
            esc(g.project),
            esc(g.source),
            esc(g.model),
            g.calls,
            g.prompt,
            g.completion,
            g.cached,
            tot,
            g.costUsd.toFixed(6),
            (g.costUsd * rate).toFixed(4),
          ].join(','),
        )
      }
      lines.push(
        [
          esc('合计'),
          '""',
          '""',
          sumCalls,
          sumPrompt,
          sumComp,
          sumCached,
          sumPrompt + sumComp,
          sumUsd.toFixed(6),
          (sumUsd * rate).toFixed(4),
        ].join(','),
      )
      const csvContent = '\uFEFF' + lines.join('\r\n')
      const savePath = await pickSavePath('project-statement.csv', ['csv'])
      if (!savePath) return
      await writeTextFile(savePath, csvContent)
      setOkMsg(`项目对账单已导出（共 ${groups.size} 个分组，${sumCalls} 条记录）`)
    } catch (e) {
      setError(String(e))
    } finally {
      setExportingBill(false)
    }
  }

  return (
    <div className="page">
      <div className="page-header">
        <div className="workbench-title-group">
          <h2>用量明细</h2>
          <span className="muted" style={{ fontSize: 12.5 }}>
            支持多条件组合筛选、行内校准编辑、CSV 批量导入与项目对账单导出
          </span>
        </div>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          <button className="btn small" onClick={openCsvImport}>
            <Upload size={13} />
            导入 CSV
          </button>
          <button className="btn small" disabled={exportingBill} onClick={exportProjectStatement}>
            <Download size={13} />
            {exportingBill ? '导出中...' : '导出项目对账单'}
          </button>
          <span className="badge mono">
            共 {total.toLocaleString('en-US')} 条 · 第 {page + 1} / {totalPages} 页
          </span>
        </div>
      </div>

      {okMsg && (
        <div className="ok-box" style={{ marginBottom: 10 }}>
          {okMsg}
        </div>
      )}
      {error && <div className="error-box">{error}</div>}

      {showCsvModal && csvPreview && (
        <div className="panel" style={{ marginBottom: 14 }}>
          <div className="panel-head">
            <div>
              <h3>CSV 导入列映射</h3>
              <div className="muted mono" style={{ fontSize: 11 }}>{csvPath}</div>
            </div>
            <button className="btn ghost small" onClick={() => setShowCsvModal(false)}>
              <X size={14} />
            </button>
          </div>
          <div className="form-grid" style={{ gridTemplateColumns: 'repeat(auto-fit, minmax(180px, 1fr))' }}>
            {(
              [
                ['recorded_at', '时间 (recorded_at)'],
                ['model_name', '模型名 (model_name)'],
                ['provider_code', '厂商 (provider_code)'],
                ['prompt_tokens', '输入 Token'],
                ['completion_tokens', '输出 Token'],
                ['cached_tokens', '缓存 Token'],
                ['cost_usd', '费用 USD'],
                ['project', '项目名'],
              ] as const
            ).map(([field, label]) => (
              <div key={field} className="form-field">
                <label>{label}</label>
                <select
                  value={csvMap[field] ?? ''}
                  onChange={(e) => setCsvMap({ ...csvMap, [field]: e.target.value })}
                >
                  <option value="">-- 不映射 --</option>
                  {csvPreview.headers.map((h) => (
                    <option key={h} value={h}>
                      {h}
                    </option>
                  ))}
                </select>
              </div>
            ))}
          </div>
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 12 }}>
            <button className="btn ghost small" onClick={() => setShowCsvModal(false)}>
              取消
            </button>
            <button className="btn primary small" disabled={csvImporting} onClick={runCsvImport}>
              {csvImporting ? '导入中...' : `确认导入（预览 ${csvPreview.total_preview_rows} 行）`}
            </button>
          </div>
        </div>
      )}

      <div className="filter-bar">
        <input
          type="date"
          className="date-input-sm"
          value={filter.from ?? ''}
          onChange={(e) => setFilter({ ...filter, from: e.target.value })}
          title="开始日期"
        />
        <input
          type="date"
          className="date-input-sm"
          value={filter.to ?? ''}
          onChange={(e) => setFilter({ ...filter, to: e.target.value })}
          title="结束日期"
        />
        <select
          className="filter-select"
          value={filter.source ?? ''}
          onChange={(e) => setFilter({ ...filter, source: e.target.value || undefined })}
          title="采集来源"
        >
          <option value="">全部来源</option>
          {Object.entries(SOURCE_LABELS).map(([k, label]) => (
            <option key={k} value={k}>
              {label}
            </option>
          ))}
        </select>
        <input
          placeholder="厂商 (如 deepseek)"
          value={filter.provider_code ?? ''}
          onChange={(e) => setFilter({ ...filter, provider_code: e.target.value })}
          onKeyDown={(e) => e.key === 'Enter' && applyFilter()}
        />
        <input
          placeholder="模型名"
          value={filter.model_name ?? ''}
          onChange={(e) => setFilter({ ...filter, model_name: e.target.value })}
          onKeyDown={(e) => e.key === 'Enter' && applyFilter()}
        />
        <input
          placeholder="会话 / 请求关键词"
          value={filter.session_keyword ?? ''}
          onChange={(e) => setFilter({ ...filter, session_keyword: e.target.value })}
          onKeyDown={(e) => e.key === 'Enter' && applyFilter()}
        />
        <button className="btn primary" onClick={applyFilter}>
          <Search size={13} />
          筛选
        </button>
        <button className="btn" onClick={resetFilter}>
          <RotateCcw size={13} />
          重置
        </button>
      </div>

      {loading ? (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <div className="skeleton" style={{ height: 42 }} />
          <div className="skeleton" style={{ height: 42 }} />
          <div className="skeleton" style={{ height: 42 }} />
          <div className="skeleton" style={{ height: 42 }} />
          <div className="skeleton" style={{ height: 42 }} />
        </div>
      ) : (
        <div className="table-wrap">
          <table className="data-table">
            <thead>
              <tr>
                <th>时间</th>
                <th>厂商 / 模型</th>
                <th>会话</th>
                <th className="num">输入</th>
                <th className="num">输出</th>
                <th className="num">缓存</th>
                <th className="num">总 Token</th>
                <th className="num">费用</th>
                <th>来源</th>
                <th>项目 / 标签</th>
                <th style={{ textAlign: 'right' }}>操作</th>
              </tr>
            </thead>
            <tbody>
              {rows.length === 0 && (
                <tr>
                  <td colSpan={11}>
                    <div className="empty-state">
                      <Inbox size={28} strokeWidth={1.6} />
                      <div>当前筛选条件下暂无用量明细</div>
                    </div>
                  </td>
                </tr>
              )}
              {rows.map((r) =>
                editingId === r.id ? (
                  <tr key={r.id} className="editing">
                    <td>
                      <input
                        type="datetime-local"
                        value={toLocalInput(draft.recorded_at ?? r.recorded_at)}
                        onChange={(e) => setDraft({ ...draft, recorded_at: toIso(e.target.value) })}
                      />
                    </td>
                    <td>
                      <input
                        placeholder="模型"
                        defaultValue={r.model_name ?? ''}
                        onChange={(e) => setDraft({ ...draft, model_name: e.target.value || null })}
                      />
                    </td>
                    <td>
                      <input
                        placeholder="会话ID"
                        defaultValue={r.session_id ?? ''}
                        onChange={(e) => setDraft({ ...draft, session_id: e.target.value || null })}
                      />
                    </td>
                    <td>
                      <input
                        type="number"
                        min={0}
                        defaultValue={r.prompt_tokens ?? ''}
                        onChange={(e) =>
                          setDraft({
                            ...draft,
                            prompt_tokens: e.target.value ? Number(e.target.value) : null,
                          })
                        }
                      />
                    </td>
                    <td>
                      <input
                        type="number"
                        min={0}
                        defaultValue={r.completion_tokens ?? ''}
                        onChange={(e) =>
                          setDraft({
                            ...draft,
                            completion_tokens: e.target.value ? Number(e.target.value) : null,
                          })
                        }
                      />
                    </td>
                    <td>
                      <input
                        type="number"
                        min={0}
                        defaultValue={r.cached_tokens ?? ''}
                        onChange={(e) =>
                          setDraft({
                            ...draft,
                            cached_tokens: e.target.value ? Number(e.target.value) : null,
                          })
                        }
                      />
                    </td>
                    <td className="num">{fmtTokens(r.total_tokens)}</td>
                    <td className="num">
                      <input
                        type="number"
                        min={0}
                        step="0.0001"
                        defaultValue={r.cost_usd ?? ''}
                        onChange={(e) => {
                          setCostEdited(true)
                          setDraft({
                            ...draft,
                            cost_usd: e.target.value ? Number(e.target.value) : null,
                          })
                        }}
                      />
                    </td>
                    <td>
                      <span className="tag">{sourceLabel(r.source)}</span>
                    </td>
                    <td>
                      <input
                        placeholder="项目/标签,分隔"
                        defaultValue={[r.project ?? '', tagsText(r.tags)].filter(Boolean).join(' / ')}
                        onChange={(e) => {
                          const text = e.target.value
                          setDraft({
                            ...draft,
                            project: text.split('/')[0]?.trim() || null,
                            tags: parseTags(text.split('/')[1] ?? ''),
                          })
                        }}
                      />
                    </td>
                    <td className="ops">
                      <button className="btn small primary" onClick={saveEdit}>
                        <Check size={12} />
                        保存
                      </button>
                      <button className="btn small" onClick={() => setEditingId(null)}>
                        <X size={12} />
                        取消
                      </button>
                    </td>
                  </tr>
                ) : (
                  <tr key={r.id}>
                    <td className="mono muted" style={{ fontSize: 12 }}>
                      {fmtDate(r.recorded_at)}
                    </td>
                    <td>
                      {r.provider_code && (
                        <>
                          <span className="provider">{r.provider_code}</span>{' '}
                        </>
                      )}
                      <span>{r.model_name ?? '-'}</span>
                    </td>
                    <td title={r.session_id ?? ''} className="ellipsis mono muted" style={{ fontSize: 12 }}>
                      {r.session_id ?? (r.request_id ? `req:${r.request_id}` : '-')}
                    </td>
                    <td className="num">{fmtTokens(r.prompt_tokens)}</td>
                    <td className="num">{fmtTokens(r.completion_tokens)}</td>
                    <td className="num" style={{ color: r.cached_tokens ? 'var(--ok)' : undefined }}>
                      {fmtTokens(r.cached_tokens)}
                    </td>
                    <td className="num" style={{ fontWeight: 650 }}>
                      {fmtTokens(r.total_tokens)}
                    </td>
                    <td className="num" style={{ fontWeight: 600 }}>
                      {displayCost(r.cost_usd, cc)}
                    </td>
                    <td>
                      <span className={`tag ${r.source === 'dsh' ? 'tag-project' : ''}`}>
                        {sourceLabel(r.source)}
                      </span>
                      {r.cost_source === 'computed' && <span className="tag">估算</span>}
                    </td>
                    <td>
                      {r.project && <span className="tag tag-project">{r.project}</span>}
                      {tagsList(r.tags).map((t) => (
                        <span key={t} className="tag">
                          {t}
                        </span>
                      ))}
                    </td>
                    <td className="ops">
                      {confirmDeleteId === r.id ? (
                        <>
                          <button
                            className="btn small danger"
                            style={{ background: 'var(--error-bg)', fontWeight: 600 }}
                            onClick={() => confirmDelete(r.id)}
                          >
                            确认删除
                          </button>
                          <button className="btn small" onClick={() => setConfirmDeleteId(null)}>
                            取消
                          </button>
                        </>
                      ) : (
                        <>
                          <button className="btn small" onClick={() => startEdit(r)} title="编辑">
                            <Pencil size={12} />
                            编辑
                          </button>
                          <button
                            className="btn small danger"
                            onClick={() => setConfirmDeleteId(r.id)}
                            title="删除"
                          >
                            <Trash2 size={12} />
                            删除
                          </button>
                        </>
                      )}
                    </td>
                  </tr>
                ),
              )}
            </tbody>
          </table>
        </div>
      )}

      <div className="pager">
        <span className="muted" style={{ fontSize: 12 }}>
          每页显示 {PAGE_SIZE} 条记录
        </span>
        <div className="row" style={{ gap: 8 }}>
          <button className="btn small" disabled={page === 0} onClick={() => load(filter, page - 1)}>
            <ChevronLeft size={14} />
            上一页
          </button>
          <button
            className="btn small"
            disabled={page + 1 >= totalPages}
            onClick={() => load(filter, page + 1)}
          >
            下一页
            <ChevronRight size={14} />
          </button>
        </div>
      </div>
    </div>
  )
}

function tagsText(tags: string | null): string {
  return tagsList(tags).join(',')
}

function tagsList(tags: string | null): string[] {
  if (!tags) return []
  try {
    const arr = JSON.parse(tags)
    return Array.isArray(arr) ? arr.filter((x) => typeof x === 'string') : []
  } catch {
    return []
  }
}

function toLocalInput(iso: string): string {
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return iso.slice(0, 16)
  const pad = (x: number) => String(x).padStart(2, '0')
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`
}

function toIso(local: string): string {
  if (!local) return ''
  return new Date(local).toISOString()
}
