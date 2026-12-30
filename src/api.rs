//! 本机 HTTP：给 MCP 用的接口，以及开发时在浏览器里预览界面。只监听 127.0.0.1。

use crate::app::App;
use crate::error::Error;
use crate::store;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::sync::Arc;
use std::time::Duration;
use tiny_http::{Header, Method, Request, Response, Server};

const MAX_BODY: u64 = 64 * 1024;
pub const UI: [(&str, &str, &[u8]); 9] = [
    ("index.html", "text/html; charset=utf-8", include_bytes!("../ui/index.html")),
    ("style.css", "text/css; charset=utf-8", include_bytes!("../ui/style.css")),
    ("app.js", "text/javascript; charset=utf-8", include_bytes!("../ui/app.js")),
    ("companion.js", "text/javascript; charset=utf-8", include_bytes!("../ui/companion.js")),
    ("club.js", "text/javascript; charset=utf-8", include_bytes!("../ui/club.js")),
    ("score.js", "text/javascript; charset=utf-8", include_bytes!("../ui/score.js")),
    // 显示和播放谱的 alphaTab，以及它的字体和音源，许可证见 licenses/
    ("vendor/alphatab.js", "text/javascript; charset=utf-8", include_bytes!("../ui/vendor/alphatab.js")),
    ("vendor/Bravura.woff2", "font/woff2", include_bytes!("../ui/vendor/Bravura.woff2")),
    ("vendor/sonivox.sf3", "application/octet-stream", include_bytes!("../ui/vendor/sonivox.sf3")),
];

/// 界面的文件；score/3 是谱架上的第 3 份谱。
pub fn ui_file(app: &App, path: &str) -> Option<(&'static str, Cow<'static, [u8]>)> {
    let name = path.split('?').next()?.trim_start_matches("/dev").trim_start_matches('/');
    let name = if name.is_empty() { "index.html" } else { name };
    if let Some(i) = name.strip_prefix("score/") {
        return Some(("application/octet-stream", app.score_bytes(i.parse().ok()?)?.into()));
    }
    UI.iter().find(|(n, _, _)| *n == name).map(|(_, kind, body)| (*kind, (*body).into()))
}

/// 界面发来的 [方法, [参数]]。
pub fn ui_request(app: &App, body: &[u8]) -> String {
    match serde_json::from_slice::<(String, Vec<Value>)>(body) {
        Ok((method, args)) => app.ui(&method, &args).to_string(),
        Err(e) => json!({"error": e.to_string()}).to_string(),
    }
}

pub fn header<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str())
}

pub fn body(request: &mut Request) -> Option<Vec<u8>> {
    let mut data = vec![];
    request.as_reader().take(MAX_BODY + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= MAX_BODY).then_some(data)
}

pub fn reply(request: Request, code: u16, kind: &str, text: impl Into<Vec<u8>>) {
    let header = Header::from_bytes("Content-Type", kind).unwrap();
    let _ = request.respond(Response::from_data(text).with_status_code(code).with_header(header));
}

pub fn local_host(request: &Request, port: u16) -> bool {
    header(request, "Host").is_some_and(|h| h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}"))
}

/// 占用端口。端口同时充当“只运行一份”的锁。
pub fn bind(port: u16) -> Result<Server, String> {
    Server::http((Ipv4Addr::LOCALHOST, port)).map_err(|e| e.to_string())
}

pub fn port() -> u16 {
    store::port("THR_PORT", 47830)
}

pub fn serve(server: Server, app: Arc<App>, token: String) {
    let port = server.server_addr().to_ip().map_or(0, |a| a.port());
    each(server, move |mut request| {
        let given = header(&request, "X-THR-Token").unwrap_or("").as_bytes();
        let same = given.len() == token.len() && given.iter().zip(token.as_bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0;
        if !same || !local_host(&request, port) || header(&request, "Origin").is_some() {
            return reply(request, 403, "application/json", json!({"error": "Forbidden."}).to_string());
        }
        let parsed = body(&mut request).and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let Some((method, params)) = parsed.as_ref().and_then(|p| Some((p["method"].as_str()?, &p["params"]))) else {
            return reply(request, 400, "application/json", json!({"error": "Bad request."}).to_string());
        };
        let (code, answer) = match app.api(method, params) {
            Ok(result) => (200, json!({"result": result})),
            Err(e) => (422, json!({"error": e.to_string()})),
        };
        reply(request, code, "application/json; charset=utf-8", answer.to_string());
    });
}

/// 每个请求一个线程。
pub fn each(server: Server, handle: impl Fn(Request) + Send + Sync + 'static) {
    let handle = Arc::new(handle);
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let handle = handle.clone();
            std::thread::spawn(move || handle(request));
        }
    });
}

/// 开发用：在浏览器里预览界面。只该配合模拟音箱使用。
pub fn serve_ui(server: Server, app: Arc<App>) {
    let port = server.server_addr().to_ip().map_or(0, |a| a.port());
    each(server, move |mut request| {
        let own = header(&request, "Origin").is_none_or(|o| o == format!("http://localhost:{port}") || o == format!("http://127.0.0.1:{port}"));
        if !local_host(&request, port) || !own {
            return reply(request, 403, "text/plain", "Forbidden");
        }
        if *request.method() == Method::Post {
            let data = body(&mut request).unwrap_or_default();
            return reply(request, 200, "application/json", ui_request(&app, &data));
        }
        match ui_file(&app, request.url()) {
            Some((kind, text)) => reply(request, 200, kind, text),
            None => reply(request, 404, "text/plain", "Not found"),
        }
    });
}

/// 调用正在运行的调音程序。Link 表示连不上它。
pub fn call(method: &str, params: &Value, timeout: Duration) -> crate::error::Result<Value> {
    let lost = |e: std::io::Error| Error::Link(e.to_string());
    let Some(token) = store::token(false) else { return Err(Error::Link("not started yet".into())) };
    let (port, body) = (port(), json!({"method": method, "params": params}).to_string());
    let mut stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(2)).map_err(lost)?;
    stream.set_read_timeout(Some(timeout)).map_err(lost)?;
    write!(stream, "POST /api HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nX-THR-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).map_err(lost)?;
    let mut raw = vec![];
    if let Err(e) = stream.read_to_end(&mut raw) {
        if [std::io::ErrorKind::TimedOut, std::io::ErrorKind::WouldBlock].contains(&e.kind()) {
            return crate::error::control("The app didn't answer in time. Check with get_tone whether the change was applied.");
        }
        return Err(lost(e));
    }
    let answer = raw.windows(4).position(|w| w == b"\r\n\r\n").and_then(|i| serde_json::from_slice::<Value>(&raw[i + 4..]).ok());
    match answer {
        Some(a) if a.get("result").is_some() => Ok(a["result"].clone()),
        Some(a) => crate::error::control(a["error"].as_str().unwrap_or("Unknown error.")),
        None => Err(Error::Link("the port is used by another program".into())),
    }
}
