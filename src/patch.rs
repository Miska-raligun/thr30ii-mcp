//! 解析音箱读回的音色数据：由 6 字节标记组成，标出 meta/data 段和嵌套的单元。

use crate::error::{Error, Result};
use std::collections::BTreeMap;

pub const STRUCT_OPEN: [u8; 6] = [0, 0, 0, 0x80, 2, 0];
pub const STRUCT_CLOSE: [u8; 6] = [2, 0, 0, 0x80, 0, 0];
pub const UNIT_OPEN: [u8; 6] = [3, 0, 0, 0x80, 7, 0];
pub const UNIT_CLOSE: [u8; 6] = [4, 0, 0, 0x80, 0, 0];
pub const DATA: [u8; 14] = *b"\x01\0\0\0\x01\0\0\x80\x02\0TRTG";
pub const META: [u8; 14] = *b"\x02\0\0\0\x01\0\0\x80\x02\0PSRP";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Val {
    Bool(bool),
    Int(u32),
    Float(f64),
}

impl Val {
    pub fn number(self) -> f64 {
        match self {
            Val::Bool(b) => b as u8 as f64,
            Val::Int(i) => i as f64,
            Val::Float(f) => f,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Unit {
    pub model: String,
    pub params: BTreeMap<String, Val>,
}

#[derive(Debug, Clone, Default)]
pub struct Patch {
    pub units: BTreeMap<String, Unit>,
    pub tempo: Option<f64>,
}

impl Patch {
    pub fn get(&self, unit: &str, param: &str) -> Option<f64> {
        self.units.get(unit)?.params.get(&format!("{param}State")).map(|v| v.number())
    }
}

pub fn parse(data: &[u8], symbol: impl Fn(usize) -> String) -> Result<Patch> {
    let bytes = |at: usize, n: usize| data.get(at..at.saturating_add(n)).ok_or_else(|| Error::Amp("The settings dump is cut short.".into()));
    let u16_at = |at| bytes(at, 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let u32_at = |at| bytes(at, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (mut patch, mut stack, mut meta, mut pos) = (Patch::default(), Vec::<String>::new(), false, 0);
    while pos + 6 <= data.len() {
        let token = &data[pos..pos + 6];
        if token == STRUCT_OPEN {
            let kind = bytes(pos + 6, 14)?;
            if kind != META && kind != DATA {
                return Err(Error::Amp(format!("Unknown structure at offset {pos}")));
            }
            meta = kind == META;
            pos += 20;
        } else if token == STRUCT_CLOSE {
            meta = false;
            pos += 6;
        } else if token == UNIT_OPEN {
            let name = symbol(u16_at(pos + 6)?);
            patch.units.insert(name.clone(), Unit { model: symbol(u16_at(pos + 16)?), ..Default::default() });
            stack.push(name);
            pos += 30;
        } else if token == UNIT_CLOSE {
            stack.pop();
            pos += 6;
        } else {
            let (key, kind, raw) = (u16_at(pos)?, data[pos + 4], u32_at(pos + 6)?);
            pos += 10;
            if kind == 4 {
                pos = pos.saturating_add(raw as usize);
                continue;
            }
            let value = match kind {
                1 => Val::Bool(raw != 0),
                3 => Val::Float(f32::from_bits(raw) as f64),
                _ => Val::Int(raw),
            };
            if meta {
                if key == 3 {
                    patch.tempo = Some(value.number());
                }
            } else if let Some(unit) = stack.last().and_then(|n| patch.units.get_mut(n)) {
                unit.params.insert(symbol(key), value);
            }
        }
    }
    Ok(patch)
}
