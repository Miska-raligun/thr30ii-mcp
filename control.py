"""给 agent 用的音色描述：易读的名字和 0-100 的数值，与 .thrl6p 结构互相转换。

不依赖界面和蓝牙，方便单独测试。
"""
from __future__ import annotations

import copy
import json
import math
import os
import secrets
import time
from pathlib import Path

from thr2 import thrl6p
from thr2.client import AMP_NAMES, CABINETS, THRError

HERE = Path(__file__).resolve().parent
STATE_DIR = Path(os.environ.get("THR_STATE_DIR", HERE / "state"))
PORT = int(os.environ.get("THR_PORT", "47830"))
DEFAULT_MAX_MASTER = 50

AMPS = {name: asset for asset, name in AMP_NAMES.items()}
AMP_KNOBS = {"gain": "Drive", "master": "Master", "bass": "Bass", "middle": "Mid", "treble": "Treble"}
EFFECTS = {
    "compressor": ("THRGroupFX1Compressor", {"compressor": "RedComp"}),
    "modulation": ("THRGroupFX2Effect", {"chorus": "StereoSquareChorus", "flanger": "L6Flanger",
                                         "phaser": "Phaser", "tremolo": "BiasTremolo"}),
    "delay": ("THRGroupFX3EffectEcho", {"tape": "TapeEcho", "digital": "L6DigitalDelay"}),
    "reverb": ("THRGroupFX4EffectReverb", {"spring": "StandardSpring", "plate": "LargePlate1",
                                           "hall": "ReallyLargeHall", "room": "SmallRoom1"}),
}
PARAMS = {"sustain": "Sustain", "level": "Level", "rate": "Freq", "speed": "Speed", "depth": "Depth",
          "feedback": "Feedback", "time": "Time", "bass": "Bass", "treble": "Treble", "tone": "Tone",
          "decay": "Decay"}


class ControlError(ValueError):
    """可以直接展示给 agent 的错误。"""


def param_key(model: str, name: str) -> str | None:
    """易读名 -> 音箱参数名；这个型号没有该参数时返回 None。"""
    valid = thrl6p.MODEL_PARAMS[model]
    if name == "predelay":
        return next((p for p in ("Pre", "PreDelay") if p in valid), None)
    return PARAMS[name] if PARAMS.get(name) in valid else None


def model_params(model: str) -> list[str]:
    return [n for n in (*PARAMS, "predelay") if param_key(model, n)]


def options() -> dict:
    return {
        "amps": list(AMPS),
        "cabinets": CABINETS,
        "amp_knobs": list(AMP_KNOBS),
        "effects": {name: {t: (["mix"] if name != "compressor" else []) + model_params(m) for t, m in types.items()}
                    for name, (_, types) in EFFECTS.items()},
        "gate": {"threshold_db": "-96 to 0", "release": "0 to 100"},
        "ranges": "All values are 0 to 100 unless noted.",
    }


def describe(preset: dict) -> dict:
    """.thrl6p -> 易读的音色。"""
    tone = preset["data"]["tone"]
    amp = tone["THRGroupAmp"]
    pct = lambda v: round(float(v) * 100, 1)  # noqa: E731
    out = {"amp": AMP_NAMES.get(amp["@asset"], amp["@asset"])}
    cab = tone.get("THRGroupCab", {}).get("SpkSimType")
    out["cabinet"] = CABINETS[int(cab)] if cab is not None and 0 <= cab < len(CABINETS) else None
    out |= {name: pct(amp[key]) for name, key in AMP_KNOBS.items() if key in amp}
    for name, (group, types) in EFFECTS.items():
        data = tone.get(group)
        if not data:
            continue
        model = data["@asset"]
        entry = {"on": bool(data["@enabled"])}
        if name != "compressor":
            entry["type"] = next((t for t, m in types.items() if m == model), model)
            entry["mix"] = pct(data.get("@wetDry", 0))
        for n in model_params(model) if model in thrl6p.MODEL_PARAMS else ():
            if param_key(model, n) in data:
                entry[n] = pct(data[param_key(model, n)])
        out[name] = entry
    gate = tone["THRGroupGate"]
    out["gate"] = {"on": bool(gate["@enabled"]), "threshold_db": round(gate["Thresh"], 1), "release": pct(gate["Decay"])}
    return out


def _number(where: str, value, lo: float, hi: float) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value) or not lo <= value <= hi:
        raise ControlError(f"{where} must be a number from {lo:g} to {hi:g}, got {value!r}.")
    return float(value)


def _choice(where: str, value, choices) -> str:
    for choice in choices:
        if str(value).strip().lower() == choice.lower():
            return choice
    raise ControlError(f"Unknown {where} {value!r}. Choose one of: {', '.join(choices)}.")


def _switch(where: str, value) -> bool:
    if not isinstance(value, bool):
        raise ControlError(f"{where} must be true or false.")
    return value


def merge(current: dict, changes: dict, max_master: float) -> tuple[dict, list[str]]:
    """把部分改动合并进当前音色。返回（新音色, 提示）。全部校验通过才会返回。"""
    if not isinstance(changes, dict) or not changes:
        raise ControlError("No changes given.")
    preset, warnings = copy.deepcopy(current), []
    tone = preset["data"]["tone"]
    amp = tone["THRGroupAmp"]
    for name, value in changes.items():
        if name == "amp":
            asset = AMPS[_choice("amp", value, AMPS)]
            if asset != amp["@asset"] and "master" not in changes and amp["Master"] * 100 > max_master:
                amp["Master"] = max_master / 100
                warnings.append(f"Master lowered to the user's limit of {max_master:g} for the new amp.")
            amp["@asset"] = asset
        elif name == "cabinet":
            tone.setdefault("THRGroupCab", {"@asset": "speakerSimulator"})["SpkSimType"] = (
                CABINETS.index(_choice("cabinet", value, CABINETS)))
        elif name in AMP_KNOBS:
            number = _number(name, value, 0, 100)
            if name == "master" and number > max_master:
                warnings.append(f"Master limited to {max_master:g}: the user set this limit in the app.")
                number = max_master
            amp[AMP_KNOBS[name]] = number / 100
        elif name in EFFECTS or name == "gate":
            if not isinstance(value, dict):
                raise ControlError(f"{name} must be an object.")
            if name == "gate":
                _merge_gate(tone["THRGroupGate"], value)
            else:
                _merge_effect(tone, name, value)
        else:
            raise ControlError(f"Unknown setting {name!r}.")
    return preset, warnings


def _merge_gate(gate: dict, value: dict) -> None:
    for key, v in value.items():
        if key == "on":
            gate["@enabled"] = _switch("gate.on", v)
        elif key == "threshold_db":
            gate["Thresh"] = _number("gate.threshold_db", v, -96, 0)
        elif key == "release":
            gate["Decay"] = _number("gate.release", v, 0, 100) / 100
        else:
            raise ControlError(f"Unknown gate setting {key!r}. Use on, threshold_db, release.")


def _merge_effect(tone: dict, name: str, value: dict) -> None:
    group, types = EFFECTS[name]
    data = tone[group]
    if "type" in value:
        model = types[_choice(f"{name} type", value["type"], types)]
        if model != data["@asset"]:  # 换型号后音箱会载入该型号的默认值，旧参数作废
            tone[group] = data = {"@asset": model, "@enabled": data["@enabled"], "@wetDry": data.get("@wetDry", 0.0)}
    for key, v in value.items():
        if key == "type":
            continue
        if key == "on":
            data["@enabled"] = _switch(f"{name}.on", v)
        elif key == "mix" and name != "compressor":
            data["@wetDry"] = _number(f"{name}.mix", v, 0, 100) / 100
        elif target := param_key(data["@asset"], key):
            data[target] = _number(f"{name}.{key}", v, 0, 100) / 100
        else:
            label = next(t for t, m in types.items() if m == data["@asset"])
            allowed = (["mix"] if name != "compressor" else []) + model_params(data["@asset"])
            raise ControlError(f"{name} type {label!r} has no setting {key!r}. It has: on, {', '.join(allowed)}.")


def read_tone(thr):
    """读取当前音色；超时会再读一次。"""
    try:
        return thr.dump()
    except THRError:
        time.sleep(0.2)
        thr.poll_events(0.05)
        return thr.dump()


def send(thr, preset: dict, current, hold: dict | None = None) -> list[str]:
    """发送有变化的参数，再读回核对；没生效的补发，最后仍不一致的会返回。

    音箱回复“收到”不等于真的生效，所以以读回的音色为准。
    """
    steps, rejected = thrl6p.plan(preset, hold, current), set()
    for attempt in range(3):
        for step in steps:
            if not _send_step(thr, step):
                rejected.add(step[1:3])
        steps = [s for s in thrl6p.plan(preset, hold, read_tone(thr)) if s[1:3] not in rejected]
        if not steps:
            break
        time.sleep(0.2)
    return [f"{unit} {name}" for unit, name in sorted(rejected | {s[1:3] for s in steps})]


def _send_step(thr, step: tuple) -> bool:
    """发送一条；超时会重发一次。返回音箱是否接受。"""
    for attempt in (1, 2):
        try:
            return thr.set_unit_type(*step[1:]) if step[0] == "type" else thr.set_param(*step[1:])
        except THRError as err:
            if str(err).startswith("Unknown symbol"):
                return False
            if attempt == 2:
                raise
            time.sleep(0.2)
            thr.poll_events(0.05)


# ---- 导入外部音色文件 ----

def check_preset(preset: dict) -> None:
    """外来文件发给音箱之前，确认型号认识、数值在范围内。"""
    tone = preset["data"]["tone"]
    known = {"THRGroupAmp": set(AMP_NAMES)} | {g: set(types.values()) for g, types in EFFECTS.values()}
    for group in (*known, "THRGroupGate", "THRGroupCab"):
        data = tone.get(group)
        if data is None and group == "THRGroupCab":
            continue
        if not isinstance(data, dict):
            raise ControlError(f"The preset has no valid {group} section.")
        if group in known and data.get("@asset") not in known[group]:
            raise ControlError(f"Unknown model {data.get('@asset')!r} in {group}.")
        if group == "THRGroupCab":
            cab = _number("SpkSimType", data.get("SpkSimType"), 0, len(CABINETS) - 1)
            if cab != int(cab):
                raise ControlError("SpkSimType must be a whole number.")
            continue
        if group != "THRGroupAmp":
            _switch(f"{group} @enabled", data.get("@enabled"))
        for key, value in data.items():
            if key not in ("@asset", "@enabled"):
                _number(f"{group} {key}", value, *((-96, 0) if key == "Thresh" else (0, 1)))
    for key in AMP_KNOBS.values():
        _number(f"THRGroupAmp {key}", tone["THRGroupAmp"].get(key), 0, 1)
    for key, lo, hi in (("Thresh", -96, 0), ("Decay", 0, 1)):
        _number(f"THRGroupGate {key}", tone["THRGroupGate"].get(key), lo, hi)


def import_presets(source: str | Path, library: Path) -> tuple[list[str], dict[str, str]]:
    """把一个 .thrl6p 文件，或文件夹里的所有 .thrl6p，复制进音色库。返回（名字, {文件: 失败原因}）。

    不改动原文件，也不覆盖同名音色：内容相同就沿用，不同则加编号。
    """
    source = Path(str(source).strip().strip('"')).expanduser()
    if source.is_dir():
        files = sorted(source.glob("*.thrl6p"))[:500]
        if not files:
            raise ControlError(f"No .thrl6p files in {source}.")
    elif source.is_file():
        files = [source]
    else:
        raise ControlError(f"File not found: {source}")
    names, failed = [], {}
    for path in files:
        try:
            if path.suffix.lower() != ".thrl6p":
                raise ControlError("Only .thrl6p files (THR Remote for THR-II) can be imported.")
            if path.stat().st_size > 1_000_000:
                raise ControlError("The file is too large to be a THR preset.")
            preset = thrl6p.read(path)
            check_preset(preset)
            stem, n = path.stem.strip(" .") or "imported", 1
            while True:
                name = stem if n == 1 else f"{stem} ({n})"
                target = library / f"{name}.thrl6p"
                if not target.exists():
                    thrl6p.write(preset, target)
                    break
                try:
                    if thrl6p.read(target) == preset:
                        break
                except thrl6p.PresetError:
                    pass
                n += 1
            names.append(name)
        except (ControlError, thrl6p.PresetError, OSError, TypeError, AttributeError) as err:
            failed[path.name] = str(err)
    return names, failed


# ---- 本机状态文件 ----

def _stored() -> dict:
    try:
        value = json.loads((STATE_DIR / "settings.json").read_text(encoding="utf-8"))
        return value if isinstance(value, dict) else {}
    except (OSError, ValueError):
        return {}


def factory_dir() -> str | None:
    """THR Remote 的安装目录（不在默认位置时，写在 settings.json 的 thr_remote_dir）。"""
    return os.environ.get("THR_REMOTE_DIR") or _stored().get("thr_remote_dir")


def load_settings() -> dict:
    try:
        return {"max_master": _number("max_master", _stored().get("max_master"), 0, 100)}
    except ControlError:
        return {"max_master": DEFAULT_MAX_MASTER}


def save_settings(settings: dict) -> None:
    STATE_DIR.mkdir(parents=True, exist_ok=True)
    (STATE_DIR / "settings.json").write_text(json.dumps(_stored() | settings, ensure_ascii=False), encoding="utf-8")


def api_token(create: bool = False) -> str | None:
    """本机接口的口令，挡住网页等无关程序。由调音程序生成，MCP 服务读取。"""
    path = STATE_DIR / "api_token.txt"
    try:
        if token := path.read_text(encoding="ascii").strip():
            return token
    except OSError:
        pass
    if not create:
        return None
    STATE_DIR.mkdir(parents=True, exist_ok=True)
    token = secrets.token_urlsafe(32)
    path.write_text(token, encoding="ascii")
    return token
