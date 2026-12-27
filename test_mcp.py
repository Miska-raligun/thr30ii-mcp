"""MCP 端到端测试：第三方 agent（手写 JSON-RPC）-> mcp_server.py -> 本机接口 -> 模拟音箱。"""
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

from fake_amp import FakeAmp, THR, app, thrl6p
import control
from api_server import Api, Server

amp = FakeAmp()
drops = {"n": 0}
handle = amp.handle


def lossy(m):  # 每 25 条吞掉一条回应，模拟真机上出现过的超时
    drops["n"] += 1
    if drops["n"] % 25 or drops["n"] < 25:
        return handle(m)
    amp.q, keep = type(amp.q)(), amp.q
    handle(m)
    amp.q = keep


def opener():
    thr = THR(amp)
    thr.connect()
    return thr


worker = app.Worker(opener)
api = Server(Api(worker, app.preset_library, app.MY_PRESETS), control.PORT, control.api_token(create=True))
worker.start()
api.start()
proc = subprocess.Popen([sys.executable, "mcp_server.py"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf-8")
ids = iter(range(1, 999))


def rpc(method, params=None, notify=False):
    msg = {"jsonrpc": "2.0", "method": method, "params": params or {}}
    if not notify:
        msg["id"] = next(ids)
    proc.stdin.write(json.dumps(msg) + "\n")
    proc.stdin.flush()
    while not notify:
        reply = json.loads(proc.stdout.readline())
        if reply.get("id") == msg["id"]:
            return reply


def tool(name, fails=False, /, **args):
    result = rpc("tools/call", {"name": name, "arguments": args})["result"]
    text = result["content"][0]["text"] if result["content"] else ""
    assert bool(result.get("isError")) == fails, (name, args, text)
    return text if fails else json.loads(text)


try:
    # 用较旧的协议版本握手，确认老 agent 也能接
    init = rpc("initialize", {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "other", "version": "1"}})
    print("protocol", init["result"]["protocolVersion"], init["result"]["serverInfo"]["name"])
    rpc("notifications/initialized", notify=True)
    tools = {t["name"]: t for t in rpc("tools/list")["result"]["tools"]}
    print("tools", sorted(tools))
    assert len(tools) == 10 and all(t["description"] for t in tools.values())
    assert tool("amp_status")["connected"] and tool("amp_status")["max_master"] == 50
    assert "Crunch / Classic" in tool("list_options")["amps"]
    guide = rpc("tools/call", {"name": "tone_guide", "arguments": {}})["result"]["content"][0]["text"]
    for name in [*control.AMPS, *control.CABINETS]:  # 指南里不能出现音箱没有的型号，也不能漏掉
        assert name in guide or name.split(" / ")[0] in ("Bass", "Acoustic", "Flat"), name
    for row in re.findall(r"^\|[^|]+\| ([A-Z][^|]+ / \w+) \+ ([^|]+?) \|", guide, re.M):
        assert row[0] in control.AMPS and row[1] in control.CABINETS, row
    prompt = rpc("prompts/get", {"name": "song_tone", "arguments": {"song": "晴天"}})["result"]["messages"][0]["content"]["text"]
    assert "晴天" in prompt and guide in prompt
    first = tool("get_tone")["tone"]
    assert first["amp"] == "Crunch / Classic" and first["master"] == 30, first

    amp.handle = lossy
    got = tool("set_tone", amp="crunch / boutique", cabinet="Boutique 2x12", gain=42, master=90, middle=62,
               compressor={"on": True, "sustain": 35}, modulation={"type": "chorus", "rate": 20},
               reverb={"on": True, "type": "hall", "mix": 25, "decay": 40}, gate={"on": False, "threshold_db": -60}, title="晴天 - 前奏", comment="用琴颈拾音器")
    assert ("card", "晴天 - 前奏", "用琴颈拾音器") in list(worker.out.queue)
    t = got["tone"]
    assert t["amp"] == "Crunch / Boutique" and t["cabinet"] == "Boutique 2x12" and t["gain"] == 42 and t["bass"] == 30, t
    assert t["master"] == 50 and "limit" in got["warnings"][0], got
    assert t["reverb"] == {"on": True, "type": "hall", "mix": 25, "tone": 50, "decay": 40, "predelay": 50}, t["reverb"]
    assert t["modulation"]["type"] == "chorus" and t["modulation"]["on"] is False and t["modulation"]["rate"] == 20
    assert t["gate"] == {"on": False, "threshold_db": -60, "release": t["gate"]["release"]} and t["compressor"]["on"]
    assert "not_accepted_by_amp" not in got, got

    # 只换箱头时，箱体和噪声门要保持不变（音箱自己会重置它们）
    kept = tool("set_tone", amp="Lead / Modern")["tone"]
    assert kept == t | {"amp": "Lead / Modern"}, (kept, t)
    tool("undo")
    # 音箱确认了却没生效的改动必须报告
    stuck, amp.handle = amp.handle, lambda m: (handle(m), amp.v.__setitem__(("GuitarProc", "SpkSimType"), 10.))
    assert tool("set_tone", cabinet="Bypass")["not_accepted_by_amp"] == ["GuitarProc SpkSimType"]
    amp.handle = stuck
    tool("undo")

    # 错误参数不能改动音箱
    state = dict(amp.v), dict(amp.types)
    assert "Choose one of" in tool("set_tone", True, amp="Marshall", gain=10)
    assert "no setting 'time'" in tool("set_tone", True, reverb={"time": 10}, gain=10)
    for bad in ({"gain": 101}, {"gain": -1}, {"reverb": {"wat": 1}}, {"delay": {"type": "echo"}}):
        tool("set_tone", True, **bad)
    tool("set_tone", True)
    assert (dict(amp.v), dict(amp.types)) == state

    names = tool("list_presets")["presets"]
    assert len(names) == 41 and tool("list_presets", query="blues")["presets"] == ["21. Hamamatsu Blues"]
    got = tool("load_preset", name="earlyvh")
    assert got["tone"]["amp"] == "Special / Classic" and got["tone"]["master"] == 50, got
    got = tool("load_preset", name="1. EarlyVH", keep_master=False)
    assert got["tone"]["master"] == 50 and got["warnings"]  # 预设是 69，被上限挡住
    assert "No single preset" in tool("load_preset", True, name="nope")

    saved = tool("save_tone", name="../测试:音色")
    assert os.path.dirname(saved["file"]) == str(app.MY_PRESETS) and os.path.exists(saved["file"]), saved
    assert "already exists" in tool("save_tone", True, name="../测试:音色")
    assert tool("list_presets", query="测试")["presets"][0].startswith("★")

    # 导入外来文件
    outside = tempfile.mkdtemp()
    demo = os.path.join(outside, "过载 演示.thrl6p")
    preset = thrl6p.read(app.preset_library()[-1][1])
    amp_data = preset["data"]["tone"]["THRGroupAmp"]
    amp_data |= {"@asset": "THR30_Blondie", "Drive": 0.7589, "Master": 0.7083}
    thrl6p.write(preset, demo)
    before = dict(amp.v), dict(amp.types)
    assert tool("import_presets", path=demo)["imported"] == ["★ 过载 演示"]
    assert tool("import_presets", path=f'"{demo}"')["imported"] == ["★ 过载 演示"], "相同内容不应重复"
    amp_data["Drive"] = 0.5
    thrl6p.write(preset, demo)
    assert tool("import_presets", path=demo)["imported"] == ["★ 过载 演示 (2)"], "不同内容不应覆盖"
    amp_data["Drive"] = 7
    thrl6p.write(preset, os.path.join(outside, "坏的.thrl6p"))
    amp_data |= {"Drive": 0.5, "@asset": "Marshall"}
    thrl6p.write(preset, os.path.join(outside, "未知.thrl6p"))
    open(os.path.join(outside, "乱.thrl6p"), "w").write("[1]")
    mixed = tool("import_presets", path=outside)
    assert mixed["imported"] == ["★ 过载 演示 (2)"] and len(mixed["failed"]) == 3, mixed
    assert "not found" in tool("import_presets", True, path=os.path.join(outside, "无.thrl6p"))
    assert (dict(amp.v), dict(amp.types)) == before, "导入不应改变声音"
    got = tool("load_preset", name="过载 演示")
    assert got["tone"]["amp"] == "Lead / Boutique" and got["tone"]["gain"] == 75.9 and got["tone"]["master"] == 50, got
    for given in sys.argv[1:]:
        if given.endswith(".thrl6p"):
            name = tool("import_presets", path=given)["imported"][0]
            want = control.describe(thrl6p.read(given))
            real = tool("load_preset", name=name)
            assert real["tone"] == want | {"master": 50}, (real, want)
            print("file OK:", name)
            tool("undo")

    for _ in range(4):
        back = tool("undo")["tone"]
    assert back == first, (back, first)
    assert "Nothing to undo" in tool("undo", True)
    assert not {(1, 13), (1, 14), (0, 14)} & set(amp.log), "不应写入用户记忆或系统设置"

    # 本机接口拒绝没有口令的请求和来自网页的请求
    for headers in ({}, {"X-THR-Token": control.api_token(), "Origin": "http://evil.example"},
                    {"X-THR-Token": control.api_token(), "Host": "evil.example"}):
        try:
            urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{control.PORT}/api", b'{"method":"status"}', headers))
            raise SystemExit("应当被拒绝")
        except urllib.error.HTTPError as err:
            assert err.code == 403
    try:
        Server(api.api, control.PORT, "x")
        raise SystemExit("第二份程序不应能启动")
    except OSError:
        pass
    print("stdio OK; commands", drops["n"])

    web = subprocess.Popen([sys.executable, "mcp_server.py", "--http"], stderr=subprocess.DEVNULL)
    try:
        body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "web", "version": "1"}}}).encode()
        req = urllib.request.Request(f"http://127.0.0.1:{os.environ.get('THR_HTTP_PORT', '47831')}/mcp", body, {
            "Content-Type": "application/json", "Accept": "application/json, text/event-stream"})
        for _ in range(40):
            try:
                text = urllib.request.urlopen(req, timeout=5).read().decode()
                break
            except urllib.error.URLError:
                time.sleep(.25)
        assert "thr30ii" in text, text
        print("http OK")
    finally:
        web.kill()
finally:
    proc.kill()
    worker.stopping.set()
