"""THR30II 的 MCP 服务，任何支持 MCP 的 agent 都能用。

默认走 stdio；加 --http 走 http://127.0.0.1:47831/mcp。加 --print-config 打印接入配置。
它不直接连音箱，只把指令转给调音程序（app.py）；程序没开时会自动打开。
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Annotated, Literal

from mcp.server import MCPServer
from mcp.server.mcpserver.exceptions import ToolError
from mcp.types import ToolAnnotations
from pydantic import BaseModel, ConfigDict, Field

import control

HTTP_PORT = int(os.environ.get("THR_HTTP_PORT", "47831"))
INSTRUCTIONS = """Controls a real Yamaha THR30II Wireless guitar amp over Bluetooth. Changes are audible immediately.

For a song, a player or a style ("I want to play ..."), call tone_guide first and follow it: it has the workflow, what each
amp resembles, starting points, and how to fix a tone from the user's feedback.

Workflow: get_tone to see the current settings, then either set_tone with only the settings you want to change, or
load_preset for a factory starting point. Every change can be reverted with undo. Call list_options for amp, cabinet
and effect names. The user may be playing or turning knobs too, so read the tone again before building on it.

Rough guide: Clean and Crunch amps suit clean, country, funk and blues; Lead and Hi Gain suit rock and metal;
Acoustic, Bass and Flat are for those instruments. gain sets distortion, master sets loudness. The user sets a master
limit in the app, and it can't be raised from here. Tones live in the amp's current settings only: this server never
writes the amp's five user memories. save_tone saves to the computer."""

server = MCPServer("thr30ii", title="Yamaha THR30II", instructions=INSTRUCTIONS, log_level="WARNING")
Percent = Annotated[float, Field(ge=0, le=100)]
READ = ToolAnnotations(readOnlyHint=True, openWorldHint=False)
CHANGE = ToolAnnotations(readOnlyHint=False, destructiveHint=False, idempotentHint=True, openWorldHint=False)


class Settings(BaseModel):
    model_config = ConfigDict(extra="forbid")
    on: bool | None = None


class Compressor(Settings):
    sustain: Percent | None = None
    level: Percent | None = None


class Modulation(Settings):
    type: Literal["chorus", "flanger", "phaser", "tremolo"] | None = None
    mix: Percent | None = None
    rate: Annotated[Percent | None, Field(description="chorus, flanger")] = None
    speed: Annotated[Percent | None, Field(description="phaser, tremolo")] = None
    depth: Annotated[Percent | None, Field(description="chorus, flanger, tremolo")] = None
    feedback: Annotated[Percent | None, Field(description="chorus, phaser")] = None
    predelay: Annotated[Percent | None, Field(description="chorus")] = None


class Delay(Settings):
    type: Literal["tape", "digital"] | None = None
    mix: Percent | None = None
    time: Percent | None = None
    feedback: Percent | None = None
    bass: Percent | None = None
    treble: Percent | None = None


class Reverb(Settings):
    type: Literal["spring", "plate", "hall", "room"] | None = None
    mix: Percent | None = None
    tone: Percent | None = None
    time: Annotated[Percent | None, Field(description="spring")] = None
    decay: Annotated[Percent | None, Field(description="plate, hall, room")] = None
    predelay: Annotated[Percent | None, Field(description="plate, hall, room")] = None


class Gate(Settings):
    threshold_db: Annotated[float | None, Field(ge=-96, le=0)] = None
    release: Percent | None = None


def request(method: str, params: dict | None = None, timeout: float = 60) -> dict:
    """调用调音程序。连不上时抛 ConnectionError。"""
    token = control.api_token()
    if token is None:
        raise ConnectionError("not started yet")
    call = urllib.request.Request(
        f"http://127.0.0.1:{control.PORT}/api", json.dumps({"method": method, "params": params or {}}).encode(),
        {"Content-Type": "application/json", "X-THR-Token": token})
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))  # 本机请求不走系统代理
    try:
        with opener.open(call, timeout=timeout) as reply:
            return json.load(reply)["result"]
    except urllib.error.HTTPError as err:
        try:
            message = json.load(err)["error"]
        except (ValueError, KeyError):
            message = str(err)
        raise ToolError(message) from err
    except TimeoutError as err:
        raise ToolError("The app didn't answer in time. Check with get_tone whether the change was applied.") from err
    except urllib.error.URLError as err:
        raise ConnectionError(str(err.reason)) from err


def start_app() -> None:
    here = Path(__file__).resolve().parent
    pythonw = Path(sys.executable).with_name("pythonw.exe")
    subprocess.Popen([str(pythonw if pythonw.exists() else sys.executable), str(here / "app.py"), "--auto"], cwd=here,
                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                     creationflags=getattr(subprocess, "DETACHED_PROCESS", 0))


def call(method: str, params: dict | None = None, need_amp: bool = True) -> dict:
    """确保程序已打开、音箱已连上，再执行。"""
    started, deadline = False, time.monotonic() + 45
    while True:
        try:
            status = request("status", timeout=5)
            if status["connected"] or not need_amp:
                break
        except ConnectionError as err:
            if not started:
                start_app()
                started = True
            status = {"message": f"The app isn't reachable ({err})."}
        if time.monotonic() > deadline:
            raise ToolError(f"The amp isn't connected. App status: {status['message']} Ask the user to turn the amp on, "
                            "turn off Bluetooth on phones and tablets that used it, and restart the amp if needed.")
        time.sleep(1)
    try:
        return request(method, params)
    except ConnectionError as err:
        raise ToolError(f"Lost contact with the app: {err}") from err


@server.tool(annotations=READ)
def amp_status() -> dict:
    """Check whether the amp is connected, and the user's master volume limit. Opens the app if it isn't running."""
    return call("status", need_amp=False)


@server.tool(annotations=READ)
def list_options() -> dict:
    """List every amp model, cabinet, effect type, and the settings each effect type has."""
    return control.options()


@server.tool(annotations=READ)
def tone_guide() -> str:
    """How to turn a song, player, style or complaint ("too muddy") into settings. Read it before designing a tone."""
    return (Path(__file__).with_name("tone_guide.md")).read_text(encoding="utf-8")


@server.prompt(title="Tone for a song")
def song_tone(song: str) -> str:
    """Set the amp up for a song."""
    return f"I want to play this on my THR30II: {song}\n\nFollow this guide, then set the tone.\n\n{tone_guide()}"


@server.tool(annotations=READ)
def get_tone() -> dict:
    """Read the amp's current tone: amp, cabinet, knobs, effects, noise gate, and speaker volumes."""
    return call("get_tone")


@server.tool(annotations=CHANGE)
def set_tone(
    amp: Annotated[str | None, Field(description="Amp model from list_options, for example 'Crunch / Boutique'")] = None,
    cabinet: Annotated[str | None, Field(description="Cabinet from list_options, for example 'British 4x12'")] = None,
    gain: Percent | None = None,
    master: Annotated[Percent | None, Field(description="Loudness of this tone. Capped at the user's limit.")] = None,
    bass: Percent | None = None,
    middle: Percent | None = None,
    treble: Percent | None = None,
    compressor: Compressor | None = None,
    modulation: Modulation | None = None,
    delay: Delay | None = None,
    reverb: Reverb | None = None,
    gate: Gate | None = None,
    title: Annotated[str | None, Field(max_length=80, description="Name shown in the app, such as the song and part")] = None,
    comment: Annotated[str | None, Field(max_length=300, description="One short line for the player, shown in the app, in their language")] = None,
) -> dict:
    """Change any part of the current tone. Settings you leave out stay as they are.

    Turning an effect's settings doesn't switch it on: pass on=true as well. Changing an effect's type loads that type's
    default settings, except the ones you pass. Returns the tone as read back from the amp.
    """
    changes = {k: v for k, v in {"amp": amp, "cabinet": cabinet, "gain": gain, "master": master, "bass": bass,
                                 "middle": middle, "treble": treble}.items() if v is not None}
    for name, model in (("compressor", compressor), ("modulation", modulation), ("delay", delay), ("reverb", reverb),
                        ("gate", gate)):
        if model is not None and (values := model.model_dump(exclude_none=True)):
            changes[name] = values
    return call("set_tone", {"changes": changes, "title": title or "", "comment": comment or ""})


@server.tool(annotations=READ)
def list_presets(query: Annotated[str, Field(description="Words to search for in preset names")] = "") -> dict:
    """List presets on this computer: the user's saved tones (marked with a star) and Yamaha's factory presets."""
    return call("list_presets", {"query": query}, need_amp=False)


@server.tool(annotations=CHANGE)
def load_preset(name: str, keep_master: Annotated[
        bool, Field(description="Keep the current master volume instead of the preset's")] = True) -> dict:
    """Load a preset into the amp's current tone. Returns the tone as read back from the amp."""
    return call("load_preset", {"name": name, "keep_master": keep_master})


@server.tool(annotations=CHANGE)
def import_presets(path: Annotated[str, Field(description="Full path of a .thrl6p file, or a folder of them")]) -> dict:
    """Copy .thrl6p preset files (exported by THR Remote or downloaded) into the preset library.

    Doesn't change the sound: call load_preset with a returned name to play it. Existing presets are never overwritten.
    """
    return call("import_presets", {"path": str(Path(path.strip().strip('"')).expanduser().absolute())}, need_amp=False)


@server.tool(annotations=ToolAnnotations(readOnlyHint=False, destructiveHint=False, openWorldHint=False))
def undo() -> dict:
    """Go back to the tone before the last change made through this server. Can be repeated."""
    return call("undo")


@server.tool(annotations=ToolAnnotations(readOnlyHint=False, destructiveHint=True, openWorldHint=False))
def save_tone(name: str, overwrite: bool = False) -> dict:
    """Save the current tone to the computer as a preset. Doesn't touch the amp's user memories."""
    return call("save_tone", {"name": name, "overwrite": overwrite})


def print_config() -> None:
    command, script = sys.executable, str(Path(__file__).resolve())
    entry = {"command": command, "args": [script]}
    quoted = f'"{command}" "{script}"'
    print("# Cursor / Claude Desktop / Gemini CLI / Cline 等 (JSON)")
    print(json.dumps({"mcpServers": {"thr30ii": entry}}, indent=2, ensure_ascii=False))
    print("\n# VS Code (.vscode/mcp.json)")
    print(json.dumps({"servers": {"thr30ii": {"type": "stdio", **entry}}}, indent=2, ensure_ascii=False))
    print("\n# Claude Code\nclaude mcp add --scope user thr30ii -- " + quoted)
    print("\n# Codex CLI\ncodex mcp add thr30ii -- " + quoted)
    print(f"\n# 只支持 HTTP 的 agent：先运行 {quoted} --http，再填\nhttp://127.0.0.1:{HTTP_PORT}/mcp")


if __name__ == "__main__":
    if "--print-config" in sys.argv:
        sys.stdout.reconfigure(encoding="utf-8")
        print_config()
    elif "--http" in sys.argv:
        server.run("streamable-http", host="127.0.0.1", port=HTTP_PORT)
    else:
        server.run()
