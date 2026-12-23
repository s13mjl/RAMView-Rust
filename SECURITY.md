# 安全策略

## 支持的版本

只有最新的 1.x 发布版本接收安全修复。

## 报告漏洞

请不要在公开 Issue 中披露漏洞细节。请通过以下任一私下渠道报告：

- 本仓库 GitHub 的 **Security → Report a vulnerability**（GitHub Security Advisories）
- 或通过维护者 GitHub 主页公开的联系方式（见 [s13mjl](https://github.com/s13mjl)）

请附上受影响版本、复现步骤与影响说明；我们会在 72 小时内确认收到，并在修复发布后致谢（如你愿意）。

## 安全模型

- **仅本机运行**：不联网、不收集遥测、不需要账号。
- **本地 HTTP API**（默认 `127.0.0.1:51888` 与 `[::1]:51888`）：
  - 只绑定回环地址，并校验 `Host` 头必须是 `127.0.0.1:<port>`、`localhost:<port>` 或 `[::1]:<port>`，否则返回 403（防 DNS rebinding）。
  - `POST /api/kill` 默认关闭（`AllowRemoteKill=false`）。开启后必须携带与 `settings.json` 中 `ApiToken` 一致的 `X-RamView-Token` 请求头；该端点不返回任何 CORS 头，网页脚本无法跨域调用。
  - 请求体上限 64 KB（超出 413），同时最多 16 个连接（超出 503），请求头上限 1 MB。
  - `"LocalApiEnabled": false` 可完全关闭本地 API。
- **进程终止**：结束前重新校验进程名与 PID；`System`、`Idle`、`csrss`、`wininit`、`services`、`lsass`、`winlogon`、`svchost`、`dwm`、`fontdrvhost`、`Memory Compression` 等核心进程一律拒绝（403）。
- **本地文件**：设置保存在 `%LOCALAPPDATA%\RAMView\settings.json`，采用临时文件 + 原子重命名写入；开机自启项位于 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 的 `RAMView` 值。
- **分发**：可执行文件未做代码签名，首次运行可能被 SmartScreen 提示。请只从本仓库 Releases 下载，并用同页的 `SHA256SUMS.txt` 校验压缩包。