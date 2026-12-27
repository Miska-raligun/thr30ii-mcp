"""调音程序的本机接口：POST http://127.0.0.1:47830/api {"method": ..., "params": {...}}

只监听本机，需要 state/api_token.txt 里的口令。蓝牙连接始终由调音程序持有，这里只转交指令。
"""
from __future__ import annotations

import hmac
import json
import re
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import control
from control import ControlError

MAX_BODY = 64 * 1024


class Api:
    """接口方法。library 返回 [(名字, 路径)]，save_dir 是用户音色目录。"""

    def __init__(self, worker, library, save_dir):
        self.worker, self.library, self.save_dir = worker, library, save_dir

    def status(self) -> dict:
        state, text = self.worker.status
        return {"connected": state == "ok", "message": text, "max_master": self.worker.max_master}

    def get_tone(self) -> dict:
        return self.worker.call("get")

    def set_tone(self, changes: dict, title: str = "", comment: str = "") -> dict:
        return self.worker.call("set", changes, str(title)[:80], str(comment)[:300])

    def undo(self) -> dict:
        return self.worker.call("undo")

    def list_presets(self, query: str = "") -> dict:
        words = str(query).lower().split()
        names = [name for name, _ in self.library() if all(w in name.lower() for w in words)]
        return {"presets": names}

    def load_preset(self, name: str, keep_master: bool = True) -> dict:
        entries = self.library()
        wanted = str(name).strip().lower()
        plain = lambda n: re.sub(r"^(★ |\d+\. )", "", n).lower()  # noqa: E731
        found = ([e for e in entries if e[0].lower() == wanted] or [e for e in entries if plain(e[0]) == wanted])
        if len(found) != 1:
            raise ControlError(f"No single preset named {name!r}. Call list_presets for exact names.")
        try:
            preset = control.thrl6p.read(found[0][1])
        except control.thrl6p.PresetError as err:
            raise ControlError(str(err)) from err
        return self.worker.call("load_for_agent", preset, found[0][0], bool(keep_master))

    def import_presets(self, path: str) -> dict:
        names, failed = control.import_presets(path, self.save_dir)
        if not names:
            raise ControlError("Nothing imported. " + " ".join(f"{f}: {why}" for f, why in failed.items()))
        self.worker.out.put(("library", f"agent 导入了 {len(names)} 个音色"))
        return {"imported": [f"★ {n}" for n in names]} | ({"failed": failed} if failed else {})

    def save_tone(self, name: str, overwrite: bool = False) -> dict:
        clean = re.sub(r'[\\/:*?"<>|\x00-\x1f]', "_", str(name)).strip(" .")[:60]
        if not clean:
            raise ControlError("Give the tone a name.")
        path = self.save_dir / (clean + ".thrl6p")
        if path.exists() and not overwrite:
            raise ControlError(f"A saved tone named {clean!r} already exists. Pick another name, or ask the user "
                               "before passing overwrite=true.")
        self.worker.call("save", path, clean)
        return {"saved": clean, "file": str(path)}


METHODS = ("status", "get_tone", "set_tone", "undo", "list_presets", "load_preset", "import_presets", "save_tone")


class Server(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = False  # 端口同时充当“只运行一份”的锁

    def __init__(self, api: Api, port: int, token: str):
        super().__init__(("127.0.0.1", port), Handler)
        self.api, self.token = api, token

    def start(self) -> None:
        threading.Thread(target=self.serve_forever, name="thr-api", daemon=True).start()


class Handler(BaseHTTPRequestHandler):
    server: Server
    timeout = 15

    def log_message(self, *args) -> None:
        pass

    def reply(self, code: int, body: dict) -> None:
        data = json.dumps(body, ensure_ascii=False).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self) -> None:
        port = self.server.server_address[1]
        token = self.headers.get("X-THR-Token", "").encode("latin-1", "replace")
        if (self.headers.get("Host") not in (f"127.0.0.1:{port}", f"localhost:{port}") or self.headers.get("Origin")
                or not hmac.compare_digest(token, self.server.token.encode())):
            return self.reply(403, {"error": "Forbidden."})
        try:
            length = int(self.headers.get("Content-Length", 0))
            if not 0 < length <= MAX_BODY:
                raise ValueError("bad length")
            request = json.loads(self.rfile.read(length))
            method, params = request["method"], request.get("params") or {}
            if method not in METHODS or not isinstance(params, dict):
                raise ValueError("unknown method")
        except (ValueError, KeyError, TypeError, AttributeError) as err:
            return self.reply(400, {"error": f"Bad request: {err}"})
        try:
            return self.reply(200, {"result": getattr(self.server.api, method)(**params)})
        except (ControlError, TypeError) as err:
            return self.reply(422, {"error": str(err)})
        except Exception as err:
            return self.reply(500, {"error": f"{type(err).__name__}: {err}"})
