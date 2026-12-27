# thr30ii-mcp

在 Windows 上用蓝牙调 Yamaha THR30II Wireless 的音色，不用插线。可以自己在界面里调，也可以让 AI agent 通过 MCP 调。

非官方项目，与 Yamaha、Line 6 无关。

```
任何 MCP agent ──stdio / HTTP──> mcp_server.py ──本机接口──> app.py（界面，独占蓝牙）──BLE──> THR30II
```

蓝牙连接始终由界面程序持有，所以换音色不用断线重连，手动调和 agent 调可以同时用。

## 安装

需要 Windows 10/11、Python 3.12 以上。

1. 双击 `setup.bat` 安装依赖。
2. 关掉 iPad 和手机的蓝牙（音箱同时只接受一个控制端），把音箱关机再开机。
3. 双击 `start.bat`。左上角变成绿点就是连上了。

音箱上的蓝牙灯不亮也可能已经连上，以绿点为准。

出厂音色从已安装的 THR Remote 读取。如果它不在默认位置，在 `state/settings.json` 里写 `{"thr_remote_dir": "安装目录"}`。

## 界面

音箱是舞台上的演员：喇叭单元是眼睛（1x12 独眼，4x12 四只），增益决定表情，箱头类型决定帽子。拖动或滚轮调旋钮，按住 Shift 微调；效果器踩一脚开关；节目单点一下就换音色。

## 点歌

直接对 agent 说“我想弹《某首歌》，帮我调一下”。它会先读 [调音指南](tone_guide.md)：找音色库里有没有现成的、查原曲用的器材、换算成 THR 的箱头和旋钮，再一次调好，并把歌名和提示显示在界面上。界面里的“复制点歌单”会生成一句可以粘贴给 agent 的话。

音色是近似，不是复刻，最后以你的耳朵为准。

## 接入 agent

运行下面的命令，会按本机路径打印 Claude Code、Codex CLI、Cursor、Gemini CLI、VS Code 等的配置：

```powershell
.venv\Scripts\python.exe mcp_server.py --print-config
```

只支持 HTTP 的 agent，先运行 `mcp_server.py --http`，再连 `http://127.0.0.1:47831/mcp`。HTTP 方式没有口令，只监听本机，不用时请关掉。

界面程序没开时，MCP 服务会自动打开它。

| 工具 | 作用 |
|---|---|
| `amp_status` | 是否已连接、主音量上限 |
| `tone_guide` | 调音指南：歌曲、风格、听感怎么变成参数 |
| `list_options` | 全部箱头、箱体、效果类型和参数 |
| `get_tone` | 读取当前音色 |
| `set_tone` | 修改任意部分，没写的保持不变 |
| `list_presets` / `load_preset` | 查找、加载音色 |
| `import_presets` | 导入 `.thrl6p` 文件或整个文件夹 |
| `undo` | 撤销 agent 的上一步 |
| `save_tone` | 把当前音色存到电脑 |

## 导入音色文件

支持 THR Remote（THR-II 系列）导出的 `.thrl6p`。在界面点“导入音色文件…”，或把文件路径告诉 agent。文件会先检查再复制到 `我的音色/`，原文件不变，同名音色不会被覆盖。

## 保护

- **主音量上限：** agent 调主音量不能超过界面里设的上限，默认 50。手动调不受限制。
- **用户记忆：** 程序不写音箱的 5 个用户记忆。要存进音箱，请长按音箱上的记忆按钮。
- **本机接口：** 只监听 127.0.0.1，需要口令，并拒绝来自网页的请求。

## 已知限制

- 只在一台固件 1.50.0b 的 THR30II Wireless 上试过。
- 关掉程序再打开，一般几秒内自动重连。如果连不上，先确认手机和平板的蓝牙已关，再重启音箱。

## 测试

不需要音箱：

```powershell
.venv\Scripts\python.exe test_mcp.py
.venv\Scripts\python.exe test_sim.py
.venv\Scripts\python.exe test_sim.py --fw150
.venv\Scripts\python.exe ui_dev.py   # 用模拟音箱在浏览器里看界面
```

## 来源

`thr2/` 的协议代码改自 [0xTHR-II](thr2/LICENSE-0xTHR-II.txt)（MIT），1.50 固件的参数编号来自 [amp-workbench](thr2/LICENSE-amp-workbench.txt)（MIT）。

“一句话调音色”的流程参考了 [ampwright](https://github.com/dogakocak/ampwright)（MIT），指南内容是为 THR30II 重新写的。
