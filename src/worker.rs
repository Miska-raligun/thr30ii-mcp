//! 独占音箱连接的后台线程。界面、本机接口和 AI 都通过 Worker 排队操作，结果经事件队列交给界面。

use crate::client::{Event, Midi, Thr};
use crate::control;
use crate::error::{Error, Result, control as invalid};
use crate::patch::Patch;
use crate::{preset, store};
use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

/// 参数一：程序要退出。参数二：别再找音箱了（退出，或关了连接开关）；已经连到一半时要连完再断，否则音箱会卡住。
pub type Opener = Box<dyn FnMut(&AtomicBool, &AtomicBool) -> Result<Box<dyn Midi>> + Send>;
type Job = Box<dyn FnOnce(&mut Core) -> Result<Value> + Send>;
struct Queued {
    job: Job,
    reply: Option<mpsc::Sender<Result<Value>>>,
    cancelled: Arc<AtomicBool>,
}

/// 各线程共用的状态。
pub struct Shared {
    pub(crate) companion: Mutex<crate::companion::Companion>,
    pub rack: Mutex<Value>,
    /// 已丢弃的旧事件数，和最近的事件。
    events: Mutex<(usize, VecDeque<Value>)>,
    arrived: Condvar,
    pending: Mutex<Vec<(String, String, f64)>>,
    status: Mutex<(&'static str, String)>,
    pub max_master: Mutex<f64>,
    pub stopping: AtomicBool,
    /// 不要连接：连接开关关着，或程序要退出。
    halt: AtomicBool,
    pub can_undo: AtomicBool,
    /// 页面刷新后要恢复的内容：刚连接时的音色、最近的状态、演出票。
    pub original: Mutex<Option<Value>>,
    pub state: Mutex<Value>,
    pub card: Mutex<Value>,
}

impl Shared {
    pub fn emit(&self, event: Value) {
        let mut log = self.events.lock().unwrap();
        log.1.push_back(event);
        if log.1.len() > 500 {
            log.1.pop_front();
            log.0 += 1;
        }
        self.arrived.notify_all();
    }

    /// 到目前为止的事件总数，页面从这里开始往后取。
    pub fn cursor(&self) -> usize {
        let log = self.events.lock().unwrap();
        log.0 + log.1.len()
    }

    /// 取 since 之后的事件和新的位置；没有新事件时最多等 0.25 秒。每个页面各记自己的位置，互不影响。
    pub fn events_since(&self, since: usize) -> (usize, Vec<Value>) {
        let log = self.events.lock().unwrap();
        let (log, _) = self.arrived.wait_timeout_while(log, Duration::from_millis(250), |l| l.0 + l.1.len() <= since).unwrap();
        let end = log.0 + log.1.len();
        (end, log.1.iter().skip(since.saturating_sub(log.0)).cloned().collect())
    }

    pub fn status(&self) -> (&'static str, String) {
        self.status.lock().unwrap().clone()
    }

    fn set_status(&self, state: &'static str, text: String) {
        *self.status.lock().unwrap() = (state, text.clone());
        self.emit(json!(["status", state, text]));
    }

    fn show_card(&self, title: &str, comment: &str) {
        *self.card.lock().unwrap() = json!([title, comment]);
        self.emit(json!(["card", title, comment]));
    }
}

pub struct Worker {
    pub shared: Arc<Shared>,
    jobs: Mutex<mpsc::Sender<Queued>>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    start: Mutex<Option<(Opener, mpsc::Receiver<Queued>)>>,
}

impl Worker {
    pub fn new(opener: Opener) -> Worker {
        let (tx, rx) = mpsc::channel();
        let shared = Shared {
            companion: Mutex::new(crate::companion::Companion::new()),
            rack: Mutex::new(crate::guitar::load()),
            events: Default::default(), arrived: Condvar::new(), pending: Default::default(), status: Mutex::new(("busy", "正在启动".into())),
            max_master: Mutex::new(store::max_master()), stopping: false.into(), halt: (store::settings().get("connect") != Some(&json!(true))).into(), can_undo: false.into(), original: Default::default(),
            state: Mutex::new(Value::Null), card: Mutex::new(json!(["", ""])),
        };
        Worker { shared: Arc::new(shared), jobs: Mutex::new(tx), thread: Mutex::new(None), start: Mutex::new(Some((opener, rx))) }
    }

    pub fn start(&self) {
        if let Some((opener, jobs)) = self.start.lock().unwrap().take() {
            let shared = self.shared.clone();
            *self.thread.lock().unwrap() = Some(std::thread::spawn(move || run(shared, opener, jobs)));
        }
    }

    /// 正常断开音箱后返回。连到一半就退出的话，音箱会卡住，要重启才能再连。
    pub fn stop(&self) {
        self.shared.stopping.store(true, SeqCst);
        self.shared.halt.store(true, SeqCst);
        let thread = self.thread.lock().unwrap().take();
        if let Some(t) = thread {
            let end = Instant::now() + Duration::from_secs(20);
            while !t.is_finished() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        self.shared.companion.lock().unwrap().end("exit");
    }

    /// 连接开关。记住选择，下次打开程序时照旧。
    pub fn switch(&self, on: bool) -> std::io::Result<()> {
        self.shared.halt.store(!on || self.shared.stopping.load(SeqCst), SeqCst);
        if !on && self.shared.status().0 != "idle" {
            self.shared.set_status("busy", "正在断开…".into());
        }
        self.shared.emit(json!(["connect", on]));
        store::save_setting("connect", json!(on))
    }

    pub fn wanted(&self) -> bool {
        !self.shared.halt.load(SeqCst)
    }

    /// 没连上时给用户的提示。
    pub fn offline(&self) -> &'static str {
        if self.wanted() { "还没连上音箱" } else { "先打开音箱上的“连接”开关" }
    }

    pub fn connected(&self) -> bool {
        self.shared.status().0 == "ok"
    }

    /// 拖动旋钮：同一参数只发最新的值。
    pub fn set_param(&self, unit: &str, param: &str, value: f64) {
        if self.connected() && value.is_finite() {
            let mut pending = self.shared.pending.lock().unwrap();
            pending.retain(|(u, p, _)| (u.as_str(), p.as_str()) != (unit, param));
            pending.push((unit.into(), param.into(), value));
        }
    }

    fn queue(&self, job: Job, reply: Option<mpsc::Sender<Result<Value>>>) -> Arc<AtomicBool> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let _ = self.jobs.lock().unwrap().send(Queued { job, reply, cancelled: cancelled.clone() });
        cancelled
    }

    /// 界面用：排队执行，结果和错误都通过事件告诉界面。
    pub fn submit(&self, job: impl FnOnce(&mut Core) -> Result<Value> + Send + 'static) -> Result<Value> {
        if !self.connected() {
            return invalid(self.offline());
        }
        self.queue(Box::new(job), None);
        Ok(json!({}))
    }

    /// 接口和 AI 用：执行并等待结果。
    pub fn call(&self, job: impl FnOnce(&mut Core) -> Result<Value> + Send + 'static) -> Result<Value> {
        let (state, text) = self.shared.status();
        if state != "ok" {
            return invalid(format!("The amp isn't connected: {text}"));
        }
        let (tx, rx) = mpsc::channel();
        let cancelled = self.queue(Box::new(job), Some(tx));
        rx.recv_timeout(Duration::from_secs(50)).unwrap_or_else(|_| {
            cancelled.store(true, SeqCst);
            invalid("The amp took too long to answer.")
        })
    }
}

fn run(shared: Arc<Shared>, mut opener: Opener, jobs: mpsc::Receiver<Queued>) {
    let stopping = || shared.stopping.load(SeqCst);
    let halted = || shared.halt.load(SeqCst);
    let mut history = vec![];
    while !stopping() {
        if halted() {
            if shared.status().0 != "idle" {
                shared.set_status("idle", "没有连接。打开开关，再找音箱".into());
            }
            refuse(&jobs);
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        if shared.status().0 != "busy" || shared.state.lock().unwrap().is_null() {
            shared.set_status("busy", "正在用蓝牙查找音箱…".into());
        }
        let connected = opener(&shared.stopping, &shared.halt).and_then(|midi| if halted() { invalid("switched off") } else { Thr::connect(midi) }).and_then(|thr| {
            let mut core = Core { thr, shared: shared.clone(), history: std::mem::take(&mut history), refresh_at: None };
            core.refresh()?;
            Ok(core)
        });
        let mut core = match connected {
            Ok(core) => core,
            Err(e) => {
                if halted() {
                    continue;
                }
                crate::log!("connect failed: {e}");
                let text = if matches!(e, Error::Timeout) { "音箱没有回应。请把音箱关机再开机后重试。".into() } else { e.to_string() };
                shared.set_status("off", text);
                refuse(&jobs);
                std::thread::sleep(Duration::from_millis(300)); // 尽量不间断地扫描，免得错过音箱的广播
                continue;
            }
        };
        shared.pending.lock().unwrap().clear();
        if halted() {
            history = core.history;
            continue;
        }
        let guitar = shared.rack.lock().unwrap()["active"].clone();
        shared.companion.lock().unwrap().begin(guitar);
        shared.emit(json!(["practice_boundary",shared.companion.lock().unwrap().status()]));
        shared.set_status("ok", format!("已通过蓝牙连接 · 固件 {}", core.thr.firmware_text()));
        while !halted() {
            if let Err(e) = core.step(&jobs) {
                crate::log!("{e}");
                if matches!(e, Error::Link(_)) || !core.thr.alive() || core.thr.missed >= 2 {
                    shared.set_status("off", "连接断开，正在重连…".into());
                    refuse(&jobs);
                    break;
                }
                shared.emit(json!(["error", e.to_string()]));
            }
        }
        let reason = if stopping() { "exit" } else if halted() { "disconnect" } else { "lost" };
        shared.companion.lock().unwrap().end(reason);
        shared.emit(json!(["practice_boundary",shared.companion.lock().unwrap().status()]));
        history = core.history; // 断线重连后仍可撤销
    }
}

fn refuse(jobs: &mpsc::Receiver<Queued>) {
    while let Ok(q) = jobs.try_recv() {
        if let Some(reply) = q.reply {
            let _ = reply.send(invalid("The amp disconnected."));
        }
    }
}

/// 持有连接的一方，只在后台线程里使用。
pub struct Core {
    thr: Thr,
    shared: Arc<Shared>,
    history: Vec<(Value, Value)>, // 每次换音色或由 AI 改动前的音色，供撤销
    refresh_at: Option<Instant>,
}

impl Core {
    fn step(&mut self, jobs: &mpsc::Receiver<Queued>) -> Result<()> {
        let pending = std::mem::take(&mut *self.shared.pending.lock().unwrap());
        for (unit, param, value) in pending {
            if !self.thr.set_param(&unit, &param, value)? {
                self.shared.emit(json!(["error", format!("音箱没有接受 {param} 的改动")]));
            }
        }
        if let Ok(q) = jobs.try_recv() {
            if !q.cancelled.load(SeqCst) {
                let result = (q.job)(self);
                self.shared.can_undo.store(!self.history.is_empty(), SeqCst);
                match q.reply {
                    None => drop(result?),
                    Some(reply) => {
                        let broken = result.as_ref().err().filter(|e| !matches!(e, Error::Control(_))).cloned();
                        let _ = reply.send(result.map_err(|e| match e {
                            Error::Control(_) => e,
                            e => Error::Control(format!("The amp didn't complete the change: {e}")),
                        }));
                        if let Some(e) = broken {
                            return Err(e);
                        }
                    }
                }
            }
        }
        for event in self.thr.poll_events(Duration::from_millis(40)) {
            match event {
                Event::Reload => self.refresh_at = Some(Instant::now() + Duration::from_millis(300)),
                Event::Param { unit, param, value } => self.shared.emit(json!(["param", unit, param, value])),
            }
        }
        if self.refresh_at.is_some_and(|t| Instant::now() >= t) {
            self.refresh()?;
        }
        if self.thr.alive() { Ok(()) } else { Err(Error::Link("link lost".into())) }
    }

    fn preset_of(&self, patch: &Patch, name: &str) -> Value {
        preset::from_patch(patch, name, self.thr.firmware)
    }

    fn refresh(&mut self) -> Result<(Value, Map<String, Value>)> {
        self.refresh_at = None;
        let patch = self.thr.read_tone()?;
        let mut volumes = Map::new();
        for name in ["GuitarVolume", "AudioVolume"] {
            match self.thr.get_global(name) {
                Ok(v) => drop(volumes.insert(name.into(), json!(v))),
                Err(Error::Link(e)) => return Err(Error::Link(e)),
                Err(_) => {}
            }
        }
        let preset = self.preset_of(&patch, "当前音色");
        self.shared.original.lock().unwrap().get_or_insert_with(|| preset.clone());
        *self.shared.state.lock().unwrap() = json!([preset::tone(&preset), volumes]);
        self.shared.emit(json!(["state", preset::tone(&preset), volumes]));
        Ok((preset, volumes))
    }

    /// 从音箱读回实际音色，作为答复。
    fn report(&mut self, warnings: Vec<String>, rejected: Vec<String>) -> Result<Value> {
        let (preset, volumes) = self.refresh()?;
        let volume = |k: &str| volumes.get(k).and_then(Value::as_f64).map(|v| (v * 100.0).round());
        let mut answer = json!({"tone": control::describe(&preset), "speaker_volumes": {"guitar": volume("GuitarVolume"), "audio": volume("AudioVolume")}});
        if !warnings.is_empty() {
            answer["warnings"] = json!(warnings);
        }
        if !rejected.is_empty() {
            answer["not_accepted_by_amp"] = json!(rejected);
        }
        Ok(answer)
    }

    fn snapshot(&mut self) -> Result<(Patch, Value)> {
        let patch = self.thr.read_tone()?;
        let preset = self.preset_of(&patch, "改动前");
        Ok((patch, preset))
    }

    fn remember(&mut self, preset: Value) {
        let rack = self.shared.rack.lock().unwrap();
        self.history.push((preset, json!({"id":rack["active"],"pending":rack["pending"]})));
        if self.history.len() > 30 {
            self.history.remove(0);
        }
    }

    fn limit(&self) -> f64 {
        *self.shared.max_master.lock().unwrap()
    }

    pub fn get(&mut self) -> Result<Value> {
        self.report(vec![], vec![])
    }

    pub fn set(&mut self, changes: &Map<String, Value>, title: &str, comment: &str) -> Result<Value> {
        let (patch, before) = self.snapshot()?;
        let (preset, warnings) = control::merge(&before, changes, self.limit())?;
        self.remember(before);
        let rejected = control::send(&mut self.thr, &preset, &patch, None)?;
        let answer = self.report(warnings, rejected)?;
        self.shared.show_card(if title.is_empty() { "agent 特调" } else { title }, comment);
        Ok(answer)
    }

    pub fn load_for_agent(&mut self, preset: &Value, name: &str, keep_master: bool) -> Result<Value> {
        let (patch, before) = self.snapshot()?;
        let (limit, mut warnings) = (self.limit(), vec![]);
        let mut master = preset::master(if keep_master { &before } else { preset });
        if master * 100.0 > limit {
            master = limit / 100.0;
            warnings.push(format!("Master limited to {limit}: the user set this limit in the app."));
        }
        self.remember(before);
        let rejected = control::send(&mut self.thr, preset, &patch, Some(master))?;
        let answer = self.report(warnings, rejected)?;
        self.shared.show_card(name, "agent 从音色库里挑的");
        Ok(answer)
    }

    pub fn undo(&mut self) -> Result<Value> {
        let Some((preset, rig)) = self.history.last().cloned() else { return invalid("Nothing to undo.") };
        let (patch, now) = self.snapshot()?;
        let (wanted, allowed, mut warnings) = (preset::master(&preset), (self.limit() / 100.0).max(preset::master(&now)), vec![]);
        if wanted > allowed {
            warnings.push(format!("Master kept at {:.0}, within the user's limit, instead of {:.0}.", allowed * 100.0, wanted * 100.0));
        }
        let rejected = control::send(&mut self.thr, &preset, &patch, Some(wanted.min(allowed)))?;
        self.history.pop();
        self.shared.guitar("restore", &rig)?;
        let answer = self.report(warnings, rejected)?;
        self.shared.show_card("", "");
        self.shared.emit(json!(["note", "撤销了一步"]));
        Ok(answer)
    }

    /// 界面里换型号。换箱头会把旋钮、箱体和噪声门重置，这里按原样还原，避免音量突变。
    pub fn model(&mut self, unit: &str, model: &str) -> Result<Value> {
        let (patch, mut preset) = self.snapshot()?;
        let group = if unit == "Amp" { "THRGroupAmp" } else { preset::FX.iter().find(|(_, u)| *u == unit).map_or("", |(g, _)| g) };
        let tone = &mut preset["data"]["tone"];
        if tone[group].is_null() {
            return invalid("没有这个效果器");
        }
        if unit == "Amp" {
            tone[group]["@asset"] = json!(model);
        } else {
            let old = tone[group].clone();
            tone[group] = json!({"@asset": model, "@enabled": old["@enabled"], "@wetDry": old["@wetDry"]});
        }
        control::check_preset(&preset)?;
        if !control::send(&mut self.thr, &preset, &patch, None)?.is_empty() {
            self.shared.emit(json!(["error", "音箱没有接受这个型号"]));
        }
        self.refresh()?;
        Ok(Value::Null)
    }

    pub fn load_file(&mut self, preset: &Value, name: &str, keep: bool, path: PathBuf, agent: bool) -> Result<Value> {
        let result = if agent { self.load_for_agent(preset, name, keep)? } else { self.load(preset, name, keep)? };
        self.shared.recall_rig(&path);
        Ok(result)
    }

    pub fn load(&mut self, preset: &Value, name: &str, keep_master: bool) -> Result<Value> {
        let (patch, before) = self.snapshot()?;
        let hold = keep_master.then(|| preset::master(&before));
        self.remember(before);
        let skipped = control::send(&mut self.thr, preset, &patch, hold)?;
        self.refresh()?;
        *self.shared.card.lock().unwrap() = json!([name, ""]);
        self.shared.emit(json!(["loaded", name, skipped]));
        Ok(Value::Null)
    }

    pub fn save(&mut self, path: PathBuf, name: &str) -> Result<Value> {
        let patch = self.thr.read_tone()?;
        preset::write(&self.preset_of(&patch, name), &path)?;
        self.shared.save_rig(&path);
        self.shared.emit(json!(["saved", name, store::names()]));
        Ok(json!({"saved": name, "file": path.display().to_string()}))
    }
}
