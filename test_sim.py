"""界面接口（Bridge）+ 模拟音箱走完整流程。"""
import json
import time

from fake_amp import K, FakeAmp, FW150, app, float_word, thrl6p, words, THR

amp = FakeAmp()


def opener():
    thr = THR(amp)
    thr.connect()
    return thr


def near(x, y):
    assert abs(x - y) < .002, (x, y)


worker = app.Worker(opener)
bridge = app.Bridge(worker)
worker.start()
tone, volumes, seen = {}, {}, []


def spin(until, limit=8):
    """处理界面事件，直到出现 until 类型的事件。"""
    global tone, volumes
    end = time.time() + limit
    while time.time() < end:
        for kind, *args in json.loads(json.dumps(bridge.poll())):  # 界面收到的必须是合法 JSON
            seen.append((kind, args))
            if kind == "state":
                tone, volumes = args
            if kind == until:
                until = None
        if until is None:
            return
    raise SystemExit(f"没等到 {until}")


def settle(check, limit=3):
    end = time.time() + limit
    while not check():
        assert time.time() < end, "超时"
        time.sleep(.02)


assert bridge.load("1. EarlyVH", True)["error"] == "还没连上音箱"
spin("state")
settle(lambda: worker.status[0] == "ok")
boot = json.loads(json.dumps(bridge.boot()))
assert ("1.50" if FW150 else "1.40") in boot["status"][1] and boot["state"][0] == tone and len(boot["cabs"]) == 17
near(tone["THRGroupAmp"]["Drive"], .3)
near(tone["THRGroupGate"]["Thresh"], -50)
near(tone["THRGroupFX4EffectReverb"]["@wetDry"], .2)
near(volumes["AudioVolume"], .6)
assert tone["THRGroupCab"]["SpkSimType"] == 3

for unit, param, value in (("Amp", "Drive", .77), ("GuitarProc", "FX4Mix", .66), ("global", "GuitarVolume", .1),
                           ("GuitarProc", "SpkSimType", 8), ("GuitarProc", "GateEnable", 0)):
    bridge.set_param(unit, param, value)
settle(lambda: abs(amp.g["GuitarVolume"] - .1) < .002 and amp.v[("GuitarProc", "GateEnable")] == 0)
near(amp.v[("Amp", "Drive")], .77)
near(amp.v[("GuitarProc", "FX4Mix")], .66)
assert amp.v[("GuitarProc", "SpkSimType")] == 8

bridge.model("Amp", "THR10X_Brown2")
spin("state")
assert amp.types["Amp"] == "THR10X_Brown2" == tone["THRGroupAmp"]["@asset"]
near(amp.v[("Amp", "Drive")], .77)
near(amp.v[("Amp", "Master")], .3)

amp.frame(0, words(4, 16, K("Amp"), K("Treble"), 4, float_word(.91)))  # 有人拧了音箱上的旋钮
spin("param")
assert seen[-1][1][:2] == ["Amp", "Treble"] and abs(seen[-1][1][2] - .91) < .002, seen[-1]

count = 0
for name in boot["presets"]:
    want = thrl6p.read(dict(app.preset_library())[name])["data"]["tone"]
    bridge.load(name, True)
    spin("loaded")
    assert seen[-1][1] == [name, []], seen[-1]
    near(amp.v[("Amp", "Drive")], want["THRGroupAmp"]["Drive"])
    near(amp.v[("Amp", "Master")], .3)
    near(amp.v[("GuitarProc", "Thresh")], want["THRGroupGate"]["Thresh"])
    assert amp.v[("GuitarProc", "SpkSimType")] == want["THRGroupCab"]["SpkSimType"], name
    for group, u in thrl6p.FX_GROUPS.items():
        assert amp.types[u] == want[group]["@asset"], (name, u)
    count += 1

bridge.restore()
spin("loaded")
assert amp.types["Amp"] == "THR10C_DC30"
near(amp.v[("Amp", "Drive")], .3)

assert bridge.save(" ..", False)["error"]
bridge.save("我/的", False)
spin("saved")
assert seen[-1][1][0] == "我_的" and "★ 我_的" in seen[-1][1][1]
assert bridge.save("我/的", False) == {"exists": "我_的"}
assert bridge.load("没有这个", True)["error"] and bridge.undo()["error"]
bridge._pick_files = lambda: [str(app.MY_PRESETS / "我_的.thrl6p"), "Z:/无.thrl6p"]
got = bridge.import_files()
assert got["imported"] == ["★ 我_的"] and len(got["failed"]) == 1, got
bridge.set_limit(70)
assert worker.max_master == 70 and app.control.load_settings()["max_master"] == 70

assert not {(1, 13), (1, 14), (0, 14)} & set(amp.log), "不应写入用户记忆或系统设置"
worker.stopping.set()
worker.join(5)
print("OK; factory presets:", count)
