import { useState } from 'react'
import { Pencil, Plus, Trash2, Waypoints, X } from 'lucide-react'

import {
  gatewayDeleteGroup,
  gatewayUpsertGroup,
  type ProxyGroup,
} from '../../api/client'
import { useGateway } from './GatewayContext'
import { suggestSlug } from './presets'

/** 路由组：把若干「供应商 + 模型」组合成一个具名入口（group/<slug>），主模型不可用时自动切备用 */
export default function GroupsCard() {
  const { groups, channels, loadAll, notify } = useGateway()

  // 路由组表单
  const [showGroupForm, setShowGroupForm] = useState(false)
  const [gpEditId, setGpEditId] = useState<number | null>(null)
  const [gpName, setGpName] = useState('')
  const [gpSlug, setGpSlug] = useState('')
  const [gpDesc, setGpDesc] = useState('')
  const [gpEnabled, setGpEnabled] = useState(true)
  const [gpMembers, setGpMembers] = useState<{ channel_id: number; model: string }[]>([])
  const [confirmDelGroup, setConfirmDelGroup] = useState<number | null>(null)

  function openNewGroup() {
    setGpEditId(null)
    setGpName('')
    setGpSlug('')
    setGpDesc('')
    setGpEnabled(true)
    setGpMembers([])
    setShowGroupForm(true)
  }

  function openEditGroup(g: ProxyGroup) {
    setGpEditId(g.id)
    setGpName(g.name)
    setGpSlug(g.slug)
    setGpDesc(g.description ?? '')
    setGpEnabled(g.enabled)
    setGpMembers(g.members.map((m) => ({ channel_id: m.channel_id, model: m.model })))
    setShowGroupForm(true)
  }

  async function handleSaveGroup() {
    try {
      await gatewayUpsertGroup({
        id: gpEditId,
        name: gpName,
        slug: gpSlug,
        description: gpDesc.trim() || null,
        enabled: gpEnabled,
        members: gpMembers,
      })
      setShowGroupForm(false)
      await loadAll()
      notify('ok', gpEditId ? '路由组已更新' : '路由组已创建')
    } catch (e) {
      notify('err', String(e))
    }
  }

  async function handleDeleteGroup(id: number) {
    try {
      await gatewayDeleteGroup(id)
      setConfirmDelGroup(null)
      await loadAll()
      notify('ok', '路由组已删除')
    } catch (e) {
      notify('err', String(e))
    }
  }

  function addGroupMember() {
    const first = channels.find((c) => c.enabled)
    if (!first) {
      notify('err', '还没有可用的供应商，请先在「供应商」页添加')
      return
    }
    setGpMembers((prev) => [
      ...prev,
      { channel_id: first.id, model: first.models[0] ?? '' },
    ])
  }

  return (
    <div className="card">
      <div className="card-head">
        <div>
          <h3 style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <Waypoints size={16} />
            <span>路由组</span>
          </h3>
          <p className="muted" style={{ fontSize: 12 }}>
            把若干「供应商 + 模型」组合成一个有名字的组。Agent 只需填
            <code>group/&lt;slug&gt;</code>，网关按顺序尝试成员：第一个是主模型，
            其余是备用，主模型不可用时自动切换。
          </p>
        </div>
        <button className="btn-primary" onClick={openNewGroup}>
          <Plus size={14} />
          <span>新建路由组</span>
        </button>
      </div>

      {groups.length === 0 ? (
        <div className="gw-empty">
          <Waypoints size={28} strokeWidth={1.5} />
          <p>还没有路由组</p>
          <p className="muted" style={{ fontSize: 12 }}>
            先在上方「供应商」页接入供应商并导入模型，再来这里把它们组合起来。
          </p>
        </div>
      ) : (
        <div className="gw-card-list">
          {groups.map((g) => (
            <div key={g.id} className="gw-item-card">
              <div className="gw-item-main">
                <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                  <strong>{g.name}</strong>
                  <code className="mono" style={{ fontSize: 12 }}>
                    group/{g.slug}
                  </code>
                  {!g.enabled && <span className="gw-pill gw-pill-warn">已停用</span>}
                </div>
                {g.description && (
                  <div className="muted" style={{ fontSize: 12, marginTop: 2 }}>
                    {g.description}
                  </div>
                )}
                <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6, marginTop: 8 }}>
                  {g.members.map((m, i) => (
                    <span
                      key={m.id}
                      className="btn-chip"
                      style={{ fontSize: 11, padding: '2px 7px', cursor: 'default' }}
                      title={i === 0 ? '主模型' : `备用 #${i}`}
                    >
                      <span className="mono">
                        {i === 0 ? '主' : `备${i}`} · {m.channel_name}/{m.model}
                      </span>
                    </span>
                  ))}
                </div>
              </div>
              <div className="gw-item-actions">
                <button className="btn-ghost" onClick={() => openEditGroup(g)}>
                  <Pencil size={13} />
                  <span>编辑</span>
                </button>
                {confirmDelGroup === g.id ? (
                  <button className="btn-ghost" onClick={() => handleDeleteGroup(g.id)}>
                    <span style={{ color: 'var(--danger, #ef4444)' }}>确认删除</span>
                  </button>
                ) : (
                  <button className="btn-ghost" onClick={() => setConfirmDelGroup(g.id)}>
                    <Trash2 size={13} />
                    <span>删除</span>
                  </button>
                )}
              </div>
            </div>
          ))}
        </div>
      )}

      {showGroupForm && (
        <div className="gw-inline-panel">
          <div className="card-head" style={{ marginBottom: 12 }}>
            <div>
              <h4>{gpEditId ? '编辑路由组' : '新建路由组'}</h4>
              <p className="muted" style={{ fontSize: 12 }}>
                成员顺序即优先级：第一个是主模型，后面的在主模型不可用时依次接管。
              </p>
            </div>
            <button className="btn-ghost" onClick={() => setShowGroupForm(false)}>
              <X size={14} />
            </button>
          </div>

          <div className="gw-form-grid">
            <label className="gw-field">
              <span>组名 *</span>
              <input
                value={gpName}
                placeholder="例如：写代码"
                onChange={(e) => {
                  setGpName(e.target.value)
                  // 新建时自动带出 slug
                  if (!gpEditId) setGpSlug(suggestSlug(e.target.value))
                }}
              />
            </label>
            <label className="gw-field">
              <span>slug *（Agent 填 group/&lt;slug&gt;）</span>
              <input
                value={gpSlug}
                placeholder="coding"
                onChange={(e) => setGpSlug(e.target.value)}
              />
            </label>
            <label className="gw-field">
              <span>说明</span>
              <input
                value={gpDesc}
                placeholder="可选"
                onChange={(e) => setGpDesc(e.target.value)}
              />
            </label>
            <label className="gw-field gw-checkbox-field">
              <input
                type="checkbox"
                checked={gpEnabled}
                onChange={(e) => setGpEnabled(e.target.checked)}
              />
              <div>
                <div style={{ fontWeight: 500 }}>启用</div>
                <div className="muted" style={{ fontSize: 12 }}>
                  停用后 Agent 请求该组会直接失败，不会落到其它路由上
                </div>
              </div>
            </label>
          </div>

          <div style={{ marginTop: 12 }}>
            <div style={{ fontSize: 12, fontWeight: 500, marginBottom: 6 }}>
              成员（按顺序尝试）
            </div>
            {gpMembers.length === 0 && (
              <div className="muted" style={{ fontSize: 12, marginBottom: 8 }}>
                还没有成员，点下方「添加成员」。
              </div>
            )}
            {gpMembers.map((m, i) => {
              const ch = channels.find((c) => c.id === m.channel_id)
              return (
                <div
                  key={i}
                  style={{ display: 'flex', gap: 8, alignItems: 'center', marginBottom: 6 }}
                >
                  <span className="muted" style={{ fontSize: 12, width: 34 }}>
                    {i === 0 ? '主' : `备${i}`}
                  </span>
                  <select
                    value={m.channel_id}
                    onChange={(e) => {
                      const id = Number(e.target.value)
                      const nc = channels.find((c) => c.id === id)
                      setGpMembers((prev) =>
                        prev.map((x, j) =>
                          j === i
                            ? { channel_id: id, model: nc?.models[0] ?? '' }
                            : x,
                        ),
                      )
                    }}
                  >
                    {channels.map((c) => (
                      <option key={c.id} value={c.id}>
                        {c.name}
                        {c.enabled ? '' : '（已停用）'}
                      </option>
                    ))}
                  </select>
                  <input
                    list={`gp-models-${i}`}
                    value={m.model}
                    placeholder="模型名"
                    style={{ flex: 1 }}
                    onChange={(e) =>
                      setGpMembers((prev) =>
                        prev.map((x, j) => (j === i ? { ...x, model: e.target.value } : x)),
                      )
                    }
                  />
                  <datalist id={`gp-models-${i}`}>
                    {(ch?.models ?? []).map((mm) => (
                      <option key={mm} value={mm} />
                    ))}
                  </datalist>
                  <button
                    className="btn-ghost"
                    title="上移"
                    disabled={i === 0}
                    onClick={() =>
                      setGpMembers((prev) => {
                        const next = [...prev]
                        ;[next[i - 1], next[i]] = [next[i], next[i - 1]]
                        return next
                      })
                    }
                  >
                    ↑
                  </button>
                  <button
                    className="btn-ghost"
                    title="移除"
                    onClick={() => setGpMembers((prev) => prev.filter((_, j) => j !== i))}
                  >
                    <X size={13} />
                  </button>
                </div>
              )
            })}
            <button className="btn-ghost" onClick={addGroupMember}>
              <Plus size={13} />
              <span>添加成员</span>
            </button>
          </div>

          <div style={{ display: 'flex', gap: 8, marginTop: 14 }}>
            <button
              className="btn-primary"
              onClick={handleSaveGroup}
              disabled={gpMembers.length === 0 || !gpName.trim() || !gpSlug.trim()}
            >
              {gpEditId ? '保存修改' : '创建'}
            </button>
            <button className="btn-ghost" onClick={() => setShowGroupForm(false)}>
              取消
            </button>
          </div>
        </div>
      )}
    </div>
  )
}
