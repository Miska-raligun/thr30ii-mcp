//! 手动记录与建议分开。这里只有软件档案，绝不向蓝牙发送琴身旋钮。
use crate::{error::{Result, control as invalid}, store, worker::Shared};
use serde_json::{Value, json};
use std::path::Path;

fn defaults() -> Value {
    let mut rack = json!({"active":"","profiles":{}, "outfit":"blazer","pending":null,"revision":0});
    for (id, kind, pickups, color) in [
        ("LP", "LP", "HH", "#ffcf33"), ("ST", "ST", "SSS", "#1fa38f"),
        ("HSS", "ST", "HSS", "#ec827b"), ("Tele", "Tele", "SS", "#ffda83"),
        ("SG", "SG", "HH", "#b23540"), ("HSH", "ST", "HSH", "#82bfea")
    ] {
        let positions = if pickups.len() == 3 {
            json!(["bridge","bridge+middle","middle","middle+neck","neck"])
        } else { json!(["bridge","bridge+neck","neck"]) };
        let knobs = match kind {
            "LP" | "SG" => json!({"bridge_volume":10,"bridge_tone":10,"neck_volume":10,"neck_tone":10}),
            "Tele" => json!({"volume":10,"tone":10}),
            _ => json!({"volume":10,"tone1":10,"tone2":10})
        };
        rack["profiles"][id] = json!({"id":id,"kind":kind,"pickups":pickups,"color":color,
            "positions":positions,"tuning":"E Standard","current":{"position":"bridge","knobs":knobs}});
    }
    rack
}

pub fn load() -> Value {
    let mut rack = store::settings().remove("guitar_rack").filter(|v| v["profiles"]["LP"].is_object()).unwrap_or_else(defaults);
    rack["pending"] = Value::Null;
    rack
}

fn active(r: &Value) -> &Value {
    &r["profiles"][r["active"].as_str().unwrap_or("")]
}

fn patch(g: &Value, p: &Value) -> Result<Value> {
    let Some(fields) = p.as_object() else { return invalid("需要吉他设置") };
    if fields.is_empty() || fields.keys().any(|k| !matches!(k.as_str(), "position" | "knobs" | "split")) {
        return invalid("只支持 position、knobs 和 split");
    }
    let mut next = g["current"].clone();
    if let Some(pos) = p.get("position") {
        if !g["positions"].as_array().is_some_and(|a| a.contains(pos)) { return invalid("这把琴没有这个档位") }
        next["position"] = pos.clone();
    }
    if let Some(knobs) = p.get("knobs") {
        let Some(items) = knobs.as_object().filter(|m| !m.is_empty()) else { return invalid("需要旋钮名称和值") };
        for (k, v) in items {
            if next["knobs"].get(k).is_none() || !v.as_f64().is_some_and(|n| (0.0..=10.0).contains(&n)) {
                return invalid(format!("不支持该旋钮或超出 0–10：{k}"));
            }
            next["knobs"][k] = v.clone();
        }
    }
    if let Some(split) = p.get("split") {
        if !split.is_boolean() || !next["split"].is_boolean() { return invalid("不支持切单") }
        next["split"] = split.clone();
    }
    Ok(next)
}

fn update(r: &mut Value, method: &str, p: &Value) -> Result<()> {
    let id = p["id"].as_str().unwrap_or("");
    let g = &r["profiles"][id];
    match method {
        "outfit" if matches!(p["value"].as_str(), Some("auto"|"blazer"|"sailor"|"vest")) => {
            r["outfit"] = p["value"].clone();
            return Ok(());
        }
        "profile" => {
            if id.trim().is_empty() || id.chars().count() > 40 || !g.is_null() ||
               ["__proto__","prototype","constructor"].contains(&id) { return invalid("请用一个新的琴名（1–40 字）") }
            let mut new = defaults()["profiles"][p["template"].as_str().unwrap_or("")].clone();
            if new.is_null() { return invalid("请选择琴型") }
            let color = p["color"].as_str().unwrap_or("");
            if color.len() != 7 || !color.starts_with('#') || !color[1..].bytes().all(|b| b.is_ascii_hexdigit()) { return invalid("颜色格式错误") }
            new["id"] = json!(id);
            new["color"] = json!(color);
            for field in ["tuning","details","strings"] {
                if let Some(s) = p[field].as_str().filter(|s| !s.is_empty()) { new[field] = json!(s.chars().take(100).collect::<String>()); }
            }
            if p["split"] == true && new["pickups"].as_str().unwrap_or("").contains('H') { new["current"]["split"] = json!(false); }
            if let Some(a) = p["positions"].as_array() {
                if !(1..=8).contains(&a.len()) || a.iter().any(|x| !x.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 60)) { return invalid("请提供 1–8 个有效档位") }
                new["positions"] = json!(a);
                new["current"]["position"] = a[0].clone();
            }
            r["profiles"][id] = new;
            r["active"] = json!(id);
        }
        "select_guitar" if g.is_object() || id.is_empty() => r["active"] = json!(id),
        "dismiss" => (),
        "restore" => {
            r["pending"] = if p["id"] == r["active"] { p["pending"].clone() } else { Value::Null };
            return Ok(());
        }
        "set_guitar" | "suggest_guitar_settings" if g.is_object() && r["active"] == id => {
            let next = patch(g, &p["settings"])?;
            if method == "suggest_guitar_settings" {
                r["pending"] = if g["current"] == next { Value::Null } else { json!({"id":id,"settings":next}) };
                return Ok(());
            }
            r["profiles"][id]["current"] = next;
        }
        _ => return invalid("请检查当前吉他和档位，或重新选择吉他"),
    }
    r["pending"] = Value::Null;
    Ok(())
}

// Don't overwrite an unrelated file just because it has the same stem as a preset.
pub fn sidecar(path: &Path) -> Option<Value> {
    let file = path.with_extension("rig.json");
    let meta = std::fs::symlink_metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > 32768 { return None }
    let v: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    (v["version"] == 1 && v["source"] == "thr30ii" && v["guitar"]["id"].is_string()).then_some(v)
}

impl Shared {
    pub fn guitar(&self, method: &str, p: &Value) -> Result<Value> {
        let mut rack = self.rack.lock().unwrap();
        let g = active(&rack);
        match method {
            "rack" => return Ok(rack.clone()),
            "list_guitars" => return Ok(json!({"active":rack["active"],"profiles":rack["profiles"]})),
            "get_guitar" => return Ok(json!({"guitar":g,"suggested":rack["pending"],"revision":rack["revision"]})),
            "get_guitar_options" => return Ok(json!({"positions":g["positions"],"controls":g["current"],"range":[0,10]})),
            _ => ()
        }
        if p.get("revision").is_some_and(|v| v != &rack["revision"]) { return invalid("设置已变化，请重新查看") }
        let mut next = rack.clone();
        update(&mut next, method, p)?;
        if next != *rack {
            next["revision"] = json!(rack["revision"].as_u64().unwrap_or(0) + 1);
            if matches!(method, "set_guitar"|"select_guitar"|"profile"|"outfit") {
                let mut saved = next.clone();
                saved["pending"] = Value::Null;
                store::save_setting("guitar_rack", saved).or_else(|e| invalid(format!("吉他设置没存上：{e}")))?;
            }
            *rack = next;
            self.emit(json!(["rack", *rack]));
        }
        Ok(json!({"guitar":active(&rack),"suggested":rack["pending"],"revision":rack["revision"]}))
    }

    pub fn save_rig(&self, path: &Path) {
        let file = path.with_extension("rig.json");
        let rack = self.rack.lock().unwrap();
        let g = active(&rack);
        if std::fs::symlink_metadata(&file).is_ok() && sidecar(path).is_none() {
            self.emit(json!(["note","保留已有的同名文件，未写入吉他设置"]));
            return;
        }
        let result = if g.is_null() {
            if !file.exists() { return }
            store::discard(&file)
        } else {
            store::write_private(&file, &json!({"version":1,"source":"thr30ii","guitar":g}).to_string())
        };
        if let Err(e) = result { self.emit(json!(["note",format!("音色已存，吉他记录未更新：{e}")])); }
    }

    pub fn recall_rig(&self, path: &Path) {
        let _ = self.guitar("dismiss", &Value::Null);
        let Some(v) = sidecar(path) else { return };
        let g = &v["guitar"];
        if self.guitar("suggest_guitar_settings", &json!({"id":g["id"],"settings":g["current"]})).is_err() {
            self.emit(json!(["note",format!("这个音色使用 {}，当前吉他保持不变",g["id"])]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn suggestion_is_not_confirmation() {
        let mut r = defaults();
        update(&mut r,"select_guitar",&json!({"id":"LP"})).unwrap();
        let p = json!({"id":"LP","settings":{"position":"neck","knobs":{"neck_tone":6.5}}});
        update(&mut r,"suggest_guitar_settings",&p).unwrap();
        assert_eq!(active(&r)["current"]["position"],"bridge");
        assert_eq!(r["pending"]["settings"]["position"],"neck");
        update(&mut r,"set_guitar",&p).unwrap();
        assert!(r["pending"].is_null());
        assert_eq!(active(&r)["current"]["knobs"]["neck_tone"],6.5);
        for bad in [json!({"position":"middle"}),json!({"split":true}),json!({"knobs":{"tone":3}}),json!({"knobs":{"neck_volume":11}})] {
            assert!(patch(active(&r),&bad).is_err());
        }
        update(&mut r,"select_guitar",&json!({"id":"ST"})).unwrap();
        assert!(update(&mut r,"set_guitar",&p).is_err());
    }
}

#[cfg(test)]
mod sidecar_tests {
    use super::*;
    #[test]
    fn unrelated_files_are_not_rigs() {
        let path = std::env::temp_dir().join(format!("thr-rig-{}.thrl6p", std::process::id()));
        let file = path.with_extension("rig.json");
        let mut data = json!({"version":1,"guitar":{"id":"LP"}});
        std::fs::write(&file, data.to_string()).unwrap();
        assert!(sidecar(&path).is_none());
        data["source"] = json!("thr30ii");
        std::fs::write(&file, data.to_string()).unwrap();
        assert_eq!(sidecar(&path),Some(data));
        std::fs::remove_file(file).unwrap();
    }
}
