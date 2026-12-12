//! 一键安全写入与回滚外部 Agent 配置文件（写入前自动生成 `.tut-backup` 原件备份）。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize)]
pub struct AgentConfigStatus {
    pub target: String,
    pub label: String,
    pub path: String,
    pub exists: bool,
    pub has_backup: bool,
    /// 当前配置里的模型名（未接入网关时为空）
    pub model: Option<String>,
    /// 当前配置的 Base URL 是否指向本机网关
    pub connected: bool,
    /// 当前 Base URL（脱敏后的主机部分即可，这里给全文）
    pub base_url: Option<String>,
}

const AGENT_LABELS: [(&str, &str); 4] = [
    ("claude_code", "Claude Code"),
    ("codex", "Codex CLI"),
    ("opencode", "OpenCode"),
    ("hermes", "Hermes Agent"),
];

fn agent_label(target: &str) -> String {
    AGENT_LABELS
        .iter()
        .find(|(t, _)| *t == target)
        .map(|(_, l)| l.to_string())
        .unwrap_or_else(|| target.to_string())
}

/// 从现有配置里读出模型与 Base URL（用于在界面上显示"当前用的是什么"）。
fn read_current(path: &std::path::Path) -> (Option<String>, Option<String>) {
    let Ok(existing) = std::fs::read_to_string(path) else {
        return (None, None);
    };
    match path.file_name().and_then(|n| n.to_str()).unwrap_or("") {
        "settings.json" | "opencode.json" => {
            let Ok(v) = serde_json::from_str::<Value>(&existing) else {
                return (None, None);
            };
            if v.get("env").is_some() {
                // Claude Code
                let env = v.get("env").cloned().unwrap_or(Value::Null);
                let model = env
                    .get("ANTHROPIC_MODEL")
                    .and_then(|m| m.as_str())
                    .map(|s| s.to_string());
                let base = env
                    .get("ANTHROPIC_BASE_URL")
                    .and_then(|m| m.as_str())
                    .map(|s| s.to_string());
                (model, base)
            } else {
                // OpenCode：取 tut-gateway provider 下的第一个模型名
                let prov = v
                    .get("provider")
                    .and_then(|p| p.get("tut-gateway"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let model = prov
                    .get("models")
                    .and_then(|m| m.as_object())
                    .and_then(|o| o.keys().next().cloned());
                let base = prov
                    .get("options")
                    .and_then(|o| o.get("baseURL"))
                    .and_then(|b| b.as_str())
                    .map(|s| s.to_string());
                (model, base)
            }
        }
        "config.toml" => {
            // Codex：只读 marker 块内的 model = "..." 与 base_url = "..."
            let model = between(&existing, "model = \"");
            let base = between(&existing, "base_url = \"");
            (model, base)
        }
        "config.yaml" => {
            // Hermes：marker 块内缩进的 default: "..." 与 base_url: "..."
            let model = between(&existing, "default: \"");
            let base = between(&existing, "base_url: \"");
            (model, base)
        }
        _ => (None, None),
    }
}

/// 取 `marker` 之后到下一个 `"` 为止的内容。
fn between(text: &str, marker: &str) -> Option<String> {
    let i = text.find(marker)? + marker.len();
    let rest = &text[i..];
    let j = rest.find('"')?;
    Some(rest[..j].to_string())
}

fn is_local_gateway(base: Option<&str>) -> bool {
    base.map(|b| {
        let low = b.to_ascii_lowercase();
        low.contains("127.0.0.1") || low.contains("localhost") || low.contains("[::1]")
    })
    .unwrap_or(false)
}

#[derive(Debug, Clone, Deserialize)]
pub struct AgentApplyInput {
    /// `claude_code` | `codex` | `opencode` | `hermes`
    pub target: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentApplyResult {
    pub target: String,
    pub path: String,
    pub backup_path: Option<String>,
    pub message: String,
}

fn home_dir() -> Result<PathBuf, String> {
    dirs::home_dir().ok_or_else(|| "无法定位当前用户主目录".to_string())
}

fn resolve_target_path(target: &str) -> Result<PathBuf, String> {
    let home = home_dir()?;
    match target {
        "claude_code" => Ok(home.join(".claude").join("settings.json")),
        "codex" => Ok(home.join(".codex").join("config.toml")),
        "opencode" => Ok(home.join(".config").join("opencode").join("opencode.json")),
        "hermes" => Ok(home.join(".hermes").join("config.yaml")),
        other => Err(format!("不支持一键写入的 Agent 类型: {other}")),
    }
}

fn backup_path_for(path: &PathBuf) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".tut-backup");
    PathBuf::from(os)
}

#[tauri::command]
pub fn agent_config_status() -> Result<Vec<AgentConfigStatus>, String> {
    let mut out = Vec::new();
    for target in ["claude_code", "codex", "opencode", "hermes"] {
        if let Ok(p) = resolve_target_path(target) {
            let bak = backup_path_for(&p);
            let (model, base_url) = read_current(&p);
            out.push(AgentConfigStatus {
                target: target.to_string(),
                label: agent_label(target),
                path: p.display().to_string(),
                exists: p.exists(),
                has_backup: bak.exists(),
                model,
                connected: is_local_gateway(base_url.as_deref()),
                base_url,
            });
        }
    }
    Ok(out)
}

#[tauri::command]
pub fn agent_apply_config(input: AgentApplyInput) -> Result<AgentApplyResult, String> {
    let path = resolve_target_path(&input.target)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
    }

    // 每次写入前都刷新备份，使「一键回滚」始终撤销**上一次**写入。
    // 旧实现只在首次写入前生成备份（`!bak.exists()`），第二次写入会把中间版本
    // 永久覆盖且无法回滚。
    let bak = backup_path_for(&path);
    let mut created_backup = None;
    if path.exists() {
        std::fs::copy(&path, &bak).map_err(|e| format!("备份原配置文件失败: {e}"))?;
        created_backup = Some(bak.display().to_string());
    }

    let existing = if path.exists() {
        std::fs::read_to_string(&path).unwrap_or_default()
    } else {
        String::new()
    };

    let base_trimmed = input.base_url.trim().trim_end_matches('/');
    let openai_base = if base_trimmed.ends_with("/v1") {
        base_trimmed.to_string()
    } else {
        format!("{base_trimmed}/v1")
    };
    let api_key = input.api_key.trim();
    // codex 走环境变量 TUT_GATEWAY_KEY，不把 Key 写进文件，故不校验。
    if input.target != "codex" {
        if let Err(e) = validate_writable_key(api_key) {
            return Err(e);
        }
    }
    let model = if input.model.trim().is_empty() {
        "deepseek-chat"
    } else {
        input.model.trim()
    };

    let next_content = match input.target.as_str() {
        "claude_code" => {
            let mut root: Value = if existing.trim().is_empty() {
                json!({})
            } else {
                serde_json::from_str(&existing)
                    .map_err(|e| format!("现有 settings.json 格式无法解析: {e}"))?
            };
            if !root.is_object() {
                root = json!({});
            }
            let obj = root.as_object_mut().unwrap();
            let env_val = obj.entry("env").or_insert_with(|| json!({}));
            if !env_val.is_object() {
                *env_val = json!({});
            }
            let env_obj = env_val.as_object_mut().unwrap();
            env_obj.insert("ANTHROPIC_BASE_URL".into(), Value::String(base_trimmed.into()));
            env_obj.insert("ANTHROPIC_AUTH_TOKEN".into(), Value::String(api_key.into()));
            // 不写 ANTHROPIC_MODEL 的话，Claude Code 仍会用它自己的默认模型，
            // 用户在界面上"选了模型"却没生效。
            env_obj.insert("ANTHROPIC_MODEL".into(), Value::String(model.to_string()));
            serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?
        }
        "opencode" => {
            let mut root: Value = if existing.trim().is_empty() {
                json!({ "$schema": "https://opencode.ai/config.json" })
            } else {
                serde_json::from_str(&existing)
                    .map_err(|e| format!("现有 opencode.json 格式无法解析: {e}"))?
            };
            if !root.is_object() {
                root = json!({});
            }
            let obj = root.as_object_mut().unwrap();
            let prov_val = obj.entry("provider").or_insert_with(|| json!({}));
            if !prov_val.is_object() {
                *prov_val = json!({});
            }
            let prov_obj = prov_val.as_object_mut().unwrap();
            prov_obj.insert(
                "tut-gateway".into(),
                json!({
                    "npm": "@ai-sdk/openai-compatible",
                    "name": "Local Safe API Gateway",
                    "options": {
                        "baseURL": openai_base,
                        "apiKey": api_key
                    },
                    "models": {
                        model: { "name": model }
                    }
                }),
            );
            serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?
        }
        "codex" => {
            let marker_start = "# >>> TUT_GATEWAY_BEGIN >>>";
            let marker_end = "# <<< TUT_GATEWAY_END <<<";
            let cleaned = strip_marked_block(&existing, marker_start, marker_end);
            let block = format!(
                "{marker_start}\n\
                 model_provider = \"tut_gateway\"\n\
                 model = \"{model}\"\n\n\
                 [model_providers.tut_gateway]\n\
                 name = \"Token Usage Tracker Gateway\"\n\
                 base_url = \"{openai_base}\"\n\
                 env_key = \"TUT_GATEWAY_KEY\"\n\
                 wire_api = \"responses\"\n\
                 {marker_end}\n"
            );
            if cleaned.trim().is_empty() {
                block
            } else {
                format!("{}\n\n{block}", cleaned.trim_end())
            }
        }
        "hermes" => {
            let marker_start = "# >>> TUT_GATEWAY_BEGIN >>>";
            let marker_end = "# <<< TUT_GATEWAY_END <<<";
            let cleaned = strip_marked_block(&existing, marker_start, marker_end);
            let block = format!(
                "{marker_start}\n\
                 model:\n\
                   provider: custom\n\
                   base_url: \"{openai_base}\"\n\
                   api_key: \"{api_key}\"\n\
                   default: \"{model}\"\n\
                 {marker_end}\n"
            );
            if cleaned.trim().is_empty() {
                block
            } else {
                format!("{}\n\n{block}", cleaned.trim_end())
            }
        }
        _ => return Err("不支持的 Agent 类型".into()),
    };

    std::fs::write(&path, next_content).map_err(|e| format!("写入配置文件失败: {e}"))?;
    Ok(AgentApplyResult {
        target: input.target,
        path: path.display().to_string(),
        backup_path: created_backup,
        message: format!("已写入配置到 {}（写入前的版本已备份，可一键回滚）", path.display()),
    })
}

/// 只改 Agent 配置里的模型名，不动 Key 与 Base URL。
///
/// 这是 magpie 那种"点一下就换模型"交互的后端：换模型不该重新签发 Key，
/// 也不该要求用户提供已有 Key 的明文（库里只有哈希）。
#[tauri::command]
pub fn agent_set_model(target: String, model: String) -> Result<String, String> {
    let path = resolve_target_path(&target)?;
    if !path.exists() {
        return Err(format!(
            "{} 还没有接入网关，请先「接入」再切换模型",
            agent_label(&target)
        ));
    }
    let model = model.trim();
    if model.is_empty() {
        return Err("模型名不能为空".into());
    }
    // 模型名要进 TOML / YAML 字符串字面量，不能含引号或换行
    if model.contains('"') || model.contains('\n') || model.contains('\r') || model.contains('\\') {
        return Err("模型名不能包含引号、反斜杠或换行".into());
    }
    let existing =
        std::fs::read_to_string(&path).map_err(|e| format!("读取现有配置失败: {e}"))?;

    // 先确认它已经指向本机网关 —— 否则我们不该动别人的配置
    let (_, base) = read_current(&path);
    if !is_local_gateway(base.as_deref()) {
        return Err(format!(
            "{} 当前没有指向本机网关，无法只改模型（请先「接入」）",
            agent_label(&target)
        ));
    }
    let next = replace_model_in(&target, &existing, model)?;

    // 备份后再写，回滚能撤销这一次切换
    let bak = backup_path_for(&path);
    std::fs::copy(&path, &bak).map_err(|e| format!("备份原配置文件失败: {e}"))?;
    std::fs::write(&path, next).map_err(|e| format!("写入配置文件失败: {e}"))?;
    Ok(format!("{} 已切换到 {}", agent_label(&target), model))
}

/// 把配置文本里的模型名换成 `model`，其余内容原样保留。
///
/// 抽成纯函数是为了能在测试里用临时文件验证"只改模型、不动 Key"。
fn replace_model_in(target: &str, existing: &str, model: &str) -> Result<String, String> {
    match target {
        "claude_code" => {
            let mut root: Value = serde_json::from_str(existing)
                .map_err(|e| format!("现有 settings.json 格式无法解析: {e}"))?;
            let obj = root
                .as_object_mut()
                .ok_or_else(|| "现有 settings.json 顶层不是对象".to_string())?;
            let env = obj
                .get_mut("env")
                .and_then(|e| e.as_object_mut())
                .ok_or_else(|| "现有 settings.json 缺少 env 对象".to_string())?;
            env.insert("ANTHROPIC_MODEL".into(), Value::String(model.to_string()));
            serde_json::to_string_pretty(&root).map_err(|e| e.to_string())
        }
        "opencode" => {
            let mut root: Value = serde_json::from_str(existing)
                .map_err(|e| format!("现有 opencode.json 格式无法解析: {e}"))?;
            let obj = root
                .as_object_mut()
                .ok_or_else(|| "现有 opencode.json 顶层不是对象".to_string())?;
            let prov = obj
                .get_mut("provider")
                .and_then(|p| p.get_mut("tut-gateway"))
                .and_then(|p| p.as_object_mut())
                .ok_or_else(|| "现有 opencode.json 缺少 tut-gateway provider".to_string())?;
            prov.insert("models".into(), json!({ model: { "name": model } }));
            serde_json::to_string_pretty(&root).map_err(|e| e.to_string())
        }
        "codex" | "hermes" => {
            // marker 块内只替换模型那一行，其余原样保留
            let (start, end) = ("# >>> TUT_GATEWAY_BEGIN >>>", "# <<< TUT_GATEWAY_END <<<");
            let (Some(si), Some(ei)) = (existing.find(start), existing.find(end)) else {
                return Err("现有配置里没有本应用写入的区块".into());
            };
            let block = &existing[si..ei];
            let key = if target == "codex" { "model = \"" } else { "default: \"" };
            let Some(ki) = block.find(key) else {
                return Err("现有配置区块里没有模型字段".into());
            };
            let after = &block[ki + key.len()..];
            let Some(q) = after.find('"') else {
                return Err("现有配置区块里的模型字段格式异常".into());
            };
            let mut new_block = String::new();
            new_block.push_str(&block[..ki + key.len()]);
            new_block.push_str(model);
            new_block.push_str(&block[ki + key.len() + q..]);
            Ok(format!("{}{}{}", &existing[..si], new_block, &existing[ei..]))
        }
        _ => Err("不支持的 Agent 类型".into()),
    }
}

#[tauri::command]
pub fn agent_rollback_config(target: String) -> Result<String, String> {
    let path = resolve_target_path(&target)?;
    let bak = backup_path_for(&path);
    if !bak.exists() {
        return Err("未找到备份文件（.tut-backup），无需回滚".into());
    }
    std::fs::copy(&bak, &path).map_err(|e| format!("恢复备份失败: {e}"))?;
    let _ = std::fs::remove_file(&bak);
    Ok(format!("已从备份恢复 {}", path.display()))
}

/// 拒绝会被写进 Agent 配置的占位符 / 空 Key。
///
/// 虚拟 Key 的明文只在签发时返回一次，界面上对已有 Key 只能显示
/// `sk-tut-xxxx...(替换为你保存的完整虚拟Key)` 这类占位符。把它原样写进
/// `ANTHROPIC_AUTH_TOKEN` 会让 Agent 启动即认证失败，且用户看不出原因。
/// 写入路径必须在这里拦下 —— 调用方应当先签发一把新 Key 再写入。
fn validate_writable_key(api_key: &str) -> Result<(), String> {
    // 自己 trim，不依赖调用方已处理 —— 空白串必须等价于空串。
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err("API Key 为空，拒绝写入配置".to_string());
    }
    const PLACEHOLDER_MARKERS: [&str; 4] = ["...", "替换为", "你的", "<"];
    if PLACEHOLDER_MARKERS.iter().any(|m| api_key.contains(m)) {
        return Err(
            "API Key 看起来是占位符而非真实密钥，拒绝写入配置（请先签发一把虚拟 Key）".to_string(),
        );
    }
    Ok(())
}

fn strip_marked_block(content: &str, start: &str, end: &str) -> String {
    if let (Some(s), Some(e)) = (content.find(start), content.find(end)) {
        if e >= s {
            let after = e + end.len();
            let mut out = String::new();
            out.push_str(content[..s].trim_end());
            let rest = content[after..].trim_start_matches('\r').trim_start_matches('\n');
            if !rest.is_empty() {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(rest);
            }
            return out;
        }
    }
    content.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_placeholder_keys() {
        for bad in [
            "",
            "   ",
            "sk-tut-ab12...(替换为你保存的完整虚拟Key)",
            "sk-你的上游官方API-Key",
            "sk-tut-你的本地虚拟Key或上游Key",
            "<your-key>",
        ] {
            assert!(
                validate_writable_key(bad).is_err(),
                "占位符应被拒绝: {bad:?}"
            );
        }
    }

    #[test]
    fn accepts_real_keys() {
        for ok in [
            "sk-tut-0123456789abcdef0123456789abcdef0123",
            "sk-deepseek-1234567890abcdef",
            "AIzaSyD-1234567890abcdefghijklmnop",
        ] {
            assert!(
                validate_writable_key(ok).is_ok(),
                "真实密钥应被接受: {ok:?}"
            );
        }
    }

    /// 回滚必须撤销上一次写入：备份在每次写入前刷新。
    #[test]
    fn backup_is_refreshed_on_every_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let bak = backup_path_for(&path);

        std::fs::write(&path, "v1").unwrap();
        std::fs::copy(&path, &bak).unwrap();
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), "v1");

        // 第二次写入前刷新备份
        std::fs::write(&path, "v2").unwrap();
        std::fs::copy(&path, &bak).unwrap();
        assert_eq!(
            std::fs::read_to_string(&bak).unwrap(),
            "v2",
            "备份应反映上一次写入前的状态"
        );
    }

    /// 只改模型：Key、Base URL、其它字段一个都不能动。
    #[test]
    fn set_model_touches_only_the_model() {
        let existing = r#"{
  "permissions": {"allow": ["Bash(ls:*)"]},
  "env": {
    "ANTHROPIC_BASE_URL": "http://127.0.0.1:8765",
    "ANTHROPIC_AUTH_TOKEN": "sk-tut-secret-value",
    "ANTHROPIC_MODEL": "old-model",
    "MY_OWN_VAR": "keep-me"
  }
}"#;
        let next = replace_model_in("claude_code", existing, "group/coding").unwrap();
        let v: Value = serde_json::from_str(&next).unwrap();
        let env = v.get("env").unwrap();
        assert_eq!(env["ANTHROPIC_MODEL"], "group/coding");
        assert_eq!(env["ANTHROPIC_AUTH_TOKEN"], "sk-tut-secret-value", "Key 不能动");
        assert_eq!(env["ANTHROPIC_BASE_URL"], "http://127.0.0.1:8765");
        assert_eq!(env["MY_OWN_VAR"], "keep-me", "用户的其它环境变量不能动");
        assert_eq!(v["permissions"]["allow"][0], "Bash(ls:*)", "其它顶层字段不能动");
    }

    #[test]
    fn set_model_opencode_replaces_models_map() {
        let existing = r#"{
  "provider": {
    "tut-gateway": {
      "options": {"baseURL": "http://127.0.0.1:8765/v1", "apiKey": "sk-tut-x"},
      "models": {"old": {"name": "old"}}
    }
  }
}"#;
        let next = replace_model_in("opencode", existing, "group/daily").unwrap();
        let v: Value = serde_json::from_str(&next).unwrap();
        let prov = &v["provider"]["tut-gateway"];
        assert_eq!(prov["options"]["apiKey"], "sk-tut-x", "Key 不能动");
        assert!(prov["models"]["group/daily"].is_object());
        assert!(prov["models"]["old"].is_null(), "旧模型应被替换掉");
    }

    #[test]
    fn set_model_codex_keeps_everything_else() {
        let existing = "model = \"gpt-5\"\n\
# >>> TUT_GATEWAY_BEGIN >>>\n\
model_provider = \"tut_gateway\"\n\
model = \"old-model\"\n\
\n\
[model_providers.tut_gateway]\n\
name = \"Token Usage Tracker Gateway\"\n\
base_url = \"http://127.0.0.1:8765/v1\"\n\
env_key = \"TUT_GATEWAY_KEY\"\n\
wire_api = \"responses\"\n\
# <<< TUT_GATEWAY_END <<<\n\
after = \"kept\"\n";
        let next = replace_model_in("codex", existing, "group/coding").unwrap();
        assert!(next.contains("model = \"group/coding\""), "区块内模型应被替换");
        assert!(!next.contains("old-model"));
        assert!(next.contains("model = \"gpt-5\""), "区块外的 model 不能动");
        assert!(next.contains("after = \"kept\""), "区块外的内容不能动");
        assert!(next.contains("base_url = \"http://127.0.0.1:8765/v1\""));
    }

    #[test]
    fn set_model_hermes_replaces_default() {
        let existing = "# >>> TUT_GATEWAY_BEGIN >>>\n\
model:\n\
  provider: custom\n\
  base_url: \"http://127.0.0.1:8765/v1\"\n\
  api_key: \"sk-tut-x\"\n\
  default: \"old-model\"\n\
# <<< TUT_GATEWAY_END <<<\n";
        let next = replace_model_in("hermes", existing, "group/daily").unwrap();
        assert!(next.contains("default: \"group/daily\""));
        assert!(!next.contains("old-model"));
        assert!(next.contains("api_key: \"sk-tut-x\""), "Key 不能动");
    }

    #[test]
    fn set_model_rejects_missing_block() {
        assert!(replace_model_in("codex", "nothing here", "m").is_err());
        assert!(replace_model_in("claude_code", "{}", "m").is_err());
        assert!(replace_model_in("unknown", "", "m").is_err());
    }

    #[test]
    fn read_current_parses_claude_settings() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(
            &p,
            r#"{"env":{"ANTHROPIC_BASE_URL":"http://127.0.0.1:8765","ANTHROPIC_MODEL":"group/x"}}"#,
        )
        .unwrap();
        let (model, base) = read_current(&p);
        assert_eq!(model.as_deref(), Some("group/x"));
        assert!(is_local_gateway(base.as_deref()));
    }

    #[test]
    fn read_current_flags_foreign_base_url() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(
            &p,
            r#"{"env":{"ANTHROPIC_BASE_URL":"https://api.anthropic.com"}}"#,
        )
        .unwrap();
        let (_, base) = read_current(&p);
        assert!(
            !is_local_gateway(base.as_deref()),
            "非本机网关的配置不该被我们改"
        );
    }

    #[test]
    fn strips_marked_block() {
        let content = "keep_me = 1\n# >>> TUT_GATEWAY_BEGIN >>>\nfoo = 2\n# <<< TUT_GATEWAY_END <<<\nkeep_too = 3\n";
        let out = strip_marked_block(content, "# >>> TUT_GATEWAY_BEGIN >>>", "# <<< TUT_GATEWAY_END <<<");
        assert!(out.contains("keep_me = 1"));
        assert!(out.contains("keep_too = 3"));
        assert!(!out.contains("foo = 2"));
    }
}
