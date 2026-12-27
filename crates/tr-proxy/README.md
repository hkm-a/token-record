# tr-proxy（`trproxy`）

Token Record 的本地用量采集代理：**按特征白名单，只对模型 API 域名做选择性 MITM，从响应体旁路提取 token 用量**。
独立 crate，不依赖 Tauri，复用仓库唯一的 `src-tauri/pricing.json`。

> 状态：代理本体可用（25 项单元测试 + 本机端到端验证通过）；主程序已读取 `proxy_usage.jsonl` 生成网络 provider 卡片，并与现有本地日志采集器按响应/请求 ID 做来源仲裁（台账 `proxy-dedupe.txt`）。详见文末“已知限制与待办”。

## 为什么这样设计

| 目标 | 做法 |
| --- | --- |
| 不影响正常网络 | PAC 只把命中白名单的 AI 域名导向 `127.0.0.1:8787`，其余域名仍走原代理/直连；PAC 里给 AI 域名写了回退（`PROXY 127.0.0.1:8787; PROXY <原代理>`）；trproxy 不在时自动回退 |
| 不解密无关流量 | `should_intercept_connect` / `should_intercept_tls` 只对白名单 host 返回 true，未命中域名由 hudsucker 原样 TCP 隧道放行 |
| 不破坏未知协议 | 白名单内 host 的未命中路径、非 HTTP 流量、解析失败的响应都原样透传，不改字节 |
| 复用已有代理 | 上游出站先向系统代理（或 `--upstream`）发 `CONNECT` 建隧道；连不上/超时自动改为直连 |
| 不写第二份价目表 | 编译期 `include_str!("../../../src-tauri/pricing.json")` |
| 低编译/资源开销 | 独立 crate，`[profile.dev] debug = 0`，不参与 `src-tauri` 构建；流式旁路解析，只缓存半行 SSE 或单个 JSON 响应 |

## 工作原理

1. 客户端（浏览器/系统/CLI）按 PAC 判断：AI 域名才连 `127.0.0.1:8787`，其它域名保持原路径。
2. trproxy 收到 `CONNECT host:443`：
   - host 命中白名单 → 用本地 CA 现场签发该 host 的临时证书解密 TLS，HTTP 请求继续走下面第 3 步；
   - host 未命中 → 直接 TCP 隧道透传，不解析。
3. 解密后的请求按 **host + path 前缀** 匹配规则，命中才标记为“待记账”；同时把该请求的 `Accept-Encoding` 设为 `identity`，保证响应体可解析。
4. 上游出站经 `UpstreamConnector`：有上游代理时先 `CONNECT host:port` 再在其上做 TLS（证书仍按真实域名端到端校验，ALPN 仅 `http/1.1`）；上游不可用/超时则直连。
5. 对 2xx 命中响应，把响应体包成 tee 流：每个数据块原样转发给客户端，同时喂给 `ResponseParser`（支持 JSON 与 SSE 拆包）；流结束、出错或客户端中断时汇总用量并追加写入 `proxy_usage.jsonl`。
6. 本机 `GET /proxy.pac` 动态返回按当前规则/上游生成的 PAC；`GET /health` 返回 `ok`。

## 快速开始

```bash
# 在仓库根目录执行；首次编译约 4 分钟（主要耗时在 aws-lc-sys / hudsucker 依赖）

# 1) 查看/生成本地 CA（写入 %APPDATA%\token-record\proxy-ca*.pem/.cer）
cargo run --manifest-path crates/tr-proxy/Cargo.toml -- print-ca

# 2) 前台启动代理（默认端口 8787，自动探测系统代理作为上游）
cargo run --manifest-path crates/tr-proxy/Cargo.toml -- run

# 3) 确认本机能取到 PAC 并用 curl 验证（不需要改系统代理）
curl.exe -sS http://127.0.0.1:8787/proxy.pac
curl.exe --ssl-no-revoke --cacert "%APPDATA%\token-record\proxy-ca.pem" ^
  -x http://127.0.0.1:8787 https://api.anthropic.com/v1/messages ^
  -H "content-type: application/json" -H "anthropic-version: 2023-06-01" ^
  -d "{\"model\":\"claude-sonnet-4-20250514\",\"max_tokens\":1,\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}"
# 没有 API Key 时预期返回 401（说明 TLS 已被本地 CA 解密并成功转发了真实请求）

# 4) 显式启用（会修改当前用户 AutoConfigURL 并向“当前用户受信任根证书”添加本地 CA）
cargo run --manifest-path crates/tr-proxy/Cargo.toml -- install
# 之后重启浏览器/终端里的 CLI 客户端；不想要时执行：
cargo run --manifest-path crates/tr-proxy/Cargo.toml -- uninstall
```

也可以直接运行编译产物 `crates/tr-proxy/target/debug/trproxy.exe`。旧的 `start-proxy.vbs` 若原本用于拉起旧原型，可把其启动命令改为 `trproxy.exe run` 后继续后台运行（stderr 即日志）。

## 命令行

```
trproxy [选项] [run|install|uninstall|status|print-ca|print-pac|print-rules]
```

| 选项 | 说明 |
| --- | --- |
| `--port <端口>` | 监听端口，默认 `8787` |
| `--upstream <地址>` | 上游 HTTP 代理，如 `127.0.0.1:7890`（也接受 `http://...`）；默认自动探测 |
| `--no-upstream` | 不使用上游代理，全部直连（与 `--upstream` 互斥） |
| `--rules <文件>` | 用户规则文件（与内置规则合并）；默认读 `<配置目录>/proxy-rules.json` |
| `--config-dir <目录>` | 配置目录，默认 `%APPDATA%\token-record`（等价环境变量 `TOKENREC_CONFIG_DIR`） |
| `--usage-file <文件>` | 用量输出，默认 `<配置目录>/proxy_usage.jsonl` |

环境变量 `TRPROXY_DEBUG=1`（或 `true`/`yes`）可在 stderr 输出诊断日志：白名单 host 的请求方法/路径/命中规则、响应状态与 content-type，以及「有响应但没解析到 usage」时响应开头的片段。默认关闭，排查接入新 provider 时临时打开即可。

| 子命令 | 说明 |
| --- | --- |
| `run`（默认） | 前台启动代理；Ctrl+C 优雅退出 |
| `install` | 信任本地 CA + 设置当前用户 `AutoConfigURL` 为 `http://127.0.0.1:<端口>/proxy.pac`；首次会把原值备份到 `pac-backup.json`（不覆盖旧的 `proxy-backup.json`） |
| `uninstall` | 若当前 `AutoConfigURL` 仍指向本代理，则恢复为安装前备份值（原值为空则删除该键）；若已被其他软件改成别的 PAC 则不动它。同时从“当前用户受信任根证书”移除本地 CA 并删除 `pac-backup.json` |
| `status` | 只读查看系统代理注册表值、PAC 是否指向本机、端口监听、CA 是否受信任、备份内容、探测到的上游 |
| `print-ca` | 生成（若不存在）并打印 CA 文件路径与 SHA1 |
| `print-pac` | 打印按当前规则/上游/绕过项生成的 PAC 脚本 |
| `print-rules` | 打印内置规则与用户规则合并后的 JSON（可复制到 `proxy-rules.json` 里改） |

## 白名单规则

规则 = `{ name, hosts[], paths[], protocol? }`：

- `hosts`：精确主机名，或 `*.example.com`（同时匹配 `example.com` 与任意子域）；大小写与末尾点不敏感。
- `paths`：路径前缀（不含查询串）；为空表示该 host 所有路径都解析。
- `protocol`：可选提示，取 `anthropic` / `openai_chat` / `openai_responses` / `gemini`；省略时由响应形状自动识别。

**host 命中**即解密 TLS；**host + path 同时命中**才解析记账。内置规则（18 个 provider）：

| provider | hosts | paths（前缀） | protocol 提示 |
| --- | --- | --- | --- |
| anthropic | api.anthropic.com | /v1/messages | anthropic |
| openai | api.openai.com | /v1/chat/completions, /v1/responses, /v1/completions | 自动 |
| codex | chatgpt.com | /backend-api/codex/responses | 自动 |
| gemini | generativelanguage.googleapis.com | /v1beta/models, /v1/models | gemini |
| vertex-gemini | aiplatform.googleapis.com | /v1/projects, /v1beta1/projects | gemini |
| deepseek | api.deepseek.com | /chat/completions, /v1/chat/completions, /beta/chat/completions | 自动 |
| moonshot | api.moonshot.cn, api.moonshot.ai | /v1/chat/completions | 自动 |
| zhipu | open.bigmodel.cn | /api/paas/v4/chat/completions | 自动 |
| dashscope | dashscope.aliyuncs.com | /compatible-mode/v1/chat/completions, /api/v1/apps, /api/v1/services | 自动 |
| siliconflow | api.siliconflow.cn | /v1/chat/completions | 自动 |
| openrouter | openrouter.ai | /api/v1/chat/completions, /api/v1/responses | 自动 |
| groq | api.groq.com | /openai/v1/chat/completions | 自动 |
| mistral | api.mistral.ai | /v1/chat/completions | 自动 |
| xai | api.x.ai | /v1/chat/completions, /v1/responses | 自动 |
| volcengine-ark | ark.cn-beijing.volces.com, ark.cn-shanghai.volces.com | /api/v3/chat/completions, /api/v3/responses | 自动 |
| baidu-qianfan | qianfan.baidubce.com | /v2/chat/completions | 自动 |
| minimax | api.minimaxi.com, api.minimax.chat | /v1/text/chatcompletion_v2, /v1/chat/completions | 自动 |
| freecode | api.freecode.sh | /api/workspace/inference/ | 自动 |

用户规则文件（`<配置目录>/proxy-rules.json` 或 `--rules`）与内置规则合并：**同名 provider 整条替换，新名字追加**。

- **新增 provider 不需要重新编译或重启 trproxy**：保存规则文件后约 2 秒内自动热加载，新 host 立即进入解密白名单，`/proxy.pac` 同步更新（客户端若缓存了 PAC，重启客户端或等其重新拉取即可）。
- 规则文件校验失败时保留当前生效的规则并在日志里提示；删除文件则退回内置规则（`--rules` 显式指定的文件被删除时保留当前规则）。
- 新 provider 在主程序 GUI 中会按 key 首字母大写显示为独立网络卡片（如 `my-gateway` → `My-gateway`），`trcli` 中显示为 `My-gateway（网络）`，无需改代码；想自定义名称/强调色或排序，再改 `src-tauri/src/gui/meta.rs`。
- 想基于现有规则改：`trproxy print-rules` 导出合并后的完整 JSON，截取需要的条目放进 `proxy-rules.json` 即可。

```json
{
  "providers": [
    {
      "name": "my-gateway",
      "hosts": ["llm.my-company.com", "*.ai.my-company.com"],
      "paths": ["/v1/chat/completions"],
      "protocol": "openai_chat"
    }
  ]
}
```

## PAC 行为

`print-pac` 生成（`run` 时 `/proxy.pac` 动态返回）的脚本：

- `localhost`、私有网段、`*.local`，以及注册表 `ProxyOverride` 里的绕过项（如 `*zhihu.com`）→ `DIRECT`；
- PAC 的 host 命中白名单任一 host → `PROXY 127.0.0.1:<端口>; PROXY <上游代理>`（无上游时为 `DIRECT`），本代理不在时自动走分号后的回退；
- 其他所有域名 → `PROXY <上游代理>`；未探测到上游时 → `DIRECT`。

说明：PAC 按 **host** 分流，所以白名单 host 的所有路径（例如 `api.anthropic.com/v1/organizations`、`chatgpt.com` 的网页请求）都会进入 trproxy，但只解密 TLS、只解析命中 path 的响应，其余原样转发；未命中 host 的流量根本不经过 trproxy。

## 上游代理与回退

- 探测顺序：注册表 `ProxyEnable=1` 时的 `ProxyServer`（优先 `https=`，其次 `http=`，跳过 SOCKS）→ 环境变量 `HTTPS_PROXY/ALL_PROXY/HTTP_PROXY`（小写同）。指向自身端口的地址会被忽略。
- 每次出站都对上游做 `CONNECT host:port`（超时 8 秒）；连接失败、超时或返回非 2xx 时打印警告并**本次直连**，不会返回 502 卡住。
- 直连超时 15 秒。上游代理不支持带用户名密码的认证（地址里的 userinfo 会被丢弃）。
- 防回环：探测时排除自身端口；PAC 的 AI 分支回退到原上游，而不是继续指向自己。

## CA 证书

文件在配置目录（默认 `%APPDATA%\token-record`），沿用旧原型命名：

| 文件 | 用途 |
| --- | --- |
| `proxy-ca.pem` | CA 证书 PEM（trproxy 复用/加载） |
| `proxy-ca-key.pem` | CA 私钥（仅本机，勿外传） |
| `proxy-ca.cer` | CA 证书 DER（`certutil` 安装到受信任根） |
| `pac-backup.json` | `install` 时记录的原 `AutoConfigURL`、PAC 地址与 CA SHA1 |

- 已有 PEM 与私钥且能解析则直接复用；损坏/缺失才用 rcgen 重新生成（CN = `Token Record Local Proxy CA`）。
- 只有显式 `install` 才会把 CA 加入“当前用户受信任根证书”；`uninstall` 会按 SHA1 移除。**trproxy 自己不会改系统代理或根证书。**
- 重新生成 CA 后需重新执行 `install`（先 `uninstall` 再 `install` 可清掉旧证书信任）。

## 用量记录 `proxy_usage.jsonl`

每行一个 JSON，字段与旧原型一致（主程序直接聚合）：

| 字段 | 说明 |
| --- | --- |
| `tool` | `provider:<规则名>`，如 `provider:anthropic` |
| `model` | `<规则名>/<响应中的原始模型名>`，取不到时为 `<规则名>/unknown` |
| `model_label` | 响应中的原始模型名（取不到为 `unknown`） |
| `input` / `output` | 输入 / 输出 token；OpenAI 系与 Gemini 已把缓存命中从输入中扣除 |
| `cache_write` / `cache_read` | 缓存写入 / 缓存读取 token（Anthropic `cache_creation*` 与 `cache_read_input_tokens`；OpenAI/DeepSeek/Gemini 的 cached 字段） |
| `cost` | 按 `src-tauri/pricing.json` 计算，四舍五入到 7 位小数；`free` 模型为 0 |
| `estimated` | 模型为 `unknown` 或价目表条目标了 `estimated` 时为 true |
| `day_key` | 本地日期 `YYYY-MM-DD` |
| `dedupe_key` | `network:<规则名>:<id>`；id 优先取响应体里的 id（如 `msg_*`、`chatcmpl-*`、`resp_*`），其次响应头 `x-request-id`/`request-id`/`openai-request-id`/`x-ds-trace-id`，再次请求头同类 ID，最后用内容+时间哈希成 32 位十六进制 |
| `session_id` | 由 `dedupe_key` 哈希得到的 32 位十六进制 |
| `timestamp` | Unix 毫秒 |

定价覆盖：`TOKENREC_PRICING_OVERRIDE=<json 路径>` 或 `~/.token-record/pricing.override.json`，与主程序相同的字段合并语义（最长子串匹配模型名）。

只记录 2xx 且解析到用量字段的响应；错误响应、不支持的响应形态不会写入记录。SSE 在流结束、流出错或客户端提前断开时落盘（提前断开时记录已解析到的部分用量）。

### 主程序消费与去重

- 主程序刷新时通过 `src-tauri/src/core/proxy_usage.rs` 读取本文件（与本地采集共用 `(mtime, size)` 解析缓存）；`tool` 以 `provider:` 开头的记录单独聚合成网络卡片，展示名与颜色在 `src/renderer/app.js` 中映射，未知 provider 按首字母大写显示。
- 旧记录缺少 `model_label` / `day_key` / `cost` / `dedupe_key` 时会回退补齐；坏行、非 `provider:` 记录与全零用量被跳过。
- 本地日志优先：网络记录的响应/请求 ID 命中本地 Claude Code（`msg`/`requestId`）、Pi、TeleAgent 消息 ID 时抑制该网络记录；`provider:codex` 与本地 `codex` 在同一天都有记录时抑制该日网络 codex 记录。
- 被抑制的 `dedupe_key` 追加到 `<配置目录>/proxy-dedupe.txt`，后续刷新始终跳过；去重在第一轮即生效，即使台账写盘失败也不会在当轮重复计入。
- 历史层（`history::merge`）中 `provider:*` 完全以当前实时扫描为准（存在覆盖、不存在移除），本地工具仍保留“较大值不被清理缩水”的旧语义；网络卡片的终身累计依赖 `proxy_usage.jsonl` 追加式文件本身。

### 支持的响应形态

- Anthropic Messages：JSON 与 SSE（`message_start` 的 usage + `message_delta` 的 `output_tokens`；兼容 `cache_creation_input_tokens`、`cache_read_input_tokens` 与新字段 `cache_creation`）。
- OpenAI Chat Completions：JSON 与 SSE 末尾带 `usage` 的 chunk；兼容 `prompt_tokens_details.cached_tokens` 与 DeepSeek 的 `prompt_cache_hit_tokens` / `prompt_cache_miss_tokens`。
- OpenAI Responses：JSON 与 SSE `response.completed` / `response.incomplete`。
- Gemini generateContent / streamGenerateContent：JSON 与 SSE 的 `usageMetadata`（SSE 保留最新累计值；`thoughtsTokenCount` 计入输出）。

## 测试与验证

```bash
cargo test --manifest-path crates/tr-proxy/Cargo.toml   # 25 项单元测试，只用临时目录，不读本机用户数据
```

已在本机手动验证过的端到端场景（均通过 `--config-dir <临时目录>` 与 `curl -x` 进行，不改系统代理）：

1. 白名单 MITM：`curl -x http://127.0.0.1:18787 --cacert <临时 CA> https://api.anthropic.com/v1/messages` 与 `https://api.openai.com/v1/models`，经上游 `127.0.0.1:7890` 隧道得到真实 API 的 401。
2. 非白名单：`https://example.com` 走 HTTP 隧道返回 200，未被解密。
3. 上游故障回退：`--upstream 127.0.0.1:1` 时打印回退警告并改为直连，请求仍成功。
4. 流式旁路：本地 mock 上游返回分块的 Anthropic/OpenAI SSE，客户端收到的字节与 mock 输出一致，`proxy_usage.jsonl` 正确写入两条记录（含 cache 与成本）。
5. PAC：只含 AI 域名的 `PROXY 127.0.0.1:18787; PROXY 127.0.0.1:7890` 分支，其余返回原代理。

注意：`install` / `uninstall` 会真实修改当前用户注册表与根证书，**自动化测试不会执行它们**；首次使用请自行运行并确认 `trproxy status`。

## 已知限制与待办

**限制**

- 客户端若不用 PAC，而是把 `HTTP_PROXY/HTTPS_PROXY` 直接设成 `127.0.0.1:8787`，则非白名单域名到达 trproxy 后会由 hudsucker 直接 TCP 隧道直连（**不经过上游代理**）。请使用 PAC 分流；CLI 工具只访问 AI 域名时不受影响。
- 只支持 HTTP/1.1 上游（ALPN 仅 `http/1.1`，未启用 hudsucker `http2`）。不解析 gzip/br 响应（命中请求已把 `Accept-Encoding` 设为 `identity`）。
- 仅 Windows 的 `install` / `uninstall` / `status` 注册表与 `certutil` 逻辑经过编写与单测；代理本体未在 macOS/Linux 验证。
- 上游代理不支持用户名密码认证；SOCKS 上游不支持。
- 规则文件（默认 `proxy-rules.json` 或 `--rules`）改动后约 2 秒自动热加载并同步 PAC，无需重启；若文件被删除，默认规则文件回退内置规则，`--rules` 显式指定的文件删除后保留当前规则。客户端可能缓存 PAC，新增 host 后需等它重新拉取或重启客户端。
- 仅当响应包含用量字段且为 2xx 时记账；部分第三方网关会删改 usage 字段，此时不会记录。
- 去重边界：通用 API 网络记录（`provider:openai` 等）与 API key 模式下的本地 Codex 可能仍双计（仅精确 ID 与 `provider:codex` 同日仲裁）；手动删除 `proxy-dedupe.txt` 且本地历史也已清空时，对应网络旧记录可能重新计入。
- Freecode 桌面端的模型请求由本地 runtime 转发到 `api.freecode.sh` 的 `/api/workspace/inference/v1/messages`（Anthropic Messages 形态）；仅该路径前缀被解析记账，账号/遥测等同 host 路径透传。其响应外层通常是 `application/vnd.freecode.inference-progress` 进度封装（若干行 NDJSON：`{"queued":..}` 排队帧、`{"fallback":..}` 回退帧，最后一行 `{"status":..,"headers":[[k,v],..]}` 的换行符之后才是真正的 SSE/JSON 响应体）；解析器会剥开该封装，再按内层 content-type 识别协议提取 usage，未封装的响应则自动回退为普通响应体解析。若内层响应仍不带 usage 字段则不会记录。
- 当前内置规则只覆盖 18 个常见 provider；旧记录中的自定义 provider（如 `workbuddy`、`xingchiapi`）可正常展示，但若新规则文件未再配置对应 host，则不会继续捕获。

**交接待办（按优先级）**

1. 本地 CLI 客户端兼容性实测：Claude Code、Codex CLI、Pi 等设置 `HTTPS_PROXY=http://127.0.0.1:8787` 并信任本地 CA（`NODE_EXTRA_CA_CERTS` / `SSL_CERT_FILE` / 系统根证书）后的行为。
2. Tauri 侧集成：把 `trproxy` 作为子进程随应用启动/退出、托盘显示运行状态与一键安装/卸载。
3. 可选增强：响应 gzip 解压解析、上游用户名密码认证、规则热加载、用量实时增量推送。
4. 可选增强：为通用 API 与 API key 模式本地 Codex 提供更细粒度的去重（如时间窗 + token 指纹），并在设置页提供去重台账/来源开关。

## 故障排查

| 现象 | 排查 |
| --- | --- |
| 启动报“无法监听 127.0.0.1:8787” | 端口被占用或已有一个 trproxy 在运行；`trproxy status` 看端口状态，或换 `--port` |
| 浏览器访问 AI 网站证书错误 | CA 未安装或已重新生成：运行 `trproxy install`；用 `trproxy status` 确认“已信任” |
| `install` 后仍没走代理 | 重启浏览器/重新打开系统代理设置；`trproxy status` 确认 AutoConfigURL 已指向本机 PAC |
| 某个 AI 域名没经过 trproxy | 检查该域名是否在规则 `hosts` 中（PAC 按 host 分流）；用 `trproxy print-pac` 确认 |
| 请求返回 502 | 看 stderr/日志里的 `[trproxy] 转发失败` 与上游回退警告；可临时加 `--no-upstream` 判断是上游代理还是网络问题 |
| 记录里模型是 `unknown` | 响应未带 `model` 字段（部分兼容网关会省略）；费用按默认价目估算（`estimated: true`） |
| 网络卡片没出现 / 数量偏少 | 确认主程序已重新构建并运行；`proxy_usage.jsonl` 有记录后刷新一次。若本地日志也记录了同一请求，网络记录会被 `proxy-dedupe.txt` 抑制属正常去重 |
| 想重算网络去重 | 关闭主程序后备份并删除 `proxy-dedupe.txt`，再启动主程序刷新；不会影响 `proxy_usage.jsonl` 与本地历史 |
| 需要恢复原状 | `trproxy uninstall`；若之后仍访问不了网络，检查系统“代理设置”的自动配置脚本是否已清空 |
