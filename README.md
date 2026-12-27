<div align="center">
  <img src="docs/readme/hero.svg" alt="Token 记录" width="100%">
</div>

<p align="center">
  <a href="https://github.com/hkm-a/token-record/releases">
    <img src="https://img.shields.io/github/v/release/hkm-a/token-record?style=flat-square&label=版本&color=70d6a6" alt="版本">
  </a>
  <a href="LICENSE">
    <img src="https://img.shields.io/github/license/hkm-a/token-record?style=flat-square&label=许可证&color=9b8cff" alt="许可证">
  </a>
  <a href="https://github.com/hkm-a/token-record/releases">
    <img src="https://img.shields.io/github/downloads/hkm-a/token-record/total?style=flat-square&label=下载&color=d97757" alt="下载">
  </a>
  <img src="https://img.shields.io/badge/语言-Rust-10a37f?style=flat-square" alt="语言">
  <img src="https://img.shields.io/badge/平台-Windows-blueviolet?style=flat-square" alt="平台">
  <img src="https://img.shields.io/badge/体积-11.4_MB-76a7e8?style=flat-square" alt="体积">
</p>

---

**当前版本：v1.8.0** · [Releases](https://github.com/hkm-a/token-record/releases/tag/v1.8.0)

本地优先的桌面悬浮窗：汇总 **Claude Code**、**Codex**、**Pi**、**Grok Build**、**TeleAgent**、**千问办公**、**商汤小浣熊** 的 token 消耗与估算费用，数值变化带动效。无需账号、不上云。

![成品预览](docs/preview.png)

折叠态（标题栏「▁」）：仅两个大数字指标。

![折叠态](docs/preview-compact.png)

---

## 30 秒上手

1. 从 [Releases](https://github.com/hkm-a/token-record/releases) 下载 `token-record.exe` 并运行（单文件绿色版，无需安装 Node / WebView2）
2. 启动后 → 悬浮窗（或 HUD 迷你条）+ 系统托盘图标
3. 若七源皆空：先用过对应 AI 工具产生本地记录后再看

开发模式（需要 Rust 工具链与 MSVC C++ 构建工具）：

```bash
cargo run --manifest-path src-tauri/Cargo.toml --bin token-record          # 开发模式启动悬浮窗
cargo build --release --manifest-path src-tauri/Cargo.toml --bin token-record  # 构建 → src-tauri/target/release/token-record.exe

cargo test --manifest-path src-tauri/Cargo.toml   # Rust 测试（核心 + CLI + GUI 编译）
cargo test --manifest-path crates/tr-proxy/Cargo.toml  # 网络代理 crate 测试
cargo run --manifest-path src-tauri/Cargo.toml --bin trcli    # 终端汇总（含数据源状态）
cargo run --manifest-path src-tauri/Cargo.toml --bin trcli -- --csv export.csv
```

---

## 它解决什么问题

AI 编码工具的用量分散在各自本地会话里，难以横向比较。本工具只读本机会话文件，按模型单价汇总 token 与费用，并以可折叠悬浮窗常驻桌面。

---

## 功能一览

| 能力 | 说明 |
|------|------|
| 七源采集 | Claude / Codex / Pi / Grok Build 本地 JSONL + TeleAgent 本地日志 + 千问办公 qwenwork.db + 商汤小浣熊会话轨迹 |
| 分项计价 | 输入 / 输出 / 缓存写 / 缓存读；可覆盖单价 |
| 今日 / 近 7 日 | 总览副行 + 7 日火花条；各工具卡右上角「今日」 |
| 折叠迷你条（HUD） | 「▁」或托盘「展开/折叠为 HUD」切换；无边框、全透明/深色半透明底，仅显示 `6.86M · $2.44` 两个大数字；悬停才出现拖拽手柄、展开按钮（回到完整面板）、关闭按钮与 tokens/cost 提示；不常驻任何按钮 |
| 导出 CSV | `trcli --csv out.csv`（Rust CLI） |
| 清空并从现在开始记录 | 标题栏「↺」两段确认，或 `trcli --reset`；只写入重置基线 `reset.json`，不删本地会话日志，旧历史备份为 `history.pre-reset-<时间>.json`，之后卡片只展示新增用量 |
| 系统托盘 | 左键切换显示/隐藏，右键菜单：显示/隐藏、刷新、展开/折叠为 HUD、退出 |
| 关窗进托盘 | ✕ = 隐藏；退出走托盘 |
| 折叠偏好记忆 | 折叠/展开状态写入 `%APPDATA%/token-record/prefs.json`，重启后保持 |
| 源状态提示 | 目录缺失 / 无会话时可见，不装傻显示全 0 |
| 单文件绿色版 | 单个 `token-record.exe`，无需系统预装 Node / Rust / WebView2；界面为原生 egui/eframe（OpenGL），不依赖系统 WebView |
| 更新提示 | 启动约 10 秒后静默读取仓库里的 `latest.json`；有新版本时版本号金色脉冲，点击打开下载页；点击版本号可手动检查 |

---

## 数据源路径

| 工具 | 默认路径 | 内容 |
|------|----------|------|
| Claude Code | `~/.claude/projects/*/*.jsonl` | `message.usage` |
| Codex | `~/.codex/sessions/**/*.jsonl` | `token_count` |
| Pi | `~/.pi/agent/sessions/**/*.jsonl` | `message.usage` |
| Grok Build | `~/.grok/sessions/**/updates.jsonl` | `turn_completed.usage` |
| TeleAgent | `~/.local/share/TeleAgent/users/*/log/ais-*.log` | `[usage_enqueue]`（TeleAgent 3.3.0+） |
| 千问办公 | `~/.qwenworkcn/.harness/flash-cli/qwenwork/qwenwork.db` | `message` 表 `tokens`（只读） |
| 商汤小浣熊 | `~/.office-raccoon/agent/sessions/*/session.jsonl` | `assistant/message.usage` |
| Freecode | `~/.freecode/native/data/opencode/opencode.db` | `session_message` 表 assistant 行 `tokens`（只读；旧版回退 `message` 表） |

可用环境变量覆盖根目录：`TOKENREC_CLAUDE_DIR` / `TOKENREC_CODEX_DIR` / `TOKENREC_PI_DIR` / `TOKENREC_GROK_DIR` / `TOKENREC_TELEAGENT_DIR` / `TOKENREC_QWENWORK_DIR`（内含 `qwenwork.db`）/ `TOKENREC_RACCOON_DIR` / `TOKENREC_FREECODE_DIR`（内含 `opencode.db`）。

TeleAgent 仅 3.3.0+ 版本在日志中记录 token 数；同一条消息在重启/重试时会重复写入日志，统计时按 `message_id` 去重并保留最早时间。

千问办公以只读方式打开 `qwenwork.db`，按消息 ID 统计主对话（`deepseek-flash` / `flash` / `pro`），不读取云端账单，也不含小模型安全审查日志。商汤小浣熊的内部模型（`raccoon-*` / `sn-*`）无公开单价，费用按默认估算费率标注。Freecode 的推理请求由桌面主进程直连上游、不经过系统代理，因此改为只读其内置引擎库 `opencode.db`，按 assistant 消息统计；`freecode-*` 暂无公开单价，同样按默认估算费率标注，网络卡片若抓到零星同名记录则按日与本地去重、不双计。

桌面上的 TRAE CN、豆包工作、PhanthyWork 暂未纳入：它们把用量保存在服务端或应用私有库里，本地没有可读的 token 记录。

**只读**：从不修改或上传会话文件；计算全在本地。

---

## 托盘菜单

| 项 | 作用 |
|----|------|
| 显示 / 隐藏 | 切换悬浮窗（左键单击托盘图标等效） |
| 刷新 | 立刻重扫会话并刷新悬浮窗 |
| 展开/折叠为 HUD | 在完整面板与迷你条之间切换（也可直接点击 HUD 悬停时出现的展开按钮） |
| 退出 | 结束进程 |

启动约 10 秒后会**静默**检查更新；有新版本时版本号变金色并脉冲，点击打开下载页。点击状态栏版本号可手动检查（显示「检查中… / 已最新 / 检查失败」）。

---

## 定价

内置表：`src-tauri/pricing.json`（美元 / 百万 token）。

推荐覆盖（不改仓库）：

```text
~/.token-record/pricing.override.json
```

```json
{
  "models": {
    "claude-opus-4": { "input": 15, "output": 75, "cacheWrite": 18.75, "cacheRead": 1.5 }
  }
}
```

`models` 同名键按字段合并（未给出的字段沿用内置值），新模型未给出的字段取默认费率；`default` 按字段合并。

环境变量：`TOKENREC_PRICING_OVERRIDE`。  
无公开价的自定义模型会**估算**并在界面标注。

---

## 周期与导出

```bash
cd src-tauri
cargo run --bin trcli
cargo run --bin trcli -- --csv export.csv
```

- 快照字段：`period.today` / `period.last7` / `byDay` / `sources`

> **v1.6.5+**：按日历史持久化至 `%APPDATA%/token-record/history.json`，不受本地会话文件清理影响，终身累计。

> **v1.6.6+**：首次刷新会校正当前仍可见的 Codex 会话重放计数，并在同目录保留 `history.pre-v1.6.6.json` 备份；已被源工具清理的旧日期无法可靠重算，继续保留原记录。

> **v1.6.6 首次升级**：旧的 updater 私钥已不可恢复，v1.6.5 及更早版本需从 Release 手动下载安装 v1.6.6；v1.6.6 已内置新公钥，后续版本会恢复自动更新。

> **v1.7.0+**：新增 TeleAgent 采集，按 `message_id` 去重；免费模型 `deepseek-v4.1-flash-1214-free` 计入 token 但费用为 0。

> **v1.8.0+**：新增千问办公与商汤小浣熊采集；卡片区改为双列网格，保持悬浮窗高度不溢出。

> **清空卡片 / 从现在开始记录**：`trcli --reset`（或标题栏 ↺ 按钮）会把当前各来源的累计值记为基线写入 `%APPDATA%/token-record/reset.json`，备份并清空 `history.json`；不删除任何本地会话日志或 `proxy_usage.jsonl`。之后每次刷新在原始聚合结果上扣除基线，只显示重置后的新增用量（按日聚合来源也能精确计入）。重置前的旧日志若日后被源工具清理，相应新增量可能延迟体现。

---

## 网络层采集代理（tr-proxy，实验性）

独立 crate：[crates/tr-proxy](crates/tr-proxy/README.md)。用本地选择性 MITM 代理从模型 API 的响应里旁路读取 token 用量，不依赖主程序、不参与主程序构建。

- 只解密白名单模型 API 域名（内置 18 个 provider，含 Freecode：`api.freecode.sh` 的 `/api/workspace/inference/` 推理路径，并会剥开 Freecode 的 `application/vnd.freecode.inference-progress` 进度封装再提取 usage）；PAC 只把这些域名导向 `127.0.0.1:8787`，其余流量仍走原代理/直连，本代理不在时自动回退。新增 provider 无需重编译：在 `%APPDATA%\token-record\proxy-rules.json` 写一条 `{ name, hosts, paths, protocol? }` 即可，trproxy 会自动热加载并同步 PAC（约 2 秒；客户端若缓存 PAC 需重启或等其重新拉取），`trproxy print-rules` 可导出合并后的规则作模板；GUI 与 `trcli` 对未知 provider 自动生成可读名称。排查新接入时可用环境变量 `TRPROXY_DEBUG=1` 打开 trproxy 诊断日志（请求命中、响应状态/content-type、解析失败时的响应开头）。
- 上游优先走系统已有代理的 CONNECT 隧道，不可用/超时时自动改为直连。
- 用量按旧 `proxy_usage.jsonl` 行格式追加到 `%APPDATA%\token-record\proxy_usage.jsonl`；主程序刷新时读取该文件，把 `provider:<name>` 映射为独立网络卡片（有数据才显示），并与本地日志采集器按响应/请求 ID 去重（Codex 同日以本地日志优先）。
- 已被本地日志覆盖的网络记录写入 `proxy-dedupe.txt` 台账，之后即使本地旧日志被清理也不会重新计入；网络卡片历史以 `proxy_usage.jsonl` 的实时扫描为准，避免与本地卡片双计。

```bash
cargo run --manifest-path crates/tr-proxy/Cargo.toml -- print-ca   # 查看/生成 CA
cargo run --manifest-path crates/tr-proxy/Cargo.toml -- run        # 前台启动代理
cargo run --manifest-path crates/tr-proxy/Cargo.toml -- install    # 显式安装：信任 CA + 设置当前用户 PAC
cargo run --manifest-path crates/tr-proxy/Cargo.toml -- uninstall  # 显式卸载并恢复原 PAC 设置
```

---

## 产品边界（明确不做）

本产品有意保持小而完整，**不包含**：

- 云同步、账号登录、多设备
- 手机端 / 浏览器扩展
- 更多工具采集（Cursor 等留待后续版本评估）
- 官方账单 API 对账（仅本地会话估算）
- 团队协作、分享、后台服务

真实需求出现时，应作为独立能力设计，而不是塞进悬浮窗。

---

## 验证

```bash
cargo test --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path crates/tr-proxy/Cargo.toml
cargo run --manifest-path src-tauri/Cargo.toml --bin trcli
```

测试覆盖：采集器、聚合去重、按日 period、价目覆盖（含用户覆盖文件和 `proxy_usage` 去重）、偏好反序列化、数据源健康检查、历史持久化。

---

## 架构

```
src-tauri/
├── src/core/         # collectors / aggregator / pricing / history / sources
├── src/gui/          # egui/eframe 界面：app（事件泵/主题/字体）、draw（HUD 与完整面板绘制）、
│                     # view（视图数据）、tray（托盘）、platform（Win32 亚克力/圆角/置顶/拖拽）、
│                     # worker（刷新线程）、update（更新检查）、format、icon
├── src/main.rs       # 入口：mod gui; gui::run()
├── src/bin/cli.rs    # trcli
├── build.rs          # Windows 构建脚本：用 embed-resource 把 icons/icon.rc 嵌入 exe
├── pricing.json      # 内置价目表
├── icons/ keys/      # 应用图标（icon.png / 多尺寸 icon.ico / icon.rc）、更新公钥
└── tests/            # Rust 测试
crates/tr-proxy/      # 独立网络层采集代理（实验性）
```

> 界面层已由 Tauri/WebView2 重写为原生 **egui/eframe（glow/OpenGL）**，核心采集、聚合、历史合并、价目表与 `trcli` 保持 Rust 原实现不变。
> CLI 二进制 `trcli` 与 GUI 共用同一条 `refresh()` 链路（采集 → 聚合 → 历史合并）。

---

## 许可证

MIT · Copyright © 2026 hkm-a
