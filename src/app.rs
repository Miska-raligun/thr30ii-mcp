//! 调音程序的各项操作：ui() 给界面用，api() 给本机接口（MCP）用。

use crate::control::{self, AMPS, CABINETS, clean_name};
use crate::error::{Result, control as invalid};
use crate::preset::{self, MODEL_PARAMS};
use crate::worker::{Opener, Worker};
use crate::score::{self, Score};
use crate::{ai, store};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

type Hook<T> = OnceLock<Box<dyn Fn() -> T + Send + Sync>>;

pub struct App {
    pub updates: OnceLock<crate::update::Updates>,
    pub worker: Worker,
    /// 由窗口提供：选文件，以及把窗口带到前面。
    pub pick_files: Hook<Vec<PathBuf>>,
    pub pick_folder: Hook<Option<PathBuf>>,
    pub show_window: Hook<()>,
    /// 正在练的谱和选中的音色。following 表示这个平台能识别看谱软件。
    score: Mutex<Option<(Score, Option<usize>)>>,
    following: AtomicBool,
    /// 等音箱连上后要换上的音色。
    waiting: Mutex<Option<usize>>,
    /// 谱是在程序里打开的，不受 Guitar Pro 有没有开着影响。
    inside: AtomicBool,
    /// 谱架上的谱，按 scores 返回的顺序。
    books: Mutex<Vec<PathBuf>>,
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
        App { updates: OnceLock::new(), worker: Worker::new(opener), pick_files: OnceLock::new(), pick_folder: OnceLock::new(), show_window: OnceLock::new(), score: Mutex::new(None),
              following: false.into(), waiting: Mutex::new(None), inside: false.into(), books: Default::default(), thinking: false.into(), turns: Default::default() }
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
            "companion_ping" => self.worker.shared.companion.lock().unwrap().ping(),
            "companion_say" => {
                let event = self.worker.shared.companion.lock().unwrap().reply(p)?;
                self.worker.shared.emit(event);
                Ok(json!({"queued":true,"target":"THR window only","next":"Return the same short message as your final reply for Kagura delivery."}))
            }
            "list_guitars" | "get_guitar" | "get_guitar_options" | "select_guitar" | "set_guitar" | "suggest_guitar_settings" => self.worker.shared.guitar(method, p),
            "get_rig" => {
                let tone = if self.worker.connected() { self.worker.call(|c| c.get())? } else { Value::Null };
                Ok(json!({"amp":tone, "instrument":self.worker.shared.guitar("get_guitar", p)?}))
            }
            "status" => {
                let (state, message) = self.worker.shared.status();
                Ok(json!({"connected": state == "ok", "guitar_id": self.worker.shared.rack.lock().unwrap()["active"], "message": message, "max_master": *self.worker.shared.max_master.lock().unwrap()}))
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
                let mut rigs = Map::new();
                let mut names = Vec::new();
                for (name,path) in store::library().into_iter().filter(|(n,_)| hit(n)) {
                    if name.starts_with("★ ") {
                        if let Some(v) = crate::guitar::sidecar(&path) {
                            rigs.insert(name.clone(), json!({"id":v["guitar"]["id"], "position":v["guitar"]["current"]["position"]}));
                        }
                    }
                    names.push(name);
                }
                let mut reply = json!({"presets":names});
                if !rigs.is_empty() { reply["rigs"] = rigs.into(); }
                Ok(reply)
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
                let file = path.to_path_buf();
                self.worker.call(move |c| c.load_file(&preset, &name, keep, file, true))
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
            "companion_pref" => shared.companion.lock().unwrap().configure(text(arg(0)),arg(1)),
            "companion_link" => Ok(shared.companion.lock().unwrap().link()),
            "companion_call" => self.worker.shared.companion.lock().unwrap().manual(),
            "practice_sample" => self.worker.shared.companion.lock().unwrap().sample(arg(0)),
            "companion_status" => Ok(self.worker.shared.companion.lock().unwrap().status()),
            "profile" | "outfit" | "select_guitar" | "set_guitar" | "dismiss" => {
                shared.guitar(method, arg(0))?;
                shared.guitar("rack", &Value::Null)
            }
            "update_check" | "update_install" => {
                let Some(updates) = self.updates.get() else { return invalid("请使用桌面版更新") };
                updates.request(method, arg(0)).or_else(|e| invalid(e.to_string()))
            }
            "boot" => {
                let cursor = shared.cursor(); // 先记位置再取状态：宁可重复收到，也不漏掉
                let amps: Map<String, Value> = AMPS.iter().map(|(a, n)| (a.to_string(), json!(n))).collect();
                let models: Map<String, Value> = MODEL_PARAMS.iter().map(|(m, p)| (m.to_string(), json!(p))).collect();
                let (state, message) = shared.status();
                let rack = shared.guitar("rack", &Value::Null)?;
                Ok(json!({"companion":self.worker.shared.companion.lock().unwrap().status(), "version":crate::update::VERSION,"desktop":self.updates.get().is_some(),"rack": rack, "amps": amps, "cabs": CABINETS, "models": models, "presets": store::names(), "status": [state, message], "state": *shared.state.lock().unwrap(),
                          "card": *shared.card.lock().unwrap(), "limit": *shared.max_master.lock().unwrap(), "ai": ai::config(), "chat": self.chat(), "follow": self.follow_config(), "score": self.score_view(), "connect": self.worker.wanted(), "cursor": cursor}))
            }
            "poll" => Ok(json!(shared.events_since(arg(0).as_u64().unwrap_or(0) as usize))),
            "connect" => {
                self.worker.switch(arg(0) == true).or_else(|e| invalid(format!("设置没存上：{e}")))?;
                Ok(Value::Null)
            }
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
                self.worker.submit(move |c| c.load_file(&preset, &name, keep, path, false))
            }
            "restore" => {
                let Some(preset) = shared.original.lock().unwrap().clone() else { return invalid(self.worker.offline()) };
                self.new_chat();
                self.worker.submit(move |c| c.load(&preset, "刚连接时的音色", false))
            }
            "undo" => {
                if !shared.can_undo.load(SeqCst) {
                    return invalid("没什么可撤销的");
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
            // 参数是音色库里的名字，或者正在练的谱的第几个音色。只能删自己存的
            "delete" => {
                let path = match arg(0).as_u64() {
                    Some(i) => self.score.lock().unwrap().as_ref().and_then(|(s, _)| Some(s.tones.get(i as usize)?.path.clone())),
                    None => store::library().into_iter().find(|(n, _)| n == text(arg(0))).map(|(_, p)| p),
                };
                let Some(path) = path.filter(|p| p.parent() == Some(store::presets_dir().as_path())) else { return invalid("只能删自己存的音色") };
                store::discard(&path).or_else(|e| invalid(format!("没删掉：{e}")))?;
                let sidecar = path.with_extension("rig.json");
                if crate::guitar::sidecar(&path).is_some() { let _ = store::discard(&sidecar); }
                if let Some((score, now)) = self.score.lock().unwrap().as_mut() {
                    if let Some(i) = score.tones.iter().position(|t| t.path == path) {
                        score.tones.remove(i);
                        *now = now.filter(|n| *n != i).map(|n| if n > i { n - 1 } else { n });
                    }
                }
                let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                shared.emit(json!(["library", format!("删掉了：{name}"), store::names()]));
                shared.emit(json!(["score", self.score_view()]));
                Ok(Value::Null)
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
                let result = self.make_tone(cut(arg(0), 500).trim(), arg(1) == true);
                self.thinking.store(false, SeqCst);
                result
            }
            "follow" => {
                store::save_setting("follow_scores", json!(arg(0) == true)).or_else(|e| invalid(format!("设置没存上：{e}")))?;
                Ok(self.follow_config())
            }
            "pick_scores" => {
                if let Some(folder) = self.pick_folder.get().and_then(|pick| pick()) {
                    for (key, value) in [("scores_dir", json!(folder)), ("follow_scores", json!(true))] {
                        store::save_setting(key, value).or_else(|e| invalid(format!("设置没存上：{e}")))?;
                    }
                }
                Ok(self.follow_config())
            }
            "scores" => {
                let folder = store::settings().get("scores_dir").and_then(Value::as_str).map(PathBuf::from);
                let books = folder.as_ref().map(|f| score::books(f)).unwrap_or_default();
                let list: Vec<_> = books.iter().map(|b| {
                    let place = b.path.parent().and_then(|p| p.strip_prefix(folder.as_ref()?).ok()).unwrap_or(Path::new(""));
                    json!({"name": b.path.file_name().unwrap_or_default().to_string_lossy(), "place": place.to_string_lossy(), "tones": b.has_tones, "locked": b.locked})
                }).collect();
                *self.books.lock().unwrap() = books.into_iter().map(|b| b.path).collect();
                Ok(json!({"folder": folder, "scores": list}))
            }
            "open_score" => {
                let Some(path) = self.book(arg(0).as_u64().unwrap_or(u64::MAX) as usize) else { return invalid("谱架变了，重新选一次") };
                if arg(1) == true {
                    return if score::open_outside(&path) { Ok(json!({})) } else { invalid("没能打开。这份谱要用 Guitar Pro 看") };
                }
                let folder = store::settings().get("scores_dir").and_then(Value::as_str).map(PathBuf::from).unwrap_or_default();
                self.inside.store(true, SeqCst);
                self.turn_page(Some(score::at(&folder, &store::presets_dir(), &path)));
                Ok(json!({}))
            }
            "close_score" => {
                if self.inside.swap(false, SeqCst) {
                    self.turn_page(None);
                }
                Ok(Value::Null)
            }
            "score_tone" => {
                let i = arg(0).as_u64().unwrap_or(u64::MAX) as usize;
                let (title, path) = {
                    let now = self.score.lock().unwrap();
                    let Some((score, tone)) = now.as_ref().and_then(|(s, _)| Some((s, s.tones.get(i)?))) else { return invalid("谱已经换了") };
                    (score.title.clone(), tone.path.clone())
                };
                self.load_file(&path)?;
                Self::prefer(&title, &path);
                self.choose(i);
                Ok(Value::Null)
            }
            // 把音箱现在的音色存给正在练的谱，下次打开就用它
            "score_save" => {
                let title = text(arg(0)).to_string();
                if self.score.lock().unwrap().as_ref().is_none_or(|(s, _)| s.title != title) {
                    return invalid("谱已经换了，没有保存");
                }
                if title.contains(['/', '\\']) {
                    return invalid("这个谱名没法当文件名");
                }
                let path = store::presets_dir().join(format!("{title}.thrl6p"));
                if path.exists() && arg(1) != true {
                    return Ok(json!({"exists": title}));
                }
                let (file, name) = (path.clone(), title.clone());
                self.worker.call(move |c| c.save(file, &name))?;
                if let Some((score, now)) = self.score.lock().unwrap().as_mut().filter(|(s, _)| s.title == title) {
                    score.tones.retain(|t| t.path != path);
                    score.tones.insert(0, score::Tone { label: score::MINE.into(), path: path.clone() });
                    *now = Some(0);
                }
                Self::prefer(&title, &path);
                self.worker.shared.emit(json!(["score", self.score_view()]));
                Ok(json!({}))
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

    /// 记住这份谱用哪个音色，下次打开直接用它。
    fn prefer(title: &str, path: &Path) {
        let mut chosen = store::settings().get("score_tones").and_then(Value::as_object).cloned().unwrap_or_default();
        chosen.insert(title.into(), json!(path));
        let _ = store::save_setting("score_tones", chosen.into());
    }

    fn follow_config(&self) -> Value {
        let s = store::settings();
        json!({"supported": self.following.load(SeqCst), "on": s.get("follow_scores") == Some(&json!(true)), "folder": s.get("scores_dir")})
    }

    fn book(&self, i: usize) -> Option<PathBuf> {
        self.books.lock().unwrap().get(i).cloned()
    }

    pub fn score_bytes(&self, i: usize) -> Option<Vec<u8>> {
        std::fs::read(self.book(i)?).ok()
    }

    fn score_view(&self) -> Value {
        self.score.lock().unwrap().as_ref().map_or(Value::Null, |(s, now)| {
            json!({"title": s.title, "now": now, "tones": s.tones.iter().map(|t| &t.label).collect::<Vec<_>>()})
        })
    }

    fn set_score(&self, score: Option<(Score, Option<usize>)>) {
        *self.score.lock().unwrap() = score;
        self.worker.shared.emit(json!(["score", self.score_view()]));
    }

    fn choose(&self, i: usize) {
        if let Some((_, now)) = self.score.lock().unwrap().as_mut() {
            *now = Some(i);
        }
        self.worker.shared.emit(json!(["score", self.score_view()]));
    }

    /// 换上谱旁边的音色。主音量总是保持不变：下载来的音色音量高低不一。
    fn load_file(&self, path: &Path) -> Result<()> {
        let preset = preset::read(path)?;
        control::check_preset(&preset)?;
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let file = path.to_path_buf();
        self.worker.submit(move |c| c.load_file(&preset, &name, true, file, false))?;
        self.new_chat();
        Ok(())
    }

    /// 盯着看谱软件，换了谱就换音色。titles 返回它现在的窗口标题，supported 表示这个平台认得出。
    pub fn follow_scores(self: &Arc<App>, supported: bool, titles: impl Fn() -> Vec<String> + Send + 'static) {
        self.following.store(supported, SeqCst);
        let app = self.clone();
        std::thread::spawn(move || {
            let (mut before, mut done) = (vec![], None);
            while !app.worker.shared.stopping.load(SeqCst) {
                std::thread::sleep(Duration::from_millis(500));
                let config = app.follow_config();
                let folder = config["folder"].as_str().filter(|_| config["on"] == true).map(str::to_string);
                let now = (folder, titles());
                let steady = std::mem::replace(&mut before, vec![now.clone()]) == [now.clone()];
                // 停稳了再找，快速切换标签时不会来回换
                if steady && done.as_ref() != Some(&now) {
                    let found = now.0.as_ref().and_then(|f| score::find(Path::new(f), &store::presets_dir(), &now.1));
                    if found.is_some() {
                        app.inside.store(false, SeqCst);
                    }
                    if !app.inside.load(SeqCst) {
                        app.turn_page(found);
                    }
                    done = Some(now);
                }
                if !app.worker.connected() || app.thinking.load(SeqCst) {
                    continue;
                }
                let next = app.waiting.lock().unwrap().take();
                if let Some(i) = next {
                    let path = app.score.lock().unwrap().as_ref().and_then(|(s, _)| Some(s.tones.get(i)?.path.clone()));
                    match path.map(|p| app.load_file(&p)) {
                        Some(Ok(())) => app.choose(i),
                        Some(Err(e)) => app.worker.shared.emit(json!(["note", format!("这首谱的音色换不上：{e}")])),
                        None => {}
                    }
                }
            }
        });
    }

    /// 谱变了：更新界面，记下要换上的音色。同一首歌的不同版本之间切换时不动音色。
    fn turn_page(&self, found: Option<Score>) {
        let old = self.score.lock().unwrap().clone();
        let Some(new) = found else {
            if old.is_some() {
                self.set_score(None);
            }
            *self.waiting.lock().unwrap() = None;
            return;
        };
        if let Some((score, now)) = &old && (score.tones == new.tones && !new.tones.is_empty() || *score == new) {
            if score.title != new.title {
                self.set_score(Some((new, *now)));
            }
            return;
        }
        let chosen = store::settings().get("score_tones").and_then(|c| c.get(&new.title)).and_then(Value::as_str).map(PathBuf::from);
        let pick = new.tones.iter().position(|t| Some(&t.path) == chosen.as_ref()).or((!new.tones.is_empty()).then_some(0));
        self.set_score(Some((new, None)));
        *self.waiting.lock().unwrap() = pick;
    }

    fn new_chat(&self) {
        self.turns.lock().unwrap().clear();
    }

    /// 正在改哪个音色；null 表示下一句会从头来。
    fn chat(&self) -> Value {
        self.turns.lock().unwrap().iter().rfind(|t| !t.undone).map_or(Value::Null, |t| json!(t.title))
    }

    /// 一句话变成音色：读当前音色，问 AI，再发给音箱。
    fn make_tone(&self, wish: &str, song: bool) -> Result<Value> {
        if wish.is_empty() {
            return invalid("先写点什么");
        }
        if !self.worker.connected() {
            return invalid(self.worker.offline());
        }
        let current = self.worker.call(|c| c.get())?;
        let turns = self.turns.lock().unwrap().clone();
        let fresh = turns.is_empty() && (song || !ai::is_tweak(wish));
        let rig = self.worker.shared.guitar("get_guitar", &Value::Null)?;
        let answer = ai::design_for_guitar(wish, &current["tone"], &turns, fresh, &rig["guitar"])?;
        if self.worker.shared.guitar("get_guitar", &Value::Null)?["revision"] != rig["revision"] {
            return invalid("吉他设置变了，请重新调音");
        }
        let changes = ai::changes(&answer, &current["tone"], fresh || answer["new"] == true);
        let title = Some(cut(&answer["title"], 80)).filter(|t| !t.trim().is_empty()).or_else(|| turns.last().map(|t| t.title.clone())).unwrap_or_else(|| wish.chars().take(40).collect());
        let comment = cut(&answer["comment"], 300);
        let turn = ai::Turn { wish: wish.into(), title: title.clone(), comment: comment.clone(), tone: Value::Object(changes.clone()), undone: false };
        let done = self.worker.call(move |c| c.set(&changes, &title, &comment))?;
        if answer["guitar"].is_object() && !rig["guitar"].is_null() {
            let suggestion = json!({"id":rig["guitar"]["id"],"revision":rig["revision"],"settings":answer["guitar"]});
            if self.worker.shared.guitar("suggest_guitar_settings", &suggestion).is_err() {
                self.worker.shared.emit(json!(["note","已调音箱，忽略了不适用的吉他建议"]));
            }
        } else if fresh {
            let _ = self.worker.shared.guitar("dismiss", &json!({"revision":rig["revision"]}));
        }
        let mut turns = self.turns.lock().unwrap();
        turns.push(turn);
        let extra = turns.len().saturating_sub(ai::MEMORY);
        turns.drain(..extra);
        Ok(json!({"warnings": done["warnings"], "not_accepted_by_amp": done["not_accepted_by_amp"]}))
    }
}
