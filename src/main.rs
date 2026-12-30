#![cfg_attr(windows, windows_subsystem = "windows")]

use std::sync::Arc;
use thr30ii::app::App;
use thr30ii::worker::Opener;
use thr30ii::{api, client::Midi, mcp, sim::FakeAmp, store};

const HELP: &str = "thr30ii                 打开调音台
thr30ii --demo          用模拟音箱打开，不碰真音箱
thr30ii mcp [--http | --kagura]    MCP 服务
thr30ii --print-config  打印接入各种 agent 的配置
thr30ii web             开发用：在浏览器里预览界面（模拟音箱）";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    match args.first().map(String::as_str) {
        Some("mcp") if has("--http") => {
            if let Err(e) = mcp::run_http() {
                say(&format!("Can't start: {e}"));
                std::process::exit(1);
            }
        }
        Some("mcp") => mcp::run_stdio(has("--kagura")),
        Some("--print-config") => say(&mcp::print_config()),
        Some("--version") => say(thr30ii::update::VERSION.trim_start_matches('v')),
        Some("web") => web(),
        None | Some("--auto" | "--demo") => desktop(has("--auto"), has("--demo")),
        _ => say(HELP),
    }
}

fn say(text: &str) {
    #[cfg(windows)] // 窗口程序默认没有控制台，借用启动它的那个
    unsafe {
        use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
    println!("{text}");
}

fn demo() -> Opener {
    let amp = FakeAmp::new(true);
    Box::new(move |_, _| Ok(Box::new(amp.again()) as Box<dyn Midi>))
}

fn web() {
    let app = Arc::new(App::new(demo()));
    app.worker.start();
    // 预览时没有 Guitar Pro，从文件里读假的窗口标题
    app.follow_scores(true, || std::fs::read_to_string(store::home().join("titles.txt")).unwrap_or_default().lines().map(String::from).collect());
    let port = store::port("THR_WEB_PORT", 47840);
    match api::bind(port) {
        Ok(server) => api::serve_ui(server, app),
        Err(e) => return say(&format!("Can't start: {e}")),
    }
    say(&format!("http://localhost:{port}/dev/"));
    loop {
        std::thread::park();
    }
}

#[cfg(not(feature = "desktop"))]
fn desktop(_: bool, _: bool) {
    say(HELP);
}

#[cfg(feature = "desktop")]
fn desktop(auto: bool, fake: bool) {
    use thr30ii::{ble, window};
    // 先占端口：已经开着一份时直接退出，避免两份抢音箱、互相覆盖日志
    let server = match api::bind(api::port()) {
        Ok(server) => server,
        Err(_) => {
            if !auto && api::call("show", &serde_json::json!({}), std::time::Duration::from_secs(3)).is_err() {
                window::message(&format!("调音台已经在运行，或者端口 {} 被别的程序占用了。", api::port()));
            }
            return;
        }
    };
    let Some(token) = store::token(true) else {
        return window::message(&format!("没法写入 {}。", store::home().display()));
    };
    store::open_log();
    std::panic::set_hook(Box::new(|p| thr30ii::log!("{p}")));
    thr30ii::log!("thr30ii {}", thr30ii::update::VERSION);
    let app = Arc::new(App::new(if fake { demo() } else { Box::new(ble::open) }));
    let shared = app.clone();
    // 窗口打开后才连音箱：连到一半时程序若退出，音箱会卡住，要重启才能再连
    let result = window::run(app, move || {
        shared.worker.start();
        shared.follow_scores(cfg!(windows), thr30ii::score::open_titles);
        api::serve(server, shared, token);
    });
    if let Err(e) = result {
        thr30ii::log!("window failed: {e}");
        window::message(&format!("窗口打不开：{e}"));
    }
}
