"""Windows 蓝牙 LE MIDI 传输层（bleak / WinRT）。

音箱以 LE_THRII 名称广播标准 BLE-MIDI 服务；SysEx 协议与 USB 完全相同。
"""
from __future__ import annotations

import asyncio
import queue
import threading
import time

from . import log

LOG = log.get("ble")
MIDI_CHARACTERISTICS = ("7772e5db-3868-4112-a1a9-f2669d106bf3",
                        "00006bf3-0000-1000-8000-00805f9b34fb")


class DeviceNotFound(RuntimeError):
    pass


def packetize(message: bytes, room: int) -> list[bytes]:
    """把一条 SysEx (F0..F7) 切成 BLE-MIDI 数据包，每包不超过 room 字节。"""
    stamp = int(time.monotonic() * 1000) & 0x1FFF
    header, ts = 0x80 | (stamp >> 7), 0x80 | (stamp & 0x7F)
    packets, current = [], bytearray((header, ts, 0xF0))
    for byte in message[1:-1]:
        if len(current) >= room:
            packets.append(bytes(current))
            current = bytearray((header,))
        current.append(byte)
    if len(current) + 2 > room:
        packets.append(bytes(current))
        current = bytearray((header,))
    current.extend((ts, 0xF7))
    packets.append(bytes(current))
    return packets


class Reassembler:
    """把 BLE-MIDI 数据包还原成完整的 SysEx。"""

    def __init__(self):
        self.buffer: bytearray | None = None

    def feed(self, packet: bytes) -> list[bytes]:
        done, i = [], 1
        while i < len(packet):
            byte = packet[i]
            if not byte & 0x80:
                if self.buffer is not None:
                    self.buffer.append(byte)
                i += 1
                continue
            status = packet[i + 1] if i + 1 < len(packet) and packet[i + 1] & 0x80 else None
            if status == 0xF0:
                self.buffer = bytearray((0xF0,))
            elif status == 0xF7:
                if self.buffer is not None:
                    done.append(bytes(self.buffer) + b"\xf7")
                self.buffer = None
            i += 1 if status is None else 2
        return done


class RawMidi:
    """阻塞式接口；内部用独立线程跑 asyncio。"""

    kind = "Bluetooth"

    def __init__(self, scan_seconds: float = 12.0):
        self.messages: queue.Queue[bytes] = queue.Queue()
        self._reassembler = Reassembler()
        self._client = self._char = None
        self._room = 20
        self.path = "bluetooth"
        self._loop = asyncio.new_event_loop()
        self._thread = threading.Thread(target=self._loop.run_forever, name="thr-ble", daemon=True)
        self._thread.start()
        try:
            self._run(self._connect(scan_seconds), scan_seconds + 110)
        except BaseException:
            self.close()
            raise

    def _run(self, coro, timeout: float):
        future = asyncio.run_coroutine_threadsafe(coro, self._loop)
        try:
            return future.result(timeout)
        except TimeoutError:
            future.cancel()
            raise OSError("蓝牙操作超时") from None

    async def _connect(self, scan_seconds: float) -> None:
        paired = await self._paired_amp()
        if paired is not None:
            for _attempt in range(1):
                try:
                    LOG.info("Connecting to the paired amp")
                    return await self._open(paired, 8)
                except Exception as err:
                    LOG.info("Paired connect failed: %r", err)
                    await self._abandon()
                    await asyncio.sleep(1.5)
        from bleak import BleakScanner
        try:
            device = await BleakScanner.find_device_by_filter(
                lambda d, adv: "THR" in (adv.local_name or d.name or "").upper(), timeout=scan_seconds)
        except Exception as err:
            raise DeviceNotFound(f"无法扫描蓝牙，请确认电脑蓝牙已打开。（{err}）") from err
        if device is None:
            raise DeviceNotFound("没找到音箱。请打开音箱电源，并关掉手机和 iPad 的蓝牙；"
                                 "还不行就长按音箱蓝牙键约 3 秒直到灯闪。")
        LOG.info("Found %s", device.name)
        if paired is not None:  # 音箱在，却用旧配对连不上：密钥已失效，清掉后重新配对
            await self._forget(paired.address)
        # 音箱只在一小段时间内广播，搜到后要立刻连续尝试，不能等下一轮扫描
        for attempt in range(1, 5):
            try:
                return await self._open(device, 12)
            except DeviceNotFound:
                raise
            except Exception as err:
                last = err
                LOG.warning("Attempt %d failed: %r", attempt, err)
                await self._abandon()
                await asyncio.sleep(0.5)
        raise DeviceNotFound(f"找到了音箱但连接中断，正在重试。（{last or type(last).__name__}）") from last

    @staticmethod
    async def _paired_amp():
        """在 Windows 的配对记录里找音箱，不依赖广播。"""
        from bleak.backends.device import BLEDevice
        from winrt.windows.devices.bluetooth import BluetoothLEDevice
        from winrt.windows.devices.enumeration import DeviceInformation
        try:
            found = await DeviceInformation.find_all_async_aqs_filter(
                BluetoothLEDevice.get_device_selector_from_pairing_state(True))
            return next((BLEDevice(x.id[-17:].upper(), x.name, None) for x in found if "THR" in x.name.upper()), None)
        except Exception as err:
            LOG.info("Can't list paired devices: %r", err)
            return None

    @staticmethod
    async def _forget(address: str) -> None:
        """只删除这台音箱自己的 LE 控制配对，不影响放音乐的那个蓝牙配对。"""
        from winrt.windows.devices.bluetooth import BluetoothLEDevice
        from winrt.windows.devices.enumeration import DeviceInformation
        for info in await DeviceInformation.find_all_async_aqs_filter(
                BluetoothLEDevice.get_device_selector_from_pairing_state(True)):
            if info.id.upper().endswith(address) and "THR" in info.name.upper():
                result = await info.pairing.unpair_async()
                LOG.info("Removed the stale pairing: %s", result.status)

    async def _abandon(self) -> None:
        client, self._client = self._client, None
        if client is not None:
            try:
                await client.disconnect()
            except Exception:
                pass

    async def _open(self, device, timeout: float) -> None:
        from bleak import BleakClient
        # 扫描到的设备用默认参数（真机上成功过的写法）；只有配对记录没有地址类型时才指定
        options = {"winrt": {"address_type": "random"}} if device.details is None else {}
        client = self._client = BleakClient(device, timeout=timeout, **options)
        await asyncio.wait_for(client.connect(), timeout + 5)
        self._char = next((c for s in client.services for c in s.characteristics
                           if c.uuid.lower() in MIDI_CHARACTERISTICS), None)
        if self._char is None:
            raise DeviceNotFound("已连上音箱，但没有找到它的蓝牙控制通道。")
        try:
            await client.start_notify(self._char, self._on_notify)
        except Exception as err:  # 音箱要求加密：首次使用需与 Windows 配对
            if not client.is_connected:
                raise
            LOG.info("Notify refused (%s); pairing with the amp", err)
            await client.pair()
            LOG.info("Paired")
            await client.start_notify(self._char, self._on_notify)
        self._response = "write-without-response" not in self._char.properties
        self._room = max(20, min(self._char.max_write_without_response_size, 180))
        LOG.info("Connected, packet size %d", self._room)

    def _on_notify(self, _char, data: bytearray) -> None:
        for message in self._reassembler.feed(bytes(data)):
            log.frame("RX", message, "ble")
            self.messages.put(message)

    def write(self, data: bytes) -> None:
        log.frame("TX", data, "ble")

        async def send():
            for packet in packetize(data, self._room):
                await self._client.write_gatt_char(self._char, packet, response=self._response)
        try:
            self._run(send(), 5)
        except OSError:
            raise
        except Exception as err:
            raise OSError(f"蓝牙发送失败：{err}") from err

    def receive(self, timeout: float | None = None) -> bytes | None:
        try:
            return self.messages.get(timeout=timeout) if timeout else self.messages.get_nowait()
        except queue.Empty:
            return None

    def alive(self) -> bool:
        return self._client is not None and self._client.is_connected

    def close(self) -> None:
        if self._client is not None:
            try:
                self._run(self._client.disconnect(), 5)
            except Exception:
                pass
        self._loop.call_soon_threadsafe(self._loop.stop)


def open_transport(via: str = "auto", bluetooth: bool = True) -> RawMidi:
    return RawMidi()


def release_bluetooth() -> None:
    """只在 USB 模式下有意义，这里不需要。"""
