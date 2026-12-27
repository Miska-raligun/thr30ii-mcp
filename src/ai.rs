//! 内置 AI：把歌名或一句描述变成音色。用 Claude API，密钥由用户自己填，只存在本机。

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

pub const DEFAULT_MODEL: &str = "claude-opus-5-6";
const GUIDE: &str = include_str!("../tone_guide.md");
const RULES: &str = "You are the sound engineer built into an app that controls a Yamaha THR30II guitar amp. The user names a song or \
describes a sound. Design the complete tone and answer in the given JSON format; the app applies it to the amp at once.

You have no tools and can't search: where the guide below mentions tool calls, web searches or asking the user, skip that and use what you know. \
Decide on the most likely reading instead of asking.

- Fill in every field. Settings that don't belong to the chosen effect type are ignored, so give them any value.
- For a small wish (\"warmer\", \"more reverb\"), start from the current tone and change only what the wish needs.
- Turn off effects the sound doesn't need.
- Copy `master` from the current tone unless the user asks for a different loudness.
- `title`: the song and part, or a short name for the sound, in the user's language.
- `comment`: at most two short sentences to the player, in the user's language: what it's based on, and one playing tip such as the pickup or tuning. \
Say so if you aren't sure about the original gear.";

pub fn config() -> Value {
    let s = store::settings();
    let text = |k: &str| s.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let model = Some(text("ai_model")).filter(|m| !m.is_empty()).unwrap_or(DEFAULT_MODEL.into());
    json!({"has_key": key().is_some(), "model": model, "base_url": text("ai_base_url")})
}

/// 保存设置。key 留空表示沿用已存的密钥。
pub fn configure(key: &str, model: &str, base_url: &str) -> Result<Value> {
    let (key, model, url) = (key.trim(), model.trim(), base_url.trim().trim_end_matches('/'));
    let local = ["http://127.0.0.1", "http://localhost"].iter().any(|p| url.strip_prefix(p).is_some_and(|r| r.is_empty() || r.starts_with([':', '/'])));
    if !(url.is_empty() || url.starts_with("https://") || local) {
        return invalid("接口地址要以 https:// 开头");
    }
    let changed = config()["base_url"] != url;
    if changed && key.is_empty() && self::key().is_some() {
        return invalid("换了接口地址，请重新填写那边的密钥"); // 免得把旧密钥发给别的服务
    }
    let saved = store::save_setting("ai_model", json!(model)).and_then(|_| store::save_setting("ai_base_url", json!(url)));
    if let Err(e) = saved {
        return invalid(format!("设置没存上：{e}"));
    }
    if !key.is_empty() {
        secret::set(key).or_else(|e| invalid(format!("密钥没存上：{e}")))?;
    }
    Ok(config())
}

pub fn forget_key() -> Result<Value> {
    secret::clear().or_else(|e| invalid(format!("没删掉：{e}")))?;
    Ok(config())
}

fn key() -> Option<String> {
    secret::get().filter(|k| !k.is_empty())
}

/// 密钥存进系统的凭据管理器；Linux 上，或指定了 THR_HOME 时，存成只有本人能读的文件。
mod secret {
    use crate::store;

    fn file() -> Option<std::path::PathBuf> {
        (cfg!(target_os = "linux") || std::env::var_os("THR_HOME").is_some()).then(|| store::home().join("ai_key.txt"))
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn entry() -> Result<keyring::Entry, String> {
        keyring::Entry::new("thr30ii", "ai-api-key").map_err(|e| e.to_string())
    }

    pub fn get() -> Option<String> {
        if let Some(f) = file() {
            return std::fs::read_to_string(f).ok().map(|t| t.trim().to_string());
        }
        #[cfg(any(windows, target_os = "macos"))]
        return entry().ok()?.get_password().ok();
        #[cfg(not(any(windows, target_os = "macos")))]
        None
    }

    pub fn set(key: &str) -> Result<(), String> {
        if let Some(f) = file() {
            return store::write_private(&f, key).map_err(|e| e.to_string());
        }
        #[cfg(any(windows, target_os = "macos"))]
        entry()?.set_password(key).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn clear() -> Result<(), String> {
        if let Some(f) = file() {
            return if f.exists() { std::fs::remove_file(f).map_err(|e| e.to_string()) } else { Ok(()) };
        }
        #[cfg(any(windows, target_os = "macos"))]
        match entry()?.delete_credential() {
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

/// 问 AI 要一个音色。tone 是当前音色，previous 是上一次的要求。
pub fn design(wish: &str, tone: &Value, previous: &str) -> Result<Value> {
    let Some(key) = key() else { return invalid("先填 API 密钥") };
    let config = config();
    let (model, url) = (config["model"].as_str().unwrap().to_string(), config["base_url"].as_str().unwrap().to_string());
    let before = if previous.is_empty() { String::new() } else { format!("The user's previous request, already applied: {previous}\n\n") };
    let ask = format!("Current tone:\n{tone}\n\n{before}The user now says: {wish}");
    let system = format!("{RULES}\n\n{GUIDE}");
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().or_else(|e| invalid(e.to_string()))?;
    let official = url.is_empty();
    let text = runtime.block_on(async {
        let mut builder = Client::builder().api_key(&key).timeout(Duration::from_secs(120)).max_retries(1);
        if !official {
            builder = builder.base_url(url).default_header("x-api-key", key.as_str()); // 有些兼容服务只认这个头
        }
        #[cfg(debug_assertions)] // 测试用：官方格式的请求发给本机的假服务
        if let (true, Ok(test)) = (official, std::env::var("THR_AI_TEST_URL")) {
            builder = builder.base_url(test);
        }
        let client = builder.build().or_else(|e| invalid(format!("AI 设置有问题：{e}")))?;
        if official {
            let format = BetaOutputConfig::new().effort(BetaEffortLevel::Low).format(BetaJsonOutputFormat::new(schema()));
            let params = MessageCreateParams::new(model, [BetaMessageParam::user(ask)], 16000)
                .system(system)
                .output_config(format)
                .add_beta("server-side-fallback-2026-07-01")
                .fallbacks(BetaFallbacksParam::Default);
            let message = client.beta().messages().create(params).await.map_err(explain)?;
            match message.stop_reason {
                Some(BetaStopReason::EndTurn) => Ok(message.text()),
                Some(BetaStopReason::Refusal) => invalid("AI 没有接这个要求，换个说法试试"),
                _ => invalid("AI 没答完整，再试一次"),
            }
        } else {
            // 其他兼容服务不一定支持指定输出格式，改为在提示里说明
            let system = format!("{system}\n\nAnswer with only one JSON object that matches this JSON Schema:\n{}", schema());
            let params = plain::MessageCreateParams::new(model, [plain::MessageParam::user(ask)], 16000).system(system);
            Ok(client.messages().create(params).await.map_err(explain)?.text())
        }
    })?;
    let json = text.find('{').zip(text.rfind('}')).filter(|(a, b)| a < b).map_or("", |(a, b)| &text[a..=b]);
    match serde_json::from_str::<Value>(json) {
        Ok(answer) if !changes(&answer).is_empty() => Ok(answer),
        _ => invalid("AI 的回答看不懂，再试一次"),
    }
}

fn explain(e: CallError) -> crate::error::Error {
    crate::log!("AI request failed: {e}");
    let text = match &e {
        CallError::Api(api) => match api.kind() {
            ApiErrorKind::Authentication => "密钥不对，检查一下 AI 设置".into(),
            ApiErrorKind::PermissionDenied => "这个密钥没有权限，或者你所在的地区用不了".into(),
            ApiErrorKind::PaymentRequired => "账户余额不够了".into(),
            ApiErrorKind::NotFound => "找不到这个模型，检查一下 AI 设置里的模型名".into(),
            ApiErrorKind::RateLimit => "问得太快了，歇一会儿再试".into(),
            ApiErrorKind::Overloaded | ApiErrorKind::InternalServerError | ApiErrorKind::ServiceUnavailable => "AI 那边正忙，过一会儿再试".into(),
            _ if e.to_string().contains("credit balance") => "账户余额不够了".into(),
            _ => format!("AI 返回了错误：{e}"),
        },
        CallError::Timeout(_) => "AI 太久没回应，再试一次".into(),
        CallError::Connection(_) => "连不上 AI 服务，检查一下网络或代理".into(),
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
        assert_eq!(secret::get(), None, "已经有真密钥，不能拿来测试");
        secret::set("test-only").unwrap();
        assert_eq!(secret::get().as_deref(), Some("test-only"));
        secret::clear().unwrap();
        secret::clear().unwrap();
        assert_eq!(secret::get(), None);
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
