# thr30ii-mcp

用蓝牙调 Yamaha THR30II Wireless 的音色，不用插线。可以自己在界面里调，可以写一句话让内置 AI 调，也可以让 AI agent 通过 MCP 调。

非官方项目，与 Yamaha、Line 6 无关。

```
任何 MCP agent ──stdio / HTTP──> thr30ii mcp ──本机接口──> thr30ii（界面，独占蓝牙）──BLE──> THR30II
```

用 Rust 写成，一个程序文件包含全部功能。蓝牙连接始终由界面程序持有，所以换音色不用断线重连，手动调和 AI 调可以同时用。

## 安装

1. 从 [Releases](../../releases) 下载对应系统的文件，放到固定的位置。
2. 关掉 iPad 和手机的蓝牙（音箱同时只接受一个控制端），把音箱关机再开机。
3. 打开程序，拨开音箱面板上的“连接”开关。左上角变成绿点就是连上了。第一次会和电脑配对。

音箱上的蓝牙灯不亮也可能已经连上，以绿点为准。

- **Windows 10/11：** 主要支持的系统。程序没有签名，第一次打开时 Windows 可能会提示来源未知。
- **macOS（Apple 芯片）、Linux：** 只保证能编译，没有连过真音箱。Linux 需要 WebKitGTK 4.1。

出厂音色从已安装的 THR Remote 读取。如果它不在默认位置，在 `settings.json` 里写 `{"thr_remote_dir": "安装目录"}`。

设置、日志和你的音色都在用户文件夹的 `.thr30ii` 里。

## 界面

音箱是舞台上的演员：喇叭单元是眼睛（1x12 独眼，4x12 四只），增益决定表情，箱头类型决定帽子。拖动或滚轮调旋钮，按住 Shift 微调，点旋钮下面的数字可以直接输入；效果器踩一脚开关；节目单点一下就换音色。

## 吉他与陪练

点台上的吉他手或琴名，选择 LP、ST、HSS、Tele、SG、HSH，也可以用模板添加自己的琴，填写型号、颜色、拾音器、调弦、弦径和实际接线档位。首次使用没有选中实体琴，黄色 LP 仅作展示。深蓝西装是默认制服，另有水手服、针织背心和按本机月份换装。

吉他面板记录拨杆、切单和琴上 0–10 的旋钮。它们与音箱上的吉他音量不同。收到建议时，点黄色“调整建议”，在实体琴上调好再点“调好了”。已选琴时，存音色也会存同名 `.rig.json`，分享前注意里面有琴名和配置。载入匹配的音色只提示差异。撤销会还原音箱和之前的建议，保留手动记录。

打开谱后，右侧小舞台跟随所选轨道里的音符、品位、扫弦、闷音和推弦切换动作。它跟谱演出，不监听麦克风或给演奏打分。

## 点歌

在“今天想弹什么？”里写歌名，或者“再温暖一点，混响大些”，点“替我调”。AI 会给出一套完整的音色，直接发到音箱，并写上弹奏提示。不满意就继续说，它记得这一轮最近 8 次调音和你撤销过哪次；换歌点“换一首”，从头来。关掉程序或加载别的音色后不再记得。

- 用的是你自己的 API 密钥，费用算在你的账户上。在“AI 设置”里选接口类型，再填地址、密钥和模型：
  - **OpenAI 兼容：** OpenAI、DeepSeek、通义千问、Kimi、智谱、OpenRouter 等（Chat Completions 接口）。本机的 Ollama 也用这种，不用填密钥。
  - **Anthropic：** Claude，以及 DeepSeek、通义千问、Kimi、智谱等兼容 Anthropic 接口的服务，模型名自己填。
- 密钥存在系统的凭据管理器里（Linux 是只有本人能读的文件），不会写进日志。每个服务分开存，不会发给别家。
- 选择吉他后，内置 AI 调音会把当前琴的档案和旋钮记录随请求发给你配置的模型。未选琴时，首次点歌只发你写的话；从谱上点“让 AI 配一个”时，发歌名、作者和你看的那一轨。接着改时，才会带上这一轮说过的话和当前音色。
- 会请模型少想一会儿（思考深度设为低），好快点出声。
- 模型越强，音色越靠谱。用 Claude 官方接口时默认是 `claude-opus-5-6`，拒答时会自动换用备用模型。

用 agent 的话，直接对它说“我想弹《某首歌》，帮我调一下”就行。它会先读[调音指南](tone_guide.md)，还能上网查原曲器材，找音色库里现成的音色。

音色是近似，不是复刻，最后以你的耳朵为准。

## 跟着谱练

在右侧选好放 Guitar Pro 谱和 `.thrl6p` 音色的文件夹，之后有两种用法，都会自动换上谱旁边的音色，主音量保持不变：

- **在 Guitar Pro 里打开谱**（只限 Windows）：程序看它的窗口标题认出是哪份谱。用右侧的开关关掉。
- **点“打开谱，跟着练”**：在程序里显示和播放，可以变速、换轨、关掉自己弹的那一轨、开节拍器，在谱上拖选一段再点“循环”可以反复练。谱里带原声伴奏的话默认放原声。作者加了锁的谱只能用 Guitar Pro 看，程序会替你打开它。

一首歌有几个音色时先用节奏音色，点别的会记住。没配音色的谱可以点“让 AI 配一个”，按歌名调好并存给这份谱；自己调的点“把现在的声音存给它”。不想要的点 ✕ 或“删掉我存的”，文件会挪到 `~/.thr30ii/删掉的音色`。下次打开就会自动换。看谱时右边有个小舞台，可以调箱头、箱体、旋钮和效果器，也能接着让 AI 改。声音从电脑默认的扬声器出来。

## 接入 agent

用 `get_rig` 一次读取音箱和吉他。音箱离线时仍可用 `list_guitars`、`select_guitar`、`get_guitar`、`get_guitar_options`。例如已选 LP 时，调用 `suggest_guitar_settings` 并传入 `{"id":"LP","settings":{"position":"neck","knobs":{"neck_tone":7}}}` 可显示建议。只有用户明确确认了实际设置，才用同样格式调用 `set_guitar`。可附上 `get_guitar` 返回的 `revision` 避免覆盖较新的操作。

运行下面的命令，会按本机路径打印 Claude Code、Codex CLI、Cursor、Gemini CLI、VS Code 等的配置：

```powershell
.\thr30ii.exe --print-config
```

只支持 HTTP 的 agent，先运行 `thr30ii mcp --http`，再连 `http://127.0.0.1:47831/mcp`。HTTP 方式没有口令，只监听本机，不用时请关掉。

界面程序没开时，MCP 服务会自动打开它。

| 工具 | 作用 |
|---|---|
| `amp_status` | 是否已连接、主音量上限和当前吉他 |
| `get_rig` | 查看音箱与吉他组合 |
| `list_guitars` / `select_guitar` | 列出、选择吉他档案 |
| `get_guitar` / `get_guitar_options` | 查询当前记录、建议和支持的控制项 |
| `suggest_guitar_settings` / `set_guitar` | 提出建议、记录已确认的设置 |
| `tone_guide` | 调音指南：歌曲、风格、听感怎么变成参数 |
| `list_options` | 全部箱头、箱体、效果类型和参数 |
| `get_tone` | 读取当前音色 |
| `set_tone` | 修改任意部分，没写的保持不变 |
| `list_presets` / `load_preset` | 查找、加载音色 |
| `import_presets` | 导入 `.thrl6p` 文件或整个文件夹 |
| `undo` | 撤销 AI 或 agent 的上一步 |
| `save_tone` | 把当前音色存到电脑 |

## 导入音色文件

支持 THR Remote（THR-II 系列）导出的 `.thrl6p`。在界面点“导入音色”，或把文件路径告诉 agent。文件会先检查再复制到 `.thr30ii/我的音色/`，原文件不变，同名音色不会被覆盖。

## 保护

- **主音量上限：** AI 和 agent 调主音量不能超过界面里设的上限，默认 50。手动调不受限制。
- **用户记忆：** 程序不写音箱的 5 个用户记忆。要存进音箱，请长按音箱上的记忆按钮。
- **本机接口：** 只监听 127.0.0.1，需要口令，并拒绝来自网页的请求。

## 已知限制

- 只在一台固件 1.50.0b 的 THR30II Wireless 上试过：连接、关开程序和重启音箱后的自动重连、换音色和撤销都测过。
- 打开音箱面板上的“连接”开关，程序才会去找音箱；关掉就断开，把音箱让给手机或平板。程序会记住开关的位置。
- 开关开着时，关掉程序再打开，或者重启音箱，一般十几秒内自动重连，每次都会重新和音箱配对。如果连不上，先确认手机和平板的蓝牙已关，再重启音箱。

## 开发

不需要音箱：

```
cargo test --no-default-features                # 用模拟音箱测试，不需要窗口和蓝牙的依赖
cargo run --no-default-features -- web          # 在浏览器里看界面
cargo run -- --demo                             # 用模拟音箱打开窗口
```

推送 `v` 开头的标签，GitHub Actions 会编译三个平台并发布。

## 来源

协议代码移植自 [0xTHR-II](licenses/LICENSE-0xTHR-II.txt)（MIT），1.50 固件的参数编号来自 [amp-workbench](licenses/LICENSE-amp-workbench.txt)（MIT）。谱的显示和播放用 [alphaTab](https://github.com/CoderLine/alphaTab) 1.9.0（[MPL-2.0](licenses/LICENSE-alphaTab.txt)，原样使用），连同它的 [Bravura](licenses/LICENSE-Bravura.txt) 字体（OFL）和 [Sonivox](licenses/LICENSE-sonivox.txt) 音源（Apache-2.0）。

“一句话调音色”的流程参考了 [ampwright](https://github.com/dogakocak/ampwright)（MIT），指南内容是为 THR30II 重新写的。

## 许可证

本项目用 [MIT](LICENSE)。第三方代码和字体、音色库仍用各自的许可证，见 [licenses](licenses)。
