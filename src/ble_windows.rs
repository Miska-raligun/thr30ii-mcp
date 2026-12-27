//! Windows 蓝牙：直接用系统的 WinRT 接口连接 LE_THRII，走标准 BLE-MIDI 服务。

use crate::client::Midi;
use crate::error::{Error, Result};
use crate::sysex::{Reassembler, packetize};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};
use windows::Devices::Bluetooth::Advertisement::*;
use windows::Devices::Bluetooth::GenericAttributeProfile::*;
use windows::Devices::Bluetooth::{BluetoothAddressType, BluetoothLEDevice};
use windows::Devices::Enumeration::*;
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataReader, DataWriter};
use windows::core::{GUID, RuntimeType};
use windows_future::{AsyncStatus, IAsyncOperation};

const CHARACTERISTICS: [GUID; 2] = [GUID::from_u128(0x7772e5db_3868_4112_a1a9_f2669d106bf3), GUID::from_u128(0x00006bf3_0000_1000_8000_00805f9b34fb)];
const NOT_FOUND: &str = "没找到音箱。请打开音箱电源，并关掉手机和 iPad 的蓝牙；还不行就把音箱关机再开。";

impl From<windows::core::Error> for Error {
    fn from(e: windows::core::Error) -> Self {
        Error::Link(format!("蓝牙出错：{} ({:08x})", e.message(), e.code().0))
    }
}

fn link<T>(text: &str) -> Result<T> {
    Err(Error::Link(text.into()))
}

struct Limit<'a> {
    end: Instant,
    stop: &'a AtomicBool,
}

impl Limit<'_> {
    fn new(seconds: u64, stop: &AtomicBool) -> Limit<'_> {
        Limit { end: Instant::now() + Duration::from_secs(seconds), stop }
    }

    fn over(&self) -> bool {
        self.stop.load(SeqCst) || Instant::now() >= self.end
    }

    /// 等系统的异步操作完成；超时或程序要退出时取消它。
    fn wait<T: RuntimeType + 'static>(&self, op: windows::core::Result<IAsyncOperation<T>>) -> Result<T> {
        let op = op?;
        while op.Status()? == AsyncStatus::Started {
            if self.over() {
                let _ = op.Cancel();
                return link("蓝牙操作超时");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(op.GetResults()?)
    }
}

/// 找到音箱并连上。先按配对记录直连，不行再扫描。
pub fn open(stop: &AtomicBool) -> Result<Box<dyn Midi>> {
    let paired = paired_amp(stop).unwrap_or_else(|e| {
        crate::log!("can't list paired devices: {e}");
        None
    });
    if let Some((address, _)) = &paired {
        crate::log!("connecting to the paired amp");
        match Ble::open(*address, true, &Limit::new(8, stop)) {
            Ok(ble) => return Ok(Box::new(ble)),
            Err(e) => crate::log!("paired connect failed: {e}"),
        }
        pause(1500, stop);
    }
    let Some(address) = scan(&Limit::new(12, stop))? else { return link(NOT_FOUND) };
    crate::log!("found the amp");
    if let Some((_, info)) = paired {
        // 音箱在，却用旧配对连不上：密钥已失效，清掉后重新配对。只删它自己的控制配对，不碰放音乐的那个
        let result = Limit::new(10, stop).wait(info.Pairing()?.UnpairAsync());
        crate::log!("removed the stale pairing: {:?}", result.and_then(|r| Ok(r.Status()?)));
    }
    // 音箱只在一小段时间内广播，搜到后要立刻连续尝试，不能等下一轮扫描
    let mut last = Error::Link("已取消".into());
    for attempt in 1..=4 {
        if stop.load(SeqCst) {
            break;
        }
        match Ble::open(address, false, &Limit::new(17, stop)) {
            Ok(ble) => return Ok(Box::new(ble)),
            Err(e) => {
                crate::log!("attempt {attempt} failed: {e}");
                last = e;
            }
        }
        pause(500, stop);
    }
    Err(Error::Link(format!("找到了音箱但连接中断，正在重试。（{last}）")))
}

fn pause(millis: u64, stop: &AtomicBool) {
    let end = Instant::now() + Duration::from_millis(millis);
    while Instant::now() < end && !stop.load(SeqCst) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn is_amp(name: &str) -> bool {
    name.to_uppercase().contains("THR")
}

fn paired_amp(stop: &AtomicBool) -> Result<Option<(u64, DeviceInformation)>> {
    let selector = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)?;
    for info in Limit::new(10, stop).wait(DeviceInformation::FindAllAsyncAqsFilter(&selector))? {
        if is_amp(&info.Name()?.to_string()) {
            // 设备标识以 aa:bb:cc:dd:ee:ff 结尾
            let id = info.Id()?.to_string();
            let hex: String = id.chars().rev().take(17).collect::<Vec<_>>().into_iter().rev().filter(|c| *c != ':').collect();
            if let Ok(address) = u64::from_str_radix(&hex, 16) {
                return Ok(Some((address, info)));
            }
        }
    }
    Ok(None)
}

fn scan(limit: &Limit) -> Result<Option<u64>> {
    let (tx, rx) = mpsc::channel();
    let watcher = BluetoothLEAdvertisementWatcher::new()?;
    watcher.SetScanningMode(BluetoothLEScanningMode::Active)?;
    let token = watcher.Received(&TypedEventHandler::new(move |_, args: windows::core::Ref<BluetoothLEAdvertisementReceivedEventArgs>| {
        if let Some(args) = args.as_ref()
            && is_amp(&args.Advertisement()?.LocalName()?.to_string())
        {
            let _ = tx.send(args.BluetoothAddress()?);
        }
        Ok(())
    }))?;
    watcher.Start().map_err(|e| Error::Link(format!("无法扫描蓝牙，请确认电脑蓝牙已打开。（{}）", e.message())))?;
    let mut found = None;
    while found.is_none() && !limit.over() {
        found = rx.recv_timeout(Duration::from_millis(100)).ok();
        if found.is_none() && watcher.Status()? == BluetoothLEAdvertisementWatcherStatus::Aborted {
            return link("无法扫描蓝牙，请确认电脑蓝牙已打开。");
        }
    }
    let _ = watcher.Stop();
    let _ = watcher.RemoveReceived(token);
    Ok(found)
}

struct Ble {
    device: BluetoothLEDevice,
    session: Option<GattSession>,
    services: Vec<GattDeviceService>,
    characteristic: Option<(GattCharacteristic, i64)>,
    option: GattWriteOption,
    room: usize,
    rx: mpsc::Receiver<Vec<u8>>,
}

impl Ble {
    fn open(address: u64, paired: bool, limit: &Limit) -> Result<Ble> {
        // 配对记录里没有地址类型，音箱用的是随机地址；扫描到的交给系统判断
        let device = limit.wait(if paired {
            BluetoothLEDevice::FromBluetoothAddressWithBluetoothAddressTypeAsync(address, BluetoothAddressType::Random)
        } else {
            BluetoothLEDevice::FromBluetoothAddressAsync(address)
        })?;
        let (tx, rx) = mpsc::channel();
        // 先建好对象再继续，中途失败时由 Drop 收尾，不会占着音箱
        let mut ble = Ble { device, session: None, services: vec![], characteristic: None, option: GattWriteOption::WriteWithoutResponse, room: 20, rx };
        let session = limit.wait(GattSession::FromDeviceIdAsync(&ble.device.BluetoothDeviceId()?))?;
        session.SetMaintainConnection(true)?;
        ble.session = Some(session.clone());
        let found = limit.wait(ble.device.GetGattServicesAsync())?;
        if found.Status()? != GattCommunicationStatus::Success {
            return link("读不到音箱的蓝牙服务");
        }
        let services: Vec<_> = found.Services()?.into_iter().collect();
        ble.services = services.clone();
        let mut target = None;
        for service in services {
            let result = limit.wait(service.GetCharacteristicsAsync())?;
            if result.Status()? == GattCommunicationStatus::Success {
                for c in result.Characteristics()? {
                    if CHARACTERISTICS.contains(&c.Uuid()?) {
                        target = Some(c);
                    }
                }
            }
        }
        let Some(target) = target else { return link("已连上音箱，但没有找到它的蓝牙控制通道。") };
        while session.SessionStatus()? != GattSessionStatus::Active {
            if limit.over() {
                return link("连接音箱超时");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let parts = Mutex::new(Reassembler::default());
        let token = target.ValueChanged(&TypedEventHandler::new(move |_, args: windows::core::Ref<GattValueChangedEventArgs>| {
            if let Some(args) = args.as_ref() {
                let reader = DataReader::FromBuffer(&args.CharacteristicValue()?)?;
                let mut packet = vec![0; reader.UnconsumedBufferLength()? as usize];
                reader.ReadBytes(&mut packet)?;
                for message in parts.lock().unwrap().feed(&packet) {
                    let _ = tx.send(message);
                }
            }
            Ok(())
        }))?;
        ble.characteristic = Some((target.clone(), token));
        if let Err(e) = subscribe(&target, limit) {
            // 音箱要求加密：首次使用需与 Windows 配对
            if !ble.alive() {
                return Err(e);
            }
            crate::log!("notify refused ({e}); pairing with the amp");
            let pairing = Limit::new(40, limit.stop);
            pair(&ble.device, &pairing)?;
            subscribe(&target, &pairing)?;
        }
        if !target.CharacteristicProperties()?.contains(GattCharacteristicProperties::WriteWithoutResponse) {
            ble.option = GattWriteOption::WriteWithResponse;
        }
        ble.room = (session.MaxPduSize()? as usize).saturating_sub(3).clamp(20, 180);
        crate::log!("connected, packet size {}", ble.room);
        Ok(ble)
    }
}

fn subscribe(c: &GattCharacteristic, limit: &Limit) -> Result<()> {
    let status = limit.wait(c.WriteClientCharacteristicConfigurationDescriptorAsync(GattClientCharacteristicConfigurationDescriptorValue::Notify))?;
    if status == GattCommunicationStatus::Success { Ok(()) } else { link(&format!("subscribe: status {}", status.0)) }
}

fn pair(device: &BluetoothLEDevice, limit: &Limit) -> Result<()> {
    let info = limit.wait(DeviceInformation::CreateFromIdAsync(&device.DeviceInformation()?.Id()?))?;
    if info.Pairing()?.IsPaired()? {
        return Ok(());
    }
    let custom = info.Pairing()?.Custom()?;
    let token = custom.PairingRequested(&TypedEventHandler::new(|_, args: windows::core::Ref<DevicePairingRequestedEventArgs>| {
        args.as_ref().map_or(Ok(()), |a| a.Accept())
    }))?;
    let mut status = DevicePairingResultStatus::Failed;
    for level in [DevicePairingProtectionLevel::EncryptionAndAuthentication, DevicePairingProtectionLevel::Encryption, DevicePairingProtectionLevel::Default] {
        status = limit.wait(custom.PairWithProtectionLevelAsync(DevicePairingKinds::ConfirmOnly, level))?.Status()?;
        if status != DevicePairingResultStatus::ProtectionLevelCouldNotBeMet {
            break;
        }
    }
    let _ = custom.RemovePairingRequested(token);
    if [DevicePairingResultStatus::Paired, DevicePairingResultStatus::AlreadyPaired].contains(&status) {
        crate::log!("paired");
        return Ok(());
    }
    link(&format!("和音箱配对失败（{}）", status.0))
}

impl Midi for Ble {
    fn write(&mut self, message: &[u8]) -> Result<()> {
        static CLOCK: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
        let Some((c, _)) = &self.characteristic else { return link("蓝牙已断开") };
        let never = AtomicBool::new(false);
        for packet in packetize(message, self.room, CLOCK.elapsed().as_millis() as u64) {
            let writer = DataWriter::new()?;
            writer.WriteBytes(&packet)?;
            let status = Limit::new(5, &never).wait(c.WriteValueWithOptionAsync(&writer.DetachBuffer()?, self.option))?;
            if status != GattCommunicationStatus::Success {
                return link(&format!("蓝牙发送失败（{}）", status.0));
            }
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> Option<Vec<u8>> {
        self.rx.recv_timeout(timeout).ok()
    }

    fn alive(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.SessionStatus().is_ok_and(|s| s == GattSessionStatus::Active))
    }
}

impl Drop for Ble {
    fn drop(&mut self) {
        if let Some((c, token)) = self.characteristic.take() {
            let _ = c.RemoveValueChanged(token);
        }
        std::thread::sleep(Duration::from_millis(100)); // 关得太快时，系统蓝牙有时会卡住
        for service in self.services.drain(..) {
            let _ = service.Close();
        }
        if let Some(session) = self.session.take() {
            let _ = session.SetMaintainConnection(false);
            let _ = session.Close();
        }
        let _ = self.device.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "需要蓝牙；只扫描，不连接"]
    fn radio_works() {
        let stop = AtomicBool::new(false);
        println!("paired: {}", paired_amp(&stop).unwrap().is_some());
        println!("advertising: {}", scan(&Limit::new(6, &stop)).unwrap().is_some());
    }
}
