"""把 icon.svg（48 像素起）和 icon-small.svg（更小的尺寸）画成 icon.res（Windows）和 icon.icns（macOS）。
改了图标后运行：python make.py "浏览器（Edge 或 Chrome）的路径"
"""
import base64, json, re, struct, subprocess, sys, tempfile
from pathlib import Path

HERE = Path(__file__).parent
WINDOWS = [16, 20, 24, 32, 40, 48, 64, 128, 256]
MAC = {b"ic07": 128, b"ic08": 256, b"ic09": 512, b"ic10": 1024, b"ic11": 32, b"ic12": 64, b"ic13": 256, b"ic14": 512}

big, small = (base64.b64encode((HERE / n).read_bytes()).decode() for n in ("icon.svg", "icon-small.svg"))
page = f"""<body><script>(async () => {{ const out = {{}}
for (const n of {json.dumps(sorted({*WINDOWS, *MAC.values()}))}) {{
  const i = new Image(); i.width = i.height = n; i.src = 'data:image/svg+xml;base64,' + (n < 48 ? '{small}' : '{big}'); await i.decode()
  const c = document.createElement('canvas'); c.width = c.height = n; c.getContext('2d').drawImage(i, 0, 0, n, n); out[n] = c.toDataURL().split(',')[1] }}
document.body.textContent = '@@' + JSON.stringify(out) + '@@' }})()</script></body>"""
with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
    html = Path(tmp, "icon.html")
    html.write_text(page, encoding="utf-8")
    dom = subprocess.run([sys.argv[1], "--headless=new", "--disable-gpu", f"--user-data-dir={tmp}/profile", "--virtual-time-budget=8000", "--dump-dom", html.as_uri()],
                         capture_output=True, encoding="utf-8", timeout=60).stdout
png = {int(n): base64.b64decode(d) for n, d in json.loads(re.search("@@({.*?})@@", dom)[1]).items()}


def resource(kind, name, data):
    head = struct.pack("<IIHHHHIHHII", len(data), 32, 0xFFFF, kind, 0xFFFF, name, 0, 0x1010, 0x0409, 0, 0)
    return head + data + b"\0" * (-len(data) % 4)


icons = b"".join(resource(3, i, png[n]) for i, n in enumerate(WINDOWS, 1))
group = struct.pack("<HHH", 0, 1, len(WINDOWS)) + b"".join(struct.pack("<BBBBHHIH", n % 256, n % 256, 0, 0, 1, 32, len(png[n]), i) for i, n in enumerate(WINDOWS, 1))
(HERE / "icon.res").write_bytes(struct.pack("<IIHHHHIHHII", 0, 32, 0xFFFF, 0, 0xFFFF, 0, 0, 0, 0, 0, 0) + icons + resource(14, 1, group))
body = b"".join(k + struct.pack(">I", len(png[n]) + 8) + png[n] for k, n in MAC.items())
(HERE / "icon.icns").write_bytes(b"icns" + struct.pack(">I", len(body) + 8) + body)
