//! macOS 和 Linux 蓝牙（btleplug）。配对由系统处理。没有在真机上测过。

use crate::client::Midi;
use crate::error::{Error, Result};
use crate::sysex::{Reassembler, packetize};
use btleplug::api::{Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType};
use btleplug::platform::{Manager, Peripheral};
use futures_util::StreamExt;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use tokio::time::{sleep, timeout};

const CHARACTERISTICS: [u128; 2] = [0x7772e5db_3868_4112_a1a9_f2669d106bf3, 0x00006bf3_0000_1000_8000_00805f9b34fb];

impl From<btleplug::Error> for Error {
    fn from(e: btleplug::Error) -> Self {
        Error::Link(format!("蓝牙出错：{e}"))
    }
}

struct Ble {
    rt: Runtime,
    amp: Peripheral,
    characteristic: Characteristic,
    rx: mpsc::Receiver<Vec<u8>>,
}

pub fn open(_stop: &AtomicBool, halt: &AtomicBool) -> Result<Box<dyn Midi>> {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().map_err(|e| Error::Link(e.to_string()))?;
    let (amp, characteristic, rx) = rt.block_on(connect(halt))?;
    crate::log!("connected");
    Ok(Box::new(Ble { rt, amp, characteristic, rx }))
}

async fn connect(halt: &AtomicBool) -> Result<(Peripheral, Characteristic, mpsc::Receiver<Vec<u8>>)> {
    let missing = |s: &str| Error::Link(s.into());
    let adapter = Manager::new().await?.adapters().await?.into_iter().next().ok_or_else(|| missing("没找到蓝牙适配器"))?;
    adapter.start_scan(ScanFilter::default()).await?;
    let end = Instant::now() + Duration::from_secs(12);
    let mut amp = None;
    while amp.is_none() && Instant::now() < end && !halt.load(SeqCst) {
        sleep(Duration::from_millis(200)).await;
        for p in adapter.peripherals().await? {
            let name = p.properties().await?.and_then(|p| p.local_name).unwrap_or_default();
            if name.to_uppercase().contains("THR") && !name.to_uppercase().contains("WIRELESS") {
                amp = Some(p);
            }
        }
    }
    let _ = adapter.stop_scan().await;
    let amp = amp.ok_or_else(|| missing("没找到音箱。请打开音箱电源，并关掉手机和 iPad 的蓝牙；还不行就把音箱关机再开。"))?;
    let ready = async {
        amp.connect().await?;
        amp.discover_services().await?;
        let c = amp.characteristics().into_iter().find(|c| CHARACTERISTICS.contains(&c.uuid.as_u128()));
        let c = c.ok_or_else(|| missing("已连上音箱，但没有找到它的蓝牙控制通道。"))?;
        let mut packets = amp.notifications().await?;
        amp.subscribe(&c).await?;
        let (tx, rx) = mpsc::channel();
        tokio::spawn(async move {
            let mut parts = Reassembler::default();
            while let Some(p) = packets.next().await {
                for m in parts.feed(&p.value) {
                    let _ = tx.send(m);
                }
            }
        });
        Ok((c, rx))
    };
    match timeout(Duration::from_secs(40), ready).await {
        Ok(Ok((c, rx))) => Ok((amp, c, rx)),
        failed => {
            let _ = amp.disconnect().await;
            Err(failed.map_or_else(|_| missing("连接音箱超时"), |r| r.err().unwrap()))
        }
    }
}

impl Midi for Ble {
    fn write(&mut self, message: &[u8]) -> Result<()> {
        static CLOCK: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
        let quick = self.characteristic.properties.contains(CharPropFlags::WRITE_WITHOUT_RESPONSE);
        let kind = if quick { WriteType::WithoutResponse } else { WriteType::WithResponse };
        for packet in packetize(message, 20, CLOCK.elapsed().as_millis() as u64) {
            let send = async { timeout(Duration::from_secs(5), self.amp.write(&self.characteristic, &packet, kind)).await };
            self.rt.block_on(send).map_err(|_| Error::Link("蓝牙操作超时".into()))??;
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> Option<Vec<u8>> {
        self.rx.recv_timeout(timeout).ok()
    }

    fn alive(&self) -> bool {
        self.rt.block_on(self.amp.is_connected()).unwrap_or(false)
    }
}

impl Drop for Ble {
    fn drop(&mut self) {
        let _ = self.rt.block_on(async { timeout(Duration::from_secs(5), self.amp.disconnect()).await });
    }
}
