# RAM VIEW-Rust

> **Real-Time Squarified Treemap RAM Visualizer for Windows** — a Rust secondary-development rewrite of [RAMView](https://github.com/Ahmadhassan806/RAMView), developed by [s13mjl](https://github.com/s13mjl).

[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.75%2B-orange.svg?style=flat-square&logo=rust)](https://www.rust-lang.org)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011-0078D6.svg?style=flat-square&logo=windows)](https://www.microsoft.com/windows)

RAM VIEW-Rust 把实时的物理内存占用画成一块块半透明玻璃方块：每个进程（或同名进程组）一块，面积按 Working Set 物理内存分配，布局使用 **Squarified Treemap**（Bruls / Huizing / van Wijk）算法，避免出现细长条。

![RAM VIEW-Rust HUD 截图](assets/screenshot-hud.png)

本项目是由 **s13mjl** 基于原 C# / WPF 版本 **RAMView** 进行**二次开发**的 Rust 重写版（RAM VIEW-Rust）：算法、排序、筛选、分组、防霸占、临界进程保护、托盘、全局热键、本地 HTTP API 与设置文件格式全部对齐；渲染层从 WPF/OpenGL 换成 **Win32 分层窗口 + GDI/GDI+ 抗锯齿软件绘制**，因此常驻内存大幅下降。

---

## 特性

- **实时 Treemap**：每 250–3000 ms 轮询一次，方块按内存权重铺满画布。
- **280 ms 缓动动画**：位置/尺寸插值、进程出现淡入、退出淡出（QuadraticEaseOut），键盘搜索时只淡化不重排。
- **双显示模式**：浮层 HUD（可拖动 / 可缩放）与紧凑任务条（横向滚动）。
- **防霸占与最小面积（§6）**：默认最小视觉面积 20 MB，最大单块占比 60%，可在设置中调节。
- **搜索与筛选**：即时子串搜索、`All / Apps / System / Highest` 预设。
- **进程详情**：点击方块查看 PID、Working Set、私有字节（PrivateUsage）、占比、实例数、路径，可打开所在目录、复制信息、结束进程。
- **内存走势**：轮询线程保留最近 120 个系统内存使用率采样点，HUD 标题区的内存卡片内绘制最近 60 点的走势折线。
- **临界进程保护（§23）**：`System / Idle / csrss / wininit / services / smss / lsass / dwm / svchost` 等一律拒绝终止；PID 0/4 直接拦截。
- **玻璃 HUD**：分层窗口整体透明度、置顶、锁定位置、点击穿透（Ghost）。
- **托盘 + 全局热键**：托盘菜单（显示/隐藏、紧凑模式、Ghost、设置、刷新、复制诊断信息、退出）、实时内存 Tooltip（带偏高/严重等级前缀）、气泡提示；`Ctrl+Shift+R` 切换显示。
- **内存阈值告警**：内存占用升到 High / Critical 阈值（默认 80% / 90%）时弹一次托盘气泡，附带当前最大进程；回落 3 个百分点才解除（滞回），同一等级 5 分钟内不重复提醒；设置页可开关告警并修改两个阈值。
- **本地 HTTP API（51888）**：`/api/snapshot`、`/api/health`、`/api/kill`，带 CORS，供网页可视化前端直接使用。
- **完全离线**：无遥测、无外部请求、无账号。

## 为什么内存这么小

原版（以及第一版 Rust 实现）使用 GPU 渲染栈，进程会映射整套图形驱动（OpenGL/D3D）与字体/纹理资源。这一版：

| 项目 | 做法 |
| --- | --- |
| 窗口 | `WS_EX_LAYERED` + `SetLayeredWindowAttributes`，圆角用窗口 Region 裁剪 |
| 绘制 | GDI+ 抗锯齿绘制到 32bpp DIB，再 `BitBlt` 到屏幕 DC（双缓冲，无闪烁） |
| 字体 | 直接使用系统 Segoe UI / Segoe MDL2 Assets，只缓存实际用到的字号 |
| 图标 | PNG 解码为预乘 BGRA 位图，GDI+ 插值贴图（无 GPU 纹理） |
| 搜索框 | 原生 `EDIT` 子控件（中文输入法正常），深色自绘外观与自绘占位符 |
| 进程数据 | 不再在快照 / Treemap / 详情里重复克隆进程列表与图标字节 |

`Cargo.toml` 的 release profile 使用 `opt-level = "z"`、LTO、`panic = "abort"`、`strip`，可执行文件约 **0.7 MB**。

> 实际内存占用随系统进程数、图标数量与 DPI 缩放变化，通常在工作集 **15–30 MB** 量级（任务管理器「工作集」）。

---

## 架构

```
RAMView-Rust/
├─ crates/
│  ├─ ramview-core/        # 纯逻辑：模型、SquarifiedTreemap、权重/防霸占、分组筛选、指标、白名单、热键解析
│  ├─ ramview-platform/    # Win32 服务：内存查询、进程枚举、图标提取、进程树终止、设置读写、自启、HTTP API、托盘/热键、剪贴板
│  └─ ramview-app/         # 可执行程序：Win32 消息循环、主窗口/设置窗口、GDI+ 绘制、动画、交互
├─ Cargo.toml              # workspace
└─ README.md
```

与原项目的对应关系：

| 原项目 | 本仓库 |
| --- | --- |
| `RAMView.Core`（Models / Algorithms / Services / Interfaces） | `crates/ramview-core` |
| `RAMView.Infrastructure`（Native / Services） | `crates/ramview-platform` |
| `RAMView.App`（MainWindow / Controls / Views / Converters） | `crates/ramview-app`（GDI+ 重绘） |

---

## 快速开始

### 下载

从 GitHub Releases 下载 `RAMView-vX.Y.Z-win64.zip`（内含 `RAMView.exe`、`LICENSE`、`README.md`），用同页 `SHA256SUMS.txt` 校验后解压运行，无需安装 Rust。压缩包由 `.github/workflows/release.yml` 在推送 `v*` 标签时自动构建。

> Scoop / winget 清单尚未提交到对应仓库，欢迎 PR。

### 环境

- Windows 10 / 11（x64）
- Rust 1.75+（MSVC toolchain，`x86_64-pc-windows-msvc`）

### 构建

```powershell
git clone https://github.com/s13mjl/RAMView-Rust.git
cd RAMView-Rust

# 开发构建
cargo build

# 发布构建
cargo build --release
```

产物：`target\release\RAMView.exe`（无控制台窗口）。

### 运行

```powershell
.\target\release\RAMView.exe
# 开机自启项会带 --minimized：启动后直接驻留托盘
.\target\release\RAMView.exe --minimized
```

### 测试

一致性测试由原项目的 xUnit 用例逐条移植，覆盖 Treemap、权重/防霸占、临界进程、分组筛选、格式化、热键、指标与设置 JSON 兼容性；此外还有：

- `crates/ramview-platform/tests/api_tests.rs`：本地 API 集成测试（随机端口真实 TCP 请求，覆盖 Host 校验、CORS、405/413/503/403/400、ETag/304、`?icons=0`、缓存复用、受保护进程）。
- `ramview-core` 单元测试：进程名归一化（`process_name.rs`，终止器与进程监控共用同一实现）、受保护名单。
- `ramview-app` 单元测试：方块标签渐进显示规则（`label.rs` 表驱动）、轮询间隔裁剪（`worker.rs`）。
- `ramview-platform` 单元测试：进程树终止顺序（`terminator.rs`）。

```powershell
cargo test
```

---

## 使用

- **拖动**：在空白/标题区域按住左键拖动；勾选 `🔒` 后锁定。
- **缩放**：拖动窗口边缘（最小 340×180，紧凑模式最小高度 60）。
- **搜索**：右上角输入框，非匹配方块淡化到 22%，布局不跳动。
- **筛选**：底部 `All / Apps / System / Highest`。
- **分组**：底部 `Group` 合并同名进程（如多个 `chrome`），块上显示 `×N`。
- **Pin**：置顶 HUD；**Ghost**：鼠标点击穿透整个窗口（用热键或托盘恢复）。
- **详情**：点击方块 → 查看信息 / 打开目录 / 复制 / 结束进程（二次确认）。
- **托盘**：左键双击显示/隐藏，右键打开菜单；Tooltip 实时显示 `已用 / 总量 (百分比)`。
- **热键**：`Ctrl+Shift+R` 显示/隐藏（可在设置文件 `GlobalHotkey` 中修改后重启生效）。
- **单实例**：重复启动 exe 不会出现第二个托盘图标，而是直接唤起已运行实例的 HUD 窗口。
- **启动提示**：全局热键被其它程序占用、或本地 API 端口绑定失败时，托盘会弹出气泡说明，不再静默失败。
- **诊断信息**：托盘菜单「复制诊断信息」把最近 200 条窗口/托盘/剪贴板/开机自启等 Win32 调用失败记录复制到剪贴板，排查环境问题不用猜。
- **键盘操作**：搜索框按 `Tab` 进入方块焦点；`Tab` / 方向键在方块间循环切换，`Enter` 打开详情，`Esc` 关闭详情或取消焦点。

---

## 常见问题

**结束进程提示「受保护的系统进程」或 API 返回 403？**
`System`、`Idle`、`csrss`、`wininit`、`services`、`lsass`、`winlogon`、`svchost`、`dwm`、`fontdrvhost`、`Memory Compression` 等核心进程被白名单拒绝，结束它们会导致系统蓝屏或注销。其它进程返回 403/失败通常是没有以管理员身份运行（权限不足）。

**本地 API 的 `/api/kill` 返回 403？**
默认关闭。编辑 `%LOCALAPPDATA%\RAMView\settings.json`，把 `AllowRemoteKill` 设为 `true` 后重启；服务会生成 `ApiToken`，调用时加请求头 `X-RamView-Token: <ApiToken>`。详见上文「本地 HTTP API」。

**热键没反应 / 端口 51888 被占用？**
热键被其它程序占用或所有回环地址都绑定失败时，启动会在托盘弹出气泡提示；可修改 `GlobalHotkey` 后重启，或用 `LocalApiEnabled=false` 关闭本地 API。重复启动 exe 不会再开第二个实例，而是直接唤起已有窗口。

**设置文件在哪里？怎么恢复默认？**
`%LOCALAPPDATA%\RAMView\settings.json`（开机自启项在注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 的 `RAMView` 值）。退出程序后删除 `settings.json` 即恢复默认设置与窗口位置。

**SmartScreen / 杀毒软件提示风险？**
`RAMView.exe` 是未签名单文件程序，并会注册全局热键、枚举进程、允许结束进程，容易被启发式拦截。请只从本仓库 Releases 下载并核对 `SHA256SUMS.txt`，或按「构建」一节自行编译。

**性能与内存占用？**
HUD 只开浮层时通常工作集 15–30 MB；网页端轮询 `/api/snapshot` 不再重复枚举进程（复用轮询缓存，可用 `If-None-Match`/`ETag` 或 `?icons=0` 进一步减负）。

更多结构说明见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)，安全问题见 [SECURITY.md](SECURITY.md)。

---

## 本地 HTTP API

默认监听 `127.0.0.1:51888` 与 `[::1]:51888`。

- 每个请求都会校验 `Host` 头，只接受 `127.0.0.1:<port>`、`localhost:<port>`、`[::1]:<port>`，否则返回 `403`，防止 DNS rebinding 让恶意网页读取进程列表。
- 请求体上限 64 KB（超出返回 `413`），同时最多处理 16 个连接（超出返回 `503`），请求头上限 1 MB。
- 只读端点（`/api/snapshot`、`/api/health`）带 `Access-Control-Allow-Origin: *`；`/api/kill` 不返回任何 CORS 头。
- 方法不匹配返回 `405`（带 `Allow` 头）。

### `GET /api/snapshot`

```json
{
  "totalPhysicalBytes": 34273861632,
  "usedPhysicalBytes": 21881787392,
  "availablePhysicalBytes": 12392074240,
  "systemMemoryUsagePercentage": 63.85,
  "summaryText": "20.38 GB / 31.92 GB",
  "formattedTotal": "31.92 GB",
  "formattedUsed": "20.38 GB",
  "formattedAvailable": "11.54 GB",
  "history": [63.2, 63.8, 64.1],
  "processes": [
    {
      "processId": 1234,
      "processName": "chrome",
      "workingSet64": 912345678,
      "privateBytes": 701234567,
      "percentageOfTracked": 12.4,
      "executablePath": "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
      "iconPngBytes": "<base64>",
      "isResponding": true,
      "startTime": "2026-11-21T09:00:00+08:00",
      "timestamp": "2026-11-21T10:30:00.123456Z",
      "instanceCount": 12,
      "formattedMemory": "870.1 MB",
      "formattedPercentage": "12.4%"
    }
  ]
}
```

响应携带 `ETag`（基于该次采样的时间戳）；客户端带 `If-None-Match` 再次请求且快照未更新时返回 `304 Not Modified`。快照直接复用轮询线程最近一次采样结果，不再为每个请求重新枚举进程和窗口；图标字节以共享引用传递，base64 每个快照最多编码一次。加 `?icons=0` 可跳过图标字段。`history` 为最近最多 120 个系统内存使用率采样（百分比，旧→新）；每个进程的 `privateBytes` 来自 `GetProcessMemoryInfo` 的 `PrivateUsage`（不含共享页，同名分组求和时不会重复计算共享内存）。

### `POST /api/kill`

默认关闭：`AllowRemoteKill` 默认为 `false`，调用返回 `403`。需要时在 `%LOCALAPPDATA%\RAMView\settings.json` 中设置 `"AllowRemoteKill": true` 后重启，服务会自动生成随机令牌并写入 `"ApiToken"`；调用时必须在请求头带上 `X-RamView-Token: <ApiToken>`（该自定义头不开放给跨域网页）：

```powershell
curl.exe -X POST http://localhost:51888/api/kill `
  -H "Content-Type: application/json" `
  -H "X-RamView-Token: <ApiToken>" `
  -d "{\"pid\":1234}"
```

成功：`{"success":true,"message":"Process 'chrome' (PID 1234) terminated"}`；受保护进程返回 403；非法 JSON 或缺少 `pid` 返回 400。`"LocalApiEnabled": false` 可完全关闭本地 API（不监听端口）。

### `GET /api/health`

```json
{"status":"ok","service":"RAMView Local Agent","port":51888}
```

`port` 字段与实际监听端口一致（`start_on_port` 改端口后同步变化）。

原项目的 `web/` 网页可视化前端可以直接连接本服务（接口字段与 CORS 行为保持一致）。

---

## 设置

设置保存在 `%LOCALAPPDATA%\RAMView\settings.json`，字段名与原版 System.Text.Json 输出完全一致（PascalCase），已保存的文件可直接沿用。

```json
{
  "RefreshIntervalMs": 1000,
  "IsGrouped": true,
  "AlwaysOnTop": true,
  "ClickThrough": false,
  "LockPosition": false,
  "StartWithWindows": false,
  "WindowOpacity": 0.96,
  "MinMemoryFloorBytes": 20971520,
  "AntiDominanceMaxAreaShare": 0.60,
  "ShowSystemProcesses": true,
  "AppMode": "Overlay",
  "OverlayLeft": 100,
  "OverlayTop": 100,
  "OverlayWidth": 540,
  "OverlayHeight": 380,
  "HighMemoryThresholdPercent": 80.0,
  "CriticalMemoryThresholdPercent": 90.0,
  "MemoryAlertsEnabled": true,
  "Theme": "Dark",
  "FilterPreset": "All",
  "GlobalHotkey": "Ctrl+Shift+R",
  "LocalApiEnabled": true,
  "AllowRemoteKill": false,
  "ApiToken": ""
}
```

设置窗口可调整：刷新间隔、整体不透明度、防霸占上限、置顶、点击穿透、锁定位置、进程分组、显示系统进程、开机自启、内存占用告警开关与 High / Critical 阈值。保存后立即应用（刷新间隔与原版一致，重启后生效）。

---

## 与原版的差异

1. **紧凑模式窗口高度 120 DIP**（原版 80 会把底部控件挤出窗口、条带几乎没有可见高度），并隐藏底部栏与 Ghost 横幅。
2. **启动时加载设置并保存窗口几何**：Rust 版启动时读取 `settings.json` 恢复全部设置，并在保存/退出时把窗口位置、尺寸、紧凑模式与 HUD 开关写回；原版从不调用 `LoadSettingsAsync`。
3. **视觉细节**：圆角、圆形、线条与文字均为 GDI+ 抗锯齿；窗口外框圆角由 Region 裁剪；没有窗口投影；Tooltip 在 HUD 内部绘制；图标使用系统 Segoe MDL2 Assets 单色字形替代彩色 Emoji；告警/确认使用原生 `MessageBoxW`。
4. **搜索框**改为原生 `EDIT` 控件（中文输入法、选择、复制粘贴均为系统行为），占位符由子类化自绘，与 HUD 字体和配色一致。

除此之外的功能、算法与 API 行为均与原版对齐。

---

## 更新日志

### 1.1.3

- **修复详情弹窗遮挡时其他方块信息消失**：点开某个进程后，背景里其它进程的图标、内存占用、百分比、实例数照常显示（只做变暗处理）。
- **修复点击空白处关不掉详情弹窗**：点击弹窗卡片外的变暗空白区域即可关闭；点击卡片内部不会误关，`Esc` 与右上角 × 照常可用。
- **修正鼠标光标**：只有按钮、方块、可点击控件显示手形光标；弹窗卡片、空白区域显示普通箭头，输入框保持 I 型光标。

### 1.1.2

- **修复设置不持久化**：启动时加载 `settings.json`；保存/退出时写回窗口位置、尺寸、紧凑模式与 HUD 开关；设置文件改为临时文件 + 原子替换，失败托盘气泡提示。
- **本地 API 加固**：`Host` 白名单、`/api/kill` 默认关闭并需 `X-RamView-Token` 令牌、请求体 64 KB 上限、16 连接上限、方法校验 405、健康检查报告实际端口、kill 不返回 CORS。
- **单实例与失败可见**：重复启动唤起已有窗口；热键被占用 / API 端口绑定失败弹托盘气泡。
- **性能**：`/api/snapshot` 复用轮询缓存 + `ETag`/304 + `?icons=0`；图标字节改为 `Arc<[u8]>` 零拷贝，图标缓存 512 条 LRU。
- **工程化**：新增 CI/Release 工作流；版本号由 `Cargo.toml` 经 `build.rs` 生成 VERSIONINFO；补齐 API 集成测试与标签/告警/间隔/进程树单元测试；`app.rs` 拆分并新增诊断环形日志（托盘「复制诊断信息」）。
- **功能**：进程详情与 API 增加私有字节（PrivateUsage）；保留 120 个采样点的内存走势并在 HUD 标题卡片内绘制折线；High/Critical 阈值托盘气泡告警（滞回 3%、同等级 5 分钟冷却，设置页可开关与改阈值）；键盘 Tab/方向键/Enter 操作方块。

### 1.1.1

- **支持按钮新增开发者选择**：标题栏「请喝咖啡 / 支持开发者」现在会弹出选择窗口，可前往原作者 Buy Me a Coffee 页面，或查看本 Rust 二次开发作者的赞赏码；支持中英文切换与 `Esc` 关闭。
- **设置页新增作者赞助卡片**：在支持开发者卡片下方新增 RAM VIEW-Rust 二次开发作者信息，点击「查看赞赏码」弹出赞赏码弹窗。
- **README 与项目更名**：项目名称统一为 RAM VIEW-Rust，注明二次开发作者，并加入赞赏码支持。
- **修复触控板滚动卡顿**：设置页滚轮改为小数像素累积，精密触控板的小增量不再被整除吞掉，滚动更平滑。
- **修正勾选框点击区域**：设置页复选框仅在点击方框本身时切换，点击整行不再触发。
- **内置赞赏码资源**：赞赏码压缩为 512×512 PNG 并编译进 exe，单文件运行无需外部图片。

### 1.1.0

- **方块标签按优先级渐进显示**：图标 → 实例数 → 进程名 → 占比 → 字节数。空间不足时只保留高优先级信息，进程名要么完整显示、要么不显示，不再出现 `abcd…` 的半截名字。
- **修复小方块圆角退化**：圆角半径随方块尺寸缩放（最多占短边 1/4），小窗口与高 DPI 下不再变成圆形/胶囊；内边距同步收缩，窄块仍能显示图标。
- **修复方块右/下侧描边被裁掉**：每个方块的裁剪区外扩 1px，像素级 1px 描边不再被切平。
- **修复中文标签垂直偏上**：GDI `DT_VCENTER` 居中字体行格而非字形，中文（CJK 回退字体）会偏高约 1.5px。改为按实测墨迹居中，中文按钮/搜索框标签误差 ≤1px，英文保持 GDI 原位置。

### 1.0.0

- 首个 Rust 版本发布。

---

## 安全说明

- 进程终止前会重新校验名称与 PID，命中白名单直接拒绝。
- 结束进程使用 `Kill(entireProcessTree: true)` 等价语义：先终止子进程再终止目标进程，并最多等待 2 秒。
- 本地 API 仅绑定回环地址并校验 `Host` 头；`/api/kill` 默认关闭（`AllowRemoteKill=false`），开启后需 `X-RamView-Token` 令牌且不返回 CORS 头；带独立的受保护进程名单，终止失败返回 403/500 与原因。
- 完整安全模型与漏洞报告渠道见 [SECURITY.md](SECURITY.md)。

---

## 许可与致谢

本项目采用 MIT 许可证，见 [LICENSE](LICENSE)。

- 原始设计与 C# / WPF 实现：[Ahmadhassan806/RAMView](https://github.com/Ahmadhassan806/RAMView)（MIT）
- RAM VIEW-Rust 二次开发作者：s13mjl

---

## 赞助支持

如果 RAM VIEW-Rust 对你有帮助，欢迎扫码赞赏，支持作者 s13mjl 的后续开发与维护：

<p align="center">
  <img src="assets/sponsor.png" alt="微信赞赏码" width="280">
</p>

---

## English Summary

RAM VIEW-Rust is a Windows desktop utility that visualizes live RAM usage as a squarified treemap of translucent glass tiles. It is a Rust secondary-development rewrite by s13mjl of the original WPF app [RAMView](https://github.com/Ahmadhassan806/RAMView), keeping the layout algorithm, filters, grouping, anti-dominance rule, protected-process denylist, tray/hotkey behavior, settings format and the local HTTP API on port 51888. The HUD is rendered by Win32 GDI (software) instead of a GPU stack, which keeps the executable around 0.7 MB and the working set in the 15–30 MB range. Build with `cargo build --release`.
