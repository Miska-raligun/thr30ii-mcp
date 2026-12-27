"""THR30II 蓝牙调音台（Windows）。"""
from __future__ import annotations

import ctypes
import logging
import os
import queue
import re
import sys
import tempfile
import threading
import time
from concurrent.futures import Future
from pathlib import Path

HERE = Path(__file__).resolve().parent
os.environ.setdefault("XDG_CACHE_HOME", str(HERE / "cache"))

import control  # noqa: E402
from api_server import Api, Server  # noqa: E402
from control import ControlError  # noqa: E402
from thr2 import log, thrl6p  # noqa: E402
from thr2.client import AMP_NAMES, CABINETS, THR, THRError  # noqa: E402
from thr2.device import RawMidi  # noqa: E402

TITLE = "THR30II 蓝牙调音台"
MY_PRESETS = Path(os.environ.get("THR_PRESET_DIR", HERE / "我的音色"))
FACTORY_DIRS = [Path(p, "Factory Presets") for p in (
    control.factory_dir(), r"C:\Program Files\Yamaha\THR Remote", r"C:\Program Files (x86)\Yamaha\THR Remote") if p]

def open_amp() -> THR:
    thr = THR(RawMidi())
    try:
        thr.connect()
    except BaseException:
        thr.close()
        raise
    return thr


def preset_library() -> list[tuple[str, Path]]:
    """用户音色（带 ★）在前，出厂音色在后。"""
    def number(path):
        match = re.match(r"\d+", path.stem)
        return int(match[0]) if match else 999
    folder = next((d for d in FACTORY_DIRS if d.is_dir()), None)
    factory = sorted(folder.glob("*.thrl6p"), key=number) if folder else []
    return [(f"★ {p.stem}", p) for p in sorted(MY_PRESETS.glob("*.thrl6p"))] + [(p.stem, p) for p in factory]


def translate(err) -> str:
    text = str(err)
    if "isn't answering" in text or "Timed out" in text:
        return "音箱没有回应。请把音箱关机再开机后重试。"
    if "rejected the unlock key" in text:
        return "音箱拒绝了控制请求，这个固件版本可能还不支持。"
    return text or type(err).__name__


class Worker(threading.Thread):
    """独占音箱连接的后台线程；结果通过 out 队列交给界面。"""

    def __init__(self, opener=open_amp):
        super().__init__(daemon=True)
        self.opener, self.out, self.jobs = opener, queue.Queue(), queue.Queue()
        self.pending: dict = {}
        self.lock = threading.Lock()
        self.stopping = threading.Event()
        self.thr = self.refresh_at = None
        self.status = ("busy", "正在启动")
        self.max_master = control.load_settings()["max_master"]
        self.history: list[dict] = []  # agent 每次改动前的音色，供撤销

    def set_param(self, unit, param, value):
        if self.thr is not None:
            with self.lock:
                self.pending[(unit, param)] = float(value)

    def submit(self, name, *args):
        self.jobs.put((name, args, None))

    def call(self, name, *args, timeout=50):
        """从其他线程执行一项操作并等待结果（本机接口用）。"""
        if self.status[0] != "ok":
            raise ControlError(f"The amp isn't connected: {self.status[1]}")
        future = Future()
        self.jobs.put((name, args, future))
        try:
            return future.result(timeout)
        except TimeoutError:
            future.cancel()
            raise ControlError("The amp took too long to answer.") from None

    def set_status(self, state, text):
        self.status = (state, text)
        self.out.put(("status", state, text))

    def run(self):
        while not self.stopping.is_set():
            if self.thr is None:
                self.connect()
                continue
            try:
                self.step()
            except Exception as err:
                log.LOGGER.warning("%r", err)
                if isinstance(err, OSError) or not self.thr.midi.alive() or self.thr.missed >= 2:
                    self.drop("连接断开，正在重连…")
                else:
                    self.out.put(("error", translate(err)))
        if self.thr:
            self.thr.close()

    def connect(self):
        self.set_status("busy", "正在用蓝牙查找音箱…")
        try:
            self.thr = self.opener()
            self.refresh()
            self.set_status("ok", f"已通过蓝牙连接 · 固件 {self.thr.firmware_text}")
        except Exception as err:
            log.LOGGER.warning("connect failed: %r", err)
            self.drop(translate(err))
            self.stopping.wait(0.3)  # 尽量不间断地扫描，免得错过音箱的广播

    def drop(self, reason):
        if self.thr:
            try:
                self.thr.close()
            except Exception:
                pass
        self.thr = None
        with self.lock:
            self.pending.clear()
        self.set_status("off", reason)
        while not self.jobs.empty():
            future = self.jobs.get_nowait()[2]
            if future and future.set_running_or_notify_cancel():
                future.set_exception(ControlError("The amp disconnected."))

    def step(self):
        with self.lock:
            pending, self.pending = self.pending, {}
        for (unit, param), value in pending.items():
            if not self.thr.set_param(unit, param, value):
                self.out.put(("error", f"音箱没有接受 {param} 的改动"))
        try:
            name, args, future = self.jobs.get_nowait()
        except queue.Empty:
            pass
        else:
            self.run_job(getattr(self, "do_" + name), args, future)
        for event in self.thr.poll_events(timeout=0.04):
            if event.opcode == 3 or (event.opcode == 2 and event.param == "recalled"):
                self.refresh_at = time.monotonic() + 0.3
            elif event.opcode == 4:
                self.out.put(("param", event.unit, event.param, event.value))
        if self.refresh_at and time.monotonic() >= self.refresh_at:
            self.refresh()
        if not self.thr.midi.alive():
            raise OSError("link lost")

    @staticmethod
    def run_job(job, args, future):
        if future is None:
            job(*args)
        elif future.set_running_or_notify_cancel():
            try:
                future.set_result(job(*args))
            except ControlError as err:  # 参数问题，与连接无关
                future.set_exception(err)
            except Exception as err:
                future.set_exception(ControlError(f"The amp didn't complete the change: {err}"))
                raise

    def refresh(self):
        self.refresh_at = None
        patch = control.read_tone(self.thr)
        if not patch.find("Amp") or not patch.find("GuitarProc"):
            raise THRError("读到的音色数据无法识别，可能是固件版本不受支持。")
        volumes = {}
        for name in ("GuitarVolume", "AudioVolume"):
            try:
                volumes[name] = self.thr.get_global(name)
            except THRError:
                pass
        preset = thrl6p.from_patch(patch, "当前音色", firmware=self.thr.firmware)
        self.out.put(("state", preset, volumes))
        return preset, volumes

    def report(self, warnings=(), rejected=()):
        """从音箱读回实际音色，作为给 agent 的答复。"""
        preset, volumes = self.refresh()
        answer = {"tone": control.describe(preset),
                  "speaker_volumes": {{"GuitarVolume": "guitar", "AudioVolume": "audio"}[k]: round(v * 100)
                                      for k, v in volumes.items()}}
        if warnings:
            answer["warnings"] = list(warnings)
        if rejected:
            answer["not_accepted_by_amp"] = list(rejected)
        return answer

    def snapshot(self):
        patch = control.read_tone(self.thr)
        return patch, thrl6p.from_patch(patch, "改动前", firmware=self.thr.firmware)

    def remember(self, preset):
        self.history = [*self.history[-29:], preset]

    def do_get(self):
        return self.report()

    def do_set(self, changes, title="", comment=""):
        patch, before = self.snapshot()
        preset, warnings = control.merge(before, changes, self.max_master)
        self.remember(before)
        answer = self.report(warnings, control.send(self.thr, preset, patch))
        self.out.put(("card", title or "agent 特调", comment))
        return answer

    def do_load_for_agent(self, preset, name, keep_master):
        patch, before = self.snapshot()
        source = before if keep_master else preset
        master, warnings = float(source["data"]["tone"]["THRGroupAmp"]["Master"]), []
        if master * 100 > self.max_master:
            master = self.max_master / 100
            warnings.append(f"Master limited to {self.max_master:g}: the user set this limit in the app.")
        self.remember(before)
        answer = self.report(warnings, control.send(self.thr, preset, patch, {("Amp", "Master"): master}))
        self.out.put(("card", name, "agent 从音色库里挑的"))
        return answer

    def do_undo(self):
        if not self.history:
            raise ControlError("Nothing to undo.")
        patch, now = self.snapshot()
        preset, warnings = self.history[-1], []
        master = lambda p: float(p["data"]["tone"]["THRGroupAmp"]["Master"])  # noqa: E731
        allowed = max(self.max_master / 100, master(now))
        if master(preset) > allowed:
            warnings.append(f"Master kept at {allowed * 100:.0f}, within the user's limit, instead of {master(preset) * 100:.0f}.")
        hold = {("Amp", "Master"): min(master(preset), allowed)}
        rejected = control.send(self.thr, preset, patch, hold)
        self.history.pop()
        answer = self.report(warnings, rejected)
        self.out.put(("note", "agent 撤销了一步"))
        return answer

    def do_model(self, unit, model):
        knobs = {}
        if unit == "Amp":  # 换箱头会把旋钮重置到 50，这里还原，避免音量突变
            amp = control.read_tone(self.thr).find("Amp")
            knobs = {k: amp.params[k + "State"] for k in thrl6p.AMP_PARAMS if k + "State" in amp.params}
        if not self.thr.set_unit_type(unit, model):
            self.out.put(("error", "音箱没有接受这个型号"))
        for key, value in knobs.items():
            self.thr.set_param(unit, key, value)
        self.refresh()

    def do_load(self, preset, name, keep_master):
        current = control.read_tone(self.thr)
        hold = {("Amp", "Master"): current.find("Amp").params["MasterState"]} if keep_master else None
        skipped = control.send(self.thr, preset, current, hold)
        self.refresh()
        self.out.put(("loaded", name, skipped))

    def do_save(self, path, name):
        thrl6p.write(thrl6p.from_patch(control.read_tone(self.thr), name, firmware=self.thr.firmware), path)
        self.out.put(("saved", name))


class Bridge:
    """界面（ui/app.js）能调用的方法。pywebview 会公开所有不带下划线的成员。"""

    def __init__(self, worker, pick_files=None):
        self._worker, self._pick_files = worker, pick_files
        self._state = self._original = None
        self._card = ("", "")

    def boot(self):
        """页面打开或刷新时取一次完整状态。"""
        return {"amps": AMP_NAMES, "cabs": CABINETS, "models": thrl6p.MODEL_PARAMS, "presets": self._names(),
                "status": self._worker.status, "state": self._state, "card": self._card,
                "limit": self._worker.max_master}

    def poll(self):
        """取回新事件；没有事件时最多等 0.25 秒。"""
        events, wait = [], 0.25
        while True:
            try:
                kind, *args = self._worker.out.get(timeout=wait) if wait else self._worker.out.get_nowait()
            except queue.Empty:
                return events
            wait = 0
            if kind == "state":
                preset, volumes = args
                self._original = self._original or preset
                self._state = args = [preset["data"]["tone"], volumes]
            elif kind == "card":
                self._card = args
            elif kind in ("library", "saved"):
                args.append(self._names())
            events.append([kind, *args])

    def set_param(self, unit, param, value):
        self._worker.set_param(unit, param, value)

    def model(self, unit, model):
        return self._job("model", unit, model)

    def load(self, name, keep_master):
        path = dict(preset_library()).get(name)
        try:
            preset = thrl6p.read(path) if path else None
        except thrl6p.PresetError as err:
            return {"error": str(err)}
        if preset is None:
            return {"error": "这个音色文件不见了"}
        return self._job("load", preset, name, bool(keep_master))

    def restore(self):
        if self._original is None:
            return {"error": "还没连上音箱"}
        return self._job("load", self._original, "刚连接时的音色", False)

    def undo(self):
        return self._job("undo") if self._worker.history else {"error": "agent 还没改过，没什么可撤销的"}

    def save(self, name, overwrite=False):
        name = re.sub(r'[\\/:*?"<>|\x00-\x1f]', "_", str(name)).strip(" .")[:60]
        if not name:
            return {"error": "起个名字吧"}
        path = MY_PRESETS / (name + ".thrl6p")
        if path.exists() and not overwrite:
            return {"exists": name}
        return self._job("save", path, name)

    def import_files(self):
        names, failed = [], {}
        for path in (self._pick_files() if self._pick_files else None) or ():
            try:
                done, bad = control.import_presets(path, MY_PRESETS)
            except ControlError as err:
                done, bad = [], {str(path): str(err)}
            names += done
            failed |= bad
        if names:
            self._worker.out.put(("library", f"导入了 {len(names)} 个音色"))
        return {"imported": [f"★ {n}" for n in names], "failed": failed}

    def set_limit(self, value):
        value = min(100.0, max(0.0, float(value)))
        self._worker.max_master = value
        control.save_settings({"max_master": value})

    def _names(self):
        return [name for name, _ in preset_library()]

    def _job(self, name, *args):
        if self._worker.thr is None:
            return {"error": "还没连上音箱"}
        self._worker.submit(name, *args)
        return {}


def shorten_webview_paths():
    """WebView2 的 .NET 组件读不了 260 个字符以上的路径；项目放得太深时，复制到临时文件夹再加载。"""
    import shutil
    import webview.util as util
    source = Path(util.__file__).with_name("lib")
    if len(str(source)) < 200:
        return
    target = Path(tempfile.gettempdir()) / "thr30ii-webview"
    shutil.copytree(source, target, dirs_exist_ok=True, ignore=shutil.ignore_patterns("*.jar"))
    original = util.interop_dll_path

    def short_path(name):
        path = Path(original(name))
        return str(target / path.relative_to(source)) if path.is_relative_to(source) else str(path)

    util.interop_dll_path = short_path


def main():
    worker = Worker()
    try:  # 先占端口：已经开着一份时直接退出，避免两份抢音箱、互相覆盖日志
        api = Server(Api(worker, preset_library, MY_PRESETS), control.PORT, control.api_token(create=True))
    except OSError:
        if "--auto" not in sys.argv:
            ctypes.windll.user32.MessageBoxW(None, "调音台已经在运行了。", TITLE, 0x40)
        return
    handler = logging.FileHandler(HERE / "log.txt", mode="w", encoding="utf-8")
    handler.setFormatter(log.FORMAT)
    log.LOGGER.addHandler(handler)
    log.enable_debug("--debug" in sys.argv)
    bleak_log = logging.getLogger("bleak.backends.winrt.client")  # 只记连接过程，便于排查
    bleak_log.addHandler(handler)
    bleak_log.setLevel(logging.DEBUG)

    import webview
    shorten_webview_paths()

    def pick_files():
        return window.create_file_dialog(webview.FileDialog.OPEN, allow_multiple=True,
                                         file_types=("THR 音色 (*.thrl6p)",))

    window = webview.create_window(TITLE, str(HERE / "ui" / "index.html"), js_api=Bridge(worker, pick_files),
                                   width=1280, height=860, min_size=(1100, 780), background_color="#7d1420")

    def ready():  # 窗口打开后才连音箱：连到一半时程序若退出，音箱会卡住，要重启才能再连
        worker.start()
        api.start()

    try:
        webview.start(ready)  # 关窗后返回
    finally:
        worker.stopping.set()
        if worker.is_alive():
            worker.join(timeout=20)


if __name__ == "__main__":
    main()
