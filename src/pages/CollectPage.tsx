// 接入页(v0.5): 主推"本地透明代理"自动检测 ——
// 把程序/客户端的 API 地址指向本机即可, 工具自动转发+自动记用量。

import { useEffect, useState } from 'react'

import { addRecord, collectorStatus } from '../api/client'

interface Status {
  port: number
  started: boolean
  error: string | null
  base_url: string
}

export default function CollectPage() {
  const [status, setStatus] = useState<Status | null>(null)
  const [msg, setMsg] = useState('')
  const [sending, setSending] = useState(false)

  // 手动上报表单(备用)
  const [model, setModel] = useState('deepseek-v4-flash')
  const [provider, setProvider] = useState('deepseek')
  const [prompt, setPrompt] = useState('')
  const [completion, setCompletion] = useState('')
  const [session, setSession] = useState('')
  const [cost, setCost] = useState('')

  useEffect(() => {
    collectorStatus()
      .then(setStatus)
      .catch(() => {})
  }, [])

  const proxyUrl = status ? `${status.base_url}` : 'http://127.0.0.1:8765'

  async function handleSend() {
    setSending(true)
    setMsg('')
    try {
      await addRecord({
        recorded_at: new Date().toISOString(),
        source: 'manual',
        provider_code: provider || null,
        model_name: model || null,
        session_id: session || null,
        prompt_tokens: prompt ? Number(prompt) : null,
        completion_tokens: completion ? Number(completion) : null,
        cost_usd: cost ? Number(cost) : null,
      })
      setMsg('已记入一条用量，去「看板」查看效果')
      setPrompt('')
      setCompletion('')
    } catch (e) {
      setMsg(`失败: ${String(e)}`)
    } finally {
      setSending(false)
    }
  }

  return (
    <div className="page">
      <div className="page-header">
        <h2>自动检测接入</h2>
        <span className={`badge ${status?.started ? 'ok-badge' : ''}`}>
          {status?.started
            ? `服务运行中 · ${status.base_url}`
            : `服务未启动 ${status?.error ? `(${status.error})` : ''}`}
        </span>
      </div>

      <div className="panel highlight-panel">
        <h3>⭐ 全自动：检测本机 DSH（DeepSeek Harness）用量</h3>
        <p>
          工具已在自动检测这台机器上 <strong>DeepSeek Harness</strong> 的每一次模型调用
          （读取 <code>~/.dsh</code> 会话用量快照，每 3 秒刷新）。你在 DSH 里正常对话即可，
          <strong>无需任何配置或代码改动</strong>——模型、token、会话自动识别并计入看板。
        </p>
        <div className="endpoint-box">
          <code>自动检测运行中 · 数据来源 ~/.dsh/storages/session_projcache</code>
        </div>
        <p className="muted" style={{ marginTop: 8 }}>
          每次 DSH 调用（如 deepseek-v4-flash）都会自动记一条：模型名、输入/输出/缓存 token、
          会话、估算费用。若本机还运行着其它国产模型客户端，可改用下方「透明代理」方式接入。
        </p>
        <p className="muted">
          此外，<strong>MiMo Code</strong>（默认 <code>~/.local/share/mimocode/mimocode.db</code>）和
          <strong>ZCode</strong>（默认 <code>~/.zcode/cli/db/db.sqlite</code>）也已接入零配置自动检测，
          运行状态见看板「自动检测通道」。
        </p>
      </div>

      <div className="panel highlight-panel">
        <h3>🫘 豆包（火山方舟 Ark）专用透明代理</h3>
        <p>
          无需修改全局默认上游，直接把调用豆包 / 火山方舟的 <code>base_url</code> 指向下方地址，
          API Key 与模型名（如 <code>doubao-seed-2-0-pro</code>、<code>doubao-seed-1-6</code> 或推理接入点{' '}
          <code>ep-xxxx</code>）保持不变。工具会自动转发到火山方舟、识别缓存命中与 Token，
          并归类到看板的「<strong>豆包</strong>」来源：
        </p>
        <div className="endpoint-box">
          <code>{proxyUrl}/doubao</code>
        </div>
        <pre className="code-block">{`from openai import OpenAI

client = OpenAI(
    api_key="你的火山方舟 ARK_API_KEY",  # 仅透传, 不保存
    base_url="${proxyUrl}/doubao",       # ← 自动转发至火山方舟
)

resp = client.chat.completions.create(
    model="doubao-seed-1-6",             # 或你的 ep-xxxx 接入点
    messages=[{"role": "user", "content": "你好"}],
)
print(resp.choices[0].message.content)`}</pre>
        <p className="muted" style={{ marginTop: 8 }}>
          注：本工具已自动零配置检测<strong>豆包桌面端 Agent / 编程模式</strong>轨迹（
          <code>%LOCALAPPDATA%\Doubao\User Data\Default\.doubao\agent_mode\workspace\.sessions\**\trajectory.jsonl</code>
          ，按每轮增量正文与图片占位估算 Token 并回填 <code>coding/snapshot</code> 时间戳）；普通聊天库（<code>im.db</code>）已加密不读取。
        </p>
      </div>

      <details className="panel">
        <summary style={{ cursor: 'pointer', fontWeight: 600 }}>
          透明代理（可选：检测非 DSH 的本机程序，需把 base_url 指向本机）
        </summary>
        <div style={{ marginTop: 10 }}>
          <p>
            在你调用 DeepSeek 的程序/客户端里，把 API 地址（base_url）改成下面这个地址，
            <strong>模型名和 Key 保持不变</strong>。之后的每一次调用都会自动识别模型、自动记录用量：
          </p>
          <div className="endpoint-box">
            <code>{proxyUrl}</code>
          </div>
          <table className="mini-table proxy-compare">
            <tbody>
              <tr>
                <td>改之前</td>
                <td>
                  <code>base_url = https://api.deepseek.com</code>
                </td>
              </tr>
              <tr>
                <td>改之后</td>
                <td>
                  <code>base_url = {proxyUrl}</code>
                </td>
              </tr>
            </tbody>
          </table>
          <p className="muted" style={{ marginTop: 8 }}>
            原理：工具在本机监听 OpenAI 兼容接口，把 /chat/completions 请求转发给真实 DeepSeek
            服务（默认上游，可在设置修改），同时自动解析响应里的 usage 入库。你的 API Key
            只是路过转发，<strong>不会被读取或保存</strong>。
          </p>
          <h4 style={{ margin: '14px 0 6px' }}>Python 示例（改一行即可）</h4>
          <pre className="code-block">{`from openai import OpenAI

client = OpenAI(
    api_key="sk-你的key",          # 保持不变
    base_url="${proxyUrl}",   # ← 只改这一行
)

resp = client.chat.completions.create(
    model="deepseek-v4-flash",     # 你的模型名, 保持不变
    messages=[{"role": "user", "content": "你好"}],
)
print(resp.choices[0].message.content)`}</pre>
        </div>
      </details>

      <div className="panel">
        <h3>手动记一条（备用 / 验证用）</h3>
        <div className="form-grid">
          <input
            placeholder="模型 (必填, 如 deepseek-v4-flash)"
            value={model}
            onChange={(e) => setModel(e.target.value)}
          />
          <input
            placeholder="厂商 (如 deepseek/kimi/glm)"
            value={provider}
            onChange={(e) => setProvider(e.target.value)}
          />
          <input
            placeholder="输入 token"
            type="number"
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
          />
          <input
            placeholder="输出 token"
            type="number"
            value={completion}
            onChange={(e) => setCompletion(e.target.value)}
          />
          <input
            placeholder="会话ID (可选)"
            value={session}
            onChange={(e) => setSession(e.target.value)}
          />
          <input
            placeholder="费用USD (可选, 留空按单价估)"
            type="number"
            value={cost}
            onChange={(e) => setCost(e.target.value)}
          />
          <button className="btn primary" disabled={sending || !model.trim()} onClick={handleSend}>
            {sending ? '写入中…' : '记一条'}
          </button>
        </div>
        {msg && <p className={msg.startsWith('失败') ? 'error-box' : 'ok-box'}>{msg}</p>}
      </div>
    </div>
  )
}
