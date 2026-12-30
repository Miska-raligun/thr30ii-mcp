//! Stable GitHub releases only. No URL, file name or executable payload supplied by the UI.
use flate2::read::ZlibDecoder;
use semver::Version;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::{Read, Write}, path::{Path, PathBuf}, sync::Mutex, time::Duration};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const LIMIT: usize = 96 * 1024 * 1024;
const API: &str = "https://api.github.com/repos/Miska-raligun/thr30ii-mcp/releases/latest";
const DOWNLOAD: &str = "https://github.com/Miska-raligun/thr30ii-mcp/releases/download";
pub const VERSION: &str = match option_env!("THR_RELEASE") {
    Some(v) => v,
    None => concat!("v", env!("CARGO_PKG_VERSION")),
};

fn hash(data: &[u8]) -> String { Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect() }

fn platform() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows","x86_64") => Ok("windows-x64"),
        ("linux","x86_64") => Ok("linux-x64"),
        ("macos","aarch64") => Ok("macos-arm64"),
        _ => Err("这个平台需要手动更新".into()),
    }
}

fn number(input: &mut &[u8]) -> Result<usize> {
    let mut bytes = [0;4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes) as usize)
}

fn apply(old: &[u8], patch: &[u8], target: &str) -> Result<Vec<u8>> {
    let mut raw = Vec::new();
    ZlibDecoder::new(patch).take((LIMIT*2+1) as u64).read_to_end(&mut raw)?;
    if raw.len() > LIMIT*2 { return Err("补丁过大".into()) }
    let mut input = raw.strip_prefix(b"THR1").ok_or("补丁格式错误")?;
    let mut out = Vec::new();
    while !input.is_empty() {
        let op = number(&mut input)?;
        let len = op & 0x7fff_ffff;
        if len == 0 || len > LIMIT-out.len() { return Err("补丁长度无效".into()) }
        if op & 0x8000_0000 != 0 {
            let at = number(&mut input)?;
            out.extend_from_slice(old.get(at..at+len).ok_or("补丁基准不符")?);
        } else {
            out.extend_from_slice(input.get(..len).ok_or("补丁不完整")?);
            input = &input[len..];
        }
    }
    if out.is_empty() || hash(&out) != target { return Err("新版程序校验失败".into()) }
    Ok(out)
}

#[derive(Clone)]
struct Asset { url: String, digest: String, size: usize, target: String, delta: bool }

fn choose(release: &Value, tag: &str, platform: &str, base: &str) -> Result<Asset> {
    let mut choices = vec![];
    for item in release["assets"].as_array().ok_or("版本信息缺少文件列表")? {
        let Some(name) = item["name"].as_str() else { continue };
        let Some(pair) = name.strip_prefix(&format!("update-{platform}-")).and_then(|s|s.strip_suffix(".thr")) else { continue };
        let Some((source,target)) = pair.split_once('-') else { continue };
        if source != base && source != "full" { continue }
        if target.len()!=64 || !target.bytes().all(|c| c.is_ascii_hexdigit()) { continue }
        let Some(digest) = item["digest"].as_str().and_then(|s|s.strip_prefix("sha256:")) else { continue };
        let size = item["size"].as_u64().unwrap_or(0);
        if size == 0 || size > (LIMIT*2) as u64 || digest.len()!=64 { continue }
        choices.push(Asset { url:format!("{DOWNLOAD}/{tag}/{name}"), digest:digest.into(), size:size as usize,
            target:target.into(), delta:source != "full" });
    }
    choices.into_iter().min_by_key(|a|a.size).ok_or_else(|| "本版本缺少可验证的更新包，请到 GitHub Releases 下载".into())
}

async fn fetch(url: &str, limit: usize) -> Result<Vec<u8>> {
    let mut response = reqwest::Client::builder().https_only(true).user_agent("THR30II-updater")
        .timeout(Duration::from_secs(120)).build()?.get(url).send().await?.error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if chunk.len() > limit-bytes.len() { return Err("下载超出预期大小".into()) }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(target_os="macos")]
const PARTS: [&str;4] = ["MacOS/thr30ii","Info.plist","Resources/icon.icns","_CodeSignature/CodeResources"];

fn location() -> Result<PathBuf> {
    let exe = std::env::current_exe()?.canonicalize()?;
    #[cfg(target_os="macos")]
    {
        if !exe.ends_with("Contents/MacOS/thr30ii") { return Err("请从正式 .app 启动".into()) }
        return Ok(exe.ancestors().nth(3).ok_or("找不到应用包")?.to_owned())
    }
    #[cfg(not(target_os="macos"))]
    Ok(exe)
}

fn image(path: &Path) -> Result<Vec<u8>> {
    #[cfg(target_os="macos")]
    {
        let mut data = vec![];
        for part in PARTS {
            let bytes = fs::read(path.join("Contents").join(part))?;
            data.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            data.extend_from_slice(&bytes);
        }
        Ok(data)
    }
    #[cfg(not(target_os="macos"))]
    Ok(fs::read(path)?)
}

fn write(path: &Path, data: &[u8], executable: bool) -> Result<()> {
    let mut f = fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(data)?;
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    let _ = executable;
    f.sync_all()?;
    Ok(())
}

fn stage(path: &Path, data: &[u8]) -> Result<()> {
    #[cfg(target_os="macos")]
    {
        let mut input = data;
        fs::create_dir(path)?;
        for part in PARTS {
            let len = number(&mut input)?;
            let file = path.join("Contents").join(part);
            fs::create_dir_all(file.parent().unwrap())?;
            write(&file,input.get(..len).ok_or("应用包不完整")?,part == PARTS[0])?;
            input = &input[len..];
        }
        if !input.is_empty() || !std::process::Command::new("/usr/bin/codesign").args(["--verify","--strict"]).arg(path).status()?.success() {
            return Err("应用签名校验失败".into())
        }
        Ok(())
    }
    #[cfg(not(target_os="macos"))]
    write(path,data,true)
}

fn install(path: &Path, old: &str, data: &[u8], target: &str) -> Result<PathBuf> {
    let parent = path.parent().ok_or("程序目录不可用")?;
    let mut random = [0;8];
    getrandom::fill(&mut random).map_err(|_|"无法创建暂存目录")?;
    let id = u64::from_le_bytes(random);
    let temp = parent.join(format!(".thr-update-{id:x}"));
    fs::create_dir(&temp)?;
    let name = path.file_name().ok_or("找不到程序文件名")?;
    let next = temp.join(name);
    let backup = parent.join(format!("THR-backup-{id:x}"));
    let previous = backup.join(name);
    let result = (|| -> Result<()> {
        stage(&next,data)?;
        if hash(&image(&next)?) != target || hash(&image(path)?) != old { return Err("文件已变化，未安装".into()) }
        fs::create_dir(&backup)?;
        #[cfg(target_os="linux")]
        fs::hard_link(path,&previous)?;
        #[cfg(not(target_os="linux"))]
        fs::rename(path,&previous)?;
        if let Err(e) = fs::rename(&next,path) {
            #[cfg(not(target_os="linux"))]
            if fs::rename(&previous,path).is_err() {
                return Err(format!("请从 {} 恢复旧版",previous.display()).into())
            }
            return Err(e.into())
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&temp);
    if result.is_err() { let _ = fs::remove_dir(&backup); }
    result.map(|_|previous)
}

#[derive(Default)]
pub struct Updates(Mutex<State>);
#[derive(Default)]
enum State {
    #[default]
    Idle,
    Ready(String,String,Asset),
    Installed(PathBuf),
}

impl Updates {
    pub fn request(&self, action: &str, confirmed: &Value) -> Result<Value> {
        let mut state = self.0.try_lock().map_err(|_|"正在更新")?;
        if let State::Installed(path) = &*state { return Ok(json!({"backup":path})) }
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let exe = location()?;
        if action == "update_check" {
            *state = State::Idle;
            let release: Value = serde_json::from_slice(&runtime.block_on(fetch(API,2_000_000))?)?;
            let tag = release["tag_name"].as_str().ok_or("版本号缺失")?;
            let version = Version::parse(tag.strip_prefix('v').ok_or("版本号格式不符")?)?;
            if release["draft"] != false || release["prerelease"] != false || !version.pre.is_empty() {
                return Err("只支持正式版".into())
            }
            if version <= Version::parse(VERSION.trim_start_matches('v'))? { return Ok(json!({"latest":true})) }
            let base = hash(&image(&exe)?);
            let asset = choose(&release,tag,platform()?,&base)?;
            let result = json!({"version":tag,"size":asset.size,"delta":asset.delta,"digest":asset.digest});
            *state = State::Ready(tag.into(),base,asset);
            return Ok(result)
        }
        let State::Ready(tag,base,asset) = &*state else { return Err("请先检查更新".into()) };
        if confirmed["version"] != tag.as_str() || confirmed["digest"] != asset.digest.as_str() { return Err("更新信息已变化".into()) }
        let old = image(&exe)?;
        if hash(&old) != *base { return Err("当前程序已变化，请重启".into()) }
        let bytes = runtime.block_on(fetch(&asset.url,asset.size))?;
        if bytes.len() != asset.size || hash(&bytes) != asset.digest { return Err("更新包校验失败".into()) }
        let new = apply(if asset.delta { &old } else { &[] },&bytes,&asset.target)?;
        let backup = install(&exe,base,&new,&asset.target)?;
        let result = json!({"backup":backup});
        *state = State::Installed(backup);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delta_matches_python_publisher() {
        assert_eq!(hash(b"abc"),"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let patch = [120, 218, 11, 241, 8, 50, 100, 96, 100, 104, 96, 0, 2, 22, 32, 46, 73, 204, 204, 1, 0, 31, 225, 3, 79];
        let mut expected = vec![65;256];
        expected.extend_from_slice(b"tail");
        let base = vec![65;256];
        assert_eq!(apply(&base,&patch,&hash(&expected)).unwrap(),expected);
        assert!(apply(&base[..32],&patch,&hash(&expected)).is_err());
        assert!(apply(&base,&patch,"wrong").is_err());
        assert!(apply(&base,&patch[..8],&hash(&expected)).is_err());
    }
    #[test]
    fn exact_base_or_full() {
        let h = hash(b"old");
        let target = hash(b"new");
        let asset = |from:&str,size:u64|json!({"name":format!("update-linux-x64-{from}-{target}.thr"),"size":size,"digest":format!("sha256:{h}")});
        let release = json!({"assets":[asset("full",500),asset(&h,80)]});
        assert!(choose(&release,"v1.0.0","linux-x64",&h).unwrap().delta);
        assert!(!choose(&release,"v1.0.0","linux-x64","other").unwrap().delta);
        assert!(choose(&release,"v1.0.0","windows-x64",&h).is_err());
    }
    #[test]
    #[cfg(not(target_os="macos"))]
    fn replace_only_verified_file() {
        let dir = std::env::temp_dir().join(format!("thr-update-test-{}",std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("test");
        fs::write(&path,b"old").unwrap();
        assert!(install(&path,&hash(b"old"),b"bad",&hash(b"new")).is_err());
        assert_eq!(fs::read(&path).unwrap(),b"old");
        let backup = install(&path,&hash(b"old"),b"new",&hash(b"new")).unwrap();
        assert_eq!(fs::read(backup).unwrap(),b"old");
        assert_eq!(fs::read(path).unwrap(),b"new");
        fs::remove_dir_all(dir).unwrap();
    }
}
