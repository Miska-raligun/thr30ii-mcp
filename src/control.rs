//! 给 agent、AI 和界面用的音色描述：易读的名字和 0-100 的数值，与 .thrl6p 互相转换。

use crate::client::Thr;
use crate::error::{Error, Result, control};
use crate::preset::{self, AMP_PARAMS, model_params};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const AMPS: [(&str, &str); 24] = [
    ("THR30_Carmen", "Clean / Modern"), ("THR10C_BJunior2", "Clean / Boutique"), ("THR10C_Deluxe", "Clean / Classic"),
    ("THR30_SR101", "Crunch / Modern"), ("THR10C_Mini", "Crunch / Boutique"), ("THR10C_DC30", "Crunch / Classic"),
    ("THR10_Brit", "Lead / Modern"), ("THR30_Blondie", "Lead / Boutique"), ("THR10_Lead", "Lead / Classic"),
    ("THR10X_Brown2", "Hi Gain / Modern"), ("THR30_FLead", "Hi Gain / Boutique"), ("THR10_Modern", "Hi Gain / Classic"),
    ("THR30_Stealth", "Special / Modern"), ("THR10X_South", "Special / Boutique"), ("THR10X_Brown1", "Special / Classic"),
    ("THR30_JKBass2", "Bass / Modern"), ("THR10_Bass_Mesa", "Bass / Boutique"), ("THR10_Bass_Eden_Marcus", "Bass / Classic"),
    ("THR10_Aco_Dynamic1", "Acoustic / Modern"), ("THR10_Aco_Tube1", "Acoustic / Boutique"), ("THR10_Aco_Condenser1", "Acoustic / Classic"),
    ("THR10_Flat_V", "Flat / Modern"), ("THR10_Flat_B", "Flat / Boutique"), ("THR10_Flat", "Flat / Classic"),
];
pub const CABINETS: [&str; 17] = [
    "British 4x12", "American 4x12", "Brown 4x12", "Vintage 4x12", "Fuel 4x12", "Juicy 4x12", "Mods 4x12", "American 2x12", "British 2x12",
    "British Blues", "Boutique 2x12", "Yamaha 2x12", "California 1x12", "American 1x12", "American 4x10", "Boutique 1x12", "Bypass",
];
pub const AMP_KNOBS: [(&str, &str); 5] = [("gain", "Drive"), ("master", "Master"), ("bass", "Bass"), ("middle", "Mid"), ("treble", "Treble")];

type Types = &'static [(&'static str, &'static str)];
pub const EFFECTS: [(&str, &str, Types); 4] = [
    ("compressor", "THRGroupFX1Compressor", &[("compressor", "RedComp")]),
    ("modulation", "THRGroupFX2Effect", &[("chorus", "StereoSquareChorus"), ("flanger", "L6Flanger"), ("phaser", "Phaser"), ("tremolo", "BiasTremolo")]),
    ("delay", "THRGroupFX3EffectEcho", &[("tape", "TapeEcho"), ("digital", "L6DigitalDelay")]),
    ("reverb", "THRGroupFX4EffectReverb", &[("spring", "StandardSpring"), ("plate", "LargePlate1"), ("hall", "ReallyLargeHall"), ("room", "SmallRoom1")]),
];
const PARAMS: [(&str, &[&str]); 12] = [
    ("sustain", &["Sustain"]), ("level", &["Level"]), ("rate", &["Freq"]), ("speed", &["Speed"]), ("depth", &["Depth"]), ("feedback", &["Feedback"]),
    ("time", &["Time"]), ("bass", &["Bass"]), ("treble", &["Treble"]), ("tone", &["Tone"]), ("decay", &["Decay"]), ("predelay", &["Pre", "PreDelay"]),
];

/// 易读名 -> 音箱参数名；这个型号没有该参数时返回 None。
fn param_key(model: &str, name: &str) -> Option<&'static str> {
    let keys = PARAMS.iter().find(|(n, _)| *n == name)?.1;
    keys.iter().find(|k| model_params(model).contains(*k)).copied()
}

fn readable_params(model: &str) -> impl Iterator<Item = &'static str> {
    PARAMS.iter().map(|(n, _)| *n).filter(move |n| param_key(model, n).is_some())
}

/// 这种效果类型在 set_tone 里能设的项目（不含 on 和 type）。
pub fn settings_of(effect: &str, model: &str) -> Vec<&'static str> {
    (effect != "compressor").then_some("mix").into_iter().chain(readable_params(model)).collect()
}

pub fn options() -> Value {
    let effects: Map<String, Value> = EFFECTS.iter()
        .map(|(name, _, types)| (name.to_string(), types.iter().map(|(t, m)| (t.to_string(), json!(settings_of(name, m)))).collect::<Map<_, _>>().into()))
        .collect();
    json!({"amps": AMPS.map(|(_, n)| n), "cabinets": CABINETS, "amp_knobs": AMP_KNOBS.map(|(n, _)| n), "effects": effects,
           "gate": {"threshold_db": "-96 to 0", "release": "0 to 100"}, "ranges": "All values are 0 to 100 unless noted."})
}

fn round1(v: f64) -> Value {
    json!((v * 10.0).round() / 10.0)
}

/// .thrl6p -> 易读的音色。
pub fn describe(preset: &Value) -> Value {
    let tone = preset::tone(preset);
    let pct = |v: &Value| round1(v.as_f64().unwrap_or(0.0) * 100.0);
    let amp = &tone["THRGroupAmp"];
    let asset = amp["@asset"].as_str().unwrap_or("");
    let mut out = Map::new();
    out.insert("amp".into(), json!(AMPS.iter().find(|(a, _)| *a == asset).map_or(asset, |(_, n)| n)));
    out.insert("cabinet".into(), json!(tone["THRGroupCab"]["SpkSimType"].as_f64().and_then(|c| CABINETS.get(c as usize))));
    for (name, key) in AMP_KNOBS {
        out.insert(name.into(), pct(&amp[key]));
    }
    for (name, group, types) in EFFECTS {
        let data = &tone[group];
        if !data.is_object() {
            continue;
        }
        let model = data["@asset"].as_str().unwrap_or("");
        let mut entry = Map::from_iter([("on".to_string(), json!(data["@enabled"] == true))]);
        if name != "compressor" {
            entry.insert("type".into(), json!(types.iter().find(|(_, m)| *m == model).map_or(model, |(t, _)| t)));
            entry.insert("mix".into(), pct(&data["@wetDry"]));
        }
        for n in readable_params(model) {
            if let Some(v) = data.get(param_key(model, n).unwrap()) {
                entry.insert(n.into(), pct(v));
            }
        }
        out.insert(name.into(), entry.into());
    }
    let gate = &tone["THRGroupGate"];
    out.insert("gate".into(), json!({"on": gate["@enabled"] == true, "threshold_db": round1(gate["Thresh"].as_f64().unwrap_or(0.0)), "release": pct(&gate["Decay"])}));
    out.into()
}

fn number(place: &str, value: &Value, lo: f64, hi: f64) -> Result<f64> {
    match value.as_f64() {
        Some(v) if (lo..=hi).contains(&v) => Ok(v),
        _ => control(format!("{place} must be a number from {lo} to {hi}, got {value}.")),
    }
}

fn choice(place: &str, value: &Value, choices: impl Iterator<Item = &'static str> + Clone) -> Result<&'static str> {
    let wanted = value.as_str().unwrap_or("").trim().to_lowercase();
    match choices.clone().find(|c| c.to_lowercase() == wanted) {
        Some(c) => Ok(c),
        None => control(format!("Unknown {place} {value}. Choose one of: {}.", choices.collect::<Vec<_>>().join(", "))),
    }
}

fn switch(place: &str, value: &Value) -> Result<bool> {
    value.as_bool().map_or_else(|| control(format!("{place} must be true or false.")), Ok)
}

/// 把部分改动合并进当前音色，返回（新音色，提示）。全部校验通过才会返回。
pub fn merge(current: &Value, changes: &Map<String, Value>, max_master: f64) -> Result<(Value, Vec<String>)> {
    if changes.is_empty() {
        return control("No changes given.");
    }
    let (mut preset, mut warnings) = (current.clone(), vec![]);
    let tone = &mut preset["data"]["tone"];
    for (name, value) in changes {
        let amp = &mut tone["THRGroupAmp"];
        match name.as_str() {
            "amp" => {
                let wanted = choice("amp", value, AMPS.iter().map(|(_, n)| *n))?;
                let asset = AMPS.iter().find(|(_, n)| *n == wanted).unwrap().0;
                if amp["@asset"] != asset && !changes.contains_key("master") && amp["Master"].as_f64().unwrap_or(0.0) * 100.0 > max_master {
                    amp["Master"] = json!(max_master / 100.0);
                    warnings.push(format!("Master lowered to the user's limit of {max_master} for the new amp."));
                }
                amp["@asset"] = json!(asset);
            }
            "cabinet" => {
                let wanted = choice("cabinet", value, CABINETS.iter().copied())?;
                let index = CABINETS.iter().position(|c| *c == wanted).unwrap();
                tone["THRGroupCab"] = json!({"@asset": "speakerSimulator", "SpkSimType": index});
            }
            "gate" => merge_gate(&mut tone["THRGroupGate"], object(name, value)?)?,
            _ => {
                if let Some((_, key)) = AMP_KNOBS.iter().find(|(n, _)| n == name) {
                    let mut v = number(name, value, 0.0, 100.0)?;
                    if name == "master" && v > max_master {
                        warnings.push(format!("Master limited to {max_master}: the user set this limit in the app."));
                        v = max_master;
                    }
                    amp[*key] = json!(v / 100.0);
                } else if let Some((_, group, types)) = EFFECTS.iter().find(|(n, _, _)| n == name) {
                    merge_effect(&mut tone[*group], name, types, object(name, value)?)?;
                } else {
                    return control(format!("Unknown setting {name:?}."));
                }
            }
        }
    }
    Ok((preset, warnings))
}

fn object<'a>(name: &str, value: &'a Value) -> Result<&'a Map<String, Value>> {
    value.as_object().map_or_else(|| control(format!("{name} must be an object.")), Ok)
}

fn merge_gate(gate: &mut Value, value: &Map<String, Value>) -> Result<()> {
    for (key, v) in value {
        match key.as_str() {
            "on" => gate["@enabled"] = json!(switch("gate.on", v)?),
            "threshold_db" => gate["Thresh"] = json!(number("gate.threshold_db", v, -96.0, 0.0)?),
            "release" => gate["Decay"] = json!(number("gate.release", v, 0.0, 100.0)? / 100.0),
            _ => return control(format!("Unknown gate setting {key:?}. Use on, threshold_db, release.")),
        }
    }
    Ok(())
}

fn merge_effect(data: &mut Value, name: &str, types: Types, value: &Map<String, Value>) -> Result<()> {
    if let Some(wanted) = value.get("type") {
        let wanted = choice(&format!("{name} type"), wanted, types.iter().map(|(t, _)| *t))?;
        let model = types.iter().find(|(t, _)| *t == wanted).unwrap().1;
        if data["@asset"] != model {
            // 换型号后音箱会载入该型号的默认值，旧参数作废
            *data = json!({"@asset": model, "@enabled": data["@enabled"] == true, "@wetDry": data["@wetDry"].as_f64().unwrap_or(0.0)});
        }
    }
    let model = data["@asset"].as_str().unwrap_or("").to_string();
    for (key, v) in value.iter().filter(|(k, _)| *k != "type") {
        let place = format!("{name}.{key}");
        if key == "on" {
            data["@enabled"] = json!(switch(&place, v)?);
        } else if key == "mix" && name != "compressor" {
            data["@wetDry"] = json!(number(&place, v, 0.0, 100.0)? / 100.0);
        } else if let Some(target) = param_key(&model, key) {
            data[target] = json!(number(&place, v, 0.0, 100.0)? / 100.0);
        } else {
            let label = types.iter().find(|(_, m)| *m == model).map_or(model.as_str(), |(t, _)| t);
            return control(format!("{name} type {label:?} has no setting {key:?}. It has: on, {}.", settings_of(name, &model).join(", ")));
        }
    }
    Ok(())
}

/// 发送有变化的参数，再读回核对；没生效的补发，最后仍不一致的会返回。
///
/// 音箱回复“收到”不等于真的生效，所以以读回的音色为准。
pub fn send(thr: &mut Thr, preset: &Value, current: &crate::patch::Patch, hold_master: Option<f64>) -> Result<Vec<String>> {
    let mut steps = preset::plan(preset, current, hold_master);
    for round in 0..3 {
        let mut refused = BTreeSet::new();
        for step in &steps {
            if !send_step(thr, step)? {
                refused.insert(step.label());
            }
        }
        // 以读回的结果为准：音箱说收到不一定生效，说没收到也可能是上一条迟到的回应
        steps = preset::plan(preset, &thr.read_tone()?, hold_master);
        if steps.is_empty() || (round > 0 && steps.iter().all(|s| refused.contains(&s.label()))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(steps.iter().map(|s| s.label()).collect::<BTreeSet<_>>().into_iter().collect())
}

/// 发送一条；超时会重发一次。返回音箱是否接受。
fn send_step(thr: &mut Thr, step: &preset::Step) -> Result<bool> {
    let send = |thr: &mut Thr| match step {
        preset::Step::Model { unit, model } => thr.set_model(unit, model),
        preset::Step::Param { unit, name, value } => thr.set_param(unit, name, *value),
    };
    let mut result = send(thr);
    if matches!(result, Err(Error::Timeout)) {
        thr.settle();
        result = send(thr);
    }
    match result {
        Err(Error::UnknownSymbol(_)) => Ok(false),
        other => other,
    }
}

/// 外来文件发给音箱之前，确认型号认识、数值在范围内。
pub fn check_preset(preset: &Value) -> Result<()> {
    let tone = preset::tone(preset);
    let mut known = vec![("THRGroupAmp", AMPS.iter().map(|(a, _)| *a).collect::<Vec<_>>())];
    known.extend(EFFECTS.iter().map(|(_, g, types)| (*g, types.iter().map(|(_, m)| *m).collect())));
    known.push(("THRGroupGate", vec![]));
    for (group, models) in known {
        let Some(data) = tone[group].as_object() else { return control(format!("The preset has no valid {group} section.")) };
        let model = data.get("@asset").and_then(Value::as_str).unwrap_or("");
        if group != "THRGroupGate" && !models.contains(&model) {
            return control(format!("Unknown model {model:?} in {group}."));
        }
        if group != "THRGroupAmp" {
            switch(&format!("{group} @enabled"), data.get("@enabled").unwrap_or(&Value::Null))?;
        }
        for (key, value) in data.iter().filter(|(k, _)| *k != "@asset" && *k != "@enabled") {
            let lo = if key == "Thresh" { -96.0 } else { 0.0 };
            number(&format!("{group} {key}"), value, lo, if key == "Thresh" { 0.0 } else { 1.0 })?;
        }
        let needed: &[&str] = match group {
            "THRGroupAmp" => &AMP_PARAMS,
            "THRGroupGate" => &["Thresh", "Decay"],
            _ => &[],
        };
        for key in needed {
            if !data.contains_key(*key) {
                return control(format!("{group} has no {key}."));
            }
        }
    }
    let cab = &tone["THRGroupCab"];
    if !cab.is_null() && number("SpkSimType", &cab["SpkSimType"], 0.0, 16.0)?.fract() != 0.0 {
        return control("SpkSimType must be a whole number.");
    }
    Ok(())
}

pub struct Imported {
    pub names: Vec<String>,
    pub failed: Map<String, Value>,
}

/// 把一个 .thrl6p 文件，或文件夹里的所有 .thrl6p，复制进音色库。
///
/// 不改动原文件，也不覆盖同名音色：内容相同就沿用，不同则加编号。
pub fn import_presets(source: &str, library: &Path) -> Result<Imported> {
    let source = PathBuf::from(source.trim().trim_matches('"'));
    let files = if source.is_dir() {
        let mut files = thrl6p_files(&source);
        files.truncate(500);
        if files.is_empty() {
            return control(format!("No .thrl6p files in {}.", source.display()));
        }
        files
    } else if source.is_file() {
        vec![source]
    } else {
        return control(format!("File not found: {}", source.display()));
    };
    let mut out = Imported { names: vec![], failed: Map::new() };
    for path in files {
        match import_one(&path, library) {
            Ok(name) => out.names.push(name),
            Err(e) => {
                out.failed.insert(path.file_name().unwrap_or_default().to_string_lossy().into(), json!(e.to_string()));
            }
        }
    }
    Ok(out)
}

fn import_one(path: &Path, library: &Path) -> Result<String> {
    if !is_thrl6p(path) {
        return control("Only .thrl6p files (THR Remote for THR-II) can be imported.");
    }
    if path.metadata().is_ok_and(|m| m.len() > 1_000_000) {
        return control("The file is too large to be a THR preset.");
    }
    let preset = preset::read(path)?;
    check_preset(&preset)?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let stem = Some(stem.trim_matches([' ', '.'])).filter(|s| !s.is_empty()).unwrap_or("imported");
    for n in 1.. {
        let name = if n == 1 { stem.to_string() } else { format!("{stem} ({n})") };
        let target = library.join(format!("{name}.thrl6p"));
        if !target.exists() {
            preset::write(&preset, &target)?;
            return Ok(name);
        }
        if preset::read(&target).is_ok_and(|old| old == preset) {
            return Ok(name);
        }
    }
    unreachable!()
}

fn is_thrl6p(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("thrl6p"))
}

/// 文件夹里的音色文件，按名字开头的编号和名字排序。
pub fn thrl6p_files(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_thrl6p(p)).collect();
    files.sort_by_cached_key(|p| {
        let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        (stem.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u32>().unwrap_or(u32::MAX), stem)
    });
    files
}

/// 去掉文件名里不能用的字符。
pub fn clean_name(name: &str) -> Result<String> {
    let clean: String = name.chars().map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    let clean: String = clean.trim_matches([' ', '.']).chars().take(60).collect();
    if clean.is_empty() { control("Give the tone a name.") } else { Ok(clean) }
}
