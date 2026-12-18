# Token Usage Tracker

> 本地运行的 LLM Token 用量统计与分析桌面工具。
> 自动检测 DeepSeek Harness / Claude Code / Codex / WorkBuddy / Hermes Agent / MiMo Code / ZCode / 豆包（Agent 编程模式 & 火山方舟）/ Antigravity / Qoder / Cursor / Trae 用量 · 本地透明代理采集 · 数据 100% 存本机，不上传任何东西。

![Version](https://img.shields.io/badge/Version-v2.5.1-6366f1)
![Tauri 2](https://img.shields.io/badge/Tauri-2.x-24C8D8?logo=tauri&logoColor=white)
![React 18](https://img.shields.io/badge/React-18-61DAFB?logo=react&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-stable-DEA584?logo=rust&logoColor=white)
![SQLite](https://img.shields.io/badge/SQLite-WAL-003B57?logo=sqlite&logoColor=white)
![Windows](https://img.shields.io/badge/Windows-10%2B-0078D6?logo=windows&logoColor=white)

LLM 用量分散在多次会话、多个客户端里，说不清**花了多少、花在哪、是否失控**。本工具把本机所有模型调用自动汇聚成一本账：Token、费用、趋势、分布，全部本地完成——无需账号、无需联网、不存 API Key。

## 功能特性

**数据采集（十四条通道，可叠加使用）**

- 🔍 **DSH 自动检测**（零配置）：应用启动后自动读取 DeepSeek Harness 的会话用量快照，每 3 秒增量入库，模型/厂商/会话/缓存自动识别，重启不重复计数
- 🤖 **Claude Code 自动检测**（零配置）：增量读取 `~/.claude/projects/**/*.jsonl` 中 assistant 行的 `usage`，按 `message.id` 去重，每 3 秒轮询，重启不重复计数
- 🧠 **Codex 自动检测**（零配置）：增量读取 `~/.codex/sessions/**/rollout-*.jsonl` 中的 `token_count` 事件，按累计值增长识别新调用并跳过重复上报，模型/推理 token/缓存自动识别
- 🛠 **WorkBuddy 自动检测**（零配置）：增量读取 `~/.workbuddy/projects/**/*.jsonl` 中 `providerData.rawUsage`，按 `messageId` 去重，模型/推理 token/缓存自动识别
- ☤ **Hermes Agent 自动检测**（零配置）：直接读取 Hermes 的 SQLite 库（`%LOCALAPPDATA%\hermes\state.db`，含 `profiles/*`），按会话/模型/厂商的累计计数**取增量**入库，重启不重复计数，应用未运行期间的用量下次扫描补齐
- 🧠 **MiMo Code 自动检测**（零配置）：读取 `~/.local/share/mimocode/mimocode.db`（桌面版兼容 `%APPDATA%\Xiaomi MiMo\mimocode\mimocode.db`）中 assistant 消息的 `tokens`，按 `message.id` 去重，模型/厂商/推理/缓存自动识别
- 🧠 **ZCode 自动检测**（零配置）：读取 `~/.zcode/cli/db/db.sqlite` 的 `model_usage` 表，逐次调用入库（含重试），模型/缓存/推理自动识别；旧版本无该表时回退 `turn_usage`
- 🫘 **豆包 / 火山方舟（Doubao）接入**：零配置自动扫描豆包桌面端 Agent 编程模式轨迹（`trajectory.jsonl` + `coding/snapshot` 历史时间戳回填），并提供免改全局上游的火山方舟专用透明代理 `http://127.0.0.1:8765/doubao` 及本地明文 JSONL 检测
- 🚀 **Antigravity 自动检测**（零配置）：增量读取 `~/.gemini/antigravity/brain/*/.system_generated/logs/transcript.jsonl` 中的精确 `input_tokens` / `cache_read_tokens` / `output_tokens` 与模型名，按 `(conversation_id, step_index)` 去重
- 💻 **Qoder / Qoder CN 自动检测**（零配置）：增量读取 `~/.qoder-cn/projects/**/*.jsonl`（官方非 0 Token 直接入库，`auto` 模式按正文估算并记录 `credits` 与上下文占比），同时兼容只读扫描 `main.sqlite` 与 `local.db`（`chat_message.token_info`）
- ⚡ **Cursor 自动检测**（零配置）：只读扫描 `%APPDATA%\Cursor\User\globalStorage\state.vscdb` 的 `cursorDiskKV`（`bubbleId:*` / `bubble:*`）及 `~/.cursor/projects/**/*.jsonl`
- 🧩 **Trae / Trae CN 探测与代理接入**：自动探测 `%APPDATA%\Trae CN` / `Trae` 安装与 `state.vscdb`（含 `workspaceStorage`）；其内置 `ai-agent` 库已加密，自定义模型（BYOK）可通过本地透明代理精确采集
- 🔁 **本地透明代理**：把任意 OpenAI 兼容客户端的 `base_url` 改成本机地址即可，自动转发 + 自动解析（流式/非流式）响应里的 usage，按上游域名与模型名智能归因厂商；API Key 只透传、不读取、不落盘
- 📮 **HTTP 上报端点**：`POST /api/v1/usage`，供脚本/程序随时上报；另有手动表单录入兜底
- ✅ 按 `request_id` 去重，同一调用永远不会被统计两次

**统计与成本**

- 📊 **多元分析看板**（5 秒自动刷新）：
  - **多视角主趋势图**：支持在「Token + 费用双轴 / 未缓存输入·缓存·输出构成堆叠 / 调用次数」之间一键切换
  - **Token 结构与效率分析**：Token 构成环形图 + **缓存命中率 / 单次均耗 / 日均消耗 / 输入输出比**四大效率指标
  - **多维占比分布环形图**：支持 **模型 / 软件 / 厂商 / 项目** × **Token / 费用 / 次数** 自由组合切换，点击软件扇区可直接联动筛选
  - **模型用量明细**：「模型用量」视角对比不同模型的 Token 构成（未缓存输入 / 缓存命中 / 输出）、调用次数、缓存率、单次均耗与费用，表头可排序；点击模型条形或表格行滑出详情抽屉，查看该模型的 Token 构成、每日趋势、单价、软件来源与厂商分布及最近调用
  - **使用日历点状图**：按月分块展示每天使用强度（5 档靛蓝/紫罗兰色阶，颜色越深用量越高），支持切换 **近 1 / 3 / 6 / 12 个月** 与具体年份，统计活跃天数、最长/当前连续天数与峰值日期
  - **按时段 7×24 热力图**：周一～周日 × 0～23 时热力矩阵，展示本地时区与最忙时段，支持切换 Token / 费用 / 次数
  - **多维用量排行** & **最近检测实时流**
- 🧩 **来源标签筛选**：一键在 DSH / Claude Code / Codex / WorkBuddy / Hermes Agent / MiMo Code / ZCode / 豆包 / 本地代理 / HTTP 上报之间切换，所有面板联动；标签栏始终列出全部软件（当前时间段无数据的软件会弱化显示，不会消失）
- 💰 内置价格库（DeepSeek / OpenAI / Anthropic / Kimi / 智谱 GLM / 小米 MiMo / 豆包·火山方舟，USD per 百万 Token），支持自定义单价覆盖与模型别名映射（如 `deepseek-chat` → `deepseek-v4-flash`、`doubao-seed-1.6` → `doubao-seed-1-6`）
- 🏷 费用优先级：官方账单金额 > 单价自动换算（明细中标注「估算」）；展示币种 CNY / USD 可切换（手动汇率）
- 📋 明细：分页 / 多条件筛选（含采集来源下拉筛选）/ 行内编辑（支持手改费用或按单价自动重算）/ 删除；导出 CSV（UTF-8 BOM，Excel 友好）/ JSON；数据库一键备份与恢复

## 数据接入方式

### 1) DSH 自动检测（推荐，零配置）

本机存在 `~/.dsh` 时自动开始：轮询 `~/.dsh/storages/session_projcache/sessions/*.json`，以 `(turn, step)` 水位线识别每一次新调用。入库口径：`prompt = 未缓存输入 + 缓存命中`，缓存 Token 单列以便分开计价。你在 DSH 里正常对话即可，无需任何改动。

### 2) Claude Code 自动检测（零配置）

本机存在 `~/.claude/projects` 时自动开始：增量读取 `~/.claude/projects/<编码后的工作目录>/<会话 id>.jsonl` 中 `type=assistant` 行携带的 `message.usage`。要点：

- **按 `message.id` 去重**：一次 LLM 调用会被写成 text / thinking / tool_use 多行，共享同一份 `usage`，只入库一次
- **增量读**：记住每个文件的字节偏移与已见 message.id，只解析追加部分；文件被截断时自动重读（由 `request_id` 唯一索引兜底去重）
- **口径**：`prompt = input + cache_creation + cache_read`，缓存命中单列（`cache_read`）以便分开计价
- **模型名原样保留**：jsonl 不含厂商字段，故厂商留空；可在设置页按模型名添加自定义单价，费用即自动估算

你在 Claude Code 里正常对话即可，无需任何改动。

### 3) Codex 自动检测（零配置）

本机存在 `~/.codex/sessions` 时自动开始：增量读取 `~/.codex/sessions/<年>/<月>/<日>/rollout-*.jsonl` 中 `payload.type=token_count` 的事件。要点：

- **口径**：`prompt = input_tokens`（**已包含缓存命中**，与 DSH 的「未缓存 + 缓存」不同）、`cached = cached_input_tokens`、`completion = output_tokens`（已含推理 token）；推理 token 数记入备注
- **按累计值增长识别新调用**：`total_token_usage` 未增长的事件是重复上报，自动跳过
- **不用 `total_token_usage` 当会话总量**：Codex 支持会话恢复（resume），此时累计值会继承上一个会话
- **模型名取自 `turn_context`**：若 `turn_context` 出现在首次调用之后，会用同段内的模型兜底补齐
- **厂商/工作目录取自 `session_meta`**（`model_provider` / `cwd`）

模型名形如 `gpt-5.6-sol`，已在内置价格库中，费用可自动估算。

### 4) WorkBuddy 自动检测（零配置）

本机存在 `~/.workbuddy/projects` 时自动开始：增量读取 `~/.workbuddy/projects/<编码后的工作目录>/<会话 id>.jsonl` 中 `providerData.rawUsage` 非空的行。要点：

- **行类型不止一种**：用量可能出现在 `type=message`（role=assistant）或 `type=function_call` 行上，两者都要收
- **口径**：`prompt = prompt_tokens`（**已包含缓存命中**：`prompt_cache_hit_tokens + prompt_cache_miss_tokens == prompt_tokens`）、`cached = prompt_cache_hit_tokens`、`completion = completion_tokens`（已含推理）；推理 token 数记入备注
- **按 `messageId` 去重**：每次调用唯一。注意 `traceId` 会被同一轮的多次调用共用，不能当去重键
- **时间为毫秒 epoch**，入库前转为 ISO8601；`sessionId` 与 `cwd` 直接从行内取

### 5) Hermes Agent 自动检测（零配置）

本机存在 Hermes home 时自动开始。Hermes 用 SQLite 持久化会话与用量，库文件为：

- Windows：`%LOCALAPPDATA%\hermes\state.db`
- macOS / Linux：`~/.hermes/state.db`
- 命名 profile 各有一份：`<hermes home>/profiles/<name>/state.db`（会一并扫描）
- 可用 `HERMES_HOME` 环境变量覆盖 home
- **免安装（portable）版**：数据放在安装目录（`<免安装根目录>\data\hermes-home\state.db`）。
  它没有注册表项也没有快捷方式线索，所以本工具会**从正在运行的 Hermes 进程路径反推**该目录——
  只要 Hermes 在运行就零配置自动识别，无需填任何东西；
  若希望 Hermes 没开时也持续检测，可在**设置页 → Hermes Agent 数据目录**固化路径
  （填根目录、`…\data\hermes-home` 或 `state.db` 文件路径都行），保存后约 3 秒生效、无需重启；留空恢复自动探测

自动探测顺序：设置页指定 → `HERMES_HOME` → 平台默认 home / `~/.hermes` → 运行中进程反推的免安装目录（后两者会合并，可同时统计多个安装）。

要点：

- **只读打开**：本工具只对 Hermes 库执行 SELECT，绝不写入
- **取增量而非逐次调用**：Hermes 存的是按 `(会话, 模型, 厂商)` 聚合的累计计数（新版本 `session_model_usage` 表；旧版本退回 `sessions` 会话总量），因此检测器用本地 `source_cursor` 水位线保存"上次已入库的累计值"，每次只入库差额；水位线在应用库里，**重启不会重复计数**
- **口径**：Hermes 的五个计数是并列相加的桶（`input_tokens` 不含缓存，`reasoning_tokens` 独立于 `output_tokens`）——
  `prompt = input + cache_read + cache_write`、`completion = output + reasoning`、`cached = cache_read`；推理 token 数记入备注
- **时间戳**：取 Hermes 的 `last_seen`（回退 `started_at`/`ended_at`），首次运行补录历史会话时也会落到各自的真实时间，不会把历史用量堆进"今天"
- **费用**：单价库里有该模型价格时按本应用单价估算（与其它通道口径一致）；没有时回退 Hermes 自报的 `actual_cost_usd`（标 official）/ `estimated_cost_usd`（标 computed）
- 有 `session_model_usage` 行的会话不会再被会话总量兜底重复计入

### 6) MiMo Code 自动检测（零配置）

本机存在 MiMo Code 的数据目录时自动开始。MiMo Code 沿用 OpenCode 的本地 SQLite 结构：

- Windows：`~/.local/share/mimocode/mimocode.db`（桌面版兼容 `%APPDATA%\Xiaomi MiMo\mimocode\mimocode.db`）
- macOS：`~/Library/Application Support/mimocode/mimocode.db`
- Linux：`$XDG_DATA_HOME/mimocode/mimocode.db` 或 `~/.local/share/mimocode/mimocode.db`
- 可用 `MIMOCODE_DATA` / `MIMOCODE_HOME` / `MIMO_HOME` 覆盖数据目录

要点：

- **只读打开**：只对 MiMo 库执行 SELECT
- **只收已完成消息**：仅采集带有 `time.completed` 的 assistant 消息，生成中的消息不会按部分 tokens 入库
- **按 `message.id` 去重**：assistant 消息入库一次；同一消息重复扫描不会重复计数
- **口径**（与 MiMo/OpenCode 的 `tokens.total` 一致）：
  `prompt = input + cache.read + cache.write`、`completion = output + reasoning`、`cached = cache.read`
- **时间戳**：取消息的 `time.completed`，历史补录落到真实时间
- **费用**：单价库有该模型时按本应用单价估算；没有时使用 MiMo 自报的 `cost`（若有），否则留空，可在设置页添加自定义单价
- **模型/厂商**：直接取消息里的 `modelID` / `providerID`（如小米 MiMo 或 magpie 路由）

### 7) ZCode 自动检测（零配置）

本机存在 ZCode 的 CLI/桌面端数据时自动开始，默认库文件：

- Windows / macOS / Linux：`~/.zcode/cli/db/db.sqlite`
- 可用 `ZCODE_HOME` / `ZCODE_DATA` 覆盖数据目录

要点：

- **只读打开**：只对 ZCode 库执行 SELECT
- **逐次调用入库**：读取 `model_usage` 表，`id` 作为去重键；每次尝试一行，重试也会分别计入
- **口径**：`prompt = input_tokens`（已包含缓存命中）、`completion = output_tokens + reasoning_tokens`、`cached = cache_read_input_tokens`
- **时间戳**：取 `completed_at`（毫秒 epoch，回退 `started_at`）
- **模型/厂商**：`model_id` 原样保留；`provider_id` 中的 `account:bigmodel-*` / `account:zai-*` 归一为 `zhipu`，其它 provider 去掉 `account:` 前缀
- **旧版本兜底**：没有 `model_usage` 表时回退 `turn_usage`（按轮聚合，因此没有模型名）
- **费用**：ZCode 表里没有成本字段，按本应用单价库估算；订阅制套餐也可只关注 token 用量

### 8) 豆包 / 火山方舟（Doubao）接入

支持三种方式（可叠加）：

1. **豆包桌面端 Agent / 编程模式自动检测（零配置）**：自动增量扫描 `%LOCALAPPDATA%\Doubao\User Data\<Profile>\.doubao\agent_mode\workspace\.sessions\<conv>\agents\<agent>\system\trajectory.jsonl`。
   - 豆包 Agent 轨迹文件包含完整的 `user` / `tool` / `assistant`（含 `tool_calls`、`image_link_list`）明文，但不含官方 API `usage` 字段，检测器按中英混排每轮增量正文与图片占位估算 Token（模型记为 `doubao-agent`，备注标注为轨迹估算）
   - 首次补录历史会话时自动读取 `User Data/coding/snapshot` 的 `startedAtMs` / `endedAtMs` 回填真实时间戳，按 `(session_id, agent_id, line_no)` 去重，重启不重复计数

2. **火山方舟 API 专用透明代理（精确记录官方 usage，无需修改全局默认上游）**：把调用豆包 / 火山方舟的 `base_url` 改成 `http://127.0.0.1:8765/doubao`，API Key 与模型名（如 `doubao-seed-2-0-pro`、`doubao-seed-1-6` 或推理接入点 `ep-xxxx`）保持不变：

```python
client = OpenAI(
    api_key="你的火山方舟 ARK_API_KEY",  # 仅透传, 不保存
    base_url="http://127.0.0.1:8765/doubao",
)
```

- 自动剥离 `/doubao`（及多余的 `/v1`）并转发到 `https://ark.cn-beijing.volces.com/api/v3`
- 兼容 Chat Completions 与 Responses API，自动提取缓存命中 Token 并归类到「豆包」来源（内置 8 款豆包系列模型单价）
- 也可在「设置 → 透明代理上游」一键点击 `豆包 (火山方舟)` 预设

3. **本地明文 JSONL 自动检测**：若在 `DOUBAO_HOME` / `%LOCALAPPDATA%\Doubao` / `~/Doubao` 的 `sessions/`、`usage/` 或 `logs/` 下存在含 `usage` 字段的 `.jsonl`，每 3 秒自动增量入库。

> 注：豆包普通桌面聊天库（`%LOCALAPPDATA%\Doubao\User Data\sdk_storage\*\im.db`）为加密数据库，不做解密读取。

### 9) Antigravity 自动检测（零配置）

本机存在 `~/.gemini/antigravity/brain` 时自动开始（可用 `ANTIGRAVITY_HOME` 覆盖）：

- 增量读取 `~/.gemini/antigravity/brain/<conversation_id>/.system_generated/logs/transcript.jsonl`
- **口径**：`input_tokens` 为未命中缓存输入、`cache_read_tokens` 为缓存命中输入，入库口径为 `prompt = input_tokens + cache_read_tokens`、`cached = cache_read_tokens`、`completion = output_tokens`
- 按 `antigravity|<conversation_id>|<step_index>` 去重，重启不重复计数，按模型名自动归因厂商（如 `gemini*` → `google`）

### 10) Qoder / Qoder CN 自动检测（零配置）

支持三种本地来源（自动探测）：

- **会话 JSONL**（实测确认）：`~/.qoder-cn/projects/**/*.jsonl`（及 `~/.qoder/projects/**/*.jsonl`）。官方 `message.usage` 非 0 时直接取精确 Token；Qoder `auto` 模式官方将 Token 置 0 但记录了 `credits` 与 `context_usage_ratio`，检测器会自动按明文对话正文估算输入/输出 Token 并在备注保留 `credits` 与上下文占比，按 `usage.request_id` 去重
- **SQLite 数据库**：只读扫描 `%APPDATA%\com.qodercn.app.stable\main.sqlite`（`chat_session_messages` / `chat_session_context_usage`）及 Qoder IDE 的 `local.db`（`chat_message.token_info`）

### 11) Cursor / Trae 自动检测

- **Cursor**：只读扫描 `%APPDATA%\Cursor\User\globalStorage\state.vscdb` 中 `cursorDiskKV` 表的 `bubbleId:*` / `bubble:*` 助手回复（提取 `tokenCount.inputTokens` / `outputTokens` 与 `modelInfo.modelName`）及 `~/.cursor/projects/**/*.jsonl`。注：Cursor 本地 `tokenCount` 属异步 best-effort 写入，部分调用本地可能为 0，精确账单以 `cursor.com/settings` 为准
- **Trae / Trae CN**：自动探测 `%APPDATA%\Trae CN` / `Trae` 及其 `state.vscdb`（含 `workspaceStorage`）。注：实机确认 Trae CN 的 `ModularData\ai-agent\database.db` 与 `ai_agent-*.alaudalog` 均已加密、不含明文 Token，若在 Trae 中使用自定义模型（BYOK），可将 Base URL 指向本地透明代理 `http://127.0.0.1:8765` 或 `http://127.0.0.1:8765/doubao` 精确采集

### 12) 本地透明代理

在你的程序里只改一行 API 地址（模型名和 Key 保持不变）：

```python
client = OpenAI(
    api_key="sk-你的key",
    base_url="http://127.0.0.1:8765",   # ← 只改这一行
)
```

- 流式请求自动注入 `stream_options.include_usage=true`，打字机体验不受影响
- 上游地址可在设置页一键切换预设（DeepSeek / 豆包·火山方舟 / Kimi / 智谱 GLM 等任何 OpenAI 兼容服务），保存后立即生效

网关同时是一个本地路由器（详见侧边栏「网关」下的控制台）：

- **多渠道与路由规则**：按路径前缀 / 模型精确名 / 模型通配符把请求分到不同上游渠道，可重写模型名，主渠道失败自动切备用
- **路由组**：把若干「渠道 + 模型」组成一个有序的组，Agent 只需填 `group/<slug>` 作为模型名
- **失败分类**：限流、配额耗尽、过载、超时才冷却并换渠道；`401/403` 只换 Key；`400/422` 与安全拒绝不冷却也不换渠道，上游的回应如实转告
- **会话亲和**：按权重分流的路由下，同一段对话留在回答过它的渠道上，避免上游缓存失效后整段历史按全价重发
- **选路原因**：每条请求在「实时流量」里都能看到它是怎么被路由的、为什么由这个渠道回答

### 13) HTTP 上报端点

```bash
curl -X POST http://127.0.0.1:8765/api/v1/usage \
  -H "Content-Type: application/json" \
  -d '{"model_name":"deepseek-v4-flash","prompt_tokens":1234,"completion_tokens":567,"cost_cny":0.02}'
```

- `model_name` 必填；`request_id` 提供则自动去重；`cost_cny` / `cost_usd` 提供则优先采用，否则按价格库估算
- `GET /api/v1/ping` 用于连通性测试
- 服务只绑定 `127.0.0.1`，外部不可达

## 快速开始

系统要求：Windows 10/11（含 WebView2 运行时）。

1. 下载安装包 `Token Usage Tracker_2.5.1_x64-setup.exe`（或直接运行绿色版 `token-usage-tracker.exe`）
2. 打开应用即可——本机存在 `~/.dsh`、`~/.claude/projects`、`~/.codex/sessions`、`~/.workbuddy/projects`、Hermes home、`mimocode.db` 或 ZCode `db.sqlite` 时自动检测即刻生效，到「看板」页等待数据点亮

### 从源码构建

依赖：Node.js ≥ 18、Rust stable（MSVC 工具链）、WebView2 Runtime。

```bash
npm install
npm run tauri dev      # 开发调试
npm run tauri build    # 产出安装包
# → src-tauri/target/release/bundle/nsis/*.exe
# → src-tauri/target/release/bundle/msi/*.msi
```

### 运行测试

```bash
cd src-tauri
cargo test --lib                                                        # 182 项单元测试（另 9 项手动真实数据测试）
cargo test --lib scan_real_codex_home -- --ignored --nocapture           # 用真实 ~/.codex 数据端到端核对(临时库, 不碰应用库)
cargo test --lib scan_real_workbuddy_home -- --ignored --nocapture       # 同上, 针对 ~/.workbuddy
cargo test --lib scan_real_hermes_home -- --ignored --nocapture          # 同上, 针对 Hermes state.db(主库 + profiles)
cargo test --lib scan_real_mimo_home -- --ignored --nocapture            # 同上, 针对 MiMo mimocode.db
cargo test --lib scan_real_zcode_home -- --ignored --nocapture           # 同上, 针对 ZCode model_usage/turn_usage
cargo test --lib scan_real_doubao_home -- --ignored --nocapture          # 同上, 针对豆包 Agent 模式 trajectory.jsonl
cargo test --lib scan_real_antigravity_home -- --ignored --nocapture     # 同上, 针对 Antigravity transcript.jsonl
cargo test --lib scan_real_qoder_home -- --ignored --nocapture           # 同上, 针对 Qoder ~/.qoder-cn JSONL / main.sqlite
# 自定义目录: $env:HERMES_HOME="D:\...\data\hermes-home"; cargo test --lib scan_real_hermes_home -- --ignored --nocapture
cargo test --test gateway_e2e                                           # 网关端到端：鉴权 / 路由 / 换 Key / 协议互转 / 失败分类 / 会话亲和
cargo test --test integration                                           # 导入-统计-导出全链路
cargo test --release --test integration perf_100k -- --ignored --nocapture   # 10 万行性能验收
```

## 项目结构

```
token-usage-tracker/
├─ src/                     # React 前端（Raycast / Bento 微光毛玻璃风）
│  ├─ api/client.ts         #   Tauri IPC 封装 + 类型镜像
│  ├─ pages/                #   看板 / 集成中心 / 明细 / 设置 / 网关控制台
│  ├─ pages/gateway/        #   网关控制台各子视图（Agent / 网关 / 供应商 / 路由与路由组 / 虚拟 Key / 实时流量）
│  ├─ components/           #   TitleBar / Chart / Sparkline / Drawer / ReportModal 等
│  └─ utils/ styles/        #   主题光晕 / ECharts 毛玻璃样式 / 全局设计系统
├─ src-tauri/
│  ├─ src/commands/         # IPC 命令薄壳
│  ├─ src/domain/           # 业务规则（记录/价格/统计/导入导出）
│  ├─ src/db/               # SQLite 连接与增量迁移(含 source_cursor 水位线表)
│  ├─ src/collector.rs      # 127.0.0.1 HTTP 收集端点
│  ├─ src/proxy.rs          # OpenAI 兼容透明代理
│  ├─ src/gateway/          # 异步反向代理网关（server / router / classify / affinity / smooth / store / protocol）
│  ├─ src/dsh_watcher.rs    # DSH 快照水位线检测
│  ├─ src/claude_code_watcher.rs  # Claude Code jsonl 增量检测
│  ├─ src/codex_watcher.rs  # Codex rollout token_count 增量检测
│  ├─ src/workbuddy_watcher.rs  # WorkBuddy rawUsage 增量检测
│  ├─ src/hermes_watcher.rs # Hermes Agent state.db 累计计数取增量
│  ├─ src/mimo_watcher.rs   # MiMo Code mimocode.db assistant tokens 增量检测
│  ├─ src/zcode_watcher.rs  # ZCode db.sqlite model_usage 逐次调用检测
│  ├─ src/doubao_watcher.rs # 豆包 Agent 轨迹估算 + 明文 JSONL 检测与桌面端探测
│  ├─ src/antigravity_watcher.rs # Antigravity transcript.jsonl 增量检测
│  ├─ src/ide_watchers.rs   # Qoder / Trae / Cursor 统一只读检测器
│  ├─ src/watcher_support.rs # 本机 SQLite 检测器共用只读连接/指纹
│  └─ tests/                # gateway_e2e.rs（网关端到端）/ integration.rs（导入-统计-导出全链路）
└─ scripts/                 # 图标生成等辅助脚本
```

## 数据与隐私

- 所有数据存于本地 SQLite（WAL 模式）：`%APPDATA%\com.tokentracker.app\tracker.db`，设置页可一键备份/恢复
- **不采集、不上传任何数据**，核心功能完全离线可用
- **不读取、不存储 API Key**（代理仅透传）
- 内置价格为公开定价快照（可能滞后于厂商调价），设置页可自定义覆盖；标「估算」的费用均为换算值

## 已知限制

- DSH 快照格式若随 DSH 版本升级变化，解析逻辑需同步更新
- Claude Code 的 jsonl 格式若随版本变化，解析逻辑需同步更新；该文件不含厂商字段，故 Claude Code 记录的厂商留空（需在设置页按模型名自定义单价才能估算费用）
- Codex 的 rollout 格式若随版本变化，解析逻辑需同步更新；其 `total_token_usage` 在会话恢复时会继承上一会话，故只用于判断"累计值是否增长"，用量一律取 `last_token_usage`
- WorkBuddy 的 jsonl 格式若随版本变化，解析逻辑需同步更新；其行内不含厂商字段，故 WorkBuddy 记录的厂商留空（需在设置页按模型名自定义单价才能估算费用）
- Hermes Agent 的 `state.db` schema 若随版本变化，解析逻辑需同步更新；本工具按其当前 schema（`session_model_usage` 优先、`sessions` 兜底）读取，schema 漂移时会退化为更粗的会话总量而不是丢数据
- MiMo Code 的 `mimocode.db` 若改用新的消息/用量结构，解析逻辑需同步更新；当前按 OpenCode 风格的 `message.data.tokens` 读取
- ZCode 的 `model_usage` schema 若随版本变化，解析逻辑需同步更新；旧版本会自动回退 `turn_usage`，但回退数据没有模型名
- ZCode 订阅套餐的 `model_usage` 不含成本字段，费用只能用本应用单价库估算；如不希望显示估算值，可删除对应模型的单价或在设置页按需覆盖
- Hermes 只提供累计计数，没有逐次调用明细，所以一条记录代表"两次扫描之间的增量"，`上报次数`不等于真实 API 调用次数（Hermes 的 `api_call_count` 未入库）
- 免安装（portable）版 Hermes 只能从**运行中的进程**反推数据目录，因此 Hermes 未运行时该通道暂时无数据（历史数据不会丢，Hermes 下次启动后按原时间补录）；要避免这种情况，可在设置页固化路径。已在本机实测 `Hermes Agent CN Desktop Portable`（schema v22，`data\hermes-home\state.db`）自动识别并正确入账
- 应用未运行期间的多次调用，只能补记每会话最后一次（快照仅含最近一次调用的用量）

## 更新日志

### v2.4.0

- 🚀 **网关路由对齐 [magpie](https://github.com/yetone/magpie) 的做法**（数据库迁移至 v9）：
  - **路由组**：把若干「渠道 + 模型」组成一个有序的组，Agent 只需填 `group/<slug>` 作为模型名；不存在的组、已禁用的组明确失败，不会被通配规则悄悄兜住
  - **失败分类**：不再把 `429` / `5xx` 一律冷却 30 秒。限流、配额耗尽、过载、超时、网络中断才冷却并换下一个候选；`401/403` 只在渠道内换 Key；`400/422` 与安全拒绝不冷却也不换渠道，上游的回应如实转告；上游没有这个模型时换候选但不冷却
  - **冷却退避**：同一渠道连续失败按 1→2→5→10 倍退避（基础 60 秒，上游给了 `Retry-After` 就听它的），答上来一次才清零
  - **会话亲和**：按权重分流的路由下，同一段对话留在回答过它的渠道上——上游缓存的是整段对话，换渠道意味着整段历史按全价重发。轮内必留；跨轮只在缓存值得留且还没冷时留；原渠道冷却或已不在候选里就不留；渠道答不上来时丢弃亲和
  - **平滑加权轮询**：按权重分流从"随机抽签"改为平滑加权轮询，权重 3:1 的两个渠道稳定按 6:2 轮转，而不是只在长期平均上成立
  - **失败开放**：排序策略只负责排序，结果不是候选的一个排列或策略 panic 时退回列表原序，每个候选仍然都会被尝试
  - **组级总预算**：串行尝试候选的总预算 540 秒，耗尽时由网关返回 504 并说明是预算耗尽，不让客户端先超时
  - **选路原因**：每条请求日志记录它是怎么路由的、亲和有没有命中、实际由谁回答；「实时流量」显示选路来源徽标与完整说明
- 🤖 **Agent 只换模型**：新增 `agent_set_model`，只改 Agent 配置里的模型名，不动 Key 与 Base URL；已接入的 Agent 在「Agent」页点一下即可换模型
- 🖥 **网关控制台重构**：按 Agent / 网关 / 供应商 / 路由与路由组 / 虚拟 Key / 实时流量六个子视图拆开，侧边栏分组导航
- 🩹 **修复**：
  - CSV 导入、数据库备份、数据库恢复此前完全不可用（Tauri 命令参数名大小写不匹配）
  - 备份会丢 WAL 中未 checkpoint 的提交、恢复会破坏数据库：备份改用 SQLite 在线备份 API，恢复改为写回活连接，并校验 schema 版本
  - 负数 Token 会触发 panic 并毒化全局数据库锁；已在手动录入、编辑、CSV 导入三条入口加校验
  - 图表 tooltip 的 XSS：项目名 / 模型名来自 CSV 导入与上游 API，插值前统一转义

### v2.3.0

- 🚀 **反向代理网关进阶（生产级本地路由器）**：
  - **虚拟 Key 细粒度权限**：数据库迁移至 v7，支持同时配置「允许调用的模型白名单（含 `*` 通配符）」与「允许访问的上游渠道白名单」，越权调用返回 HTTP 403 并写入日志，`GET /v1/models` 同步按白名单过滤
  - **单渠道多 Key 轮询（Key Pool）+ 加权负载均衡**：渠道支持每行一把 API Key 本地 AES-256-GCM 加密托管，自动轮询并在遇到 429/401/403 时自动换下一把 Key 重试；新增渠道权重 (`weight`) 与路由调度策略（`failover` 主备 / `weighted` 按权重分流）
  - **补齐 Gemini 协议互转**：新增 OpenAI / Anthropic ↔ Gemini 非流式与 SSE 流式实时双向转换（含 `systemInstruction`、`tool_calls`/`functionCall` 与 `usageMetadata`），让 Claude Code / Codex / OpenCode / Cursor 无感调用 Google Gemini 官方 API
- 🤖 **Agent 一键托管与内置只读 MCP Server**：
  - **一键备份、写入与回滚 Agent 配置**：在「Agent 一键接入向导」中支持对 Claude Code (`~/.claude/settings.json`)、Codex CLI (`~/.codex/config.toml`)、OpenCode (`~/.config/opencode/opencode.json`)、Hermes Agent (`~/.hermes/config.yaml`) 自动生成 `.tut-backup` 备份并写入网关配置，支持一键回滚恢复
  - **内置只读 MCP Server（`POST /mcp`）**：遵循 MCP JSON-RPC 2.0，暴露 `get_usage_overview`、`get_top_projects_and_models`、`get_gateway_channel_health`、`get_recent_usage` 4 个只读工具，让外部 Agent 直接查询本机 Token 消耗与渠道健康状态
- 📊 **分析治理、导入导出与工程优化**：
  - **渠道性能体检面板**：在「网关总览」横向对比各渠道近 24h 请求数、成功率、平均 TTFT、总耗时、Failover 次数与百万 Token 均价
  - **价格库一键同步 & 版本更新检查**：设置页新增远程 JSON 价格表手动拉取更新与 GitHub Releases 新版本检测（离线优先，仅点击时联网）
  - **CSV 导入界面回归 & 项目账单对账导出**：明细页回归 CSV 列映射导入弹窗，新增按「项目 × 来源 × 模型」汇总带总计行的 Excel 友好对账单导出
  - **前端路由级按需懒加载与分包**：拆分为页面级动态导入 + `echarts` / `react` / `lucide-react` 独立分包，主入口 JS 从 1.5MB 降至 34 kB

### v2.2.0

- 🖥 **系统托盘常驻 + 用户可控开机自启**：
  - 新增系统托盘图标与菜单（显示主窗口 / 重载反向代理网关 / 彻底退出），默认开启「关闭窗口最小化到托盘」保护后台代理与采集不断连
  - 设置页新增「开机自动启动（静默驻留托盘）」开关（默认关闭，用户按需开启，写入当前用户启动项 `HKCU\...\Run`）
- 🔔 **系统原生桌面通知预警**：当预算超限/熔断或主渠道触发 Failover 故障切换时弹出 Windows 原生通知（同类事件 5 分钟冷却防刷屏），设置页支持开关与测试通知
- 💰 **上游官方账户余额查询**：支持在「上游渠道」卡片一键查询 DeepSeek / OpenRouter / 硅基流动 (SiliconFlow) / Moonshot Kimi 官方实时余额
- 🛡 **虚拟 Key 模型白名单**（数据库迁移 v6）：支持精确模型名与 `*` 通配符权限控制

### v2.1.0

- 🔌 **安全官方 API 统一分发体验升级**：
  - 新增聚合 `GET /v1/models` 端点，汇总已启用渠道模型与路由模型供外部 Agent 自动发现；渠道「测速 / 拉模型」自动解析并持久化上游 `/models` 列表
  - 扩充 14 个官方/聚合/本地 API 预设（新增 OpenRouter、阿里云百炼 Qwen、硅基流动 SiliconFlow、腾讯云混元、Groq、Ollama 本地）
  - 新增交互式「Agent 一键接入向导」（覆盖 Claude Code / Codex CLI / OpenCode & MiMo / Cursor & Cline / Hermes Agent / Python SDK），并补齐路由场景模板与虚拟 Key 编辑能力

### v2.0.1

- 🛠 **版本管理自动化**：新增版本号同步与自动递增脚本（`scripts/bump-version.mjs`）及项目构建约定（`AGENTS.md`），前端统一通过 Vite 注入的 `__APP_VERSION__` 读取版本号，保持 `package.json`、`Cargo.toml`、`tauri.conf.json` 与 `README.md` 一致

### v2.0.0

- 🚀 **全新异步反向代理网关（Axum + Tokio + Reqwest）**：
  - 底层由阻塞式 `tiny_http` 升级为异步非阻塞网关，支持热重载端口/监听地址与零重启配置生效，100% 兼容原有 `/api/v1/usage`、`/api/v1/ping` 与 `/doubao`
  - **多渠道上游池与混合鉴权**：支持一键预设 DeepSeek / OpenAI / Anthropic / Gemini / 豆包·火山方舟 / 智谱 / Kimi / MiMo；上游 API Key 本地 AES-256-GCM 加密托管（不存明文），留空即自动透传客户端 Key；支持签发多把 `sk-tut-*` 本地虚拟 Key 实现项目归因与局域网（`0.0.0.0`）强制鉴权
  - **三协议原生采集 + OpenAI ↔ Anthropic 双向互转**：原生支持 OpenAI（Chat / Responses）、Anthropic（`/v1/messages`）与 Gemini（`/v1beta/models`）精确用量与缓存采集；内置非流式 & SSE 流式 OpenAI ↔ Anthropic 双向转换器（含 `tools`/`tool_use` 与 `thinking`/`reasoning_content`），支持 Claude Code 无缝调用国产/OpenAI 兼容模型
  - **路由、模型重写、故障切换与预算风控**：支持路径前缀 / 模型精确 / 模型通配符路由与模型名重写；主渠道遇 429/5xx/超时自动冷却并 Failover 至备用渠道；支持全局与虚拟 Key 级 RPM 限流及日/月预算告警或 429 熔断拦截
  - **「代理网关」可视化控制台与实时流量观测**：新增左侧一级入口，提供 24h 吞吐/TTFT 指标、渠道测速、路由与虚拟 Key 管理、实时请求流列表及可选正文抓包详情抽屉

### v1.1.0

- ✨ **Raycast / Bento 微光毛玻璃视觉全面焕新**：
  - 引入轻量矢量图标库 `lucide-react`，全面替换旧版 Unicode 符号与系统 Emoji，统一线性图标体系
  - 建立深色微光 / 浅色毛玻璃双表面层级与 1px 高光内描边，新增 **星云蓝紫 / 极光青翠 / 紫晶幻彩** 三套可即时切换的环境光晕主色
  - 升级悬浮胶囊分段控制器、定制深浅色下拉框、等宽数字排版（`tabular-nums`）与首屏 Bento 骨架屏
- 🪟 **Tauri 一体化无边框窗口与沉降式圆角画布**：
  - 启用无边框自定义标题栏（`TitleBar`），支持窗口拖拽、双击最大化、快捷明暗与主色光晕切换、最小化/最大化/关闭控制；Web 预览模式下自动隐藏桌面窗口按钮
  - 重构为通透左侧边栏 + 右侧沉降式圆角主画布（Inset Canvas）布局
- 📊 **Bento 仪表盘与 ECharts 图表视觉精修**：
  - 核心 KPI 主卡加入柔和径向光晕，`Sparkline` 升级为渐变面积折线 + 末端微光圆点；吸顶筛选栏升级为毛玻璃浮舱
  - 封装统一毛玻璃 ECharts Tooltip（[chartTheme.ts](src/utils/chartTheme.ts)），柱状图改为垂直渐变圆角柱，网格线改为低对比度虚线，抽屉与周报弹窗增加背景毛玻璃模糊
- 🔌 **采集页重构为「集成中心（Integration Hub）」**：
  - 顶部新增本地透明代理网关状态横幅与一键复制地址；主体升级为零配置采集通道实时状态 Bento 卡片网格，以及带一键复制和可折叠 Python 示例的豆包 / OpenAI 代理接入卡
- 🛠 **用量明细与系统设置页精致化**：
  - 明细表新增来源色彩徽章、骨架加载态与空状态提示，将原生 `window.confirm` 删除确认替换为行内二次确认胶囊
  - 系统设置页重组为 Bento 分组卡片，新增三态主题图标选择卡、主色光晕切换器、顶部悬浮毛玻璃 Toast 及行内备份恢复确认

### v1.0.0

- 🎨 **全新桌面端数据分析工作台**：重构为左侧边栏导航 + 宽屏 Bento 布局，拆分为 **总览仪表盘 / 成本与效率 / 会话与项目 / 时间与习惯** 四大分析视角；新增 **跟随系统 / 浅色 / 深色** 主题一键切换（ECharts 图表实时换色），自动检测通道收拢为顶部状态胶囊与侧滑抽屉
- 📊 **深度诊断与可视化拓展**：
  - **KPI 环比 + Sparkline + 智能洞察条**：自动计算上一等长周期环比涨跌幅与迷你趋势线，纯本地提炼核心洞察结论
  - **双周期叠图 + 异常尖峰标注**：主趋势图支持叠加「上一周期」虚线对比，并自动标记超出均值 + 1.5σ 的异常高峰日（`Peak`）
  - **缓存省钱审计 + Token 流向桑基图 + 模型性价比象限**：按单价库量化缓存命中省钱金额，直观呈现 `软件 → 厂商 → 模型` 流向与单次均耗/均价散点对比
  - **What-If 模型替换费用模拟器**：基于当前真实 Token 结构实时试算切换目标模型后的花费与节省空间
  - **高消耗会话 & 上下文膨胀诊断**：Top 20 会话排行自动标记单轮 ≥100k 高膨胀会话，点击滑出逐轮上下文增长曲线抽屉；点击趋势图任意日期滑出单日小时剖析抽屉
  - **工作日 vs 周末用量规律** & **预算水位预警**：支持在设置页配置月度/日度预算并实时推算月底预计花费
- 🧾 **一键生成周报 / 月报复盘卡片**：支持周报/月报/近30天/当前筛选切换，汇总总 Token、花费、缓存省钱、最常用工具、最烧钱项目、最长连续活跃天数与最晚写代码时段，支持暗夜/白卡实时预览及 **2x 高清 PNG 长图 / Markdown 一键导出**
- 🔎 **全局吸顶多维筛选** & **一键补算历史缺失费用**：支持自定义日期区间与 `软件 + 模型 + 项目` 叠加联动筛选，设置页价格库新增历史缺失费用一键补算按钮

### v0.5.1

- 🫘 **豆包桌面端 Agent / 编程模式零配置检测**：增量扫描 `User Data\<Profile>\.doubao\agent_mode\workspace\.sessions\**\trajectory.jsonl`，按每轮中英混排正文与图片占位估算 Token，并自动读取 `coding/snapshot` 回填历史真实时间戳
- 🚀 **新增 Antigravity / Qoder / Cursor / Trae 自动检测**：
  - **Antigravity**：增量解析 `~/.gemini/antigravity/brain/*/.system_generated/logs/transcript.jsonl`，精确统计未缓存输入、缓存命中与输出 Token
  - **Qoder / Qoder CN**：增量解析 `~/.qoder-cn/projects/**/*.jsonl`（兼容 `auto` 模式正文估算与 `credits` / 上下文占比记录），同时支持 `main.sqlite` 与 `local.db`（`chat_message.token_info`）
  - **Cursor / Trae**：支持 `state.vscdb`（`cursorDiskKV` / `ItemTable` / `workspaceStorage`）只读探测与采集，Trae 加密库场景清晰提示通过透明代理接入
- 🎨 **看板顶部检测状态条布局优化**：固定紧凑单行高度、禁止右侧时间范围按钮组竖排折行、超长通道列表自动 `…` 省略、本地代理告警收起为胶囊标签，鼠标悬停弹出浮框完整展示所有通道与告警详情
- 🔧 修复 Windows GNU 工具链下 `cargo test --lib` 因缺少 ComCtl32 v6 清单导致的 `0xc0000139` 退出问题

### v0.5.0

- 🧠 接入 **MiMo Code** 自动检测：读取 `~/.local/share/mimocode/mimocode.db`（桌面版兼容 `%APPDATA%\Xiaomi MiMo\mimocode\mimocode.db`）的 assistant `tokens`，按 `message.id` 去重，自动识别模型/厂商/推理/缓存
- 🧠 接入 **ZCode** 自动检测：读取 `~/.zcode/cli/db/db.sqlite` 的 `model_usage`，逐次调用入库（含重试），旧版本回退 `turn_usage`
- 🫘 接入 **豆包（Doubao / 火山方舟）**：新增 `/doubao` 专用透明代理通道（无需改全局上游即可转发至 `ark.cn-beijing.volces.com/api/v3`，兼容 Chat Completions 与 Responses API）、8 款豆包系列模型内置单价及别名映射、设置页上游一键预设，以及本地明文 JSONL 检测与桌面端状态探测
- 📊 **多元分析看板升级**：
  - 新增 **使用日历点状图**（12 个月分块点阵，支持近 1 / 3 / 6 / 12 个月及年份切换，5 档颜色深度 + 活跃/连续天数统计）
  - 新增 **按时段 7×24 热力图**（周一～周日 × 0～23 时，标出最忙时段与本地时区）
  - 新增 **Token 结构与效率分析**（构成环形图 + 缓存命中率 / 单次均耗 / 日均消耗 / 输入输出比）与 **多维占比分布环形图**（模型 / 软件 / 厂商 / 项目 × Token / 费用 / 次数）
  - 主趋势图支持「Token+费用 / 构成堆叠 / 调用次数」切换，排行支持多维度与多指标排序
- 💰 内置价格库新增智谱 GLM 5.3 / GLM 5.3 Flash / FlashX、小米 MiMo V2.6 Pro / Flash、豆包 Seed 2.0 / 1.6 / 1.5 系列，模型名查找改为大小写不敏感（适配 ZCode 的 `GLM-5.3-Flash`）
- 🐛 修复明细页行内编辑无法保存手改费用、时间输入框不回显更新的问题，并补充来源筛选与友好名称展示
- 🐛 修复看板顶部状态横幅在仅本地通道运行时误亮黄灯的问题，以及透明代理此前固定写死 `deepseek` 厂商的问题

### v0.4.0

- ☤ 新增 **Hermes Agent 自动检测**通道：只读读取 `state.db`（Windows `%LOCALAPPDATA%\hermes\state.db`，含 `profiles/*`，可用 `HERMES_HOME` 覆盖），按 `(会话, 模型, 厂商)` 的累计计数取增量入库，重启不重复计数
- ✨ **免安装（portable）版零配置识别**：从正在运行的 Hermes 进程路径反推 `…\data\hermes-home`（30 秒一次的轻量进程枚举，不引入额外依赖；无需管理员权限）；设置页同时新增「Hermes Agent 数据目录」，可固化路径（根目录 / `data\hermes-home` / `state.db` 三种写法都接受），保存后约 3 秒生效、无需重启。已在本机 `Hermes Agent CN Desktop Portable`（schema v22）上实测：自动识别 + 口径正确 + 重复扫描不重复计数
- ✨ 引入通用 **`source_cursor` 水位线表**（数据迁移 v4）：为累计型数据源保存"上次已入库的累计值"，应用未运行期间的用量下次扫描自动补齐
- ✨ 来源标签筛选扩展到 **7 个来源**（DSH / Claude Code / Codex / WorkBuddy / Hermes Agent / 本地代理 / HTTP 上报）
- ✨ 看板「自动检测通道」面板新增 Hermes Agent 状态与库路径
- 🔧 检测器每轮先读 Hermes 库、再短暂持应用库锁入库，避免大库拖慢其它通道写库
- 🔧 Hermes 库文件指纹未变化时跳过查询，减少每 3 秒的空转
- 🔧 清理 `proxy.rs` 测试中多余的 `mut`（编译零警告）

### v0.3.0

- ✨ 新增 **Codex 自动检测**通道：读取 `~/.codex/sessions/**/rollout-*.jsonl` 的 `token_count` 事件，按累计值增长识别新调用、跳过重复上报，自动识别模型与推理 token
- ✨ 新增 **WorkBuddy 自动检测**通道：读取 `~/.workbuddy/projects/**/*.jsonl` 的 `providerData.rawUsage`，按 `messageId` 去重，自动识别模型与推理 token
- ✨ 来源标签筛选扩展到 **6 个来源**（DSH / Claude Code / Codex / WorkBuddy / 本地代理 / HTTP 上报）
- ✨ 看板「自动检测通道」面板：逐个显示各通道运行状态与读取路径
- 🔧 Codex / WorkBuddy 的首次历史补录包在单事务内，避免数千次 fsync 拖慢启动
- 🔧 `.workbuddy/` 等工具本地状态加入 `.gitignore`

### v0.2.0

- ✨ 新增 **Claude Code 自动检测**通道：读取 `~/.claude/projects/**/*.jsonl`，按 `message.id` 去重、字节偏移增量读，与 DSH 检测同为零配置
- ✨ 看板新增 **来源（软件）标签筛选**：所有面板联动；标签栏始终完整，不随时间段消失
- ✨ 看板新增 **按软件拆分**面板：各软件 Token 占比、费用与记录次数
- 🐛 修复明细页筛选静默失效（前端 `filter` 被 serde 静默丢弃，日期/厂商/模型/关键词筛选此前全部无效）
- 🐛 修复带筛选条件时分页查询报 `Wrong number of parameters`（SQL 中无编号 `?` 与 `?1`/`?2` 撞号）
- 🐛 修复来源标签随日期范围消失、导致误以为数据丢失的问题
- 🔧 数据迁移 v3：清理 Claude Code 早期版本误写入的厂商字段

### v0.1.0

首个版本：DSH 自动检测 / 本地透明代理 / HTTP 上报端点三条采集通道，看板、明细、价格库与备份恢复。

## 路线图

- [x] 预算设置与阈值告警（仪表盘实时水位条与月底预计花费预警）
- [x] 系统原生通知预警（超预算 / Failover 桌面推送与系统托盘常驻）
- [x] CSV 导入界面回归 + 项目对账单导出
- [ ] 界面国际化（i18n）
- [ ] macOS / Linux 打包

## 示例数据

- [示例数据](sample-usage.csv) — 用量记录格式样例

## License

尚未设置开源协议（个人项目可考虑 MIT / Apache-2.0）。
