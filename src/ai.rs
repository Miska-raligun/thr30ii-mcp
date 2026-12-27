//! 内置 AI：把歌名或一句描述变成音色。支持 Anthropic 和 OpenAI 两种接口，密钥由用户自己填，只存在本机。

use crate::control::{self, AMP_KNOBS, AMPS, CABINETS, EFFECTS};
use crate::error::{Result, control as invalid};
use crate::store;
use anthropic::types::beta::messages::{
    BetaEffortLevel, BetaFallbacksParam, BetaJsonOutputFormat, BetaMessageParam, BetaOutputConfig, BetaStopReason, MessageCreateParams,
};
use anthropic::types::messages as plain;
use anthropic::{ApiErrorKind, CallError, Client};
use serde_json::{Map, Value, json};
use std::time::Duration;

const DEFAULT_MODEL: &str = "claude-opus-5-6";
const OPENAI_URL: &str = "https://api.openai.com/v1";
const GUIDE: &str = include_str!("../tone_guide.md");
const RULES: &str = "You are the sound engineer built into an app that controls a Yamaha THR30II guitar amp. The user names a song or \
describes a sound. Design the complete tone and answer in the given JSON format; the app applies it to the amp at once.

You have no tools and can't search: where the guide below mentions tool calls, web searches or asking the user, skip that and use what you know. \
Decide on the most likely reading instead of asking.

- Fill in every field. Settings that don't belong to the chosen effect type are ignored, so give them any value.
- When the user is still working on the same sound (\"warmer\", \"more reverb\", \"too muddy\"), refine the current tone: change only what the wish \
needs, copy every other setting, and keep the title. The current tone may include changes the user made by hand; keep those.
- Use the conversation so far: don't undo earlier wishes, and don't repeat a tone the user took back.
- When the user names a different song or sound, design it from scratch.
- Turn off effects the sound doesn't need.
- Copy `master` from the current tone unless the user asks for a different loudness.
- `title`: the song and part, or a short name for the sound, in the user's language.
- `comment`: at most two short sentences to the player, in the user's language: what it's based on, and one playing tip such as the pickup or tuning. \
Say so if you aren't sure about the original gear.";

/// 用哪种接口、哪个服务、哪个模型。
struct Service {
    openai: bool,
    /// 空表示 Claude 官方
    url: String,
    model: String,
}

impl Service {
    fn new(api: &str, url: &str, model: &str) -> Service {
        let openai = api == "openai";
        // 有人会把完整的请求地址贴进来
        let url = url.trim().trim_end_matches('/');
        let url = if openai { url.trim_end_matches("/chat/completions") } else { url.trim_end_matches("/v1/messages").trim_end_matches("/v1") };
        let default = |text: &str, other: &str| if text.is_empty() { other.to_string() } else { text.to_string() };
        Service {
            openai,
            url: default(url, if openai { OPENAI_URL } else { "" }),
            model: default(model.trim(), if openai || !url.is_empty() { "" } else { DEFAULT_MODEL }),
        }
    }

    fn saved() -> Service {
        let s = store::settings();
        let text = |k: &str| s.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        Service::new(&text("ai_api"), &text("ai_base_url"), &text("ai_model"))
    }

    fn api(&self) -> &'static str {
        if self.openai { "openai" } else { "anthropic" }
    }

    /// 本机上的服务，例如 Ollama，不需要密钥。
    fn local(&self) -> bool {
        ["http://127.0.0.1", "http://localhost"].iter().any(|p| self.url.strip_prefix(p).is_some_and(|r| r.is_empty() || r.starts_with([':', '/'])))
    }

    /// 每个服务各存各的密钥，不会发给别家。
    fn account(&self) -> String {
        format!("{} {}", self.api(), self.url).trim().to_string()
    }

    fn key(&self) -> Option<String> {
        secret::get(&self.account()).filter(|k| !k.is_empty())
    }

    fn describe(&self) -> Value {
        let has_key = self.key().is_some();
        json!({"api": self.api(), "base_url": self.url, "model": self.model, "has_key": has_key, "ready": !self.model.is_empty() && (has_key || self.local())})
    }
}

pub fn config() -> Value {
    Service::saved().describe()
}

/// 保存设置。key 留空表示沿用这个服务已存的密钥。
pub fn configure(key: &str, model: &str, base_url: &str, api: &str) -> Result<Value> {
    let (key, service) = (key.trim(), Service::new(api, base_url, model));
    if !(service.url.is_empty() || service.url.starts_with("https://") || service.local()) {
        return invalid("接口地址要以 https:// 开头，本机的服务可以用 http://localhost");
    }
    if service.model.is_empty() {
        return invalid("还要填模型名，服务商的文档里有");
    }
    if !service.openai && service.url.is_empty() && !service.model.starts_with("claude") {
        return invalid("Claude 官方没有这个模型。要用别家的模型，请先填它的接口地址");
    }
    if !key.is_empty() {
        secret::set(&service.account(), key).or_else(|e| invalid(format!("密钥没存上：{e}")))?;
    }
    for (name, value) in [("ai_api", service.api()), ("ai_base_url", &service.url), ("ai_model", &service.model)] {
        store::save_setting(name, json!(value)).or_else(|e| invalid(format!("设置没存上：{e}")))?;
    }
    Ok(config())
}

pub fn forget_key() -> Result<Value> {
    secret::clear(&Service::saved().account()).or_else(|e| invalid(format!("没删掉：{e}")))?;
    Ok(config())
}

/// 密钥存进系统的凭据管理器；Linux 上，或指定了 THR_HOME 时，存成只有本人能读的文件。
mod secret {
    use crate::store;
    use serde_json::{Map, Value};

    fn file() -> Option<std::path::PathBuf> {
        (cfg!(target_os = "linux") || std::env::var_os("THR_HOME").is_some()).then(|| store::home().join("ai_keys.json"))
    }

    fn read(f: &std::path::Path) -> Map<String, Value> {
        std::fs::read_to_string(f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn entry(account: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new("thr30ii", account).map_err(|e| e.to_string())
    }

    pub fn get(account: &str) -> Option<String> {
        if let Some(f) = file() {
            return read(&f).get(account)?.as_str().map(String::from);
        }
        #[cfg(any(windows, target_os = "macos"))]
        return entry(account).ok()?.get_password().ok();
        #[cfg(not(any(windows, target_os = "macos")))]
        None
    }

    pub fn set(account: &str, key: &str) -> Result<(), String> {
        if let Some(f) = file() {
            let mut keys = read(&f);
            keys.insert(account.into(), key.into());
            return store::write_private(&f, &Value::from(keys).to_string()).map_err(|e| e.to_string());
        }
        #[cfg(any(windows, target_os = "macos"))]
        entry(account)?.set_password(key).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn clear(account: &str) -> Result<(), String> {
        if let Some(f) = file() {
            let mut keys = read(&f);
            keys.remove(account);
            return store::write_private(&f, &Value::from(keys).to_string()).map_err(|e| e.to_string());
        }
        #[cfg(any(windows, target_os = "macos"))]
        match entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {}
            Err(e) => return Err(e.to_string()),
        }
        Ok(())
    }
}

/// 回答的格式。每一项都必填，换来的是格式一定正确；和所选效果无关的参数由 changes() 丢掉。
pub fn schema() -> Value {
    let object = |fields: Vec<(String, Value)>| {
        let required: Vec<_> = fields.iter().map(|(k, _)| k.clone()).collect();
        json!({"type": "object", "properties": fields.into_iter().collect::<Map<_, _>>(), "required": required, "additionalProperties": false})
    };
    let number = |text: &str| json!({"type": "number", "description": text});
    let string = |text: &str| json!({"type": "string", "description": text});
    let mut fields = vec![
        ("title".to_string(), string("At most 40 characters")),
        ("comment".to_string(), string("At most 120 characters")),
        ("amp".to_string(), json!({"type": "string", "enum": AMPS.map(|(_, n)| n)})),
        ("cabinet".to_string(), json!({"type": "string", "enum": CABINETS})),
    ];
    fields.extend(AMP_KNOBS.map(|(n, _)| (n.to_string(), number("0 to 100"))));
    for (name, _, types) in EFFECTS {
        let mut inner = vec![("on".to_string(), json!({"type": "boolean"}))];
        if types.len() > 1 {
            inner.push(("type".into(), json!({"type": "string", "enum": types.iter().map(|(t, _)| *t).collect::<Vec<_>>()})));
        }
        for (t, model) in types {
            for s in control::settings_of(name, model) {
                match inner.iter_mut().find(|(n, _)| n == s) {
                    Some((_, v)) => {
                        let text = format!("{}, {t}", v["description"].as_str().unwrap());
                        v["description"] = json!(text);
                    }
                    None => inner.push((s.into(), number(&format!("0 to 100. Used by {t}")))),
                }
            }
        }
        fields.push((name.into(), object(inner)));
    }
    fields.push(("gate".into(), object(vec![
        ("on".into(), json!({"type": "boolean"})), ("threshold_db".into(), number("-96 to 0")), ("release".into(), number("0 to 100")),
    ])));
    object(fields)
}

/// 把 AI 的回答变成 set_tone 的改动：丢掉无关参数，把数值收进范围。
pub fn changes(answer: &Value) -> Map<String, Value> {
    let clamp = |v: &Value, lo: f64, hi: f64| v.as_f64().map(|n| json!(n.clamp(lo, hi)));
    let mut out = Map::new();
    for name in ["amp", "cabinet"] {
        if answer[name].is_string() {
            out.insert(name.into(), answer[name].clone());
        }
    }
    for (name, _) in AMP_KNOBS {
        if let Some(v) = clamp(&answer[name], 0.0, 100.0) {
            out.insert(name.into(), v);
        }
    }
    for (name, _, types) in EFFECTS {
        let given = &answer[name];
        let mut entry = Map::new();
        if given["on"].is_boolean() {
            entry.insert("on".into(), given["on"].clone());
        }
        let model = if types.len() == 1 { Some(types[0].1) } else { types.iter().find(|(t, _)| given["type"] == *t).map(|(_, m)| *m) };
        if let Some(model) = model {
            if types.len() > 1 {
                entry.insert("type".into(), given["type"].clone());
            }
            for s in control::settings_of(name, model) {
                if let Some(v) = clamp(&given[s], 0.0, 100.0) {
                    entry.insert(s.into(), v);
                }
            }
        }
        if !entry.is_empty() {
            out.insert(name.into(), entry.into());
        }
    }
    let gate = &answer["gate"];
    let mut entry = Map::new();
    if gate["on"].is_boolean() {
        entry.insert("on".into(), gate["on"].clone());
    }
    for (name, lo, hi) in [("threshold_db", -96.0, 0.0), ("release", 0.0, 100.0)] {
        if let Some(v) = clamp(&gate[name], lo, hi) {
            entry.insert(name.into(), v);
        }
    }
    if !entry.is_empty() {
        out.insert("gate".into(), entry.into());
    }
    out
}

/// 这一轮里的一次调音。
#[derive(Clone)]
pub struct Turn {
    pub wish: String,
    pub title: String,
    pub comment: String,
    pub tone: Value,
    /// 用户撤销了它
    pub undone: bool,
}

/// 只带最近几次，免得越聊越慢、越贵。
pub const MEMORY: usize = 8;

fn recall(turns: &[Turn]) -> String {
    if turns.is_empty() {
        return String::new();
    }
    let mut text = String::from("The conversation so far, oldest first:\n");
    for (i, t) in turns.iter().enumerate() {
        let fate = if t.undone { "The user didn't like this and took it back." } else { "Applied." };
        text += &format!("{}. User: {}\n   You: {} - {}\n   Your tone: {}\n   {fate}\n", i + 1, t.wish, t.title, t.comment, t.tone);
    }
    text + "\n"
}

/// 问 AI 要一个音色。tone 是音箱当前的音色，turns 是这一轮之前的调音。
pub fn design(wish: &str, tone: &Value, turns: &[Turn]) -> Result<Value> {
    let service = Service::saved();
    let key = match service.key() {
        Some(k) => k,
        None if service.local() => "local".into(),
        None => return invalid("先填 API 密钥"),
    };
    let ask = format!("{}Current tone:\n{tone}\n\nThe user now says: {wish}", recall(turns));
    let system = format!("{RULES}\n\n{GUIDE}");
    // 其他服务不一定支持指定输出格式，改为在提示里说明
    let spelled_out = format!("{system}\n\nAnswer with only one JSON object that matches this JSON Schema:\n{}", schema());
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().or_else(|e| invalid(e.to_string()))?;
    let text = runtime.block_on(async {
        if service.openai {
            ask_openai(&service, &key, &spelled_out, &ask).await
        } else if service.url.is_empty() {
            ask_claude(&service, &key, &system, &ask).await
        } else {
            ask_compatible(&service, &key, &spelled_out, &ask).await
        }
    })?;
    let text = text.rsplit("</think>").next().unwrap_or(""); // 有些模型把思考过程写在回答前面
    let json = text.find('{').zip(text.rfind('}')).filter(|(a, b)| a < b).map_or("", |(a, b)| &text[a..=b]);
    match serde_json::from_str::<Value>(json) {
        Ok(answer) if !changes(&answer).is_empty() => Ok(answer),
        _ => invalid("AI 的回答看不懂，再试一次，或者换个强一点的模型"),
    }
}

const PATIENCE: Duration = Duration::from_secs(180);

async fn ask_claude(service: &Service, key: &str, system: &str, ask: &str) -> Result<String> {
    #[allow(unused_mut)]
    let mut builder = Client::builder().api_key(key).timeout(PATIENCE).max_retries(1);
    #[cfg(debug_assertions)] // 测试用：官方格式的请求发给本机的假服务
    if let Ok(test) = std::env::var("THR_AI_TEST_URL") {
        builder = builder.base_url(test);
    }
    let client = builder.build().or_else(|e| invalid(format!("AI 设置有问题：{e}")))?;
    let format = BetaOutputConfig::new().effort(BetaEffortLevel::Low).format(BetaJsonOutputFormat::new(schema()));
    let params = MessageCreateParams::new(service.model.clone(), [BetaMessageParam::user(ask)], 16000)
        .system(system)
        .output_config(format)
        .add_beta("server-side-fallback-2026-07-01")
        .fallbacks(BetaFallbacksParam::Default);
    let message = client.beta().messages().create(params).await.map_err(explain)?;
    match message.stop_reason {
        Some(BetaStopReason::EndTurn) => Ok(message.text()),
        Some(BetaStopReason::Refusal) => invalid(REFUSED),
        _ => invalid(CUT_SHORT),
    }
}

/// 兼容 Anthropic 接口的其他服务。
async fn ask_compatible(service: &Service, key: &str, system: &str, ask: &str) -> Result<String> {
    let client = Client::builder().api_key(key).timeout(PATIENCE).max_retries(1).base_url(service.url.as_str())
        .default_header("x-api-key", key) // 有些服务只认这个头
        .build().or_else(|e| invalid(format!("AI 设置有问题：{e}")))?;
    let params = plain::MessageCreateParams::new(service.model.clone(), [plain::MessageParam::user(ask)], 16000).system(system);
    Ok(client.messages().create(params).await.map_err(explain)?.text())
}

/// OpenAI 的 Chat Completions 接口，大多数服务商和本地模型都支持。
async fn ask_openai(service: &Service, key: &str, system: &str, ask: &str) -> Result<String> {
    let mut builder = reqwest::Client::builder().timeout(PATIENCE);
    if service.local() {
        builder = builder.no_proxy();
    }
    let client = builder.build().or_else(|e| invalid(format!("AI 设置有问题：{e}")))?;
    let mut body = json!({"model": service.model, "messages": [{"role": "system", "content": system}, {"role": "user", "content": ask}], "response_format": {"type": "json_object"}});
    loop {
        let sent = client.post(format!("{}/chat/completions", service.url)).bearer_auth(key).json(&body).send().await;
        let reply = sent.or_else(|e| {
            crate::log!("AI request failed: {e}");
            invalid(if e.is_timeout() { TOO_SLOW } else { NO_CONNECTION })
        })?;
        let status = reply.status().as_u16();
        let text = reply.text().await.or_else(|e| invalid(if e.is_timeout() { TOO_SLOW } else { NO_CONNECTION }))?;
        // 不认识 response_format 的服务会报参数错误，去掉再问一次
        if matches!(status, 400 | 422) && body.as_object_mut().unwrap().remove("response_format").is_some() {
            continue;
        }
        let answer: Value = serde_json::from_str(&text).unwrap_or_default();
        if status != 200 {
            let detail = answer["error"]["message"].as_str().or(answer["message"].as_str()).unwrap_or("").chars().take(200).collect::<String>();
            crate::log!("AI request failed: HTTP {status}");
            return invalid(trouble(status, &detail));
        }
        let choice = &answer["choices"][0];
        if choice["finish_reason"] == "content_filter" || choice["message"]["refusal"].is_string() {
            return invalid(REFUSED);
        }
        if choice["finish_reason"] == "length" {
            return invalid(CUT_SHORT);
        }
        return match choice["message"]["content"].as_str() {
            Some(t) => Ok(t.into()),
            None => invalid("这个地址的回答不是 OpenAI 格式，检查一下接口类型和地址"),
        };
    }
}

const REFUSED: &str = "AI 没有接这个要求，换个说法试试";
const CUT_SHORT: &str = "AI 没答完整，再试一次";
const TOO_SLOW: &str = "AI 太久没回应，再试一次";
const NO_CONNECTION: &str = "连不上 AI 服务，检查一下接口地址、网络或代理";

fn trouble(status: u16, detail: &str) -> String {
    match status {
        401 => "密钥不对，检查一下 AI 设置".into(),
        402 => "账户余额不够了".into(),
        403 => "这个密钥没有权限，或者你所在的地区用不了".into(),
        404 => "找不到这个模型或地址，检查一下 AI 设置".into(),
        429 if detail.contains("quota") || detail.contains("balance") => "账户余额或额度不够了".into(),
        429 => "问得太快了，歇一会儿再试".into(),
        500.. => "AI 那边正忙，过一会儿再试".into(),
        _ if detail.contains("credit balance") => "账户余额不够了".into(),
        _ => format!("AI 返回了错误 {status}：{detail}"),
    }
}

fn explain(e: CallError) -> crate::error::Error {
    crate::log!("AI request failed: {e}");
    let text = match &e {
        CallError::Api(api) => match api.kind() {
            ApiErrorKind::Authentication => trouble(401, ""),
            ApiErrorKind::PermissionDenied => trouble(403, ""),
            ApiErrorKind::PaymentRequired => trouble(402, ""),
            ApiErrorKind::NotFound => trouble(404, ""),
            ApiErrorKind::RateLimit => trouble(429, ""),
            ApiErrorKind::Overloaded | ApiErrorKind::InternalServerError | ApiErrorKind::ServiceUnavailable => trouble(500, ""),
            _ => trouble(400, &e.to_string()),
        },
        CallError::Timeout(_) => TOO_SLOW.into(),
        CallError::Connection(_) => NO_CONNECTION.into(),
        _ => format!("AI 出错了：{e}"),
    };
    crate::error::Error::Control(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "会读写本机的凭据管理器"]
    fn system_key_store() {
        let (one, two) = ("test https://one.example", "test https://two.example");
        secret::set(one, "first").unwrap();
        secret::set(two, "second").unwrap();
        assert_eq!((secret::get(one).as_deref(), secret::get(two).as_deref()), (Some("first"), Some("second")));
        for account in [one, two, two] {
            secret::clear(account).unwrap();
        }
        assert_eq!((secret::get(one), secret::get(two)), (None, None));
    }

    #[test]
    #[ignore = "要联网；用假密钥敲各家的门，只看能不能连上"]
    fn services_answer() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for url in [OPENAI_URL, "https://api.deepseek.com"] {
            let service = Service::new("openai", url, "test");
            let error = runtime.block_on(ask_openai(&service, "not-a-key", "s", "u")).unwrap_err().to_string();
            assert!(error.contains("密钥不对"), "{url}: {error}");
        }
        let error = runtime.block_on(ask_claude(&Service::new("", "", ""), "not-a-key", "s", "u")).unwrap_err().to_string();
        assert!(error.contains("密钥不对"), "{error}");
    }

    #[test]
    fn pasted_addresses_are_cleaned() {
        let url = |api: &str, u: &str| Service::new(api, u, "m").url;
        assert_eq!(url("openai", "https://a.example/v1/chat/completions/"), "https://a.example/v1");
        assert_eq!(url("openai", ""), OPENAI_URL);
        assert_eq!(url("anthropic", "https://a.example/anthropic/v1/messages"), "https://a.example/anthropic");
        assert!(!Service::new("openai", "http://localhost.evil.example/v1", "m").local());
        assert!(Service::new("openai", "http://localhost:11434/v1", "m").local());
    }

    #[test]
    fn answers_become_valid_changes() {
        let mut answer = json!({"title": "t", "comment": "c", "amp": "Lead / Classic", "cabinet": "British 4x12", "gain": 140, "master": 30, "bass": 50, "middle": -5, "treble": 60,
            "compressor": {"on": false, "sustain": 30, "level": 50}, "gate": {"on": true, "threshold_db": -120, "release": 20}});
        for (name, _, types) in EFFECTS.iter().skip(1) {
            let all = &schema()["properties"][name]["properties"];
            let mut e: Map<String, Value> = all.as_object().unwrap().keys().map(|k| (k.clone(), json!(40))).collect();
            e.insert("on".into(), json!(true));
            for (t, _) in *types {
                e.insert("type".into(), json!(t));
                answer[*name] = json!(e);
                let got = changes(&answer);
                assert_eq!((&got["gain"], &got["middle"], &got["gate"]["threshold_db"]), (&json!(100.0), &json!(0.0), &json!(-96.0)));
                let tone = json!({"data": {"tone": {"THRGroupAmp": {"@asset": "THR10_Flat", "Master": 0.3}, "THRGroupGate": {}, "THRGroupFX1Compressor": {"@asset": "RedComp"},
                    "THRGroupFX2Effect": {"@asset": "Phaser"}, "THRGroupFX3EffectEcho": {"@asset": "TapeEcho"}, "THRGroupFX4EffectReverb": {"@asset": "SmallRoom1"}}}});
                control::merge(&tone, &got, 50.0).unwrap();
            }
        }
    }
}
