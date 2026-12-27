//! 模拟音箱，用于测试和 --demo。数据经过真实的 BLE 分包和重组，行为按真机记录。

use crate::client::{FW_150, Midi};
use crate::control::AMPS;
use crate::error::Result;
use crate::patch::{DATA, META, STRUCT_CLOSE, STRUCT_OPEN, UNIT_CLOSE, UNIT_OPEN};
use crate::preset::{AMP_PARAMS, MODEL_PARAMS, model_params};
use crate::symbols150;
use crate::sysex::{Frame, IDENTITY_REQUEST, Reassembler, packetize, words};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
pub struct State {
    pub values: BTreeMap<(String, String), f64>,
    pub models: BTreeMap<String, String>,
    pub globals: BTreeMap<String, f64>,
    /// 收到过的命令（组, 命令号）。
    pub log: Vec<(u8, u32)>,
    /// 每 25 条命令吞掉一条回应，模拟真机上出现过的丢失。
    pub lossy: bool,
    /// 箱体卡在这个值：音箱回复收到，却不生效。
    pub stuck_cabinet: Option<f64>,
}

impl State {
    fn put(&mut self, unit: &str, param: &str, value: f64) {
        self.values.insert((unit.into(), param.into()), value);
    }
}

pub struct FakeAmp {
    pub state: Arc<Mutex<State>>,
    firmware: u32,
    table: Vec<String>,
    rx: Reassembler,
    out: VecDeque<Vec<u8>>,
    head: HashMap<u8, u32>,
}

fn names_140() -> Vec<String> {
    let mut names: Vec<String> = ["GuitarProc", "Y2GuitarFlow", "Amp", "FX1", "FX2", "FX3", "FX4", "GuitarVolume", "AudioVolume"].map(Into::into).into();
    names.extend(AMPS.map(|(a, _)| a.to_string()));
    names.extend(MODEL_PARAMS.map(|(m, _)| m.to_string()));
    let mut params: Vec<String> = AMP_PARAMS.iter().chain(&["Thresh", "GateEnable", "SpkSimType"]).chain(MODEL_PARAMS.iter().flat_map(|(_, p)| *p)).map(|p| p.to_string()).collect();
    params.extend((1..5).flat_map(|n| [format!("FX{n}Enable"), format!("FX{n}Mix")]));
    for name in params.iter().flat_map(|p| [p.clone(), format!("{p}State")]) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

impl FakeAmp {
    pub fn new(fw150: bool) -> FakeAmp {
        let mut s = State::default();
        for (unit, model) in [("Amp", "THR10C_DC30"), ("FX1", "RedComp"), ("FX2", "Phaser"), ("FX3", "TapeEcho"), ("FX4", "StandardSpring")] {
            s.models.insert(unit.into(), model.into());
            for p in if unit == "Amp" { &AMP_PARAMS[..] } else { model_params(model) } {
                s.put(unit, p, if unit == "Amp" { 0.3 } else { 0.25 });
            }
            if unit != "Amp" {
                s.put("GuitarProc", &format!("{unit}Enable"), 0.0);
            }
            if !["Amp", "FX1"].contains(&unit) {
                s.put("GuitarProc", &format!("{unit}Mix"), 0.2);
            }
        }
        for (p, v) in [("GateEnable", 1.0), ("Thresh", -50.0), ("SpkSimType", 3.0)] {
            s.put("GuitarProc", p, v);
        }
        s.globals = [("GuitarVolume".to_string(), 0.4), ("AudioVolume".to_string(), 0.6)].into();
        let (firmware, table) = if fw150 { (FW_150, symbols150::table()) } else { (0x0140_0061, names_140()) };
        FakeAmp { state: Arc::new(Mutex::new(s)), firmware, table, rx: Reassembler::default(), out: VecDeque::new(), head: HashMap::new() }
    }

    /// 同一台音箱的另一条连接，用于重连。
    pub fn again(&self) -> FakeAmp {
        FakeAmp { state: self.state.clone(), firmware: self.firmware, table: self.table.clone(), rx: Reassembler::default(), out: VecDeque::new(), head: HashMap::new() }
    }

    fn key(&self, name: &str) -> u16 {
        self.table.iter().position(|n| n == name).unwrap_or_else(|| panic!("simulated amp has no symbol {name}")) as u16
    }

    fn emit(&mut self, message: Vec<u8>) {
        let mut r = Reassembler::default();
        let got: Vec<_> = packetize(&message, 55, 77).iter().flat_map(|p| r.feed(p)).collect();
        assert_eq!(got, [message]);
        self.out.extend(got);
    }

    fn answer(&mut self, ab: u8, data: Vec<u8>) {
        let mut whole = words(&[1, data.len() as u32]);
        whole.extend(data);
        for (i, part) in whole.chunks(210).enumerate() {
            self.emit(Frame { family: 0x24, model: 2, ab, counter: 0, part: i as u8, payload: part.into() }.encode());
        }
    }

    fn symbols(&self) -> Vec<u8> {
        let (mut entries, mut strings) = (vec![], vec![]);
        for name in &self.table {
            entries.extend(words(&[strings.len() as u32, 0, name.len() as u32]));
            strings.extend(name.as_bytes());
            strings.push(0);
        }
        let mut out = words(&[self.table.len() as u32, (8 + entries.len() + strings.len()) as u32]);
        out.extend(entries);
        out.extend(strings);
        out
    }

    fn dump(&self, s: &State) -> Vec<u8> {
        let values = |unit: &str| -> Vec<u8> {
            let mut out = vec![];
            for ((_, p), v) in s.values.iter().filter(|((u, _), _)| u == unit) {
                let (kind, raw) = if p.ends_with("Enable") { (1, *v as u32) } else if p == "SpkSimType" { (2, *v as u32) } else { (3, (*v as f32).to_bits()) };
                out.extend(self.key(&format!("{p}State")).to_le_bytes());
                out.extend([0, 0, kind, 0]);
                out.extend(raw.to_le_bytes());
            }
            out
        };
        let unit = |name: &str, model: &str, inner: Vec<u8>| -> Vec<u8> {
            [&UNIT_OPEN[..], &self.key(name).to_le_bytes(), &[0; 8], &self.key(model).to_le_bytes(), &[0; 12], &inner, &UNIT_CLOSE].concat()
        };
        let mut inner = values("GuitarProc");
        for (u, m) in &s.models {
            inner.extend(unit(u, m, values(u)));
        }
        let name = "测试\0".as_bytes();
        let title = [&[0, 0, 0, 0, 4, 0][..], &(name.len() as u32).to_le_bytes(), name].concat();
        [&STRUCT_OPEN[..], &META, &title, &STRUCT_CLOSE, &STRUCT_OPEN, &DATA, &unit("GuitarProc", "Y2GuitarFlow", inner), &STRUCT_CLOSE].concat()
    }

    fn handle(&mut self, m: &[u8]) {
        if m == IDENTITY_REQUEST {
            let version = if self.firmware == FW_150 { [0x62, 0, 50, 1] } else { [0x61, 0, 40, 1] };
            return self.emit([&[0xF0, 0x7E, 0x7F, 6, 2, 0, 1, 0x0C, 0x24, 0, 2, 0][..], &version, &[0xF7]].concat());
        }
        let f = Frame::decode(m).expect("a control frame");
        let w = f.words();
        let (op, body) = match self.head.remove(&f.ab) {
            Some(op) => (op, w),
            None if w.len() == 2 && w[1] != 0 => {
                self.head.insert(f.ab, w[0]);
                return;
            }
            None => (w[0], w[2..].to_vec()),
        };
        let shared = self.state.clone();
        let mut s = shared.lock().unwrap();
        s.log.push((f.ab, op));
        let name = |k: u32| self.table[k as usize].clone();
        let reply = match (f.ab, op) {
            (_, 1) => words(&[self.firmware]),
            (0, 4) => words(&[if body == [if self.firmware == FW_150 { 0xDD54_CD72 } else { 0x7986_615C }] { 0 } else { u32::MAX }]),
            (0, 3) => self.symbols(),
            (0, 8) => {
                let (unit, model) = (name(body[0]), name(body[1]));
                s.values.retain(|(u, _), _| *u != unit);
                for p in if unit == "Amp" { &AMP_PARAMS[..] } else { model_params(&model) } {
                    s.put(&unit, p, 0.5);
                }
                if unit == "Amp" {
                    // 真机换箱头时会一并重置箱体和噪声门
                    for (p, v) in [("SpkSimType", 15.0), ("GateEnable", 0.0), ("Thresh", -38.0), ("Decay", 0.6)] {
                        s.put("GuitarProc", p, v);
                    }
                }
                s.models.insert(unit, model);
                words(&[0])
            }
            (0, 9) => words(&[0, 4, (s.globals[&name(body[1])] as f32).to_bits()]),
            (0, 10) => {
                let (param, value) = (name(body[1]), if body[2] == 2 { body[3] as f64 } else { f32::from_bits(body[3]) as f64 });
                if body[0] == u32::MAX {
                    s.globals.insert(param, value);
                } else if param != "SpkSimType" || self.firmware != FW_150 || body[2] == 2 {
                    s.put(&name(body[0]), &param, value); // 真机 1.50：箱体发浮点数时确认了但不生效
                }
                words(&[0])
            }
            (1, 12) => [&[0; 16][..], &self.dump(&s)].concat(),
            other => panic!("unexpected command {other:?}"),
        };
        if let Some(v) = s.stuck_cabinet {
            s.put("GuitarProc", "SpkSimType", v);
        }
        if !(s.lossy && s.log.len() % 25 == 0) {
            drop(s);
            self.answer(f.ab, reply);
        }
    }
}

impl Midi for FakeAmp {
    fn write(&mut self, message: &[u8]) -> Result<()> {
        for packet in packetize(message, 20, 123) {
            for m in self.rx.feed(&packet) {
                assert_eq!(m, message);
                self.handle(&m);
            }
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> Option<Vec<u8>> {
        if self.out.is_empty() {
            std::thread::sleep(timeout);
        }
        self.out.pop_front()
    }

    fn alive(&self) -> bool {
        true
    }
}
