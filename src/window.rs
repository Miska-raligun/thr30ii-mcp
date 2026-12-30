//! 桌面窗口：用系统自带的网页组件显示 ui/。

use crate::api::{ui_file, ui_request};
use crate::app::App;
use crate::store;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::http::{Response, header::CONTENT_TYPE};
use wry::{NewWindowResponse, WebContext, WebViewBuilder};

pub const TITLE: &str = "THR30II 蓝牙调音台";

enum Ask {
    Pick(mpsc::Sender<Vec<PathBuf>>),
    Folder(mpsc::Sender<Option<PathBuf>>),
    Show,
}

pub fn message(text: &str) {
    rfd::MessageDialog::new().set_title(TITLE).set_description(text).show();
}

/// 打开窗口，关窗后断开音箱并退出程序。ready 在窗口打开后才调用。
pub fn run(app: Arc<App>, ready: impl FnOnce()) -> Result<(), Box<dyn std::error::Error>> {
    app.updates.get_or_init(Default::default);
    let events = EventLoopBuilder::<Ask>::with_user_event().build();
    let builder = WindowBuilder::new().with_title(TITLE).with_inner_size(LogicalSize::new(1280.0, 830.0)).with_min_inner_size(LogicalSize::new(1100.0, 750.0));
    #[cfg(windows)]
    let builder = {
        use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows};
        use tao::{dpi::PhysicalSize, window::Icon};
        let icon = |size| Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok(); // 见 build.rs
        builder.with_window_icon(icon(32)).with_taskbar_icon(icon(256))
    };
    let window = builder.build(&events)?;
    let proxy = std::sync::Mutex::new(events.create_proxy());
    let _ = app.pick_files.set(Box::new(move || {
        let (tx, rx) = mpsc::channel();
        let _ = proxy.lock().unwrap().send_event(Ask::Pick(tx));
        rx.recv().unwrap_or_default()
    }));
    let proxy = std::sync::Mutex::new(events.create_proxy());
    let _ = app.pick_folder.set(Box::new(move || {
        let (tx, rx) = mpsc::channel();
        let _ = proxy.lock().unwrap().send_event(Ask::Folder(tx));
        rx.recv().unwrap_or_default()
    }));
    let proxy = std::sync::Mutex::new(events.create_proxy());
    let _ = app.show_window.set(Box::new(move || drop(proxy.lock().unwrap().send_event(Ask::Show))));

    let mut context = WebContext::new(Some(store::home().join("webview")));
    let backend = app.clone();
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_background_color((0x7d, 0x14, 0x20, 255))
        .with_asynchronous_custom_protocol("thr".into(), move |_, request, responder| {
            let backend = backend.clone();
            std::thread::spawn(move || {
                let path = request.uri().path();
                let (code, kind, body) = if path == "/ui-api" {
                    (200, "application/json", ui_request(&backend, request.body()).into_bytes().into())
                } else if let Some((kind, text)) = ui_file(&backend, path) {
                    (200, kind, text)
                } else {
                    (404, "text/plain", Default::default())
                };
                responder.respond(Response::builder().status(code).header(CONTENT_TYPE, kind).body(body).unwrap());
            });
        })
        .with_navigation_handler(|url| url.starts_with("thr://localhost/") || url.starts_with("http://thr.localhost/"))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_url("thr://localhost/");
    #[cfg(not(target_os = "linux"))]
    let view = builder.build(&window)?;
    #[cfg(target_os = "linux")]
    let view = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().ok_or("no window box")?)?
    };

    ready();
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let _ = &view;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                window.set_visible(false);
                app.worker.stop();
                *flow = ControlFlow::Exit;
            }
            Event::UserEvent(Ask::Show) => {
                window.set_minimized(false);
                window.set_focus();
            }
            Event::UserEvent(Ask::Pick(tx)) => {
                let files = rfd::FileDialog::new().set_parent(&window).add_filter("THR 音色", &["thrl6p"]).pick_files();
                let _ = tx.send(files.unwrap_or_default());
            }
            Event::UserEvent(Ask::Folder(tx)) => {
                let _ = tx.send(rfd::FileDialog::new().set_parent(&window).set_title("谱和音色放在哪个文件夹？").pick_folder());
            }
            _ => {}
        }
    })
}
