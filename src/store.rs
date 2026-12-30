//! 本机文件：设置、接口口令、音色库、日志。都在用户目录的 .thr30ii 里，可用 THR_HOME 改位置。

use crate::control::thrl6p_files;
use serde_json::{Map, Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const DEFAULT_MAX_MASTER: f64 = 50.0;

pub fn home() -> PathBuf {
    let user = || std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default();
    std::env::var_os("THR_HOME").map(PathBuf::from).unwrap_or_else(|| user().join(".thr30ii"))
}

pub fn port(name: &str, default: u16) -> u16 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

pub fn presets_dir() -> PathBuf {
    home().join("我的音色")
}

pub fn settings() -> Map<String, Value> {
    let text = std::fs::read_to_string(home().join("settings.json")).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save_setting(key: &str, value: Value) -> std::io::Result<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap();
    let mut all = settings();
    all.insert(key.into(), value);
    std::fs::create_dir_all(home())?;
    std::fs::write(home().join("settings.json"), serde_json::to_string_pretty(&json!(all)).unwrap())
}

pub fn max_master() -> f64 {
    settings().get("max_master").and_then(Value::as_f64).filter(|v| (0.0..=100.0).contains(v)).unwrap_or(DEFAULT_MAX_MASTER)
}

/// 写入只有本人能读的文件。
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())
}

/// 本机接口的口令，挡住网页等无关程序。由调音程序生成，MCP 服务读取。
pub fn token(create: bool) -> Option<String> {
    let path = home().join("api_token.txt");
    if let Some(t) = std::fs::read_to_string(&path).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) {
        return Some(t);
    }
    if !create {
        return None;
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).ok()?;
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    write_private(&path, &token).ok()?;
    Some(token)
}

/// 删掉用户自己的音色。其实是挪到“删掉的音色”里，误删了还能找回来。
pub fn discard(path: &Path) -> std::io::Result<()> {
    let bin = home().join("删掉的音色");
    std::fs::create_dir_all(&bin)?;
    let filename = path.file_name().unwrap_or_default().to_string_lossy();
    let (name, suffix) = if let Some(stem) = filename.strip_suffix(".rig.json") {
        (stem, "rig.json")
    } else {
        (path.file_stem().and_then(|s| s.to_str()).unwrap_or_default(), "thrl6p")
    };
    let place = (1..).map(|i| bin.join(if i == 1 { format!("{name}.{suffix}") } else { format!("{name} ({i}).{suffix}") })).find(|p| !p.exists()).unwrap();
    std::fs::rename(path, place)
}

/// 用户音色（带 ★）在前，THR Remote 的出厂音色在后。
pub fn library() -> Vec<(String, PathBuf)> {
    let stem = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let configured = settings().get("thr_remote_dir").and_then(Value::as_str).map(PathBuf::from);
    let folders = std::env::var_os("THR_REMOTE_DIR").map(PathBuf::from).into_iter().chain(configured).chain(
        [r"C:\Program Files\Yamaha\THR Remote", r"C:\Program Files (x86)\Yamaha\THR Remote"].map(PathBuf::from));
    let factory = folders.map(|f| f.join("Factory Presets")).find(|f| f.is_dir()).map(|f| thrl6p_files(&f)).unwrap_or_default();
    let mine = thrl6p_files(&presets_dir()).into_iter().map(|p| (format!("★ {}", stem(&p)), p));
    mine.chain(factory.into_iter().map(|p| (stem(&p), p))).collect()
}

pub fn names() -> Vec<String> {
    library().into_iter().map(|(n, _)| n).collect()
}

static LOG: OnceLock<Mutex<std::fs::File>> = OnceLock::new();

pub fn open_log() {
    let _ = std::fs::create_dir_all(home());
    if let Ok(f) = std::fs::File::create(home().join("log.txt")) {
        let _ = LOG.set(Mutex::new(f));
    }
}

pub fn write_log(text: std::fmt::Arguments) {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let s = t.as_secs() % 86400;
    let line = format!("{:02}:{:02}:{:02}.{:03}Z {text}", s / 3600, s / 60 % 60, s % 60, t.subsec_millis());
    match LOG.get() {
        Some(f) => drop(writeln!(f.lock().unwrap(), "{line}")),
        None => eprintln!("{line}"),
    }
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::store::write_log(format_args!($($arg)*)) };
}
