//! THR-II 的 SysEx 帧，以及 BLE-MIDI 的分包和重组。
//!
//! 帧：F0 | 00 01 0C | family model 4D | ab cnt part | last_hi last_lo | payload | F7。
//! payload 每 7 字节编码成 8 字节，第一个字节收集 7 个最高位；解码后多为小端 32 位字。

pub const IDENTITY_REQUEST: [u8; 6] = [0xF0, 0x7E, 0x7F, 0x06, 0x01, 0xF7];
const LINE6: [u8; 3] = [0x00, 0x01, 0x0C];
pub const SUB_ID: u8 = 0x4D;

fn encode7(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() * 8 / 7 + 8);
    for group in raw.chunks(7) {
        let at = out.len();
        out.push(0);
        for i in 0..7 {
            let byte = group.get(i).copied().unwrap_or(0);
            if byte & 0x80 != 0 {
                out[at] |= 1 << (6 - i);
            }
            out.push(byte & 0x7F);
        }
    }
    out
}

fn decode7(coded: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(coded.len());
    for group in coded.chunks_exact(8) {
        for (i, byte) in group[1..].iter().enumerate() {
            out.push(if group[0] & (1 << (6 - i)) != 0 { byte | 0x80 } else { *byte });
        }
    }
    out
}

pub fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub fn unpack(data: &[u8]) -> Vec<u32> {
    data.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub family: u8,
    pub model: u8,
    pub ab: u8,
    pub counter: u8,
    pub part: u8,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn encode(&self) -> Vec<u8> {
        assert!((1..=256).contains(&self.payload.len()));
        let last = self.payload.len() - 1;
        let mut out = vec![0xF0];
        out.extend(LINE6);
        out.extend([self.family, self.model, SUB_ID, self.ab, self.counter & 0x7F, self.part, (last >> 4) as u8, (last & 15) as u8]);
        out.extend(encode7(&self.payload));
        out.push(0xF7);
        out
    }

    /// 不是音箱控制帧时返回 None。
    pub fn decode(m: &[u8]) -> Option<Frame> {
        if m.len() < 13 || m[0] != 0xF0 || m[m.len() - 1] != 0xF7 || m[1..4] != LINE6 || m[6] != SUB_ID {
            return None;
        }
        let last = (m[10] as usize) << 4 | m[11] as usize;
        let mut payload = decode7(&m[12..m.len() - 1]);
        payload.truncate(last + 1);
        Some(Frame { family: m[4], model: m[5], ab: m[7], counter: m[8], part: m[9], payload })
    }

    pub fn words(&self) -> Vec<u32> {
        unpack(&self.payload)
    }
}

#[derive(Debug, Clone)]
pub struct Identity {
    pub family: u8,
    pub model: u8,
    pub firmware: u32,
}

/// F0 7E dev 06 02 mfr(3) fam(2) model(2) ver(4) F7
pub fn parse_identity(m: &[u8]) -> Option<Identity> {
    if m.len() < 17 || m[..2] != [0xF0, 0x7E] || m[3..5] != [0x06, 0x02] {
        return None;
    }
    let minor = (m[14] / 10) << 4 | m[14] % 10; // 固件号里次版本是 BCD
    Some(Identity { family: m[8] & 0x7F, model: m[10] & 0x7F, firmware: u32::from_be_bytes([m[15], minor, m[13], m[12]]) })
}

/// 把一条 SysEx 切成 BLE-MIDI 数据包，每包不超过 room 字节。
pub fn packetize(message: &[u8], room: usize, millis: u64) -> Vec<Vec<u8>> {
    let stamp = (millis & 0x1FFF) as u16;
    let (header, ts) = (0x80 | (stamp >> 7) as u8, 0x80 | (stamp & 0x7F) as u8);
    let mut packets = vec![];
    let mut current = vec![header, ts, 0xF0];
    for &byte in &message[1..message.len() - 1] {
        if current.len() >= room {
            packets.push(std::mem::replace(&mut current, vec![header]));
        }
        current.push(byte);
    }
    if current.len() + 2 > room {
        packets.push(std::mem::replace(&mut current, vec![header]));
    }
    current.extend([ts, 0xF7]);
    packets.push(current);
    packets
}

#[derive(Default)]
pub struct Reassembler(Option<Vec<u8>>);

impl Reassembler {
    pub fn feed(&mut self, packet: &[u8]) -> Vec<Vec<u8>> {
        let (mut done, mut i) = (vec![], 1);
        while i < packet.len() {
            if packet[i] & 0x80 == 0 {
                if let Some(b) = &mut self.0 {
                    b.push(packet[i]);
                }
                i += 1;
                continue;
            }
            match packet.get(i + 1).filter(|b| **b & 0x80 != 0) {
                None => {
                    i += 1;
                    continue;
                }
                Some(0xF0) => self.0 = Some(vec![0xF0]),
                Some(0xF7) => {
                    if let Some(mut b) = self.0.take() {
                        b.push(0xF7);
                        done.push(b);
                    }
                }
                _ => {}
            }
            i += 2;
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_survive_every_packet_size() {
        for len in [1, 6, 7, 8, 55, 210, 256] {
            let payload: Vec<u8> = (0..len).map(|i| (i * 37 + 129) as u8).collect();
            let frame = Frame { family: 0x24, model: 2, ab: 1, counter: 99, part: 3, payload };
            let bytes = frame.encode();
            assert_eq!(Frame::decode(&bytes).unwrap(), frame);
            for room in [20, 21, 55, 93, 180] {
                let (mut r, mut got) = (Reassembler::default(), vec![]);
                for p in packetize(&bytes, room, 0x1FFF) {
                    assert!(p.len() <= room);
                    got.extend(r.feed(&p));
                }
                assert_eq!(got, [bytes.clone()]);
            }
        }
    }

    #[test]
    fn identity_gives_the_firmware_word() {
        let m = [0xF0, 0x7E, 0x7F, 6, 2, 0, 1, 0xC, 0x24, 0, 2, 0, 0x62, 0, 50, 1, 0xF7];
        assert_eq!(parse_identity(&m).unwrap().firmware, 0x01500062);
    }
}
