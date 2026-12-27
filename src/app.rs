//! 调音程序的各项操作：ui() 给界面用，api() 给本机接口（MCP）用。

use crate::control::{self, AMPS, CABINETS, clean_name};
use crate::error::{Result, control as invalid};
use crate::preset::{self, MODEL_PARAMS};
use crate::worker::{Opener, Worker};
use crate::{ai, store};
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Mutex, OnceLock};

type Hook<T> = OnceLock<Box<dyn Fn() -> T + Send + Sync>>;

pub struct App {
    pub worker: Worker,
    /// 由窗口提供：选文件，以及把窗口带到前面。
    pub pick_files: Hook<Vec<PathBuf>>,
    pub show_window: Hook<()>,
    thinking: AtomicBool,
    /// 内置 AI 这一轮的调音过程
    turns: Mutex<Vec<ai::Turn>>,
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn cut(v: &Value, max: usize) -> String {
    text(v).chars().take(max).collect()
}

/// 音色名去掉 ★ 和出厂编号。
fn plain(name: &str) -> String {
    let name = name.strip_prefix("★ ").unwrap_or(name);
    let rest = name.trim_start_matches(|c: char| c.is_ascii_digit());
    let name = if rest.len() < name.len() { rest.strip_prefix(". ").unwrap_or(name) } else { name };
    name.to_lowercase()
}

impl App {
    pub fn new(opener: Opener) -> App {
        App { worker: Worker::new(opener), pick_files: OnceLock::new(), show_window: OnceLock::new(), thinking: false.into(), turns: Default::default() }
    }

    fn import(&self, paths: &[String], who: &str) -> (Vec<String>, Map<String, Value>) {
        let (mut names, mut failed) = (vec![], Map::new());
        for path in paths {
            match control::import_presets(path, &store::presets_dir()) {
                Ok(done) => {
                    names.extend(done.names.into_iter().map(|n| format!("★ {n}")));
                    failed.extend(done.failed);
                }
                Err(e) => drop(failed.insert(path.clone(), json!(e.to_string()))),
            }
        }
        if !names.is_empty() {
            self.worker.shared.emit(json!(["library", format!("{who}导入了 {} 个音色", names.len()), store::names()]));
        }
        (names, failed)
    }

    /// 本机接口。
    pub fn api(&self, method: &str, p: &Value) -> Result<Value> {
        match method {
            "status" => {
                let (state, message) = self.worker.shared.status();
                Ok(json!({"connected": state == "ok", "message": message, "max_master": *self.worker.shared.max_master.lock().unwrap()}))
            }
            "show" => {
                if let Some(show) = self.show_window.get() {
                    show();
                }
                Ok(json!({}))
            }
            "get_tone" => self.worker.call(|c| c.get()),
            "set_tone" => {
                let changes = p["changes"].as_object().cloned().unwrap_or_default();
                let (title, comment) = (cut(&p["title"], 80), cut(&p["comment"], 300));
                self.worker.call(move |c| c.set(&changes, &title, &comment))
            }
            "undo" => self.worker.call(|c| c.undo()),
            "list_presets" => {
                let query = text(&p["query"]).to_lowercase();
                let hit = |n: &String| query.split_whitespace().all(|w| n.to_lowercase().contains(w));
                Ok(json!({"presets": store::names().into_iter().filter(hit).collect::<Vec<_>>()}))
            }
            "load_preset" => {
                let (all, wanted) = (store::library(), text(&p["name"]).trim().to_lowercase());
                let exact: Vec<_> = all.iter().filter(|(n, _)| n.to_lowercase() == wanted).collect();
                let found = if exact.is_empty() { all.iter().filter(|(n, _)| plain(n) == wanted).collect() } else { exact };
                let [(name, path)] = found[..] else {
                    return invalid(format!("No single preset named {}. Call list_presets for exact names.", p["name"]));
                };
                let (preset, name, keep) = (preset::read(path)?, name.clone(), p["keep_master"] != false);
                control::check_preset(&preset)?;
                self.worker.call(move |c| c.load_for_agent(&preset, &name, keep))
            }
            "import_presets" => {
                let path = text(&p["path"]).to_string();
                let (names, failed) = self.import(&[path], "agent ");
                if names.is_empty() {
                    return invalid(format!("Nothing imported. {}", failed.iter().map(|(f, why)| format!("{f}: {}", text(why))).collect::<Vec<_>>().join(" ")));
                }
                let mut out = json!({"imported": names});
                if !failed.is_empty() {
                    out["failed"] = failed.into();
                }
                Ok(out)
            }
            "save_tone" => {
                let name = clean_name(text(&p["name"]))?;
                let path = store::presets_dir().join(format!("{name}.thrl6p"));
                if path.exists() && p["overwrite"] != true {
                    return invalid(format!("A saved tone named {name:?} already exists. Pick another name, or ask the user before passing overwrite=true."));
                }
                self.worker.call(move |c| c.save(path, &name))
            }
            _ => invalid(format!("Unknown method {method:?}.")),
        }
    }

    /// 界面（ui/app.js）调用的方法。出错时返回 {"error": ...}。
    pub fn ui(&self, method: &str, args: &[Value]) -> Value {
        self.ui_call(method, args).unwrap_or_else(|e| json!({"error": e.to_string()}))
    }

    fn ui_call(&self, method: &str, args: &[Value]) -> Result<Value> {
        let shared = &self.worker.shared;
        let arg = |i: usize| args.get(i).unwrap_or(&Value::Null);
        match method {
            "boot" => {
                let cursor = shared.cursor(); // 先记位置再取状态：宁可重复收到，也不漏掉
                let amps: Map<String, Value> = AMPS.iter().map(|(a, n)| (a.to_string(), json!(n))).collect();
                let models: Map<String, Value> = MODEL_PARAMS.iter().map(|(m, p)| (m.to_string(), json!(p))).collect();
                let (state, message) = shared.status();
                Ok(json!({"amps": amps, "cabs": CABINETS, "models": models, "presets": store::names(), "status": [state, message], "state": *shared.state.lock().unwrap(),
                          "card": *shared.card.lock().unwrap(), "limit": *shared.max_master.lock().unwrap(), "ai": ai::config(), "chat": self.chat(), "cursor": cursor}))
            }
            "poll" => Ok(json!(shared.events_since(arg(0).as_u64().unwrap_or(0) as usize))),
            "set_param" => {
                self.worker.set_param(text(arg(0)), text(arg(1)), arg(2).as_f64().unwrap_or(f64::NAN));
                Ok(Value::Null)
            }
            "model" => {
                let (unit, model) = (text(arg(0)).to_string(), text(arg(1)).to_string());
                self.worker.submit(move |c| c.model(&unit, &model))
            }
            "load" => {
                let (name, keep) = (text(arg(0)).to_string(), arg(1) != false);
                let Some((_, path)) = store::library().into_iter().find(|(n, _)| *n == name) else { return invalid("这个音色文件不见了") };
                let preset = preset::read(&path)?;
                control::check_preset(&preset)?;
                self.new_chat();
                self.worker.submit(move |c| c.load(&preset, &name, keep))
            }
            "restore" => {
                let Some(preset) = shared.original.lock().unwrap().clone() else { return invalid("还没连上音箱") };
                self.new_chat();
                self.worker.submit(move |c| c.load(&preset, "刚连接时的音色", false))
            }
            "undo" => {
                if !shared.can_undo.load(SeqCst) {
                    return invalid("AI 还没改过，没什么可撤销的");
                }
                if let Some(t) = self.turns.lock().unwrap().iter_mut().rfind(|t| !t.undone) {
                    t.undone = true;
                }
                self.worker.submit(|c| c.undo())
            }
            "save" => {
                let Ok(name) = clean_name(text(arg(0))) else { return invalid("起个名字吧") };
                let path = store::presets_dir().join(format!("{name}.thrl6p"));
                if path.exists() && arg(1) != true {
                    return Ok(json!({"exists": name}));
                }
                self.worker.submit(move |c| c.save(path, &name))
            }
            "import_files" => {
                let files = self.pick_files.get().map(|pick| pick()).unwrap_or_default();
                let (names, failed) = self.import(&files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(), "");
                Ok(json!({"imported": names, "failed": failed}))
            }
            "set_limit" => {
                let value = arg(0).as_f64().unwrap_or(store::DEFAULT_MAX_MASTER).clamp(0.0, 100.0);
                *shared.max_master.lock().unwrap() = value;
                store::save_setting("max_master", json!(value)).or_else(|e| invalid(format!("设置没存上：{e}")))?;
                Ok(Value::Null)
            }
            "ai" => {
                if self.thinking.swap(true, SeqCst) {
                    return invalid("上一单还没调完");
                }
                let result = self.make_tone(cut(arg(0), 500).trim());
                self.thinking.store(false, SeqCst);
                result
            }
            "ai_chat" => Ok(self.chat()),
            "ai_new" => {
                self.new_chat();
                Ok(self.chat())
            }
            "ai_save" => ai::configure(text(arg(0)), text(arg(1)), text(arg(2)), text(arg(3))),
            "ai_forget" => ai::forget_key(),
            _ => invalid(format!("Unknown method {method:?}.")),
        }
    }

    fn new_chat(&self) {
        self.turns.lock().unwrap().clear();
    }

    /// 正在改哪个音色；null 表示下一句会从头来。
    fn chat(&self) -> Value {
        self.turns.lock().unwrap().iter().rfind(|t| !t.undone).map_or(Value::Null, |t| json!(t.title))
    }

    /// 一句话变成音色：读当前音色，问 AI，再发给音箱。
    fn make_tone(&self, wish: &str) -> Result<Value> {
        if wish.is_empty() {
            return invalid("先写点什么");
        }
        if !self.worker.connected() {
            return invalid("还没连上音箱");
        }
        let current = self.worker.call(|c| c.get())?;
        let turns = self.turns.lock().unwrap().clone();
        let answer = ai::design(wish, &current["tone"], &turns)?;
        let changes = ai::changes(&answer);
        let title = Some(cut(&answer["title"], 80)).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| wish.chars().take(40).collect());
        let comment = cut(&answer["comment"], 300);
        let turn = ai::Turn { wish: wish.into(), title: title.clone(), comment: comment.clone(), tone: Value::Object(changes.clone()), undone: false };
        let done = self.worker.call(move |c| c.set(&changes, &title, &comment))?;
        let mut turns = self.turns.lock().unwrap();
        turns.push(turn);
        let extra = turns.len().saturating_sub(ai::MEMORY);
        turns.drain(..extra);
        Ok(json!({"warnings": done["warnings"], "not_accepted_by_amp": done["not_accepted_by_amp"]}))
    }
}
