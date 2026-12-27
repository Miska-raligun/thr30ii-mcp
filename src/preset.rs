//! THR Remote 的音色文件（.thrl6p，JSON 格式），以及把它变成一串音箱命令。

use crate::error::{Result, control};
use crate::patch::{Patch, Val};
use serde_json::{Map, Value, json};
use std::path::Path;

pub const FX: [(&str, &str); 4] =
    [("THRGroupFX1Compressor", "FX1"), ("THRGroupFX2Effect", "FX2"), ("THRGroupFX3EffectEcho", "FX3"), ("THRGroupFX4EffectReverb", "FX4")];
pub const AMP_PARAMS: [&str; 5] = ["Drive", "Master", "Bass", "Mid", "Treble"];
pub const MODEL_PARAMS: [(&str, &[&str]); 11] = [
    ("RedComp", &["Sustain", "Level"]),
    ("StereoSquareChorus", &["Freq", "Depth", "Pre", "Feedback"]),
    ("L6Flanger", &["Freq", "Depth"]),
    ("Phaser", &["Speed", "Feedback"]),
    ("BiasTremolo", &["Speed", "Depth"]),
    ("TapeEcho", &["Time", "Feedback", "Bass", "Treble"]),
    ("L6DigitalDelay", &["Time", "Feedback", "Bass", "Treble"]),
    ("StandardSpring", &["Time", "Tone"]),
    ("LargePlate1", &["Decay", "PreDelay", "Tone"]),
    ("ReallyLargeHall", &["Decay", "PreDelay", "Tone"]),
    ("SmallRoom1", &["Decay", "PreDelay", "Tone"]),
];

pub fn model_params(model: &str) -> &'static [&'static str] {
    MODEL_PARAMS.iter().find(|(m, _)| *m == model).map_or(&[], |(_, p)| p)
}

pub fn tone(preset: &Value) -> &Value {
    &preset["data"]["tone"]
}

pub fn master(preset: &Value) -> f64 {
    tone(preset)["THRGroupAmp"]["Master"].as_f64().unwrap_or(0.0)
}

pub fn read(path: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(path).or_else(|e| control(format!("Can't read {}: {e}", path.display())))?;
    let preset: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).or_else(|e| control(format!("Can't read {}: {e}", path.display())))?;
    if !tone(&preset)["THRGroupAmp"].is_object() {
        return control("Not a THR-II preset: no data.tone.THRGroupAmp.");
    }
    Ok(preset)
}

pub fn write(preset: &Value, path: &Path) -> Result<()> {
    let text = serde_json::to_string_pretty(preset).expect("JSON value") + "\n";
    let save = || -> std::io::Result<()> {
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
        std::fs::write(path, text)
    };
    save().or_else(|e| control(format!("Can't write {}: {e}", path.display())))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Model { unit: &'static str, model: String },
    Param { unit: &'static str, name: String, value: f64 },
}

impl Step {
    pub fn label(&self) -> String {
        match self {
            Step::Model { unit, model } => format!("{unit} {model}"),
            Step::Param { unit, name, .. } => format!("{unit} {name}"),
        }
    }
}

/// 把音色变成有序的命令，只包含和 current 不同的项。
///
/// 先换箱头再调旋钮（换型号会把旋钮重置到一半），然后是箱体、效果器、开关和噪声门。
/// 换箱头还会重置箱体和噪声门，所以那时它们一律重发。hold_master 用来代替预设里的主音量。
pub fn plan(preset: &Value, current: &Patch, hold_master: Option<f64>) -> Vec<Step> {
    let tone = tone(preset);
    let mut steps = vec![];
    let param = |steps: &mut Vec<Step>, unit: &'static str, name: &str, value: f64, forced: bool| {
        if forced || current.get(unit, name).is_none_or(|old| (old - value).abs() > 0.0005) {
            steps.push(Step::Param { unit, name: name.into(), value });
        }
    };
    let switched = |unit: &str, model: Option<&str>| model.is_some_and(|m| current.units.get(unit).is_none_or(|u| u.model != m));

    let amp = &tone["THRGroupAmp"];
    let asset = amp["@asset"].as_str();
    let new_amp = switched("Amp", asset);
    if new_amp {
        steps.push(Step::Model { unit: "Amp", model: asset.unwrap().into() });
    }
    for name in AMP_PARAMS {
        let held = if name == "Master" { hold_master } else { None };
        if let Some(v) = held.or(amp[name].as_f64()) {
            param(&mut steps, "Amp", name, v, new_amp);
        }
    }
    if let Some(cab) = tone["THRGroupCab"]["SpkSimType"].as_f64() {
        param(&mut steps, "GuitarProc", "SpkSimType", cab, new_amp);
    }
    for (group, unit) in FX {
        let model = tone[group]["@asset"].as_str();
        let new = switched(unit, model);
        if new {
            steps.push(Step::Model { unit, model: model.unwrap().into() });
        }
        for name in model_params(model.unwrap_or("")) {
            if let Some(v) = tone[group][*name].as_f64() {
                param(&mut steps, unit, name, v, new);
            }
        }
    }
    for (group, unit) in FX {
        if let Some(mix) = tone[group]["@wetDry"].as_f64().filter(|_| unit != "FX1") {
            param(&mut steps, "GuitarProc", &format!("{unit}Mix"), mix, false);
        }
        if let Some(on) = tone[group]["@enabled"].as_bool() {
            param(&mut steps, "GuitarProc", &format!("{unit}Enable"), on as u8 as f64, false);
        }
    }
    let gate = &tone["THRGroupGate"];
    for name in ["Thresh", "Decay"] {
        if let Some(v) = gate[name].as_f64() {
            param(&mut steps, "GuitarProc", name, v, new_amp);
        }
    }
    if let Some(on) = gate["@enabled"].as_bool() {
        param(&mut steps, "GuitarProc", "GateEnable", on as u8 as f64, new_amp);
    }
    steps
}

/// 把读回的音色变成 .thrl6p。
pub fn from_patch(patch: &Patch, name: &str, firmware: u32) -> Value {
    let get = |n: &str| patch.get("GuitarProc", n);
    let unit = |name: &str| {
        let mut m = Map::new();
        if let Some(u) = patch.units.get(name) {
            m.insert("@asset".into(), json!(u.model));
            for (k, v) in &u.params {
                if let (Val::Float(f), false) = (v, k.starts_with("SyncSelect")) {
                    m.insert(k.trim_end_matches("State").into(), json!(f));
                }
            }
        }
        m
    };
    let mut tone = Map::new();
    tone.insert("THRGroupAmp".into(), unit("Amp").into());
    if let Some(cab) = get("SpkSimType") {
        tone.insert("THRGroupCab".into(), json!({"@asset": "speakerSimulator", "SpkSimType": cab as i64}));
    }
    for (group, name) in FX.into_iter().filter(|(_, n)| patch.units.contains_key(*n)) {
        let mut m = unit(name);
        m.insert("@enabled".into(), json!(get(&format!("{name}Enable")).unwrap_or(0.0) != 0.0));
        if name != "FX1" {
            m.insert("@wetDry".into(), json!(get(&format!("{name}Mix")).unwrap_or(0.0)));
        }
        tone.insert(group.into(), m.into());
    }
    tone.insert(
        "THRGroupGate".into(),
        json!({"@asset": "noiseGate", "@enabled": get("GateEnable").unwrap_or(0.0) != 0.0, "Decay": get("Decay").unwrap_or(0.2), "Thresh": get("Thresh").unwrap_or(-60.0)}),
    );
    tone.insert("global".into(), json!({"THRPresetParamTempo": patch.tempo.filter(|t| *t > 0.0).unwrap_or(110.0) as i64}));
    json!({"data": {"device": 0x240002, "device_version": firmware, "meta": {"name": name, "tnid": 0}, "tone": tone},
           "meta": {"original": 0, "pbn": 0, "premium": 0}, "schema": "L6Preset", "version": 5})
}
