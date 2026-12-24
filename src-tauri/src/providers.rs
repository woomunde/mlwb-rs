// Provider 层：13 家预设（5 国内 + 4 国际 + 3 本地），
// 三协议：OpenAI 兼容 / Anthropic 原生 / Gemini 原生。
// 不预置默认厂商——运行时由用户选择。密钥从 SQLite keys 表取。
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub region: String, // cn | intl | local
    pub protocol: String, // openai | anthropic | gemini
    pub base_url: String,
    pub default_models: Vec<String>,
    pub requires_key: bool,
    pub note: Option<String>,
}

fn p(id: &str, name: &str, region: &str, proto: &str, base: &str, models: Vec<&str>, requires_key: bool, note: Option<String>) -> Provider {
    Provider {
        id: id.into(), name: name.into(), region: region.into(), protocol: proto.into(),
        base_url: base.into(), default_models: models.into_iter().map(|s| s.to_string()).collect(),
        requires_key, note,
    }
}

pub fn presets() -> Vec<Provider> {
    vec![
        p("deepseek", "DeepSeek", "cn", "openai", "https://api.deepseek.com", vec!["deepseek-chat", "deepseek-reasoner"], true, None),
        p("glm", "智谱 GLM", "cn", "openai", "https://open.bigmodel.cn/api/paas/v4", vec!["glm-4", "glm-4-flash"], true, None),
        p("kimi", "月之暗面 Kimi", "cn", "openai", "https://api.moonshot.cn/v1", vec!["moonshot-v1-8k", "moonshot-v1-128k"], true, None),
        p("qwen", "通义千问 Qwen", "cn", "openai", "https://dashscope.aliyuncs.com/compatible-mode/v1", vec!["qwen-plus", "qwen-max"], true, None),
        p("minimax", "MiniMax", "cn", "openai", "https://api.minimax.cn/v1", vec!["MiniMax-M3", "MiniMax-M3.1-Flash"], true, None),
        p("openai", "OpenAI", "intl", "openai", "https://api.openai.com/v1", vec!["gpt-4o", "gpt-4o-mini"], true, None),
        p("gemini", "Google Gemini", "intl", "gemini", "https://generativelanguage.googleapis.com/v1beta", vec!["gemini-2.5-flash", "gemini-2.5-pro"], true, Some("Gemini 原生协议（非 OpenAI 兼容）".into())),
        p("anthropic", "Anthropic Claude", "intl", "anthropic", "https://api.anthropic.com/v1", vec!["claude-sonnet-4-20250514", "claude-haiku-4-20250414"], true, Some("Anthropic 原生协议（非 OpenAI 兼容）".into())),
        p("mistral", "Mistral", "intl", "openai", "https://api.mistral.ai/v1", vec!["mistral-large-latest", "mistral-small-latest"], true, None),
        p("ollama", "本地 Ollama", "local", "openai", "http://localhost:11434/v1", vec!["llama3", "qwen2.5", "deepseek-r1"], false, Some("本地免 key，跑 ollama serve".into())),
        p("lms", "本地 LM Studio", "local", "openai", "http://localhost:1234/v1", vec!["local-model"], false, Some("本地免 key，LM Studio 导出 OpenAI 兼容服务".into())),
        p("custom", "自定义端点", "local", "openai", "", vec!["custom"], false, Some("任意 OpenAI 兼容网关/代理".into())),
    ]
}

pub fn by_id(id: &str) -> Option<Provider> {
    presets().into_iter().find(|p| p.id == id)
}

#[derive(Clone, Serialize)]
pub struct ChatMsg {
    pub role: String,
    pub content: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ChatResult {
    pub content: String,
    pub model: String,
    pub usage: Option<serde_json::Value>,
}

/// 非流式对话：一次请求拿全文。流式由 Tauri 事件通道增量推送（见 lib.rs）。
pub async fn chat_openai_compat(
    client: &reqwest::Client,
    provider: &Provider,
    model: &str,
    api_key: &str,
    messages: &[ChatMsg],
) -> Result<ChatResult, String> {
    let base = provider.base_url.trim_end_matches('/');
    if base.is_empty() {
        return Err(format!("provider {} 需要填写 base_url", provider.id));
    }
    let url = format!("{}/chat/completions", base);
    let mut req = client.post(&url).json(&serde_json::json!({
        "model": model,
        "messages": messages,
        "stream": false,
    }));
    if !api_key.is_empty() {
        req = req.bearer_auth(api_key);
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|e| e.to_string())?.chars().take(300).collect::<String>();
        return Err(format!("{} HTTP {}: {}", provider.name, status, body));
    }
    let data: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let content = data["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string();
    Ok(ChatResult {
        content,
        model: data["model"].as_str().unwrap_or(model).to_string(),
        usage: data.get("usage").cloned(),
    })
}

/// Anthropic Messages API：system 走独立字段，不混进 messages。
pub async fn chat_anthropic(
    client: &reqwest::Client,
    provider: &Provider,
    model: &str,
    api_key: &str,
    messages: &[ChatMsg],
) -> Result<ChatResult, String> {
    if api_key.is_empty() {
        return Err("Anthropic 需要 API key".into());
    }
    let base = if provider.base_url.is_empty() {
        "https://api.anthropic.com/v1".to_string()
    } else {
        provider.base_url.trim_end_matches('/').to_string()
    };
    let url = format!("{}/messages", base);
    let system: String = messages.iter().filter(|m| m.role == "system").map(|m| m.content.clone()).collect::<Vec<_>>().join("\n");
    let rest: Vec<ChatMsg> = messages.iter().filter(|m| m.role != "system").cloned().collect();
    let resp = client
        .post(&url)
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .json(&serde_json::json!({
            "model": model,
            "max_tokens": 4096,
            "system": if system.is_empty() { serde_json::Value::Null } else { serde_json::json!(system) },
            "messages": rest,
            "stream": false,
        }))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|e| e.to_string())?.chars().take(300).collect::<String>();
        return Err(format!("anthropic HTTP {}: {}", status, body));
    }
    let data: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let content = data["content"]
        .as_array()
        .map(|blocks| blocks.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join(""))
        .unwrap_or_default();
    Ok(ChatResult {
        content,
        model: data["model"].as_str().unwrap_or(model).to_string(),
        usage: data.get("usage").cloned(),
    })
}

/// Gemini 原生 API（v1beta）：POST /models/{model}:generateContent，
/// 响应 candidates[0].content.parts[].text；key 走 x-goog-api-key（或 ?key=）。
pub async fn chat_gemini(
    client: &reqwest::Client,
    provider: &Provider,
    model: &str,
    api_key: &str,
    messages: &[ChatMsg],
) -> Result<ChatResult, String> {
    if api_key.is_empty() {
        return Err("Gemini 需要 API key".into());
    }
    let base = if provider.base_url.is_empty() {
        "https://generativelanguage.googleapis.com/v1beta".to_string()
    } else {
        provider.base_url.trim_end_matches('/').to_string()
    };
    let url = format!("{}/models/{}:generateContent", base, model);
    let system: String = messages.iter().filter(|m| m.role == "system").map(|m| m.content.clone()).collect::<Vec<_>>().join("\n");
    let rest: Vec<ChatMsg> = messages.iter().filter(|m| m.role != "system").cloned().collect();
    let mut body = serde_json::json!({
        "contents": rest.iter().map(|m| serde_json::json!({
            "role": if m.role == "assistant" { "model" } else { "user" },
            "parts": [{ "text": m.content }]
        })).collect::<Vec<_>>()
    });
    if !system.is_empty() {
        body["systemInstruction"] = serde_json::json!({ "parts": [{ "text": system }] });
    }
    let resp = client
        .post(&url)
        .header("x-goog-api-key", api_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let b = resp.text().await.map_err(|e| e.to_string())?.chars().take(300).collect::<String>();
        return Err(format!("gemini HTTP {}: {}", status, b));
    }
    let data: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let content = data["candidates"][0]["content"]["parts"]
        .as_array()
        .map(|ps| ps.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join(""))
        .unwrap_or_default();
    Ok(ChatResult {
        content,
        model: data["modelVersion"].as_str().unwrap_or(model).to_string(),
        usage: data.get("usageMetadata").cloned(),
    })
}

/// 统一入口：按协议分发。
pub async fn chat(
    client: &reqwest::Client,
    provider: &Provider,
    model: &str,
    api_key: &str,
    messages: &[ChatMsg],
) -> Result<ChatResult, String> {
    match provider.protocol.as_str() {
        "anthropic" => chat_anthropic(client, provider, model, api_key, messages).await,
        "gemini" => chat_gemini(client, provider, model, api_key, messages).await,
        _ => chat_openai_compat(client, provider, model, api_key, messages).await,
    }
}
