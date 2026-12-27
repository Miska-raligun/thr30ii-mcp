//! THR-II 的控制协议：解锁、读取、修改。只改当前音色，从不写用户记忆和系统设置。
//!
//! 协议资料来自 Martin Zwerschke 的逆向笔记，移植自 0xTHR-II (MIT, Dan Michael)。

use crate::error::{Error, Result};
use crate::patch::{self, Patch, Val};
use crate::symbols150;
use crate::sysex::{Frame, IDENTITY_REQUEST, Identity, parse_identity, unpack, words};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const GLOBAL_UNIT: u32 = 0xFFFF_FFFF;
const NOT_ACK: u32 = 0xFFFF_FFFF;
const TYPE_ENUM: u32 = 2;
const TYPE_FLOAT: u32 = 4;
pub const FW_150: u32 = 0x0150_0062;

/// 传输整条 SysEx 的通道：蓝牙，或测试用的模拟音箱。
pub trait Midi: Send {
    fn write(&mut self, message: &[u8]) -> Result<()>;
    fn receive(&mut self, timeout: Duration) -> Option<Vec<u8>>;
    fn alive(&self) -> bool;
}

pub enum Event {
    Param { unit: String, param: String, value: f64 },
    /// 换了型号，或调出了用户记忆，需要重新读取。
    Reload,
}

pub struct Thr {
    midi: Box<dyn Midi>,
    family: u8,
    model: u8,
    pub firmware: u32,
    symbols: Vec<String>,
    events: VecDeque<Event>,
    pub missed: u32,
    counters: [u8; 2],
}

impl Thr {
    pub fn connect(mut midi: Box<dyn Midi>) -> Result<Thr> {
        let id = Self::identify(midi.as_mut())?;
        let mut thr = Thr { midi, family: id.family, model: id.model, firmware: id.firmware, symbols: vec![], events: VecDeque::new(), missed: 0, counters: [0; 2] };
        thr.drain(Duration::from_millis(300));
        if let Some(fw) = thr.command(0, 0x01, &[])?.0.first() {
            thr.firmware = *fw;
        }
        let key = match thr.firmware {
            0x0130_0063 => 0x686F_BEEB,
            0x0131_006B => 0x9809_EB24,
            0x0140_0061 => 0x7986_615C,
            _ => 0xDD54_CD72,
        };
        if !thr.accepted(0x04, &[key])? {
            return Err(Error::Amp(format!("音箱拒绝了控制请求，固件 {} 可能还不支持。", thr.firmware_text())));
        }
        if let Err(e) = thr.command(1, 0x01, &[]) {
            crate::log!("no answer to the B-group firmware question: {e}");
        }
        thr.symbols = if thr.firmware == FW_150 { symbols150::table() } else { thr.download_symbols()? };
        thr.missed = 0;
        Ok(thr)
    }

    fn identify(midi: &mut dyn Midi) -> Result<Identity> {
        for _ in 0..4 {
            midi.write(&IDENTITY_REQUEST)?;
            let end = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < end {
                if let Some(id) = midi.receive(Duration::from_millis(200)).and_then(|m| parse_identity(&m)) {
                    crate::log!("amp identified, firmware {:08x}", id.firmware);
                    return Ok(id);
                }
            }
        }
        Err(Error::Timeout)
    }

    pub fn firmware_text(&self) -> String {
        let [a, b, c, d] = self.firmware.to_be_bytes();
        format!("{a}.{b:x}.{c:x}{}", d as char)
    }

    pub fn alive(&self) -> bool {
        self.midi.alive()
    }

    fn send(&mut self, ab: u8, payload: Vec<u8>) -> Result<()> {
        let counter = self.counters[ab as usize];
        self.counters[ab as usize] = (counter + 1) & 0x7F;
        self.midi.write(&Frame { family: self.family, model: self.model, ab, counter, part: 0, payload }.encode())
    }

    /// 带参数的 A 组命令分两帧发：先发命令头，再发参数。
    fn command(&mut self, ab: u8, op: u32, body: &[u32]) -> Result<(Vec<u32>, Vec<u8>)> {
        let body = words(body);
        self.send(ab, words(&[op, body.len() as u32]))?;
        if !body.is_empty() {
            self.send(ab, body)?;
        }
        self.answer(ab, Duration::from_secs(if op == 0x03 { 10 } else { 2 }))
    }

    fn accepted(&mut self, op: u32, body: &[u32]) -> Result<bool> {
        Ok(self.command(0, op, body)?.0.first() != Some(&NOT_ACK))
    }

    fn answer(&mut self, ab: u8, timeout: Duration) -> Result<(Vec<u32>, Vec<u8>)> {
        let end = Instant::now() + timeout;
        let (mut total, mut data, mut next) = (None, vec![], 0u8);
        while let Some(m) = self.midi.receive(end.saturating_duration_since(Instant::now())) {
            let Some(f) = Frame::decode(&m) else { continue };
            let w = f.words();
            if total.is_none() && f.ab == ab && f.part == 0 && w.len() >= 2 && w[0] == 1 {
                total = Some(w[1] as usize);
                data.extend(&f.payload[8..]);
                next = 1;
            } else if total.is_some() && f.ab == ab && f.part == next {
                data.extend(&f.payload);
                next = next.wrapping_add(1);
            } else {
                self.queue(&f);
                continue;
            }
            if let Some(t) = total.filter(|t| data.len() >= *t) {
                data.truncate(t);
                self.missed = 0;
                return Ok((unpack(&data), data));
            }
        }
        self.missed += 1;
        crate::log!("timed out waiting for an answer (group {ab}, {} of {total:?} bytes)", data.len());
        Err(Error::Timeout)
    }

    fn drain(&mut self, time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            if let Some(f) = self.midi.receive(Duration::from_millis(50)).and_then(|m| Frame::decode(&m)) {
                self.queue(&f);
            }
        }
    }

    fn queue(&mut self, f: &Frame) {
        let w = f.words();
        if f.part != 0 || w.is_empty() {
            return;
        }
        match (w[0], w.len()) {
            (4, 6..) => {
                let value = if w[4] == TYPE_FLOAT { f32::from_bits(w[5]) as f64 } else { w[5] as f64 };
                let unit = if w[2] == GLOBAL_UNIT { "global".into() } else { self.symbol(w[2] as usize) };
                self.events.push_back(Event::Param { unit, param: self.symbol(w[3] as usize), value });
            }
            (3, 4..) => self.events.push_back(Event::Reload),
            (2, 6..) if w[5] != 1 => self.events.push_back(Event::Reload),
            _ => {}
        }
    }

    /// 读取音箱主动发来的事件。
    pub fn poll_events(&mut self, timeout: Duration) -> Vec<Event> {
        let mut next = self.midi.receive(timeout);
        while let Some(m) = next {
            if let Some(f) = Frame::decode(&m) {
                self.queue(&f);
            }
            next = self.midi.receive(Duration::ZERO);
        }
        self.events.drain(..).collect()
    }

    fn symbol(&self, key: usize) -> String {
        self.symbols.get(key).cloned().unwrap_or_else(|| format!("0x{key:04x}"))
    }

    fn key(&self, name: &str) -> Result<u32> {
        let found = self.symbols.iter().position(|s| s == name);
        found.map(|i| i as u32).ok_or_else(|| Error::UnknownSymbol(name.into()))
    }

    fn download_symbols(&mut self) -> Result<Vec<String>> {
        crate::log!("downloading the symbol table");
        let data = self.command(0, 0x03, &[])?.1;
        let parse = || -> Option<Vec<String>> {
            let count = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
            let strings = data.get(8 + 12 * count..)?;
            let entries = data.get(8..8 + 12 * count)?.chunks_exact(12).map(unpack);
            entries.map(|e| Some(String::from_utf8_lossy(strings.get(e[0] as usize..(e[0] + e[2]) as usize)?).into_owned())).collect()
        };
        parse().ok_or_else(|| Error::Amp("The amp's symbol table is damaged.".into()))
    }

    pub fn get_global(&mut self, name: &str) -> Result<f64> {
        let w = self.command(0, 0x09, &[GLOBAL_UNIT, self.key(name)?])?.0;
        if w.len() < 3 || w[0] != 0 {
            return Err(Error::Amp(format!("Global parameter {name:?} is not available.")));
        }
        Ok(if w[1] == TYPE_FLOAT { Val::Float(f32::from_bits(w[2]) as f64) } else { Val::Int(w[2]) }.number())
    }

    pub fn set_param(&mut self, unit: &str, param: &str, value: f64) -> Result<bool> {
        let unit = if unit == "global" { GLOBAL_UNIT } else { self.key(unit)? };
        // 固件 1.50 的箱体只认枚举；发浮点数时音箱会确认，但不生效
        let (kind, raw) = if param == "SpkSimType" && self.firmware >= 0x0150_0000 { (TYPE_ENUM, value as u32) } else { (TYPE_FLOAT, (value as f32).to_bits()) };
        self.accepted(0x0A, &[unit, self.key(param)?, kind, raw])
    }

    pub fn set_model(&mut self, unit: &str, model: &str) -> Result<bool> {
        self.accepted(0x08, &[self.key(unit)?, self.key(model)?])
    }

    fn dump(&mut self) -> Result<Patch> {
        self.send(1, words(&[0x0C, 4, 0xFFFF_FFFF]))?;
        let data = self.answer(1, Duration::from_secs(10))?.1;
        let patch = patch::parse(data.get(16..).unwrap_or(&[]), |k| self.symbol(k))?;
        if !patch.units.contains_key("Amp") || !patch.units.contains_key("GuitarProc") {
            return Err(Error::Amp("读到的音色数据无法识别，可能是固件版本不受支持。".into()));
        }
        Ok(patch)
    }

    /// 读取当前音色；回应丢失时再读一次。
    pub fn read_tone(&mut self) -> Result<Patch> {
        match self.dump() {
            Err(Error::Timeout) => {
                self.settle();
                self.dump()
            }
            other => other,
        }
    }

    /// 重发之前，先收走迟到的回应。
    pub fn settle(&mut self) {
        std::thread::sleep(Duration::from_millis(200));
        let late = self.poll_events(Duration::from_millis(50));
        self.events.extend(late);
    }
}
