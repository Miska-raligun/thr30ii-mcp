"""模拟音箱：数据经过真实的 BLE 分包/重组。命令行加 --fw150 模拟固件 1.50.0b，否则 1.40.0a。"""
import os
import queue
import struct
import sys
import tempfile

os.environ["XDG_CACHE_HOME"] = tempfile.mkdtemp()  # 模拟数据不能混进真实缓存、设置和音色
os.environ.setdefault("THR_PORT", "47930")

import control as _real  # noqa: E402  先读出厂音色位置，再切到临时目录
if _real.factory_dir():
    os.environ["THR_REMOTE_DIR"] = _real.factory_dir()
_real.STATE_DIR = __import__("pathlib").Path(tempfile.mkdtemp())
os.environ["THR_STATE_DIR"] = str(_real.STATE_DIR)
os.environ["THR_PRESET_DIR"] = tempfile.mkdtemp()

import app  # noqa: E402
from thr2 import patch as P, thrl6p  # noqa: E402
from thr2.client import THR  # noqa: E402
from thr2.device import Reassembler, packetize  # noqa: E402
from thr2.sysex import IDENTITY_REQUEST, Frame, float_word, word_float, words  # noqa: E402

NAMES = ["GuitarProc", "Y2GuitarFlow", "Amp", "FX1", "FX2", "FX3", "FX4", "GuitarVolume", "AudioVolume",
         *app.AMP_NAMES, *thrl6p.MODEL_PARAMS]
for _p in ["Drive", "Master", "Bass", "Mid", "Treble", "Thresh", "GateEnable", "SpkSimType",
           *(p for ps in thrl6p.MODEL_PARAMS.values() for p in ps),
           *(f"FX{n}{x}" for n in range(1, 5) for x in ("Enable", "Mix"))]:
    NAMES += [_p, _p + "State"]
TABLE = list(dict.fromkeys(NAMES))
FW150 = "--fw150" in sys.argv
if FW150:
    from thr2.symbols150 import TABLE
FIRMWARE, KEY = (0x01500062, 0xDD54CD72) if FW150 else (0x01400061, 0x7986615C)
K = TABLE.index


def symbol_blob():
    entries, strings = b"", b""
    for name in TABLE:
        entries += words(len(strings), 0, len(name))
        strings += name.encode() + b"\0"
    return words(len(TABLE), 8 + len(entries) + len(strings)) + entries + strings


class FakeAmp:
    kind, path = "Bluetooth", "sim"

    def __init__(self):
        self.rx, self.q, self.head, self.log = Reassembler(), queue.Queue(), {}, []
        self.types = {"FX1": "RedComp", "Amp": "THR10C_DC30", "FX2": "Phaser", "FX3": "TapeEcho", "FX4": "StandardSpring"}
        self.v = {("Amp", k): .3 for k in thrl6p.AMP_PARAMS}
        for u, t in self.types.items():
            for p in thrl6p.MODEL_PARAMS.get(t, ()):
                self.v[(u, p)] = .25
        for n in range(1, 5):
            self.v[("GuitarProc", f"FX{n}Enable")] = 0.
        for n in (2, 3, 4):
            self.v[("GuitarProc", f"FX{n}Mix")] = .2
        self.v |= {("GuitarProc", "GateEnable"): 1., ("GuitarProc", "Thresh"): -50., ("GuitarProc", "SpkSimType"): 3.}
        self.g = {"GuitarVolume": .4, "AudioVolume": .6}

    def alive(self):
        return True

    def close(self):
        pass

    def receive(self, timeout=None):
        try:
            return self.q.get(timeout=timeout) if timeout else self.q.get_nowait()
        except queue.Empty:
            return None

    def emit(self, msg):
        r = Reassembler()
        assert [m for p in packetize(msg, 55) for m in r.feed(p)] == [msg]
        self.q.put(msg)

    def frame(self, ab, data, part=0):
        self.emit(Frame(0x24, 2, ab, 0, part, data).encode())

    def answer(self, ab, data):
        whole = words(1, len(data)) + data
        for i, o in enumerate(range(0, len(whole), 210)):
            self.frame(ab, whole[o:o + 210], i)

    def dump(self):
        def val(name, v):
            t, raw = (1, int(v)) if name.endswith("Enable") else (2, int(v)) if name == "SpkSimType" else (3, float_word(v))
            return struct.pack("<HHBBI", K(name + "State"), 0, t, 0, raw)

        def vals(u):
            return b"".join(val(p, v) for (x, p), v in self.v.items() if x == u and p + "State" in TABLE)

        def unit(name, typ, inner):
            return (P.UNIT_OPEN + struct.pack("<H", K(name)) + bytes(8) + struct.pack("<H", K(typ)) + bytes(12)
                    + inner + P.UNIT_CLOSE)
        name = "测试\0".encode()
        inner = vals("GuitarProc") + b"".join(unit(u, t, vals(u)) for u, t in self.types.items())
        return (P.STRUCT_OPEN + P.META + P.TOKEN_META + struct.pack("<HHBBI", 0, 0, 4, 0, len(name)) + name + P.STRUCT_CLOSE
                + P.STRUCT_OPEN + P.DATA + P.TOKEN_DATA + unit("GuitarProc", "Y2GuitarFlow", inner) + P.STRUCT_CLOSE)

    def write(self, data):
        for p in packetize(data, 20):
            assert len(p) <= 20
            for m in self.rx.feed(p):
                assert m == data
                self.handle(m)

    def handle(self, m):
        if m == IDENTITY_REQUEST:
            return self.emit(bytes.fromhex("f07e7f060200010c2400020061002801f7"))
        f = Frame.decode(m)
        w = f.words
        if f.ab in self.head:
            op, body = self.head.pop(f.ab), w
        elif w[1] and len(w) == 2:
            self.head[f.ab] = w[0]
            return None
        else:
            op, body = w[0], w[2:]
        self.log.append((f.ab, op))
        ok = words(0)
        if op == 1:
            return self.answer(f.ab, words(FIRMWARE))
        if (f.ab, op) == (0, 4):
            return self.answer(0, words(0 if body == [KEY] else 0xFFFFFFFF))
        if (f.ab, op) == (0, 3):
            return self.answer(0, symbol_blob())
        if (f.ab, op) == (0, 8):
            u, t = TABLE[body[0]], TABLE[body[1]]
            self.types[u] = t
            for k in [k for k in self.v if k[0] == u]:
                del self.v[k]
            for p in (thrl6p.AMP_PARAMS if u == "Amp" else thrl6p.MODEL_PARAMS[t]):
                self.v[(u, p)] = .5
            if u == "Amp":  # 真机换箱头时会一并重置箱体和噪声门
                self.v |= {("GuitarProc", "SpkSimType"): 15., ("GuitarProc", "GateEnable"): 0.,
                           ("GuitarProc", "Thresh"): -38., ("GuitarProc", "Decay"): .6}
            return self.answer(0, ok)
        if (f.ab, op) == (0, 9):
            return self.answer(0, words(0, 4, float_word(self.g[TABLE[body[1]]])))
        if (f.ab, op) == (0, 10):
            p, v = TABLE[body[1]], float(body[3]) if body[2] == 2 else word_float(body[3])
            if p == "SpkSimType" and FW150 and body[2] != 2:
                return self.answer(0, ok)  # 真机 1.50：确认了但不生效
            if body[0] == 0xFFFFFFFF:
                self.g[p] = v
            else:
                self.v[(TABLE[body[0]], p)] = v
            return self.answer(0, ok)
        if (f.ab, op) == (1, 12):
            return self.answer(1, bytes(16) + self.dump())
        raise AssertionError(("unexpected", f.ab, op, body))
