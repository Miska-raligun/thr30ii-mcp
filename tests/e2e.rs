//! 端到端：第三方 agent（手写 JSON-RPC）-> thr30ii mcp -> 本机接口 -> 模拟音箱；以及内置 AI -> 假的 AI 服务。
//! 环境变量是全进程共用的，所以每种固件各跑一个子进程。

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use thr30ii::app::App;
use thr30ii::client::Midi;
use thr30ii::control::{AMPS, CABINETS};
use thr30ii::sim::{FakeAmp, State};
use thr30ii::{api, preset, store};

/// TEST_EXE 用于在另一台机器上运行交叉编译出来的测试。
fn exe() -> String {
    std::env::var("TEST_EXE").unwrap_or(env!("CARGO_BIN_EXE_thr30ii").into())
}

#[test]
fn firmware_140() {
    child("140");
}

#[test]
fn firmware_150() {
    child("150");
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn child(firmware: &str) {
    let home = std::env::temp_dir().join(format!("thr30ii-test-{firmware}-{}", std::process::id()));
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "everything", "--ignored", "--nocapture"])
        .env("THR_HOME", home.join("home")).env("THR_REMOTE_DIR", home.join("remote")).env("TEST_FW", firmware)
        .env("THR_PORT", free_port().to_string()).env("THR_HTTP_PORT", free_port().to_string()).env("THR_AI_TEST_URL", format!("http://127.0.0.1:{}", free_port()))
        .env("NO_PROXY", "127.0.0.1")
        .status().unwrap();
    let _ = std::fs::remove_dir_all(&home);
    assert!(status.success());
}

struct Agent {
    process: Child,
    out: BufReader<std::process::ChildStdout>,
    id: u32,
}

impl Agent {
    fn send(&mut self, message: Value) {
        writeln!(self.process.stdin.as_mut().unwrap(), "{message}").unwrap();
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params}));
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], self.id);
        reply["result"].clone()
    }

    fn call(&mut self, name: &str, args: Value) -> (bool, String) {
        let r = self.rpc("tools/call", json!({"name": name, "arguments": args}));
        (r["isError"] == true, r["content"][0]["text"].as_str().unwrap().to_string())
    }

    fn ok(&mut self, name: &str, args: Value) -> Value {
        let (failed, text) = self.call(name, args.clone());
        assert!(!failed, "{name} {args}: {text}");
        serde_json::from_str(&text).unwrap()
    }

    fn fails(&mut self, name: &str, args: Value) -> String {
        let (failed, text) = self.call(name, args.clone());
        assert!(failed, "{name} {args} should fail: {text}");
        text
    }
}

fn http(port: u16, head: &str, body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(s, "{head}Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut text = String::new();
    s.read_to_string(&mut text).unwrap();
    (text[9..12].parse().unwrap(), text)
}

fn save(preset: &Value, path: &Path) -> String {
    preset::write(preset, path).unwrap();
    path.display().to_string()
}

#[test]
#[ignore = "由上面两个测试启动"]
fn everything() {
    let fw = std::env::var("TEST_FW").unwrap();
    let amp = FakeAmp::new(fw == "150");
    let state: Arc<Mutex<State>> = amp.state.clone();
    let app = Arc::new(App::new(Box::new(move |_, _| Ok(Box::new(amp.again()) as Box<dyn Midi>))));
    let port = api::port();

    // 出厂音色：编号要按数字排序
    let factory = Path::new(&std::env::var("THR_REMOTE_DIR").unwrap()).join("Factory Presets");
    let effect = |model: &str| json!({"@asset": model, "@enabled": false, "@wetDry": 0.2});
    let demo = json!({"data": {"tone": {
        "THRGroupAmp": {"@asset": "THR10X_Brown1", "Drive": 0.53, "Master": 0.69, "Bass": 0.5, "Mid": 0.6, "Treble": 0.4}, "THRGroupCab": {"@asset": "speakerSimulator", "SpkSimType": 3},
        "THRGroupFX1Compressor": {"@asset": "RedComp", "@enabled": false, "Sustain": 0.4, "Level": 0.5}, "THRGroupFX2Effect": effect("Phaser"),
        "THRGroupFX3EffectEcho": effect("TapeEcho"), "THRGroupFX4EffectReverb": effect("LargePlate1"),
        "THRGroupGate": {"@asset": "noiseGate", "@enabled": true, "Thresh": -60, "Decay": 0.2}}}});
    for name in ["10. Ten", "2. Blues Two", "1. EarlyVH"] {
        save(&demo, &factory.join(format!("{name}.thrl6p")));
    }
    assert_eq!(store::names(), ["1. EarlyVH", "2. Blues Two", "10. Ten"]);

    api::serve(api::bind(port).unwrap(), app.clone(), store::token(true).unwrap());
    assert!(api::bind(port).is_err(), "第二份程序不应能启动");
    app.worker.start();
    let is = |state: &str| {
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while app.worker.shared.status().0 != state {
            assert!(std::time::Instant::now() < end, "没有变成 {state}：{:?}", app.worker.shared.status());
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    is("idle");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(app.worker.shared.status().0, "idle", "开关没开就不找音箱");
    assert!(app.ui("ai", &[json!("晴天")])["error"].as_str().unwrap().contains("开关"));
    app.ui("connect", &[json!(true)]);
    is("ok");
    app.ui("connect", &[json!(false)]);
    is("idle");
    assert_eq!((app.ui("boot", &[])["connect"].clone(), store::settings()["connect"].clone()), (json!(false), json!(false)));
    app.ui("connect", &[json!(true)]);
    is("ok");
    let mut process = Command::new(exe()).arg("mcp").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let out = BufReader::new(process.stdout.take().unwrap());
    let mut a = Agent { process, out, id: 0 };

    // 用较旧的协议版本握手，确认老 agent 也能接
    let init = a.rpc("initialize", json!({"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "other", "version": "1"}}));
    assert_eq!((&init["protocolVersion"], &init["serverInfo"]["name"]), (&json!("2024-11-05"), &json!("thr30ii")));
    a.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    assert_eq!(a.rpc("ping", json!({})), json!({}));
    let tools = a.rpc("tools/list", json!({}));
    let names = tools["tools"].as_array().unwrap();
    assert_eq!(names.len(), 19);
    for name in ["get_rig","list_guitars","get_guitar","get_guitar_options","select_guitar","set_guitar","suggest_guitar_settings"] {
        assert!(names.iter().any(|t| t["name"] == name));
    }
    assert!(a.ok("get_rig",json!({}))["instrument"]["guitar"].is_null());
    assert_eq!(a.ok("list_guitars",json!({}))["profiles"]["LP"]["pickups"],"HH");
    a.ok("select_guitar",json!({"id":"LP"}));
    assert_eq!(a.ok("get_guitar_options",json!({}))["positions"].as_array().unwrap().len(),3);
    a.fails("set_guitar",json!({"id":"LP","settings":{"position":"middle"}}));
    let request = json!({"id":"LP","settings":{"position":"neck","knobs":{"neck_tone":7}}});
    a.ok("suggest_guitar_settings",request.clone());
    assert_eq!(a.ok("get_guitar",json!({}))["guitar"]["current"]["position"],"bridge");
    assert_eq!(app.ui("boot",&[])["rack"]["pending"]["settings"]["position"],"neck");
    a.ok("set_guitar",request);
    assert_eq!(a.ok("get_guitar",json!({}))["guitar"]["current"]["position"],"neck");
    a.ok("select_guitar",json!({"id":""}));
    // Exercise the actual stdio bridge without a model, device or external transport.
    app.ui("connect",&[json!(false)]);
    is("idle");
    assert_eq!(app.ui("companion_pref",&[json!("kagura"),json!(true)])["prefs"]["kagura"],true);
    app.ui("connect",&[json!(true)]);
    is("ok");
    let session = app.ui("companion_status",&[])["session"].clone();
    let prefs=app.ui("companion_pref",&[json!("local"),json!(false)]);
    assert_eq!(prefs["prefs"]["kagura"],true);
    assert_eq!(store::settings()["companion_prefs"]["local"],false);
    assert!(app.ui("companion_pref",&[json!("bad"),json!(true)])["error"].is_string());
    assert!(session.is_string());
    let mut bridge = Command::new(exe()).args(["mcp","--kagura"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut input = bridge.stdin.take().unwrap();
    let mut output = BufReader::new(bridge.stdout.take().unwrap());
    let (tx,rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        while output.read_line(&mut line).unwrap()>0 {
            let msg: Value = serde_json::from_str(&line).unwrap();
            if tx.send(msg).is_err() { break }
            line.clear();
        }
    });
    writeln!(input,"{}",json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}})).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(8)).unwrap()["id"],1);
    writeln!(input,"{}",json!({"jsonrpc":"2.0","method":"notifications/initialized"})).unwrap();
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "no wake before client registers");
    writeln!(input,"{}",json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(8)).unwrap()["id"],2);
    let notice = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(notice["method"],"notifications/message");
    assert_eq!(notice["params"]["logger"],"kagura.wake");
    let prompt = notice["params"]["data"].as_str().unwrap();
    assert!(!prompt.contains("把位练习"));
    assert!(!prompt.contains("NO_REPLY"));
    assert!(prompt.contains("最终回复"));
    let id = prompt.split_once("id=").unwrap().1.split('。').next().unwrap();
    let ctx = a.ok("get_practice_context",json!({"id":id}));
    assert_eq!(ctx["reason"],"start");
    assert_eq!(app.ui("companion_link",&[])["delivery"]["last"]["stage"],"read");
    assert_eq!(ctx["summary"]["session"],session);
    let cursor = app.worker.shared.cursor();
    let reply = json!({"id":id,"text":"休息一下吧。"});
    a.ok("companion_say",reply.clone());
    assert!(app.worker.shared.events_since(cursor).1.contains(&json!(["companion_reply",session,"休息一下吧。"])));
    a.fails("companion_say",reply);
    assert_eq!(app.ui("companion_link",&[])["delivery"]["last"]["stage"],"replied");
    for n in 1..=2 {
        app.ui("practice_sample",&[json!({"session":session,"key":"piece","seq":n,"score_actions":{"high":n}})]);
    }
    app.ui("connect",&[json!(false)]);
    is("idle");
    let q: Value = serde_json::from_slice(&std::fs::read(store::home().join("practice.json")).unwrap()).unwrap();
    assert_eq!(q["pending"].as_array().unwrap().len(),1);
    assert_eq!(q["pending"][0]["reason"],"end");
    let progress=app.ui("companion_link",&[]);
    assert_eq!(progress["delivery"]["next"],"end");
    assert!(progress["delivery"]["wait"].as_u64().unwrap()>0);
    assert_eq!(q["pending"][0]["summary"]["session"],session);
    assert_eq!(q["pending"][0]["summary"]["scores"][0]["score_actions"]["high"],2);
    app.ui("companion_pref",&[json!("kagura"),json!(false)]);
    app.ui("connect",&[json!(true)]);
    is("ok");
    a.fails("get_practice_context",json!({"id":id}));
    drop(input);
    assert!(bridge.wait().unwrap().success());
    let status = a.ok("amp_status", json!({}));
    assert_eq!(status["max_master"], 50.0);
    let guide = a.call("tone_guide", json!({})).1;
    for (_, name) in AMPS { // 指南不能漏掉型号，也不能写错
        assert!(guide.contains(name) || ["Bass", "Acoustic", "Flat"].contains(&name.split(" / ").next().unwrap()), "{name}");
    }
    for row in guide.lines().filter(|l| l.starts_with('|') && l.matches('|').count() == 6 && l.contains(" + ") && l.contains(" / ") && !l.starts_with("| Style")) {
        let (amp, cab) = row.split('|').nth(2).unwrap().trim().split_once(" + ").unwrap();
        assert!(AMPS.iter().any(|(_, n)| *n == amp) && CABINETS.contains(&cab), "{row}");
    }
    let prompt = a.rpc("prompts/get", json!({"name": "song_tone", "arguments": {"song": "晴天"}}));
    assert!(prompt["messages"][0]["content"]["text"].as_str().unwrap().contains("晴天"));
    let first = a.ok("get_tone", json!({}))["tone"].clone();
    assert_eq!((&first["amp"], &first["master"]), (&json!("Crunch / Classic"), &json!(30.0)));

    state.lock().unwrap().lossy = true;
    let got = a.ok("set_tone", json!({"amp": "crunch / boutique", "cabinet": "Boutique 2x12", "gain": 42, "master": 90, "middle": 62, "treble": null,
        "compressor": {"on": true, "sustain": 35}, "modulation": {"type": "chorus", "rate": 20}, "reverb": {"on": true, "type": "hall", "mix": 25, "decay": 40},
        "gate": {"on": false, "threshold_db": -60}, "title": "晴天 - 前奏", "comment": "用琴颈拾音器"}));
    let t = got["tone"].clone();
    assert_eq!(json!([t["amp"], t["cabinet"], t["gain"], t["bass"], t["master"]]), json!(["Crunch / Boutique", "Boutique 2x12", 42.0, 30.0, 50.0]));
    assert!(got["warnings"][0].as_str().unwrap().contains("limit") && got.get("not_accepted_by_amp").is_none(), "{got}");
    assert_eq!(t["reverb"], json!({"on": true, "type": "hall", "mix": 25.0, "tone": 50.0, "decay": 40.0, "predelay": 50.0}));
    assert_eq!(json!([t["modulation"]["type"], t["modulation"]["on"], t["modulation"]["rate"], t["gate"]["on"], t["gate"]["threshold_db"], t["compressor"]["on"]]), json!(["chorus", false, 20.0, false, -60.0, true]));
    assert_eq!(app.ui("boot", &[])["card"], json!(["晴天 - 前奏", "用琴颈拾音器"]));

    // 只换箱头时，箱体和噪声门要保持不变（音箱自己会重置它们）
    let kept = a.ok("set_tone", json!({"amp": "Lead / Modern"}))["tone"].clone();
    let mut want = t.clone();
    want["amp"] = json!("Lead / Modern");
    assert_eq!(kept, want);
    a.ok("undo", json!({}));
    // 音箱确认了却没生效的改动必须报告
    state.lock().unwrap().stuck_cabinet = Some(10.0);
    assert_eq!(a.ok("set_tone", json!({"cabinet": "Bypass"}))["not_accepted_by_amp"], json!(["GuitarProc SpkSimType"]));
    state.lock().unwrap().stuck_cabinet = None;
    a.ok("undo", json!({}));

    // 错误参数不能改动音箱
    let snapshot = || {
        let s = state.lock().unwrap();
        (s.values.clone(), s.models.clone())
    };
    let before = snapshot();
    assert!(a.fails("set_tone", json!({"amp": "Marshall", "gain": 10})).contains("Choose one of"));
    assert!(a.fails("set_tone", json!({"reverb": {"time": 10}, "gain": 10})).contains("no setting \"time\""));
    for bad in [json!({"gain": 101}), json!({"gain": -1}), json!({"gain": "5"}), json!({"reverb": {"wat": 1}}), json!({"delay": {"type": "echo"}}), json!({"wat": 1}), json!({})] {
        a.fails("set_tone", bad);
    }
    assert_eq!(snapshot(), before);

    assert_eq!(a.ok("list_presets", json!({"query": "blues"}))["presets"], json!(["2. Blues Two"]));
    let got = a.ok("load_preset", json!({"name": "earlyvh"}));
    assert_eq!(json!([got["tone"]["amp"], got["tone"]["cabinet"], got["tone"]["master"]]), json!(["Special / Classic", "Vintage 4x12", 50.0]));
    let got = a.ok("load_preset", json!({"name": "1. EarlyVH", "keep_master": false}));
    assert!(got["tone"]["master"] == 50.0 && got["warnings"].is_array(), "预设是 69，应被上限挡住");
    assert!(a.fails("load_preset", json!({"name": "nope"})).contains("No single preset"));

    a.ok("select_guitar",json!({"id":"LP"}));
    let saved = a.ok("save_tone", json!({"name": "../测试:音色"}));
    assert_eq!(Path::new(saved["file"].as_str().unwrap()).parent().unwrap(), store::presets_dir());
    assert!(a.fails("save_tone", json!({"name": "../测试:音色"})).contains("already exists"));
    assert!(a.ok("list_presets", json!({"query": "测试"}))["presets"][0].as_str().unwrap().starts_with('★'));

    let sidecar = Path::new(saved["file"].as_str().unwrap()).with_extension("rig.json");
    assert!(sidecar.exists());
    a.ok("set_guitar",json!({"id":"LP","settings":{"position":"bridge"}}));
    let presets = a.ok("list_presets",json!({"query":"测试"}));
    let key = presets["presets"][0].as_str().unwrap();
    assert_eq!(presets["rigs"][key]["position"],"neck");
    a.ok("load_preset",json!({"name":key}));
    let after = a.ok("get_guitar",json!({}));
    assert_eq!(after["suggested"]["settings"]["position"],"neck");
    assert_eq!(after["guitar"]["current"]["position"],"bridge");
    a.ok("undo",json!({}));
    assert!(a.ok("get_guitar",json!({}))["suggested"].is_null());
    a.ok("select_guitar",json!({"id":""}));

    // 导入外来文件
    let outside = factory.parent().unwrap().parent().unwrap().join("outside");
    let mut p = demo.clone();
    let mut tune = |k: &str, v: Value| {
        p["data"]["tone"]["THRGroupAmp"][k] = v;
        p.clone()
    };
    tune("@asset", json!("THR30_Blondie"));
    let file = save(&tune("Drive", json!(0.7589)), &outside.join("过载 演示.thrl6p"));
    let before = snapshot();
    assert_eq!(a.ok("import_presets", json!({"path": file}))["imported"], json!(["★ 过载 演示"]));
    assert_eq!(a.ok("import_presets", json!({"path": format!("\"{file}\"")}))["imported"], json!(["★ 过载 演示"]), "相同内容不应重复");
    save(&tune("Drive", json!(0.5)), &outside.join("过载 演示.thrl6p"));
    assert_eq!(a.ok("import_presets", json!({"path": file}))["imported"], json!(["★ 过载 演示 (2)"]), "不同内容不应覆盖");
    save(&tune("Drive", json!(7)), &outside.join("坏的.thrl6p"));
    tune("Drive", json!(0.5));
    save(&tune("@asset", json!("Marshall")), &outside.join("未知.thrl6p"));
    std::fs::write(outside.join("乱.thrl6p"), "[1]").unwrap();
    let mixed = a.ok("import_presets", json!({"path": outside.display().to_string()}));
    assert!(mixed["imported"] == json!(["★ 过载 演示 (2)"]) && mixed["failed"].as_object().unwrap().len() == 3, "{mixed}");
    assert!(a.fails("import_presets", json!({"path": outside.join("无.thrl6p").display().to_string()})).contains("not found"));
    assert_eq!(snapshot(), before, "导入不应改变声音");
    let got = a.ok("load_preset", json!({"name": "过载 演示"}));
    assert_eq!(json!([got["tone"]["amp"], got["tone"]["gain"], got["tone"]["master"]]), json!(["Lead / Boutique", 75.9, 50.0]));
    if let Ok(real) = std::env::var("TEST_PRESET") { // 用真实下载的文件核对一遍
        let name = a.ok("import_presets", json!({"path": real}))["imported"][0].clone();
        let mut want = thr30ii::control::describe(&preset::read(Path::new(&real)).unwrap());
        want["master"] = json!(50.0);
        assert_eq!(a.ok("load_preset", json!({"name": name}))["tone"], want);
        a.ok("undo", json!({}));
        println!("real preset ok: {name}");
    }

    state.lock().unwrap().lossy = false; // 丢包重试上面已经测够了
    built_in_ai(&app, &state);
    for _ in 0..4 { // AI 成功调了五次，撤销过一次
        a.ok("undo", json!({}));
    }

    let mut back = Value::Null;
    for _ in 0..4 {
        back = a.ok("undo", json!({}))["tone"].clone();
    }
    assert_eq!(back, first);
    assert!(a.fails("undo", json!({})).contains("Nothing to undo"));
    assert!(state.lock().unwrap().log.iter().all(|c| ![(1, 13), (1, 14), (0, 14)].contains(c)), "不应写入用户记忆或系统设置");

    // 界面的操作
    let ui = |method: &str, args: Value| app.ui(method, args.as_array().unwrap());
    let cursor = std::cell::Cell::new(ui("boot", json!([]))["cursor"].clone());
    let settle = |want: &str| {
        for _ in 0..200 {
            let got = ui("poll", json!([cursor.take()]));
            cursor.set(got[0].clone());
            for e in got[1].as_array().unwrap() {
                assert_ne!(e[0], "error", "{e}");
                if e[0] == want {
                    return e.clone();
                }
            }
        }
        panic!("no {want} event")
    };
    assert_eq!(ui("load", json!(["1. EarlyVH", true])), json!({}));
    assert_eq!(settle("loaded"), json!(["loaded", "1. EarlyVH", []]));
    assert_eq!(state.lock().unwrap().values[&("Amp".into(), "Master".into())], 0.3f32 as f64);
    assert_eq!(ui("model", json!(["Amp", "THR10_Flat"])), json!({}));
    settle("state");
    assert_eq!(a.ok("get_tone", json!({}))["tone"]["cabinet"], "Vintage 4x12");
    ui("set_param", json!(["Amp", "Drive", 0.75]));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(state.lock().unwrap().values[&("Amp".into(), "Drive".into())], 0.75);
    ui("restore", json!([]));
    settle("loaded");
    assert_eq!(a.ok("get_tone", json!({}))["tone"], first);
    assert_eq!(ui("save", json!(["测试", false])), json!({}));
    assert!(settle("saved")[2].as_array().unwrap().contains(&json!("★ 测试")));
    assert_eq!(ui("save", json!(["测试", false])), json!({"exists": "测试"}));
    ui("set_limit", json!([70]));
    assert_eq!(a.ok("amp_status", json!({}))["max_master"], 70.0);
    assert_eq!(store::max_master(), 70.0);

    // 打开谱就换上它的音色；同一首歌换版本不动；自己点过的下次还用；关掉谱不动
    let songs = store::home().join("songs");
    let presets: Vec<_> = store::library().into_iter().filter(|(n, _)| !n.starts_with('★')).map(|(_, p)| p).collect();
    for (from, to) in [(0, "甲/音色/Yamaha THR/音色X-甲-SOLO.thrl6p"), (1, "甲/音色/Yamaha THR/音色X-甲-节奏.thrl6p"), (2, "乙/乙.thrl6p")] {
        std::fs::create_dir_all(songs.join(to).parent().unwrap()).unwrap();
        let text = std::fs::read_to_string(&presets[from]).unwrap() + &" ".repeat(from); // 内容相同的会被当成重复
        std::fs::write(songs.join(to), text).unwrap();
    }
    for score in ["甲/甲.gp", "甲/甲 教学版.gp", "乙/乙.gp5"] {
        std::fs::write(songs.join(score), "").unwrap();
    }
    store::save_setting("scores_dir", json!(songs)).unwrap();
    ui("follow", json!([true]));
    let titles = Arc::new(Mutex::new(vec!["Guitar Pro 8".to_string()]));
    let seen = titles.clone();
    app.follow_scores(true, move || seen.lock().unwrap().clone());
    let open = |title: &str| *titles.lock().unwrap() = vec![title.to_string()];
    let page = |want: Value| {
        for _ in 0..50 {
            if ui("boot", json!([]))["score"] == want {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("score is {}, not {want}", ui("boot", json!([]))["score"]);
    };
    open("甲");
    assert_eq!(settle("loaded")[1], "音色X-甲-节奏");
    page(json!({"title": "甲", "now": 0, "tones": ["节奏", "SOLO"]}));
    open("甲 教学版 - Guitar Pro 8");
    page(json!({"title": "甲 教学版", "now": 0, "tones": ["节奏", "SOLO"]}));
    assert_eq!(ui("score_tone", json!([1])), Value::Null);
    assert_eq!(settle("loaded")[1], "音色X-甲-SOLO");
    open("乙");
    assert_eq!(settle("loaded")[1], "乙");
    open("甲 教学版");
    assert_eq!(settle("loaded")[1], "音色X-甲-SOLO", "记得上次点的");
    open("Guitar Pro 8");
    page(Value::Null);
    // 在程序里打开谱，效果一样，而且不受 Guitar Pro 影响
    let shelf = ui("scores", json!([]));
    let names: Vec<_> = shelf["scores"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    let number = names.iter().position(|n| *n == "乙.gp5").unwrap();
    assert_eq!((shelf["scores"][number]["tones"].clone(), shelf["scores"][number]["place"].clone()), (json!(true), json!("乙")));
    assert_eq!(ui("open_score", json!([number])), json!({}));
    assert_eq!(settle("loaded")[1], "乙");
    page(json!({"title": "乙", "now": 0, "tones": ["乙"]}));
    assert_eq!(app.score_bytes(number), Some(vec![]));
    assert_eq!(app.score_bytes(99), None);
    assert!(ui("score_save", json!(["甲"]))["error"].as_str().unwrap().contains("换了"));
    assert_eq!(ui("score_save", json!(["乙"])), json!({}));
    page(json!({"title": "乙", "now": 0, "tones": ["我存的", "乙"]}));
    assert_eq!(ui("score_save", json!(["乙"])), json!({"exists": "乙"}));
    assert!(ui("delete", json!([1]))["error"].as_str().unwrap().contains("自己存的"), "谱旁边的音色不能删");
    assert_eq!(ui("delete", json!([0])), Value::Null);
    page(json!({"title": "乙", "now": null, "tones": ["乙"]}));
    let gone = store::home().join("删掉的音色");
    assert!(gone.join("乙.thrl6p").exists() && !store::presets_dir().join("乙.thrl6p").exists());
    assert_eq!(ui("score_save", json!(["乙"])), json!({}));
    assert_eq!(ui("delete", json!(["★ 乙"])), Value::Null);
    assert!(gone.join("乙 (2).thrl6p").exists(), "同名的也要留着");
    assert!(ui("delete", json!(["★ 乙"])).get("error").is_some());
    ui("close_score", json!([]));
    page(Value::Null);
    ui("follow", json!([false]));

    // 本机接口拒绝没有口令的请求和来自网页的请求
    let (token, status) = (store::token(false).unwrap(), r#"{"method":"status"}"#);
    let good = format!("POST /api HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nX-THR-Token: {token}\r\n");
    assert_eq!(http(port, &good, status).0, 200);
    for bad in [format!("POST /api HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n"), format!("{good}Origin: http://evil.example\r\n"), good.replace(&token, "x"),
                format!("POST /api HTTP/1.0\r\nHost: evil.example\r\nX-THR-Token: {token}\r\n")] {
        assert_eq!(http(port, &bad, status).0, 403);
    }
    assert_eq!(http(port, &good, "{").0, 400);

    // MCP 走 HTTP
    let mcp_port = thr30ii::mcp::http_port();
    let mut web = Command::new(exe()).args(["mcp", "--http"]).spawn().unwrap();
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        if TcpStream::connect(("127.0.0.1", mcp_port)).is_ok() {
            break;
        }
    }
    let head = format!("POST /mcp HTTP/1.0\r\nHost: 127.0.0.1:{mcp_port}\r\nContent-Type: application/json\r\n");
    let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"amp_status","arguments":{}}}"#;
    let (code, text) = http(mcp_port, &head, call);
    assert!(code == 200 && text.contains("connected"), "{text}");
    assert_eq!(http(mcp_port, &format!("{head}Origin: http://evil.example\r\n"), call).0, 403);
    assert_eq!(http(mcp_port, &head, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).0, 202);
    web.kill().unwrap();
    let _ = web.wait();
    drop(a.process.stdin.take());
    assert!(a.process.wait().unwrap().success(), "agent 关掉后，MCP 进程应自己退出");
    app.worker.stop();
}

/// 假的 AI 服务：记下请求，按顺序给出准备好的回答。
fn fake_ai(port: u16, answers: Vec<(u16, Value)>) -> std::thread::JoinHandle<Vec<(String, Value)>> {
    let server = TcpListener::bind(("127.0.0.1", port)).unwrap();
    std::thread::spawn(move || {
        answers.into_iter().map(|(code, answer)| {
            let mut s = BufReader::new(server.accept().unwrap().0);
            let (mut head, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                s.read_line(&mut line).unwrap();
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
                head += &line;
            }
            let mut body = vec![0; length];
            s.read_exact(&mut body).unwrap();
            let text = answer.to_string();
            write!(s.get_mut(), "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{text}", text.len()).unwrap();
            (head, serde_json::from_slice(&body).unwrap())
        }).collect()
    })
}

fn built_in_ai(app: &App, state: &Mutex<State>) {
    let ui = |method: &str, args: Value| app.ui(method, args.as_array().unwrap());
    let url = std::env::var("THR_AI_TEST_URL").unwrap();
    let port: u16 = url.rsplit(':').next().unwrap().parse().unwrap();
    let error = |v: Value| v["error"].as_str().unwrap_or_else(|| panic!("no error in {v}")).to_string();
    assert!(error(ui("ai", json!(["晴天"]))).contains("密钥"));
    assert!(error(ui("ai_save", json!(["k", "", "http://evil.example"]))).contains("https"));
    let config = ui("ai_save", json!(["sk-test-secret", "", ""]));
    assert_eq!(config, json!({"api": "anthropic", "base_url": "", "model": "claude-opus-5-6", "has_key": true, "ready": true}));
    assert!(!ui("boot", json!([])).to_string().contains("sk-test-secret"), "密钥不能回到界面");
    assert!(error(ui("ai_save", json!(["k", "", "", "openai"]))).contains("模型名"));
    let other = ui("ai_save", json!(["", "m", "https://other.example", "openai"]));
    assert_eq!((&other["has_key"], &other["ready"]), (&json!(false), &json!(false)), "密钥不能带到别的服务");
    assert!(error(ui("ai", json!(["晴天"]))).contains("密钥"));
    assert_eq!(ui("ai_save", json!(["", "", "", "anthropic"])), config, "换回来还记得原来的密钥");

    let tone = json!({"title": "晴天 - 间奏", "comment": "用琴颈拾音器。", "amp": "Lead/Boutique", "cabinet": "Vox AC30 2x12", "gain": 68, "master": 95, "bass": 48, "middle": 62, "treble": 58,
        "compressor": {"on": false, "sustain": 20, "level": 50},
        "modulation": {"on": false, "type": "tremolo", "mix": 1, "rate": 2, "speed": 33, "depth": 4, "feedback": 5, "predelay": 6},
        "delay": {"on": true, "type": "tape", "mix": 18, "time": 38, "feedback": 30, "bass": 50, "treble": 50},
        "reverb": {"on": true, "type": "hall", "mix": 15, "time": 9, "tone": 50, "decay": 45, "predelay": 10}, "gate": {"on": true, "threshold_db": -200, "release": 30}});
    let message = |text: String, stop: &str| json!({"id": "msg_1", "type": "message", "role": "assistant", "model": "claude-opus-5-6", "content": [{"type": "text", "text": text}],
        "stop_reason": stop, "stop_sequence": null, "usage": {"input_tokens": 1, "output_tokens": 1}});
    let denied = json!({"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}});
    let service = fake_ai(port, vec![(200, message(tone.to_string(), "end_turn")), (401, denied), (200, message(String::new(), "refusal"))]);
    let done = ui("ai", json!(["周杰伦 晴天"]));
    assert!(done.get("error").is_none(), "{done}");
    let card = ui("boot", json!([]))["card"].clone();
    assert_eq!(card, json!(["晴天 - 间奏", "用琴颈拾音器。"]));
    {
        let s = state.lock().unwrap();
        let v = |u: &str, p: &str| (s.values[&(u.to_string(), p.to_string())] * 100.0).round();
        assert_eq!((s.models["Amp"].as_str(), s.models["FX2"].as_str(), v("Amp", "Drive"), v("FX4", "Decay"), v("GuitarProc", "Thresh")), ("THR30_Blondie", "BiasTremolo", 68.0, 45.0, -9600.0));
        assert_eq!(v("Amp", "Master"), 50.0, "AI 也不能超过主音量上限");
    }
    assert_eq!(ui("ai_chat", json!([])), "晴天 - 间奏");
    let after = state.lock().unwrap().values.clone();
    assert!(error(ui("ai", json!(["温暖一点"]))).contains("密钥不对"));
    assert!(error(ui("ai", json!(["温暖一点"]))).contains("换个说法"));
    assert_eq!(state.lock().unwrap().values, after, "AI 出错时不应改动音箱");
    let seen = service.join().unwrap();
    let (head, body) = &seen[0];
    let head = head.to_lowercase();
    assert!(head.starts_with("post /v1/messages") && head.contains("bearer sk-test-secret") && head.contains("server-side-fallback-2026-07-01"), "{head}");
    assert_eq!(json!([body["model"], body["fallbacks"], body["output_config"]["effort"]]), json!(["claude-opus-5-6", "default", "low"]));
    assert!(body["messages"][0].to_string().contains("晴天") && body["system"].to_string().contains("Lead / Boutique"));
    assert!(!body["messages"].to_string().contains("Current tone"), "点歌不带当前音色");
    assert!(seen[1].1["messages"].to_string().contains("Current tone"), "接着改要带");
    assert!(seen[1].1["messages"].to_string().contains("周杰伦 晴天"), "要带上上一次的要求");
    assert!(!body["messages"].to_string().contains("conversation so far"), "第一次没有历史");

    // 兼容 Claude 接口的其他服务：不用指定输出格式，回答外面包着别的字也能认
    let service = fake_ai(port, vec![(400, json!({"type": "error", "error": {"type": "invalid_request_error", "message": "output_config"}})), (200, message(format!("好的：\n```json\n{tone}\n```"), "end_turn"))]);
    ui("ai_save", json!(["other-key", "some-model", url]));
    let done = ui("ai", json!(["再来一次"]));
    assert!(done.get("error").is_none(), "{done}");
    let seen = service.join().unwrap();
    assert_eq!(seen[0].1["output_config"]["effort"], "low");
    let (head, body) = &seen[1];
    assert!(head.to_lowercase().contains("x-api-key: other-key") && !head.contains("anthropic-beta") && body["model"] == "some-model" && body.get("output_config").is_none(), "{head}");
    let said = body["messages"].to_string();
    assert!(said.contains("周杰伦 晴天") && !said.contains("温暖一点"), "只记调成功的：{said}");

    // 接着改：记得整轮对话，也知道哪次被撤销了；换一首就从头来
    let service = fake_ai(port, vec![(200, message(tone.to_string(), "end_turn")), (200, message(tone.to_string(), "end_turn"))]);
    ui("undo", json!([]));
    ui("ai", json!(["低音少一点"]));
    assert_eq!(ui("ai_new", json!([])), Value::Null);
    ui("ai", json!(["另一首歌"]));
    let seen = service.join().unwrap();
    let said = seen[0].1["messages"].to_string();
    assert!(said.contains("周杰伦 晴天") && said.contains("再来一次") && said.matches("took it back").count() == 1, "{said}");
    assert!(!seen[1].1["messages"].to_string().contains("conversation so far"));
    assert_eq!(ui("ai_forget", json!([]))["has_key"], false);

    // OpenAI 接口：本机服务不用密钥；不认 response_format 就去掉再问；回答前面可以有思考过程
    let reply = |text: String, finish: &str| json!({"id": "c", "object": "chat.completion", "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": finish}]});
    let config = ui("ai_save", json!(["", "local-model", format!("{url}/v1/chat/completions"), "openai"]));
    assert_eq!(config, json!({"api": "openai", "base_url": format!("{url}/v1"), "model": "local-model", "has_key": false, "ready": true}));
    let mut tone = tone;
    tone["gain"] = json!(22);
    let service = fake_ai(port, vec![(400, json!({"error": {"message": "reasoning_effort is not supported"}})), (400, json!({"error": {"message": "response_format is not supported"}})), (200, reply(format!("<think>{{先想想}}</think>{tone}"), "stop"))]);
    let done = ui("ai", json!(["轻一点"]));
    assert!(done.get("error").is_none(), "{done}");
    assert_eq!((state.lock().unwrap().values[&("Amp".to_string(), "Drive".to_string())] * 100.0).round(), 22.0);
    let seen = service.join().unwrap();
    assert!(seen[0].0.to_lowercase().starts_with("post /v1/chat/completions"), "{}", seen[0].0);
    assert_eq!(json!([seen[0].1["model"], seen[0].1["response_format"]["type"], seen[2].1.get("response_format"), seen[0].1["reasoning_effort"], seen[1].1.get("reasoning_effort")]), json!(["local-model", "json_object", null, "low", null]));
    assert!(seen[2].1["messages"][0].to_string().contains("Lead / Boutique") && seen[2].1["messages"][1].to_string().contains("轻一点"));

    ui("ai_save", json!(["sk-openai", "m", format!("{url}/v1"), "openai"]));
    let after = state.lock().unwrap().values.clone();
    let service = fake_ai(port, vec![(401, json!({"error": {"message": "bad key"}})), (429, json!({"error": {"message": "You exceeded your current quota"}})),
        (200, reply("{".into(), "length")), (200, reply("你好".into(), "stop")), (200, json!({"hello": 1}))]);
    for expected in ["密钥不对", "额度", "没答完整", "看不懂", "不是 OpenAI 格式"] {
        let text = error(ui("ai", json!(["晴天"])));
        assert!(text.contains(expected), "{text}");
    }
    assert_eq!(state.lock().unwrap().values, after, "AI 出错时不应改动音箱");
    assert!(service.join().unwrap()[0].0.to_lowercase().contains("authorization: bearer sk-openai"));
}
