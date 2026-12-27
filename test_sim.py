"""界面 + 模拟音箱走完整流程。"""
import sys
import time
import tkinter as tk

from fake_amp import K, FakeAmp, FW150, app, float_word, thrl6p, words, THR

amp = FakeAmp()


def opener():
    thr = THR(amp)
    thr.connect()
    return thr


def near(x, y):
    assert abs(x - y) < .002, (x, y)


root = tk.Tk()
worker = app.Worker(opener)
a = app.App(root, worker)
errors = []
root.report_callback_exception = lambda *e: errors.append(e)
worker.start()


def spin(sec):
    end = time.time() + sec
    while time.time() < end:
        root.update()
        time.sleep(.005)


spin(1.5)
assert ("1.50" if FW150 else "1.40") in a.status.cget("text"), a.status.cget("text")
near(a.amp_knobs["Drive"].value, .3)
near(a.gate_knobs["Thresh"].value, -50)
near(a.fx["FX4"]["mix"].value, .2)
near(a.volumes["AudioVolume"].value, .6)
assert a.cab.current() == 3

a.amp_knobs["Drive"].change(.77)
a.fx["FX4"]["mix"].change(.66)
a.volumes["GuitarVolume"].change(.1)
spin(.6)
near(amp.v[("Amp", "Drive")], .77)
near(amp.v[("GuitarProc", "FX4Mix")], .66)
near(amp.g["GuitarVolume"], .1)

a.category.current(3)
a.character.current(0)
a.pick_amp()
spin(.8)
assert amp.types["Amp"] == "THR10X_Brown2"
near(amp.v[("Amp", "Drive")], .77)
near(amp.v[("Amp", "Master")], .3)

amp.frame(0, words(4, 16, K("Amp"), K("Treble"), 4, float_word(.91)))  # 有人拧了音箱上的旋钮
spin(.3)
near(a.amp_knobs["Treble"].value, .91)

count, titles = 0, set()
for name, path in a.presets:
    if name.startswith("★"):
        continue
    preset = thrl6p.read(path)
    worker.submit("load", preset, name, True)
    spin(.3)
    tone = preset["data"]["tone"]
    assert amp.types["Amp"] == tone["THRGroupAmp"]["@asset"], name
    near(amp.v[("Amp", "Drive")], tone["THRGroupAmp"]["Drive"])
    near(amp.v[("Amp", "Master")], .3)
    for group, u in thrl6p.FX_GROUPS.items():
        assert amp.types[u] == tone[group]["@asset"], (name, u)
    titles.add("未被接受" in root.title())
    count += 1

a.restore()
spin(.6)
assert amp.types["Amp"] == "THR10C_DC30"
near(amp.v[("Amp", "Drive")], .3)
assert not {(1, 13), (1, 14), (0, 14)} & set(amp.log), "不应写入用户记忆或系统设置"
assert not errors, errors
print("OK; factory presets:", count, "; any skipped settings:", titles)
if "--shot" in sys.argv:
    root.attributes("-topmost", True)
    spin(.5)
    from ctypes import windll
    print("HWND", windll.user32.GetParent(root.winfo_id()), flush=True)
    spin(12)
a.quit()
