//! 跟着看谱软件换音色：Guitar Pro 的窗口标题就是当前谱的文件名，据此在谱的文件夹里找同一首歌的 .thrl6p 音色。

use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

/// 用户自己存给这份谱的音色。
pub const MINE: &str = "我存的";

#[derive(Clone, Debug, PartialEq)]
pub struct Tone {
    pub label: String,
    pub path: PathBuf,
}

/// 正在练的谱。
#[derive(Clone, Debug, PartialEq)]
pub struct Score {
    pub title: String,
    pub tones: Vec<Tone>,
}

fn stem(p: &Path) -> String {
    same(&p.file_stem().unwrap_or_default().to_string_lossy())
}

/// 统一写法再比较：同一个「が」可能写成一个字符，也可能拆成两个。
fn same(text: &str) -> String {
    text.nfc().collect::<String>().trim().to_string()
}

/// “谱名 - Guitar Pro 8” 里的谱名，没存的改动带 *。
fn title(window: &str) -> String {
    let name = window.rsplit_once(" - Guitar Pro").map_or(window, |(name, _)| name);
    same(name.trim().trim_matches('*'))
}

fn walk(folder: &Path, depth: usize, scores: &mut Vec<PathBuf>, tones: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        // file_type 不跟随链接，不会绕圈
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            if depth > 0 {
                walk(&path, depth - 1, scores, tones);
            }
            continue;
        }
        match path.extension().unwrap_or_default().to_string_lossy().to_lowercase().as_str() {
            "gp" | "gpx" | "gp3" | "gp4" | "gp5" => scores.push(path),
            "thrl6p" => tones.push(path),
            _ => {}
        }
    }
}

/// 音色属于哪个歌曲文件夹：去掉“音色/Yamaha THR”这样的下级目录。
fn song_folder(tone: &Path) -> &Path {
    let mut folder = tone.parent().unwrap_or(tone);
    while let (Some(name), Some(parent)) = (folder.file_name(), folder.parent()) {
        let name = name.to_string_lossy().to_lowercase();
        if !(name == "音色" || name == "thr" || name.contains("yamaha") || name.starts_with("thr ") || name.starts_with("thr30")) {
            break;
        }
        folder = parent;
    }
    folder
}

/// “音色ACG-歌名-SOLO-琴桥档位” 只留 “SOLO-琴桥档位”。
fn label(name: &str) -> String {
    let parts: Vec<_> = name.strip_prefix("音色").unwrap_or(name).split('-').collect();
    if parts.len() > 2 { parts[2..].join("-") } else { name.to_string() }
}

/// 练习从头开始，先用节奏音色；SOLO 和特殊效果留给自己点。
fn rank(name: &str) -> u8 {
    let name = name.to_lowercase();
    if name.contains("节奏") {
        0
    } else if ["solo", "哇", "wah", "delay", "octave"].iter().any(|w| name.contains(w)) {
        2
    } else {
        1
    }
}

/// 谱架上的一份谱。
pub struct Book {
    pub path: PathBuf,
    pub has_tones: bool,
    /// 作者加了锁，内容是加密的，只有 Guitar Pro 能打开。
    pub locked: bool,
}

fn is_locked(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom::End};
    let mut tail = vec![];
    // .gp 是 zip，文件名都列在末尾
    let read = std::fs::File::open(path).and_then(|mut f| {
        let length = f.metadata()?.len();
        f.seek(End(-(length.min(4096) as i64)))?;
        f.read_to_end(&mut tail)
    });
    read.is_ok() && tail.windows(10).any(|w| w == b"editLocked")
}

/// 谱的文件夹里全部的谱。
pub fn books(folder: &Path) -> Vec<Book> {
    let (mut scores, mut tones) = (vec![], vec![]);
    walk(folder, 6, &mut scores, &mut tones);
    scores.sort();
    let homes: Vec<_> = tones.iter().map(|t| song_folder(t)).filter(|h| *h != folder).collect();
    scores.into_iter().map(|path| Book { has_tones: homes.iter().any(|h| path.starts_with(h)), locked: is_locked(&path), path }).collect()
}

/// 用系统默认的程序打开谱，通常是 Guitar Pro。
pub fn open_outside(path: &Path) -> bool {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        use windows::core::{HSTRING, PCWSTR, w};
        ShellExecuteW(None, w!("open"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL).0 as isize > 32
    }
    #[cfg(not(windows))]
    std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(path).spawn().is_ok()
}

/// 一份谱和它的音色。
pub fn at(folder: &Path, mine: &Path, path: &Path) -> Score {
    let (mut scores, mut files) = (vec![], vec![]);
    walk(folder, 6, &mut scores, &mut files);
    collect(folder, mine, stem(path), &[path.to_path_buf()], &files)
}

/// 标题里没有认得的谱时返回 None；谱没配音色时 tones 为空。
pub fn find(folder: &Path, mine: &Path, titles: &[String]) -> Option<Score> {
    let (mut scores, mut files) = (vec![], vec![]);
    walk(folder, 6, &mut scores, &mut files);
    let title = titles.iter().map(|t| title(t)).find(|t| !t.is_empty() && scores.iter().any(|s| stem(s) == *t))?;
    // 同名的谱可能有几份
    let copies: Vec<_> = scores.into_iter().filter(|s| stem(s) == title).collect();
    Some(collect(folder, mine, title, &copies, &files))
}

/// 取离谱最近、有音色的那个歌曲文件夹，谱可能在更深的目录里。mine 是用户自己的音色，和谱同名就排最前。
fn collect(folder: &Path, mine: &Path, title: String, copies: &[PathBuf], files: &[PathBuf]) -> Score {
    let near = |tone: &PathBuf| {
        let home = song_folder(tone);
        let ours = home != folder && home.starts_with(folder) && copies.iter().any(|s| s.starts_with(home));
        ours.then(|| home.components().count())
    };
    let closest = files.iter().filter_map(near).max();
    let mut found: Vec<PathBuf> = files.iter().filter(|t| near(t).is_some() && near(t) == closest).cloned().collect();
    found.sort_by_cached_key(|p| (rank(&stem(p)), stem(p)));
    let mut tones: Vec<Tone> = crate::control::thrl6p_files(mine).into_iter().filter(|p| stem(p) == title)
        .map(|path| Tone { label: MINE.into(), path }).collect();
    let mut seen: Vec<Vec<u8>> = vec![];
    for path in found {
        // 同一个音色常常放了两份
        let Ok(bytes) = std::fs::read(&path) else { continue };
        if !seen.contains(&bytes) {
            seen.push(bytes);
            tones.push(Tone { label: label(&stem(&path)), path });
        }
    }
    Score { title, tones }
}

/// Guitar Pro 各个窗口的标题。
#[cfg(not(windows))]
pub fn open_titles() -> Vec<String> {
    vec![]
}

#[cfg(windows)]
pub fn open_titles() -> Vec<String> {
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible};
    use windows::core::{BOOL, PWSTR};

    fn is_guitar_pro(pid: u32) -> bool {
        let (mut name, mut length) = ([0u16; 1024], 1024);
        let done = unsafe {
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
            let done = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut length);
            let _ = CloseHandle(process);
            done
        };
        done.is_ok() && String::from_utf16_lossy(&name[..length as usize]).to_lowercase().ends_with("\\guitarpro.exe")
    }

    unsafe extern "system" fn each(window: HWND, found: LPARAM) -> BOOL {
        // found 指向下面的 titles，枚举期间一直有效
        let titles = unsafe { &mut *(found.0 as *mut Vec<String>) };
        let (mut text, mut pid) = ([0u16; 512], 0);
        unsafe {
            if IsWindowVisible(window).as_bool() {
                let length = GetWindowTextW(window, &mut text);
                GetWindowThreadProcessId(window, Some(&mut pid));
                if length > 0 && is_guitar_pro(pid) {
                    titles.push(String::from_utf16_lossy(&text[..length as usize]));
                }
            }
        }
        true.into()
    }

    let mut titles: Vec<String> = vec![];
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut titles as *mut _ as isize)) };
    titles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_find_their_tones() {
        let root = std::env::temp_dir().join(format!("thr-score-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let put = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        put("dl/A/Final A 教学版.gp", "");
        put("dl/A/bass/GTP/A bass.gp5", "");
        put("dl/A/音色/Yamaha THR/音色ACG-A-SOLO-琴桥档位.thrl6p", "1");
        put("dl/A/音色/Yamaha THR/音色ACG-A-失真节奏-琴桥档位.thrl6p", "2");
        put("dl/A/Yamaha THR/音色ACG-A-失真节奏-琴桥档位.thrl6p", "2");
        put("dl/B/B .gp", "");
        put("dl/合集/C/C.gp", "");
        put("dl/合集/D/D.gp", "");
        put("dl/合集/D/D 清音.thrl6p", "3");
        put("dl/散谱.gp", "");
        put("dl/散音色.thrl6p", "4");
        put("mine/C.thrl6p", "5");
        put("dl/E/独\u{304c} - x.gp", "");
        put("mine/独\u{304c} - x.thrl6p", "6");
        let see = |title: &str| find(&root.join("dl"), &root.join("mine"), &["打开".into(), title.into()])
            .map(|s| s.tones.into_iter().map(|t| t.label).collect::<Vec<_>>());
        assert_eq!(see("Final A 教学版").unwrap(), ["失真节奏-琴桥档位", "SOLO-琴桥档位"]);
        assert_eq!(see("*A bass* - Guitar Pro 8").unwrap().len(), 2, "谱在更深的目录里也算同一首歌");
        assert_eq!(see("B").unwrap(), [""; 0]);
        assert_eq!(see("C").unwrap(), ["我存的"], "不能拿到隔壁 D 的音色");
        assert_eq!(see("D").unwrap(), ["D 清音"]);
        assert_eq!(see("独か\u{3099} - x - Guitar Pro 8").unwrap(), ["我存的"], "拆开写的浊音也要认得");
        assert_eq!(see("散谱").unwrap(), [""; 0]);
        assert_eq!(see("Guitar Pro 8"), None);
        put("dl/A/锁.gp", "PK...editLocked...");
        let all = books(&root.join("dl"));
        let of = |name: &str| all.iter().find(|b| stem(&b.path) == name).map(|b| (b.has_tones, b.locked)).unwrap();
        assert_eq!((of("Final A 教学版"), of("锁"), of("B"), of("散谱")), ((true, false), (true, true), (false, false), (false, false)));
        assert_eq!(at(&root.join("dl"), &root.join("mine"), &root.join("dl/合集/D/D.gp")).tones[0].label, "D 清音");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    #[ignore = "需要开着 Guitar Pro；THR_SCORES 是谱的文件夹"]
    #[cfg(windows)]
    fn sees_guitar_pro() {
        let titles = open_titles();
        let t = std::time::Instant::now();
        println!("{titles:?}\n{:#?}", find(Path::new(&std::env::var("THR_SCORES").unwrap()), Path::new(""), &titles));
        println!("took {:?}", t.elapsed());
    }
}
