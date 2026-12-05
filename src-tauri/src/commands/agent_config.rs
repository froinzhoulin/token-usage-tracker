//! 一键安全写入与回滚外部 Agent 配置文件（写入前自动生成 `.tut-backup` 原件备份）。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize)]
pub struct AgentConfigStatus {
    pub target: String,
    pub path: String,
    pub exists: bool,
    pub has_backup: bool,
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
            out.push(AgentConfigStatus {
                target: target.to_string(),
                path: p.display().to_string(),
                exists: p.exists(),
                has_backup: bak.exists(),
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

    let bak = backup_path_for(&path);
    let mut created_backup = None;
    if path.exists() && !bak.exists() {
        std::fs::copy(&path, &bak).map_err(|e| format!("备份原配置文件失败: {e}"))?;
        created_backup = Some(bak.display().to_string());
    } else if bak.exists() {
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
        message: format!("已写入配置到 {}（原文件已自动备份，可随时一键回滚）", path.display()),
    })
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
