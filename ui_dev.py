"""用模拟音箱在浏览器里打开界面：python ui_dev.py，再访问 http://127.0.0.1:47840/dev/。仅供开发。"""
import json
import mimetypes
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from fake_amp import THR, FakeAmp, app

UI = Path(__file__).with_name("ui")


def opener():
    thr = THR(FakeAmp())
    thr.connect()
    return thr


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, data, kind):
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        name = self.path.split("?")[0].removeprefix("/dev/") or "index.html"
        path = UI / Path(name).name
        if not path.is_file():
            return self.send_error(404)
        self.reply(path.read_bytes(), (mimetypes.guess_type(name)[0] or "text/plain") + "; charset=utf-8")

    def do_POST(self):
        method, args = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        assert not method.startswith("_")
        self.reply(json.dumps(getattr(self.server.bridge, method)(*args)).encode(), "application/json")


if __name__ == "__main__":
    worker = app.Worker(opener)
    worker.start()
    server = ThreadingHTTPServer(("127.0.0.1", 47840), Handler)
    server.bridge = app.Bridge(worker)
    server.serve_forever()
