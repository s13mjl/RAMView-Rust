# RAM VIEW-Rust 架构说明

本文补充 README「架构」一节，说明轮询、渲染、设置与本地 API 的数据流和契约。

## 1. 分层与 crate 职责

| crate | 内容 |
| --- | --- |
| `ramview-core` | 纯逻辑、无 Win32 依赖：模型（`ProcessMemoryInfo` / `MemorySnapshot` / `AppSettings`）、Squarified Treemap 布局、权重与防霸占、分组/筛选/百分比、阈值状态、进程名归一化、受保护名单、热键解析、i18n |
| `ramview-platform` | Win32 服务：物理内存查询（`GlobalMemoryStatusEx`）、进程枚举（`sysinfo` + `GetProcessMemoryInfo`）、图标提取、进程树终止、设置读写、开机自启、HTTP API、托盘/热键、剪贴板、诊断环形日志 |
| `ramview-app` | 可执行程序：Win32 消息循环、分层窗口、GDI+ 软件绘制、动画、交互、设置/支持窗口；`app.rs` 只保留状态与启动，其余拆到 `app/{window_host,services,settings_ops,input,paint}.rs` |

## 2. 轮询线程 → channel → UI

```
PollWorker 线程 (每轮可 100 ms – 600 s，默认 1 s，首次 150 ms)
  ├─ RAMMonitor::get_system_memory_snapshot()          GlobalMemoryStatusEx
  ├─ ProcessMonitor::get_processes(grouped, show_system, filter)
  │    ├─ sysinfo refresh_processes_specifics(memory + exe)
  │    ├─ main_windows_by_pid() 一次 EnumWindows + window_responding(WM_NULL)
  │    ├─ private_bytes_for_pid() → GetProcessMemoryInfo::PrivateUsage
  │    ├─ group/filter/sort/percentages，前 50 项取图标（IconExtractor LRU 512）
  │    └─ 图标字节为 Arc<[u8]>，缓存命中和跨线程传递只复制指针
  ├─ history: VecDeque<f32>（最近 120 个系统内存使用率采样）
  ├─ publish_snapshot(SnapshotCache)   ← API 与 UI 共享同一份 Arc<SharedSnapshot>
  └─ result_tx.send(Polled) + wake_ui() → PostMessage(WM_APP+1)

UI 线程 WM_APP+1 → drain_events()
  → apply_polled(): vm.snapshot / vm.processes(Arc) / vm.memory_history / vm.visual_state
      ├─ AlertTracker.update() 边沿触发 High/Critical/恢复托盘气泡
      ├─ update_tray_tooltip()（带偏高/严重前缀）
      └─ recalc_layout() → MainViewModel::recalculate_treemap_layout() → AnimatedTreemap::sync()
```

- 用户操作（改筛选/分组、结束进程、托盘"刷新"）调用 `trigger_poll()` 把最新 `PollConfig` 送进 `trigger_tx`，线程立即再跑一轮。
- 轮询间隔来自最新设置，`clamp_refresh_ms()` 限定 100 ms–600 000 ms。
- 线程退出：`PollWorker::shutdown()` 关闭 `trigger_tx` 并 join。

## 3. 分层窗口与 GDI+ 绘制

- 主窗口：`WS_POPUP | WS_THICKFRAME ...` + `WS_EX_LAYERED`；`SetLayeredWindowAttributes` 控制整体透明度（默认 0.96）。
- `WM_NCCALCSIZE/WM_NCPAINT` 返回 0 去掉非客户区；Windows 11 优先用 `DwmSetWindowAttribute(DWMWA_WINDOW_CORNER_PREFERENCE=ROUND)`，旧系统降级为 `SetWindowRgn` 圆角 Region。
- 每帧：`Surface`（32bpp DIB + GDI+ Graphics）→ `main_window::paint()`：
  - `paint_header`（脉冲点、标题、内存卡片 + 走势折线、搜索框、6 个窗口按钮）
  - 可选 Ghost 横幅、中间 Treemap（`AnimatedTreemap` 280 ms 缓动，33 ms 定时器刷新）或紧凑条
  - 底部筛选/分组/Pin/Ghost/Lock、详情弹窗、内部 Tooltip
- 画完 `BitBlt` 到窗口 DC；`Surface` 按窗口尺寸复用，只有尺寸/DPI 变化时重建。
- 方块标签由纯函数 `label::plan_labels()` 决定：图标 → 实例角标 → 进程名 → 占比 → 字节数的优先级取舍都有单元测试。
- 键盘可达性：搜索框按 `Tab` 进入方块焦点，`Tab/方向键` 循环切换，`Enter` 打开详情，`Esc` 关闭弹窗/清除焦点。

## 4. 设置与窗口几何

- 位置：`%LOCALAPPDATA%\RAMView\settings.json`，PascalCase JSON（兼容原 C# 版）。
- 启动：`SettingsService::load_settings()` → `MainViewModel` / `SettingsForm`。
- 几何：保存/退出时把窗口矩形按 DPI 换算成 DIP 写入 `OverlayLeft/Top/Width/Height`，并写入 `AppMode` 与 HUD 工具条开关；启动时若对应矩形与任一显示器相交（`MonitorFromRect`）则恢复，否则居中 720×480。首次运行（无设置文件）始终居中。
- 写入：`settings.json.tmp` + `fs::rename` 原子替换；失败通过托盘气泡提示。
- 新增字段均带默认值（`LocalApiEnabled=true`、`AllowRemoteKill=false`、`ApiToken=""`、`MemoryAlertsEnabled=true`），旧设置文件可直接加载。

## 5. 本地 HTTP API 契约

监听：`127.0.0.1:<port>` 与 `[::1]:<port>`（默认 51888；`start_on_port(.., 0)` 由系统分配端口）。

通用规则：

| 场景 | 状态码 |
| --- | --- |
| `Host` 不在 `127.0.0.1:port` / `localhost:port` / `[::1]:port`（或缺失） | 403 |
| 路径不存在 | 404 |
| 方法不允许（含 `Allow` 头） | 405 |
| 请求头超过 1 MB | 431 |
| 请求体超过 64 KB | 413 |
| 同时连接超过 16 个 | 503 |
| 请求行无法解析 | 400 |

- `OPTIONS` → 204；只读端点带 `Access-Control-Allow-Origin: *`，`/api/kill` 不带任何 CORS 头。
- `GET /api/health` → `{"status":"ok","service":"RAMView Local Agent","port":<实际端口>}`。
- `GET /api/snapshot[?icons=0]` → 直接读取轮询线程发布的 `SharedSnapshot`（首轮完成前才回退到即时枚举）：
  - 字段：`totalPhysicalBytes/usedPhysicalBytes/availablePhysicalBytes/systemMemoryUsagePercentage/summaryText/formatted*/history/processes[]`；
  - 每个进程：`processId/processName/workingSet64/privateBytes/percentageOfTracked/executablePath/iconPngBytes/isResponding/startTime/timestamp/instanceCount/formattedMemory/formattedPercentage`；
  - 响应带 `ETag`（采样时间戳毫秒），`If-None-Match` 命中返回 304；`?icons=0` 省略 `iconPngBytes`；
  - 图标 base64 每个快照最多编码一次（`OnceLock` 懒计算）。
- `POST /api/kill`：`AllowRemoteKill=false` → 403 说明；开启后校验 `X-RamView-Token == ApiToken`；非法 JSON/缺 `pid` → 400；PID 不存在 → 200 `Process already exited`；受保护进程 → 403；成功 → 200。

## 6. 诊断与测试

- `ramview_platform::diag`：200 条环形日志，`win!` 宏包裹关键 Win32 调用，托盘菜单「复制诊断信息」导出到剪贴板；debug 构建同时打印到 stderr。
- `cargo test --workspace` 包含：core 一致性测试 + 归一化/保护名单单测；platform 的 API 真实 TCP 集成测试、设置往返/原子写、进程树顺序、诊断环；app 的标签规则、告警状态机、间隔裁剪单测。
- CI（`.github/workflows/ci.yml`）：`cargo fmt --check` → `cargo clippy -D warnings` → `cargo test` → `cargo build --release`；`v*` 标签触发 `.github/workflows/release.yml` 生成 `RAMView-vX.Y.Z-win64.zip` 与 `SHA256SUMS.txt`。