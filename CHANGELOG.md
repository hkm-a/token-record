# 变更记录

## 未发布 · 2026-12-27

### 变更

- **界面层重写为原生 egui/eframe**：窗口、绘制、托盘与系统集成不再使用 Tauri v2 / WebView2，改为 `egui 0.38 + eframe 0.38`（glow/OpenGL 后端），以单个 `token-record.exe` 绿色分发，不再需要 NSIS 安装包、Node 前端或 WebView2 运行时。核心采集、聚合、`proxy_usage` 去重、历史合并、基线重置、价目表与 `trcli` 保持原 Rust 实现不变。
- **HUD 迷你条**：默认单行 `6.86M · $2.44`（等宽数字、白 + 绿）；背景全透明或 40% 深色半透明、无边框/1px 极淡描边，无标题与窗口按钮；悬停才显示拖拽手柄、展开按钮（tooltip「展开面板」，点击切回完整面板并写回 `compact:false`）、关闭按钮与 tokens/cost 提示，不悬停时没有任何按钮；总高 26px，左右留白 47px 以容下两个悬停按钮。HUD 关闭系统亚克力，展开态保留亚克力毛玻璃；整窗圆角裁剪（HUD 13px / 展开 18px，按 DPR 换算），无矩形底纹与阴影。
- **托盘**：左键单击切换显示/隐藏、右键弹出菜单；菜单为「显示/隐藏、刷新、展开/折叠为 HUD、退出」。托盘项与 HUD 悬停展开按钮都能回到完整面板。
- **窗口交互**：标题栏拖拽移动、置顶与静音状态写入配置目录 `ui.json`；关闭按钮隐藏到托盘；折叠偏好继续写入 `prefs.json`。
- **更新提示**：读取仓库 `public/latest.json` 与当前版本比较；新版金色脉冲并点击打开下载页，手动点击版本号显示「检查中… / 已最新 / 检查失败」；不再由 updater 静默安装重启。
- **桌面图标**：新增 `src-tauri/build.rs`（`embed-resource` 离线可用）+ `icons/icon.rc`，只给 `token-record.exe` 嵌入图标资源，桌面/资源管理器/任务栏显示品牌图标（渐变圆角方块 + 白色 T）而非默认 exe 图标。`icons/icon.ico` 改为多尺寸（16/20/24/32/40/48/64/128 32bpp BMP + 256 PNG，由 `scripts/make-ico.ps1` 从矢量重绘生成）；缺少 Windows SDK 时构建只警告、不阻断。
- **Freecode 网络拦截**：`tr-proxy` 内置规则新增 `freecode`（host `api.freecode.sh`，path 前缀 `/api/workspace/inference/`，协议自动识别，覆盖本地 runtime 转发的 Anthropic Messages 形态 SSE）；仅推理路径解析记账，账号/遥测等同 host 路径透传。GUI 网络卡片元数据与 `trcli` 标签同步为「Freecode」，内置规则共 18 个 provider / 21 个 host；`crates/tr-proxy/README.md` 同步。
- **Freecode 用量解析（进度封装）**：真实对话排查发现 Freecode 的推理响应外层是 `application/vnd.freecode.inference-progress` 进度封装：前面若干行 NDJSON（`{"queued":..}`、`{"fallback":..}`），遇到 `{"status":..,"headers":[[k,v],..]}` 行的换行符之后才是真正的 SSE/JSON 响应体，导致此前直接按响应体解析不到 usage。`tr-proxy` 的解析器现会先剥开该封装，按内层 content-type 选择协议（Anthropic SSE / JSON 等）再提取 usage；未封装或格式不符时自动回退为普通响应体解析，并保证跨字节分片正确。新增环境变量 `TRPROXY_DEBUG=1` 诊断日志（白名单 host 的请求命中、响应状态与 content-type、未解析到 usage 时的响应开头预览），默认关闭。
- **网络规则热加载与数据驱动扩展**：`tr-proxy` 运行期间监视规则文件（默认 `%APPDATA%\token-record\proxy-rules.json`，或 `--rules` 指定的文件），内容变化后约 2 秒内自动热加载并同步 `/proxy.pac`；新增/覆盖 provider 只需写 JSON，无需重新编译或重启代理（类比 sing-box 本地 rule-set 自动重载、Clash/mihomo 规则集热更新、ModelTap 的 `sites` 配置）。解析失败或规则字段缺失时保留当前规则并写日志；删除规则文件回退内置规则。新增 `trproxy print-rules` 导出合并后的规则 JSON 作为模板；`Handler` 内部改为可替换规则（`RwLock<Arc<Rules>>`）；`trcli` 对未登记的 `provider:<key>` 自动生成「首字母大写 + （网络）」标签（GUI 此前已有同样兜底），新增 provider 不必再改 `meta.rs`/`cli.rs` 即可显示。
- **Freecode 本地用量采集**：排查确认 Freecode 桌面主进程的推理 POST 默认由 Node/undici 直连 `api.freecode.sh`，绕过系统代理与 `trproxy`，网络层无法稳定捕获（仅 GET 与写通道回退窗口内的请求可见）。新增只读采集器读取 Freecode 引擎库 `~/.freecode/native/data/opencode/opencode.db`：新版 `session_message` 表 `type='assistant'` 行，旧版回退 `message` 表 `role='assistant'`，按 `data.tokens`（input / output + reasoning / 缓存读写）与 `data.time.created` 统计，`dedupe_key = freecode:<消息ID>`，模型记为 `freecode-<id>`（当前为 `freecode-free`，按默认估算费率标注）；支持 `TOKENREC_FREECODE_DIR` 覆盖。来源探测、GUI 卡片元数据（本地来源第 8 位）、`trcli` 标签同步；`proxy_usage::arbitrate` 新增按日仲裁：本地 `freecode` 在某天有用量时抑制当天的 `provider:freecode` 网络事件并写入去重台账，避免双计。
- **移除旧前端**：删除 `src/`（renderer / JS 核心 / JS 价目表）、`test/`、`package.json`、`package-lock.json`、`.npmrc`、Tauri 配置（`build.rs`、`tauri.conf.json`、`capabilities/`、`gen/`）及 Electron 时期的快捷方式/图标脚本文本；发布工作流改为 `cargo test` + `cargo build --release` 并上传 `token-record.exe`。

### 验证

- `cargo test --manifest-path src-tauri/Cargo.toml`：lib 9、bin 3、core_tests 39、json_check 1、refresh_bench 1 全部通过；`cargo test --manifest-path crates/tr-proxy/Cargo.toml` 28 项通过（含用户规则合并/错误返回、规则序列化往返、运行时替换规则立即生效）。
- 实机验证（`TOKENREC_CONFIG_DIR` 指向临时配置目录，真实配置未改动）：展开态 420×262 与 HUD 190×26 渲染正常；HUD 悬停手柄/展开按钮（点击后切换为 420×262 并写回 `compact:false`）/关闭按钮/提示、关闭隐藏且进程存活；托盘左键切换、菜单命令「显示/隐藏」「展开/折叠为 HUD」生效；折叠/展开写回 `prefs.json`；置顶切换窗口扩展样式、静音写入 `ui.json`；清空两段确认后写入 `reset.json` 并显示空态横幅；标题栏拖拽移动；版本点击显示「已最新」；暗色 tooltip 正常。
- 内存：本机 eframe/glow 空窗口基线约 WS 192MB / Priv 183MB（AMD 驱动映射为主）；本应用约 WS 220–260MB / Priv 226–250MB，其中约 38MB 为两份微软雅黑字体。
- 图标：`ExtractAssociatedIcon` 从 release exe 提取到渐变 T 图标；桌面上替换后的 `token-record.exe` 校验一致。
- Freecode 拦截：临时配置目录 + 临时端口 18799 的独立 trproxy 实例实测 `print-pac` 与 PAC 均含 `api.freecode.sh`，`curl` POST `/api/workspace/inference/v1/messages` 经代理透传到上游（无凭据返回 403，无 usage 不记账）；真实配置部署后重启 trproxy（18 provider / 21 host），实时 PAC 含 `api.freecode.sh` 且回退仍为 `PROXY 127.0.0.1:7890`。真实 Freecode 对话的 usage 字段是否由上游返回待用户实际对话验证。
- Freecode 本地采集：真实引擎库 `opencode.db`（890 条 assistant 消息、约 87.5M token、3 个会话）在临时配置目录下经 `trcli` 验证出现在本地 `Freecode` 卡片，模型 `freecode-free` 标注估算；真实配置启动后 `proxy-dedupe.txt` 自动登记 `network:freecode:msg_6310…`，原有 1 条网络记录不再与本地双计。`cargo test`：lib 10、bin 3、core_tests 41、json_check 1、refresh_bench 1 全部通过（新增 Freecode 新/旧表解析与按日去重仲裁测试；顺带修复 reset 基线测试硬编码日期导致跨天失败的问题）。
- 规则热加载：临时配置目录 + 临时端口 18799 实测——初始 PAC 无新 host；写入 `proxy-rules.json` 新增 `example-llm` 后 4 秒内 PAC 出现该 host（provider 18→19）；改为非法 JSON 后保留旧规则并在日志提示解析错误；删除规则文件后 PAC 移除该 host（回落 18 个内置 provider）；`print-rules` 输出为合法 JSON 且含全部 18 个 provider。

## 1.8.0 — 2026-12-23

### 新增

- **千问办公用量采集**：只读打开 `~/.qwenworkcn/.harness/flash-cli/qwenwork/qwenwork.db`，统计 `message` 表中 assistant 消息的 `tokens`（输入 / 输出 + 推理 / 缓存读写），按消息 ID 去重；当前主对话模型为 `deepseek-flash`、`flash`、`pro`，标为 `qwenwork-*` 避免通用名与其他来源冲突。价目表补充 `qwenwork-deepseek-flash`（按库内实扣费率反推：输入 0.15 / 输出 0.6 / 缓存读 0.003 美元每百万 token），`qwenwork-flash` 与 `qwenwork-pro` 记为免费。
- **商汤小浣熊用量采集**：解析 `~/.office-raccoon/agent/sessions/*/session.jsonl`，读取 `assistant/message.usage` 的 `prompt_tokens` / `completion_tokens`，模型取自同会话的 `request/header`。内部模型 `raccoon-*` / `sn-*` 无公开单价，按默认费率估算并标注。
- **悬浮窗双列网格**：同时展示 7 个来源后卡片改为两列布局，最后一张奇数卡跨两列；今日文案字号与宽度微调，避免截断。
- 数据源探测、空态提示、`trcli` 标签同步为七源；桌面上的 TRAE CN、豆包工作、PhanthyWork 用量保存在服务端或应用私有库（IndexedDB），本地无 token 记录，暂未纳入。

### 验证

- `npm test` 31 项通过；`cargo test` 38 项通过（新增千问办公 DB 解析、商汤小浣熊轨迹解析与价目匹配测试）。
- 本机实测：千问办公 592,828,253 token / $3.90（与 `qwenwork.db` 会话汇总一致，18 个会话）；商汤小浣熊 56,363,888 token / 估算 $56.90（3 个会话）；七源合计 695,928,986 token。
- 渲染层用模拟快照在 420px 宽度下截图核对：双列卡片无横向溢出，今日数值不截断。

### 发布

- 版本 1.7.0 → 1.8.0。

## 1.7.0 — 2026-12-23

### 新增

- **TeleAgent 用量采集**：读取 `~/.local/share/TeleAgent/users/*/log/ais-*.log`（可用 `TOKENREC_TELEAGENT_DIR` 覆盖）中的 `[usage_enqueue]` 记录，将输入 / 输出 token 与费用作为第五个来源，在悬浮窗卡片、空源提示与 `trcli` 中展示。同一条消息在重启或重试时会被重复入队（甚至跨天重放），按 `message_id` 去重并保留最早时间，避免重复计数与归日漂移。
- TeleAgent 3.3.0+ 的日志才包含 `[usage_enqueue]` 的 token 数；更早版本只有 `[usage_observed]` 标记，暂无可用用量。
- 内置价目表补充 `deepseek-v4.1-flash-1214-free`（免费）；README 与 hero 同步为五源。

### 验证

- `npm test` 31 项通过；`cargo test` 35 项通过（新增 TeleAgent 解析 / 去重与免费模型计价测试）。
- 本机真实日志：59 条唯一消息，输入 3,839,730 / 输出 25,683 token，与独立脚本复核一致；`trcli` 显示 TeleAgent 卡片与今日 135,722 token。

### 发布

- 版本 1.6.9 → 1.7.0。

## 1.6.9 — 2026-12-22

### 修复

- **折叠偏好从未保存成功**：前端保存时把字段写成 snake_case `open_at_login`，而 Rust 侧期望 `openAtLogin`，反序列化失败导致偏好写入被拒绝；前端还硬编码 `version: '1.6.5'`。现新增后端 `set_compact` 命令，只改 `compact` 字段并写回当前 `CARGO_PKG_VERSION`；`Preferences` 支持缺省字段（局部或旧格式 JSON 均可解析）。
- **高 DPI 下窗口内容被裁剪**：`fitContent` 原先用 `LogicalSize(420, targetH)`，依赖 Tauri 窗口的 `scale_factor`。在部分会话中窗口 `scale_factor` 与 WebView 的 `devicePixelRatio` 不一致（实测 DPR 1.44 对 1.0），窗口物理尺寸不足，页面被挤成 292 CSS 宽并截断下方卡片。现改用 `PhysicalSize` 并按 `window.devicePixelRatio` 换算物理像素，保证 CSS 视口始终为 420×内容高度；DPR=1 时行为与原先一致。
- **CSP 缺失**：`tauri.conf.json` 的 `security` 曾为空对象，现补回限制性 CSP（`default-src 'self'`，仅放行自身脚本/样式、IPC 与内联 data 图；脚本与样式允许内联以兼容现有页面）。
- **空源卡片残留占位芯片**：`.stat-chips` 的 `display:flex` 盖过 `hidden` 属性，Pi / Grok 目录缺失时仍显示「入 0 出 0 存 0」；补 `.stat-chips[hidden]{display:none}`。
- **价目覆盖文件未生效**：Tauri v2 重写后 Rust 定价只读内置表，README 承诺的 `~/.token-record/pricing.override.json`（或 `TOKENREC_PRICING_OVERRIDE`）被忽略。现按 JS 端 `mergeTables` 语义合并 `models` / `default`：同名模型按字段覆盖，新模型缺省字段取默认费率。

### 文档

- README 版本号、开发命令、架构图、托盘菜单与实际实现对齐；移除迁移后已不存在的便携包、位置记忆、托盘导出/价目/更新/自启等描述。
- 补齐 1.6.7、1.6.8 变更记录。

### 验证

- `npm test` 31 项通过；`cargo test` 35 项通过（新增价目覆盖合并与偏好反序列化测试）。
- `cargo run --bin trcli` 本机真实会话输出正常；本地 `tauri build` 产出安装包。

### 发布

- 版本 1.6.8 → 1.6.9。

## 1.6.8 — 2026-07-30

### 修复

- **更新包签名产物**：`bundle.createUpdaterArtifacts` 设为 `true`，构建时同时产出 updater 签名文件（`.sig`），修复自动更新因缺少签名产物无法发布的问题。
- 发布自动更新清单 `public/latest.json`，指向 v1.6.8 安装包与签名。

## 1.6.7 — 2026-07-30

### 修复

- **Claude Fable 5 定价**：新增 `claude-fable-5` 标准费率与 `claude-opus-4-8` 实扣费率，价目表更新至 2026-07-30。
- **估算标记失真**：模型是否估算改由价目表 `estimated` 字段决定（`pricing::is_estimated`），免费模型不再被一律标为估算，自定义模型的估算提示保留。
- **跨午夜今日窗口错位**：`build_period` 改用快照已确定的 `today_key` 生成近 7 日窗口，避免跨午夜刷新时今日统计与柱图窗口错位。

### 发布

- 新增 GitHub Actions 发布流程（`.github/workflows/release.yml`）：推送 `v*` 标签时构建并用仓库密钥签名安装包，自动创建 Release。
- 版本 1.6.6 → 1.6.7。

## 1.6.6 — 2026-07-30

### 修复

- **Claude Code 流式记录少计**：同一请求会先写入占位用量、再追加完整用量。聚合器现保留时间更晚的记录；同一时间戳时保留 token 总量更高的完整记录，避免重启后扫描仍漏记。
- **Codex 会话重放重复累计**：单个 JSONL 内完整相同的 `last_token_usage + total_token_usage` 快照现在只计一次；累计总量相同但本次增量不同的合法记录不会被误删。
- **推理 token 未计入输出与费用**：Codex 的 `reasoning_output_tokens`、Grok Build 的 `reasoningTokens` 现按价目表契约并入输出；Codex 的缓存写入 token 也纳入总量与费用。
- **历史无法回落到修正值**：首次运行 v1.6.6 会备份 `%APPDATA%/token-record/history.json`，并以当前可见 Codex 源日志校正对应日期；源文件已清理的历史保持原样，避免不可验证的改写。

### 验证

- 新增 Codex 完整重放、相同累计不同增量、Codex/Grok 推理输出、Codex 历史下降校正等回归测试。
- 本机真实日志复核：Claude 补回 240,585 token；Grok 补入 141,267 推理 token；Codex 完成重放去重、推理与缓存写入校正。
- 版本 1.6.5 → 1.6.6。

### 更新密钥轮换

- 旧 updater 私钥无法恢复，已生成新密钥并配置为仓库 Actions Secret。v1.6.5 及更早客户端无法验证新签名，需手动安装 v1.6.6；v1.6.6 之后将使用新密钥恢复自动更新。

## 1.6.5 — 2026-07-28

### 修复

- **总量随数据源清理缩水**：各工具会自动清理本地旧会话文件（本机磁盘仅存
  8 天数据，"总计"因此几乎等于"近 7 日"）。恢复 Electron 时代被迁移丢失的
  按日历史持久化：每次刷新将扫描结果按 (日期, 工具) 合并进
  `%APPDATA%/token-record/history.json`——可见天以磁盘为准且只增不减，
  被源清理的天永久保留。总量/工具卡片/今日/近 7 日全部改从合并后历史计算，
  从此终身累计。
- 历史文件损坏时跳过写盘并保留原文件，绝不用空数据覆盖累计值；写盘走
  临时文件 + 改名的原子路径。

### 变更

- 快照 `byDay.tools` 子项升级为含 `cost`/`estimated` 的完整记录；
  CSV 导出的工具费用列由固定 0 改为真实值。
- CLI（trcli）改走与 GUI 完全相同的 refresh 链路，总量口径一致。
- 新增 4 项历史合并语义测试（新增天/清理保留/增长覆盖/缩水保护/多工具同天）。
- 版本 1.6.4 → 1.6.5。

## 1.6.4 — 2026-07-28

### 修复

- **✕ 隐藏与 📌 置顶按钮从未生效**：JS 端 `hide()` / `setAlwaysOnTop()` 需要
  `core:window:allow-hide` / `allow-set-always-on-top` 权限，而 `core:window:default`
  只含只读权限——调用一直被 ACL 静默拒绝。已补齐两项权限。
- **↻ 刷新按钮不渲染**：`refreshNow` 此前只更新内部缓存不触发渲染，最多延迟 2 秒
  由下一次轮询呈现。现直接走 feed 渲染链路，点击立即出数。
- **点击版本号"检查中…"卡死**：无更新时没有任何反馈且状态被误置为 available。
  `check_update` 现返回检查结果，前端补充"已最新 / 检查失败"反馈并自动恢复。
- **折叠/展开残余卡顿**：fitContent 移除 100ms 人为延时（scrollHeight 读取自带
  同步布局），偏好写盘移至阻塞线程池，点击后窗口立即缩放。

### 变更

- **数字单位新增 B 档**：总量超过 10 亿 token 显示 1.23B / 12.3B / 123B，
  M/K 档同步按数量级递减小数位，保持约 4 位有效字符。
- **状态栏移除"估算 / 无会话 / 源缺失"文案**：语义不明，各卡片右上角已有
  针对性的状态提示，整行信息冗余。
- 版本 1.6.3 → 1.6.4。

## 1.6.3 — 2026-07-28

### 修复

- **拖拽卡顿（根因）**：`get_snapshot` 此前是同步命令，在主线程上每 2 秒全量重读并解析
  各工具会话目录（本机实测约 500MB / 单次 5.2s），Win32 消息循环被持续阻塞。
  现改为 `async` + `spawn_blocking` 移出主线程，并为逐文件解析增加 (mtime, size)
  缓存——未变化的文件不再重读，热刷新实测 5.2s → 0.12s（约 45 倍）。
- **折叠死区（根因）**：`setSize` 等窗口调用传入普通对象会被序列化为
  `{"undefined": …}`，Rust 端反序列化失败、调用静默无效——窗口从未真正缩放，
  始终保持初始 680px 高，内容下方的透明区域挡住鼠标，形成"死区"。
  现改传 `LogicalSize` 实例，窗口高度真实贴合内容。
- **窗口尺寸抖动**：`fitContent` 此前每 tick 连发 6 次窗口调用
  （setResizable/setMinSize/setSize/setMaxSize/SetWindowPos），且展开时被上次
  残留的 `maxSize` 钳制。现在高度未变化时零窗口操作；窗口保持 `resizable: false`，
  程序化缩放不需要 resizable/min/max 任何配合，相关调用与权限一并移除。
- 刷新逻辑加串行锁，轮询与手动刷新并发触发时不再重复扫盘。

### 变更

- 版本 1.6.2 → 1.6.3；`get_version` 与默认偏好版本改由 `CARGO_PKG_VERSION` 派生。
- 新增回归测试 `refresh_bench.rs`：断言缓存前后聚合结果一致。

## 1.6.2 — 2026-07-28

### 修复

- **拖拽卡顿**：`backdrop-filter` 从 blur(28px) 降为 blur(8px)，拖拽期间自动禁用滤镜，
  添加 `will-change: transform` GPU 加速
- **折叠死区**：折叠后窗口下方区域无法点击的问题，通过 `setMinSize` + 两步 resize
  强制 Windows DWM 刷新窗口可见区域
- **性能**：日常 backdrop-filter 强度降低 70%（28→8px），减少帧率开销

### 变更

- 版本 1.6.1 → 1.6.2

## 1.6.1 — 2026-07-28
### 安全与健壮性

- **CSP 策略**：从 null（无限制）改为 restrictive CSP，限制 script/style/connect 来源
- **权限收敛**：移除不必要的 `shell:allow-open` 权限，仅保留 `core:default` + `updater:default`
- **panic 防护**：`home_dir()` unwrap 改为 fallback `.`
- **panic 防护**：`pricing.rs` 解析 pricing.json 失败时返回默认定价而非 panic
- **delta 安全**：`compute_delta` 中 `cost_delta` 用 `.max(0.0)` 防止负值

### 代码清理

- 移除未使用的 `tauri-plugin-shell` 依赖
- 移除未使用的 `get_app_info` 命令
- 移除 `refreshNow` 中 dispatch CustomEvent 的死代码
- 移除根目录重复的 `latest.json`
- `pricing.rs` 的 `get_entry` 改用 `match_model` 消除重复子串匹配逻辑

### 测试

- Rust 集成测试 15/15 通过
- JS 核心测试 27/27 通过

## 1.6.0 — 2026-07-28

### 重构

- **Tauri v2 迁移完成**：从 Electron（63MB）迁移至 Tauri v2（3.8MB），体积缩小 17×
- **Rust 后端**：采集器、聚合器、定价计算全部用 Rust 重写，编译时嵌入 pricing.json
- **前端桥接**：`tauri-bridge.js` 提供 `window.api` 兼容接口，`app.js` 零改动
- **Delta 增量**：后端计算快照 delta，仅 token 增量 > 0 时前端弹气泡，消除鬼畜刷新
- **透明悬浮窗**：`transparent: true` + `shadow: false` + `decorations: false`
- **自动更新**：集成 `tauri-plugin-updater`，签名密钥对已生成
- **Rust CLI**：`trcli` 二进制（569KB），输出与 JS CLI 一致
- **垃圾清理**：删除全部 Electron 运行时代码（main/collectors/cli/store/files/paths）
- **垃圾清理**：删除 electron-builder 配置、afterPack.js、launch.cmd
- **垃圾清理**：删除 32 个 Electron 依赖测试，保留 27 个核心逻辑测试
- **双托盘修复**：删除 tauri.conf.json trayIcon 配置（与代码手动创建重复）

### 测试

- Rust 集成测试 15/15 通过
- JS 核心测试 27/27 通过（aggregator/calculator/csv/date/history）


### 优化

- **自动更新重构**：修复 v2.0.0-test 标签被当作最新版的问题，改用严格 semver 过滤
- **自动更新**：下载过程实时显示进度（版本号处显示百分比），完成后显示「↻重启」
- **自动更新**：点击版本号先弹确认对话框再下载，下载完确认后再重启
- **Bug 修复**：修复悬浮窗刷新按钮无效的问题（缺失 IPC handler）
- **性能**：采集器改为并行 I/O，多数据源时刷新速度大幅提升
- **性能**：fileCache 限制 500 条目上限，防止长期使用内存膨胀
- **重构**：提取 shared/date.js 消除 localDayKey 重复定义
- **重构**：拆分 Store 职责，提取 history.js / csv.js 独立模块
- **健壮性**：HTTP 重定向增加 5 次上限，防止无限循环
- **健壮性**：静默 catch 分支添加 console.warn，便于问题定位
- **UI**：窗口隐藏时不播放收银音效
- **测试**：新增 date / history / csv / updater 单元测试（共 18 个）
- **测试**：全部 59 个测试通过
## 1.5.7 — 2026-07-27

### 新增
- 版本号闪烁检测到更新后自动弹出确认对话框（非静默模式下可直接更新）

### 修复
- 修复版本号闪烁通知链路验证：现确认 silent 模式返回结果后调用方能正确发送 update-available 事件到渲染层
- 新增环境变量 TOKENREC_SIMULATE_UPDATE=1 可强制模拟有新版本用于调试 UI

## 1.5.6 — 2026-07-27

### 改进
- 托盘菜单极致压缩：显/隐 → 刷新 → 导出 → 定价 → 更新 → 自启 → 退出，宽度大幅收窄

## 1.5.5 — 2026-07-27

### 修复
- 修复版本号闪烁从未生效的 bug：静默检查发现新版本时不再弹原生对话框，改为通知悬浮窗 UI 闪烁版本号，点击后自动更新

## 1.5.4 — 2026-07-27

### 改进
- 托盘菜单进一步收窄：去掉顶部装饰标题（版本号 tooltip 已显示），最宽项从「Token 记录 v1.5.3」降到「显示 / 隐藏」

## 1.5.3 — 2026-07-27

### 改进
- **悬浮窗版本号更新提示**：检测到新版本时版本号变金色闪烁，右侧小圆点呼吸，点击即自动更新
- 更新流程：点版本号 → 静默下载 → 替换 → 自动重启，全程无需手动操作

## 1.5.2 — 2026-07-27

### 改进
- **一键自动更新**：点「下载并更新」→ 自动下载 exe → 老进程退出 → 批处理替换 → 自动重启新版本
- 更新流程不再手动操作，体验与常规软件一致

## 1.5.1 — 2026-07-27

### 新增
- **Pi 采集**：新增 `~/.pi/agent/sessions/**/*.jsonl` 数据源，支持 Pi 的 token 与缓存统计
- Pi 卡片在 UI 中位列第三（Claude → Codex → Pi → Grok）
- **Codex 按日拆分修复**：跨日 sessions 的 token 按事件实际发生日归因，修复今日 token 虚高问题
- 定价新增 Pi 模型（GLM-5.2、deepseek-v4-flash、mimo-v2.5 等）

### 变更
- 升级 v1.4.5 → v1.5.0
- README / CLI / 空态提示 四源同步
- 四源采集器引用、状态检查、注释全面对齐

## 1.5.1 — 2026-07-27

### 改进
- 托盘菜单缩短标签："导出 CSV…"→"导出…"、"打开价目覆盖文件"→"价目覆盖"、"检查更新…"→"检查更新"
- 菜单整体更窄，不再撑宽

## 1.4.5 — 2026-07-27

### 折叠态
- 最小化后**只保留**总 Tokens / 总花费两个大数字（+ 标题栏）
- 隐藏 7 日柱、工具卡、状态栏与周期副行；窗口贴内容高度

## 1.4.4 — 2026-07-24

- 窗口高度跟随内容，消除卡片与状态栏之间空白

## 1.4.3 — 2026-07-24

- 去掉「今日/近7日」大卡片，并入总览副行；7 日改为单行火花条
- 模型名回到卡片二级行；信息密度提高

## 1.4.2 — 2026-07-24

- 「今日」移到卡片右上角（原模型名位置）；卡片更矮

## 1.4.1 — 2026-07-24

### 界面（明显放宽）
- 窗口 **500×880**；卡片脚注改为「入/出/存」芯片，不再挤成一行乱码感
- 今日/近7日费用与 token **分两行**显示
- 卡片/标题/状态栏留白再加大

## 1.4.0 — 2026-07-24

### 新增
- **自动更新**：启动静默检查 GitHub Releases；托盘「检查更新…」可下载便携包或打开发布页

### 界面
- 窗口加宽加高（460×780），区块/卡片内边距与间距加大，缓解拥挤感
- 周期迷你柱加高；卡片区间隙与字号微调

## 1.3.0 — 2026-07-24

### 新增
- 采集源健康检查：`snapshot.sources`（目录缺失 / 无会话 / 正常）
- 悬浮窗空态横幅与卡片级源状态提示
- CLI 打印各数据源路径与状态
- README 产品边界、发布与 30 秒上手

### 发布
- Windows 便携包 `TokenRecord-1.3.0-portable.exe`

## 1.2.0 — 2026-07-24

- 系统托盘真图标与完整菜单
- 关窗进托盘、窗口位置记忆、开机自启
- electron-builder 便携打包

## 1.1.0 — 2026-07-24

- 按日聚合 `byDay`、今日 / 近 7 日 `period`
- CSV 导出、`daily.json` 历史
- 用户价目覆盖 `pricing.override.json`
- UI 今日/近 7 日与迷你柱

## 1.0.0

- 三源采集、计价、悬浮窗、动效与 CLI
