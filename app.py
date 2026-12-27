"""THR30II 蓝牙调音台（Windows）。"""
from __future__ import annotations

import logging
import math
import os
import queue
import re
import sys
import threading
import time
import tkinter as tk
from concurrent.futures import Future
from pathlib import Path
from tkinter import filedialog, messagebox, simpledialog, ttk

HERE = Path(__file__).resolve().parent
os.environ.setdefault("XDG_CACHE_HOME", str(HERE / "cache"))

import control  # noqa: E402
from api_server import Api, Server  # noqa: E402
from control import ControlError  # noqa: E402
from thr2 import log, thrl6p  # noqa: E402
from thr2.client import AMP_NAMES, THR, THRError  # noqa: E402
from thr2.device import RawMidi  # noqa: E402

TITLE = "THR30II 蓝牙调音台"
MY_PRESETS = Path(os.environ.get("THR_PRESET_DIR", HERE / "我的音色"))
FACTORY_DIRS = [Path(p, "Factory Presets") for p in (
    control.factory_dir(), r"C:\Program Files\Yamaha\THR Remote", r"C:\Program Files (x86)\Yamaha\THR Remote") if p]

BG, CARD, FG, DIM, ACCENT, TRACK = "#17181b", "#222428", "#eceae4", "#96989e", "#f0a63a", "#3a3d43"
FONT = "Microsoft YaHei UI"

CATEGORIES = [("Clean", "清音"), ("Crunch", "轻过载"), ("Lead", "主音"), ("Hi Gain", "高增益"),
              ("Special", "特殊"), ("Bass", "贝斯"), ("Acoustic", "木吉他"), ("Flat", "平直")]
CHARACTERS = [("Modern", "现代"), ("Boutique", "精品"), ("Classic", "经典")]
AMP_GRID = {tuple(v.split(" / ")): k for k, v in AMP_NAMES.items()}
CABS = ["British 4x12", "American 4x12", "Brown 4x12", "Vintage 4x12", "Fuel 4x12", "Juicy 4x12",
        "Mods 4x12", "American 2x12", "British 2x12", "British Blues", "Boutique 2x12", "Yamaha 2x12",
        "California 1x12", "American 1x12", "American 4x10", "Boutique 1x12", "无箱体（直通）"]
AMP_KNOBS = [("Drive", "增益"), ("Master", "主音量"), ("Bass", "低音"), ("Mid", "中音"), ("Treble", "高音")]
EFFECTS = {
    "FX1": ("压缩", [("RedComp", "压缩")]),
    "FX2": ("调制", [("StereoSquareChorus", "合唱"), ("L6Flanger", "镶边"), ("Phaser", "移相"), ("BiasTremolo", "颤音")]),
    "FX3": ("延迟", [("TapeEcho", "磁带延迟"), ("L6DigitalDelay", "数字延迟")]),
    "FX4": ("混响", [("StandardSpring", "弹簧"), ("LargePlate1", "板式"), ("ReallyLargeHall", "大厅"), ("SmallRoom1", "房间")]),
}
LABELS = {"Sustain": "延音", "Level": "电平", "Freq": "速率", "Speed": "速度", "Depth": "深度", "Pre": "预延迟",
          "Feedback": "反馈", "Time": "时间", "Bass": "低音", "Treble": "高音", "Tone": "音色",
          "Decay": "衰减", "PreDelay": "预延迟"}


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

    def do_set(self, changes):
        patch, before = self.snapshot()
        preset, warnings = control.merge(before, changes, self.max_master)
        self.remember(before)
        answer = self.report(warnings, control.send(self.thr, preset, patch))
        self.out.put(("note", "agent 调整了音色"))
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
        self.out.put(("note", f"agent 加载了 {name}"))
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
            knobs = {k: amp.params[k + "State"] for k, _ in AMP_KNOBS if k + "State" in amp.params}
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


class Knob(tk.Canvas):
    def __init__(self, master, label, command, lo=0.0, hi=1.0, fmt=None):
        super().__init__(master, width=84, height=104, bg=CARD, highlightthickness=0, takefocus=1, cursor="hand2")
        self.label, self.command, self.lo, self.hi = label, command, lo, hi
        self.fmt = fmt or (lambda v: str(round(v * 100)))
        self.value, self.touched, self.focused = lo, 0.0, False
        self.bind("<Button-1>", self.press)
        self.bind("<B1-Motion>", lambda e: self.change(self.start[1] + (self.start[0] - e.y) / 160))
        self.bind("<MouseWheel>", lambda e: self.nudge((1 if e.delta > 0 else -1) * (0.01 if e.state & 1 else 0.02)))
        for key, step in (("<Up>", .01), ("<Right>", .01), ("<Down>", -.01), ("<Left>", -.01)):
            self.bind(key, lambda e, s=step: self.nudge(s))
        self.bind("<FocusIn>", lambda e: self.focus_ring(True))
        self.bind("<FocusOut>", lambda e: self.focus_ring(False))
        self.draw()

    @property
    def fraction(self):
        return (self.value - self.lo) / (self.hi - self.lo)

    def focus_ring(self, on):
        self.focused = on
        self.draw()

    def press(self, event):
        self.focus_set()
        self.start = (event.y, self.fraction)

    def nudge(self, delta):
        self.change(self.fraction + delta)
        return "break"

    def change(self, fraction):
        self.value = self.lo + max(0.0, min(1.0, fraction)) * (self.hi - self.lo)
        self.touched = time.monotonic()
        self.draw()
        self.command(self.value)

    def show(self, value):
        """显示音箱发来的值；用户正在拧这个旋钮时忽略。"""
        if isinstance(value, (int, float)) and time.monotonic() - self.touched > 0.8:
            self.value = max(self.lo, min(self.hi, float(value)))
            self.draw()

    def draw(self):
        self.delete("all")
        box, f = (16, 6, 68, 58), self.fraction
        self.create_arc(*box, start=-45, extent=270, style="arc", width=5, outline=TRACK)
        if f > 0.002:
            self.create_arc(*box, start=225, extent=-270 * f, style="arc", width=5, outline=ACCENT)
        self.create_oval(25, 15, 59, 49, fill="#33363c", outline=ACCENT if self.focused else "#4a4d54")
        a = math.radians(225 - 270 * f)
        self.create_line(42 + 6 * math.cos(a), 32 - 6 * math.sin(a), 42 + 14 * math.cos(a), 32 - 14 * math.sin(a),
                         fill=FG, width=3, capstyle="round")
        self.create_text(42, 70, text=self.fmt(self.value), fill=FG, font=(FONT, 10, "bold"))
        self.create_text(42, 90, text=self.label, fill=DIM, font=(FONT, 9))


def card(master, title):
    outer = tk.Frame(master, bg=CARD, padx=12, pady=8)
    head = tk.Frame(outer, bg=CARD)
    head.pack(fill="x")
    tk.Label(head, text=title, bg=CARD, fg=FG, font=(FONT, 11, "bold")).pack(side="left")
    body = tk.Frame(outer, bg=CARD)
    body.pack(fill="both", expand=True, pady=(6, 0))
    return outer, head, body


def combo(master, values, command, width):
    box = ttk.Combobox(master, values=values, state="readonly", width=width, font=(FONT, 9))
    box.bind("<<ComboboxSelected>>", lambda e: (box.selection_clear(), command(box.current())))
    box.bind("<MouseWheel>", lambda e: "break")
    return box


def check(master, text, command=None, value=False):
    var = tk.BooleanVar(value=value)
    button = tk.Checkbutton(master, variable=var, text=text, bg=CARD, fg=FG, selectcolor=TRACK, activebackground=CARD,
                            activeforeground=FG, font=(FONT, 9), command=lambda: command and command(var.get()))
    button.var = var
    return button


class App:
    def __init__(self, root, worker):
        self.root, self.worker = root, worker
        self.original, self.fx, self.presets = None, {}, []
        root.title(TITLE)
        root.configure(bg=BG)
        style = ttk.Style()
        style.theme_use("clam")
        style.configure("TCombobox", background=TRACK, arrowcolor=FG, bordercolor=TRACK)
        style.map("TCombobox", fieldbackground=[("readonly", TRACK)], foreground=[("readonly", FG)])
        root.option_add("*TCombobox*Listbox.background", TRACK)
        root.option_add("*TCombobox*Listbox.foreground", FG)
        self.build()
        self.reload_presets()
        root.protocol("WM_DELETE_WINDOW", self.quit)
        root.after(30, self.pump)

    def build(self):
        top = tk.Frame(self.root, bg=BG)
        top.pack(fill="x", padx=14, pady=(12, 4))
        self.dot = tk.Label(top, text="●", bg=BG, fg=DIM, font=(FONT, 13))
        self.dot.pack(side="left")
        self.status = tk.Label(top, bg=BG, fg=FG, font=(FONT, 10), justify="left", wraplength=880)
        self.status.pack(side="left", padx=6)
        main = tk.Frame(self.root, bg=BG)
        main.pack(fill="both", expand=True, padx=10, pady=(4, 12))
        left = tk.Frame(main, bg=BG)
        left.pack(side="left", fill="both", expand=True)

        row = tk.Frame(left, bg=BG)
        row.pack(fill="x")
        amp, head, body = card(row, "箱头")
        amp.pack(side="left", fill="both", expand=True, padx=4, pady=4)
        self.cab = combo(head, CABS, lambda i: self.send("GuitarProc", "SpkSimType", i), 15)
        self.cab.pack(side="right")
        tk.Label(head, text="箱体", bg=CARD, fg=DIM, font=(FONT, 9)).pack(side="right", padx=(12, 4))
        self.character = combo(head, [z for _, z in CHARACTERS], self.pick_amp, 6)
        self.character.pack(side="right", padx=4)
        self.category = combo(head, [z for _, z in CATEGORIES], self.pick_amp, 8)
        self.category.pack(side="right", padx=4)
        self.amp_knobs = self.knobs(body, "Amp", AMP_KNOBS)
        volume, _, body = card(row, "音箱音量")
        volume.pack(side="left", fill="both", padx=4, pady=4)
        self.volumes = self.knobs(body, "global", [("GuitarVolume", "吉他"), ("AudioVolume", "音频")])

        grid = tk.Frame(left, bg=BG)
        grid.pack(fill="both", expand=True)
        for i, (unit, (title, models)) in enumerate(EFFECTS.items()):
            outer, head, body = card(grid, title)
            outer.grid(row=i // 2, column=i % 2, sticky="nsew", padx=4, pady=4)
            switch = check(head, "开", lambda on, u=unit: self.send("GuitarProc", u + "Enable", on))
            switch.pack(side="right")
            picker = None
            if len(models) > 1:
                picker = combo(head, [z for _, z in models], lambda n, u=unit, m=models: self.job("model", u, m[n][0]), 9)
                picker.pack(side="right", padx=6)
            self.fx[unit] = {"switch": switch, "picker": picker, "models": [m for m, _ in models], "body": body,
                             "model": None, "knobs": {}, "mix": None}
            self.fx_model(unit, models[0][0])
        grid.columnconfigure((0, 1), weight=1, uniform="fx")

        gate, head, body = card(left, "噪声门")
        gate.pack(fill="x", padx=4, pady=4)
        self.gate = check(head, "开", lambda on: self.send("GuitarProc", "GateEnable", on))
        self.gate.pack(side="right")
        self.gate_knobs = {
            "Thresh": Knob(body, "阈值 dB", lambda v: self.send("GuitarProc", "Thresh", v), -96, 0, lambda v: f"{v:.0f}"),
            "Decay": Knob(body, "释放", lambda v: self.send("GuitarProc", "Decay", v))}
        for knob in self.gate_knobs.values():
            knob.pack(side="left")
        tk.Label(body, text="上下拖动或滚轮调旋钮，按住 Shift 滚动可微调。\n改动即时生效，但只是临时的；\n长按音箱上的记忆按钮可存进音箱。",
                 bg=CARD, fg=DIM, font=(FONT, 9), justify="left").pack(side="left", padx=20)

        side, _, body = card(main, "音色库")
        side.pack(side="left", fill="y", padx=4, pady=4)
        for text, command in (("恢复到刚连接时的音色", self.restore), ("把当前音色存到电脑…", self.save),
                              ("导入音色文件…", self.import_files), ("加载选中的音色", self.load)):
            tk.Button(body, text=text, command=command, bg=TRACK, fg=FG, activebackground=ACCENT, relief="flat",
                      font=(FONT, 10), pady=3).pack(side="bottom", fill="x", pady=2)
        limit = tk.Frame(body, bg=CARD)
        limit.pack(side="bottom", fill="x", pady=(0, 4))
        tk.Label(limit, text="agent 主音量上限", bg=CARD, fg=FG, font=(FONT, 9)).pack(side="left")
        limits = [str(n) for n in range(10, 101, 10)]
        self.limit = combo(limit, limits, lambda i: self.set_limit(float(limits[i])), 5)
        self.limit.set(f"{self.worker.max_master:g}")
        self.limit.pack(side="right")
        self.keep = check(body, "加载时保持主音量不变", value=True)
        self.keep.pack(side="bottom", anchor="w", pady=(6, 2))
        bar = ttk.Scrollbar(body)
        bar.pack(side="right", fill="y")
        self.listbox = tk.Listbox(body, width=27, height=10, bg=BG, fg=FG, selectbackground=ACCENT, selectforeground=BG,
                                  bd=0, highlightthickness=0, font=(FONT, 10), activestyle="none", yscrollcommand=bar.set)
        self.listbox.pack(side="left", fill="both", expand=True)
        bar.config(command=self.listbox.yview)
        self.listbox.bind("<Double-Button-1>", lambda e: self.load())
        self.listbox.bind("<Return>", lambda e: self.load())

    def knobs(self, body, unit, names):
        made = {}
        for param, label in names:
            made[param] = Knob(body, label, lambda v, p=param: self.send(unit, p, v))
            made[param].pack(side="left")
        return made

    def send(self, unit, param, value):
        self.worker.set_param(unit, param, value)

    def job(self, name, *args):
        if self.worker.thr is None:
            self.flash("还没连上音箱")
        else:
            self.worker.submit(name, *args)

    def pick_amp(self, _=None):
        a, b = self.category.current(), self.character.current()
        if a >= 0 and b >= 0:
            self.job("model", "Amp", AMP_GRID[(CATEGORIES[a][0], CHARACTERS[b][0])])

    def fx_model(self, unit, model):
        slot = self.fx[unit]
        if slot["picker"] and model in slot["models"]:
            slot["picker"].current(slot["models"].index(model))
        if slot["model"] == model:
            return
        slot["model"], slot["mix"] = model, None
        for child in slot["body"].winfo_children():
            child.destroy()
        if unit != "FX1":
            slot["mix"] = Knob(slot["body"], "混合", lambda v: self.send("GuitarProc", unit + "Mix", v))
            slot["mix"].pack(side="left")
        slot["knobs"] = self.knobs(slot["body"], unit, [(p, LABELS[p]) for p in thrl6p.MODEL_PARAMS.get(model, ())])

    def show_state(self, preset, volumes):
        tone = preset["data"]["tone"]
        if self.original is None:
            self.original = preset
        amp = tone["THRGroupAmp"]
        category, _, character = AMP_NAMES.get(amp["@asset"], "").partition(" / ")
        for box, options, value in ((self.category, CATEGORIES, category), (self.character, CHARACTERS, character)):
            names = [n for n, _ in options]
            if value in names:
                box.current(names.index(value))
            else:
                box.set("")
        for name, knob in self.amp_knobs.items():
            knob.show(amp.get(name))
        for name, knob in self.volumes.items():
            knob.show(volumes.get(name))
        self.show_param("GuitarProc", "SpkSimType", tone.get("THRGroupCab", {}).get("SpkSimType", -1))
        for group, unit in thrl6p.FX_GROUPS.items():
            if data := tone.get(group):
                self.fx_model(unit, data["@asset"])
                slot = self.fx[unit]
                slot["switch"].var.set(data["@enabled"])
                if slot["mix"]:
                    slot["mix"].show(data.get("@wetDry"))
                for name, knob in slot["knobs"].items():
                    knob.show(data.get(name))
        gate = tone["THRGroupGate"]
        self.gate.var.set(gate["@enabled"])
        for name, knob in self.gate_knobs.items():
            knob.show(gate.get(name))

    def show_param(self, unit, param, value):
        if unit == "Amp" and param in self.amp_knobs:
            self.amp_knobs[param].show(value)
        elif unit == "global" and param in self.volumes:
            self.volumes[param].show(value)
        elif unit in self.fx and param in self.fx[unit]["knobs"]:
            self.fx[unit]["knobs"][param].show(value)
        elif unit == "GuitarProc":
            slot = self.fx.get(param[:3])
            if param in self.gate_knobs:
                self.gate_knobs[param].show(value)
            elif param == "GateEnable":
                self.gate.var.set(bool(value))
            elif param == "SpkSimType" and 0 <= int(value) < len(CABS):
                self.cab.current(int(value))
            elif slot and param.endswith("Enable"):
                slot["switch"].var.set(bool(value))
            elif slot and param.endswith("Mix") and slot["mix"]:
                slot["mix"].show(value)

    def set_limit(self, value):
        self.worker.max_master = value
        control.save_settings({"max_master": value})

    def reload_presets(self):
        self.presets = preset_library()
        self.listbox.delete(0, "end")
        for name, _ in self.presets:
            self.listbox.insert("end", name)

    def load(self):
        chosen = self.listbox.curselection()
        if not chosen:
            self.flash("先在列表里选一个音色")
            return
        name, path = self.presets[chosen[0]]
        try:
            self.job("load", thrl6p.read(path), name, self.keep.var.get())
        except thrl6p.PresetError as err:
            messagebox.showerror("无法加载", str(err))

    def import_files(self):
        paths = filedialog.askopenfilenames(parent=self.root, title="导入 THR 音色（可多选）",
                                            filetypes=[("THR 音色", "*.thrl6p")])
        names, failed = [], {}
        for path in paths:
            done, bad = control.import_presets(path, MY_PRESETS)
            names += done
            failed |= bad
        if names:
            self.library_changed(f"已导入 {len(names)} 个音色，双击即可加载", f"★ {names[0]}")
        if failed:
            messagebox.showerror("有文件无法导入", "\n\n".join(f"{f}\n{why}" for f, why in failed.items()))

    def library_changed(self, text, select=None):
        self.reload_presets()
        self.flash(text)
        for i, (name, _) in enumerate(self.presets):
            if name == select:
                self.listbox.selection_clear(0, "end")
                self.listbox.selection_set(i)
                self.listbox.see(i)

    def save(self):
        name = simpledialog.askstring("保存音色", "给这个音色起个名字：", parent=self.root)
        name = re.sub(r'[\\/:*?"<>|]', "_", name or "").strip(" .")
        if not name:
            return
        path = MY_PRESETS / (name + ".thrl6p")
        if not path.exists() or messagebox.askyesno("已存在", f"“{name}”已存在，要覆盖吗？"):
            self.job("save", path, name)

    def restore(self):
        if self.original:
            self.job("load", self.original, "刚连接时的音色", False)
        else:
            self.flash("还没连上音箱")

    def flash(self, text):
        self.root.title(f"{TITLE} — {text}")

    def pump(self):
        while True:
            try:
                kind, *args = self.worker.out.get_nowait()
            except queue.Empty:
                break
            if kind == "status":
                self.dot.config(fg={"ok": "#5ec27a", "busy": ACCENT, "off": "#d9604f"}[args[0]])
                if args[0] != "busy" or not self.status.cget("text"):
                    self.status.config(text=args[1])
            elif kind == "state":
                self.show_state(*args)
            elif kind == "param":
                self.show_param(*args)
            elif kind == "library":
                self.library_changed(*args)
            elif kind in ("error", "note"):
                self.flash(args[0])
            elif kind == "loaded":
                self.flash(f"已加载 {args[0]}" + (f"（{len(args[1])} 项未被接受）" if args[1] else ""))
            elif kind == "saved":
                self.reload_presets()
                self.flash(f"已保存 {args[0]}")
        self.root.after(30, self.pump)

    def quit(self):
        self.worker.stopping.set()
        self.root.withdraw()
        self.worker.join(timeout=15)
        self.root.destroy()


def main():
    worker = Worker()
    try:  # 先占端口：已经开着一份时直接退出，避免两份抢音箱、互相覆盖日志
        api = Server(Api(worker, preset_library, MY_PRESETS), control.PORT, control.api_token(create=True))
    except OSError:
        if "--auto" not in sys.argv:
            tk.Tk().withdraw()
            messagebox.showinfo(TITLE, "调音台已经在运行了。")
        return
    handler = logging.FileHandler(HERE / "log.txt", mode="w", encoding="utf-8")
    handler.setFormatter(log.FORMAT)
    log.LOGGER.addHandler(handler)
    log.enable_debug("--debug" in sys.argv)
    bleak_log = logging.getLogger("bleak.backends.winrt.client")  # 只记连接过程，便于排查
    bleak_log.addHandler(handler)
    bleak_log.setLevel(logging.DEBUG)
    root = tk.Tk()
    App(root, worker)
    worker.start()
    api.start()
    root.mainloop()


if __name__ == "__main__":
    main()
