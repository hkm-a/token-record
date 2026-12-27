//! trproxy：Token Record 的本地用量采集代理（仅解密白名单模型 API 域名）。

use hudsucker::certificate_authority::RcgenAuthority;
use hudsucker::rcgen::{Issuer, KeyPair};
use hudsucker::rustls::crypto::aws_lc_rs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tr_proxy::{
    ca, connector::UpstreamConnector, handler::Handler, recorder::Recorder, rules::Rules,
    system_proxy,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Run,
    Install,
    Uninstall,
    Status,
    PrintCa,
    PrintPac,
    PrintRules,
    Help,
    Version,
}

#[derive(Debug, Clone)]
struct Options {
    command: Command,
    port: u16,
    upstream: Option<String>,
    no_upstream: bool,
    rules: Option<PathBuf>,
    config_dir: Option<PathBuf>,
    usage_file: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            command: Command::Run,
            port: 8787,
            upstream: None,
            no_upstream: false,
            rules: None,
            config_dir: None,
            usage_file: None,
        }
    }
}

fn print_usage() {
    println!(
        r#"trproxy {version} — Token Record 本地用量采集代理

用法:
  trproxy [选项] [run|install|uninstall|status|print-ca|print-pac|print-rules]

子命令:
  run          启动本地代理（默认，前台运行，Ctrl+C 优雅退出）
  install      信任本地 CA 并设置当前用户 PAC（显式执行，会修改当前用户系统设置）
  uninstall    恢复安装前的 PAC 设置并移除已信任的本地 CA
  status       查看系统代理、PAC 备份、CA 信任与端口状态
  print-ca     生成/打印本地 CA 文件路径
  print-pac    打印按当前规则与上游生成的 PAC 脚本
  print-rules  打印内置规则与用户规则合并后的 JSON（可复制到 proxy-rules.json 修改）

选项:
  --port <端口>        监听端口（默认 8787）
  --upstream <地址>    上游代理，如 127.0.0.1:7890（默认自动探测系统代理）
  --no-upstream        不使用上游代理，全部直连
  --rules <文件>       用户规则文件（与内置规则合并；默认 <配置目录>/proxy-rules.json）
  --config-dir <目录>  配置目录（默认 %APPDATA%\token-record）
  --usage-file <文件>  用量记录输出（默认 <配置目录>/proxy_usage.jsonl）
  -h, --help           显示帮助
  -V, --version        显示版本

工作方式:
  1. 只有 PAC 判定为模型 API 的域名才会交给 trproxy；其余流量保持原代理/直连，不经过本程序。
  2. trproxy 只对白名单 host 做 TLS 解密；白名单内未命中的路径、以及任何无法识别的协议都原样透传。
  3. 响应体边转发边旁路解析 token 用量，字节不做修改；解析不到就不记录。
  4. 上游出站优先经系统代理（或 --upstream）的 CONNECT 隧道，失败/超时自动改为直连。
"#,
        version = env!("CARGO_PKG_VERSION")
    );
}

fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Options, String> {
    let mut opts = Options::default();
    let mut it = args.into_iter();
    let mut command_set = false;
    while let Some(arg) = it.next() {
        let mut take_value = |name: &str| -> Result<String, String> {
            it.next().ok_or_else(|| format!("选项 {name} 缺少参数"))
        };
        match arg.as_str() {
            "-h" | "--help" => opts.command = Command::Help,
            "-V" | "--version" => opts.command = Command::Version,
            "--port" => {
                let v = take_value("--port")?;
                let port: u16 = v.parse().map_err(|_| format!("无效端口: {v}"))?;
                if port == 0 {
                    return Err("端口不能为 0".to_string());
                }
                opts.port = port;
            }
            "--upstream" => {
                let v = take_value("--upstream")?;
                if v.trim().is_empty() {
                    return Err("--upstream 不能为空".to_string());
                }
                opts.upstream = Some(v);
            }
            "--no-upstream" => opts.no_upstream = true,
            "--rules" => opts.rules = Some(PathBuf::from(take_value("--rules")?)),
            "--config-dir" => opts.config_dir = Some(PathBuf::from(take_value("--config-dir")?)),
            "--usage-file" => opts.usage_file = Some(PathBuf::from(take_value("--usage-file")?)),
            other if other.starts_with('-') => return Err(format!("未知选项: {other}")),
            other => {
                if command_set {
                    return Err(format!("多余参数: {other}"));
                }
                opts.command = match other {
                    "run" | "start" => Command::Run,
                    "install" => Command::Install,
                    "uninstall" => Command::Uninstall,
                    "status" => Command::Status,
                    "print-ca" => Command::PrintCa,
                    "print-pac" => Command::PrintPac,
                    "print-rules" => Command::PrintRules,
                    "help" => Command::Help,
                    "version" => Command::Version,
                    _ => return Err(format!("未知子命令: {other}")),
                };
                command_set = true;
            }
        }
    }
    if opts.no_upstream && opts.upstream.is_some() {
        return Err("--upstream 与 --no-upstream 不能同时使用".to_string());
    }
    Ok(opts)
}

fn main() {
    let opts = match parse_args(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("[trproxy] 参数错误: {e}\n");
            print_usage();
            std::process::exit(2);
        }
    };

    if let Some(dir) = &opts.config_dir {
        std::env::set_var("TOKENREC_CONFIG_DIR", dir);
    }

    let result = match opts.command {
        Command::Help => {
            print_usage();
            Ok(())
        }
        Command::Version => {
            println!("trproxy {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Command::Run => run_blocking(opts),
        Command::Install => cmd_install(&opts),
        Command::Uninstall => cmd_uninstall(),
        Command::Status => cmd_status(&opts),
        Command::PrintCa => cmd_print_ca(),
        Command::PrintPac => cmd_print_pac(&opts),
        Command::PrintRules => cmd_print_rules(&opts),
    };

    if let Err(e) = result {
        eprintln!("[trproxy] 错误: {e}");
        std::process::exit(1);
    }
}

fn resolve_upstream(opts: &Options) -> Result<Option<String>, String> {
    if opts.no_upstream {
        return Ok(None);
    }
    if let Some(raw) = &opts.upstream {
        let addr = system_proxy::normalize_proxy_addr(raw)
            .ok_or_else(|| format!("无效或不受支持的 --upstream 地址（仅支持 HTTP 代理）: {raw}"))?;
        return Ok(Some(addr));
    }
    Ok(system_proxy::detect_upstream(opts.port))
}

fn load_rules(opts: &Options) -> Result<Rules, String> {
    match &opts.rules {
        Some(path) => {
            if !path.exists() {
                return Err(format!("规则文件不存在: {}", path.display()));
            }
            Ok(Rules::load_with(Some(path)))
        }
        None => Ok(Rules::load()),
    }
}

/// 监视规则文件：内容变化即热加载并同步 PAC。新增/覆盖 provider 只需改 JSON，
/// 不必重新编译或重启 trproxy；解析失败时保留当前生效的规则。
async fn watch_rules(path: PathBuf, strict: bool, handler: Handler) {
    use std::time::Duration;
    let mut last = std::fs::read(&path).ok();
    let mut ticker = tokio::time::interval(Duration::from_secs(2));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        ticker.tick().await;
        let raw = std::fs::read(&path).ok();
        if raw == last {
            continue;
        }
        if strict && raw.is_none() {
            // --rules 显式指定的文件被删除：保留当前规则，等文件重新出现
            last = raw;
            eprintln!("[trproxy] 规则文件不存在，保留当前规则：{}", path.display());
            continue;
        }
        last = raw;
        match Rules::try_load_with(Some(&path)) {
            Ok(rules) => {
                let providers = rules.providers.len();
                let hosts: usize = rules.providers.iter().map(|p| p.hosts.len()).sum();
                handler.replace_rules(Arc::new(rules));
                eprintln!(
                    "[trproxy] 规则已热加载：{providers} 个 provider / {hosts} 个 host；PAC 已同步（客户端若缓存 PAC，需重启或等其重新拉取）"
                );
            }
            Err(e) => eprintln!("[trproxy] 规则文件有误，保留当前规则：{e}"),
        }
    }
}

fn run_blocking(opts: Options) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("创建异步运行时失败: {e}"))?;
    runtime.block_on(run_proxy(opts))
}

async fn run_proxy(opts: Options) -> Result<(), String> {
    let rules = load_rules(&opts)?;
    let upstream = resolve_upstream(&opts)?;
    let bypass = system_proxy::detect_bypass();

    let loaded_ca = ca::load_or_generate()?;
    let files = ca::ca_files();
    let key = KeyPair::from_pem(&loaded_ca.key_pem)
        .map_err(|e| format!("解析 CA 私钥 {} 失败: {e}", files.key_pem.display()))?;
    let issuer = Issuer::from_ca_cert_pem(&loaded_ca.cert_pem, key)
        .map_err(|e| format!("解析 CA 证书 {} 失败: {e}", files.cert_pem.display()))?;
    let authority = RcgenAuthority::new(issuer, 1_000, aws_lc_rs::default_provider());

    let usage_path = opts
        .usage_file
        .clone()
        .unwrap_or_else(Recorder::default_path);
    let recorder = Arc::new(Recorder::new(usage_path.clone()));

    let provider_count = rules.providers.len();
    let host_count: usize = rules.providers.iter().map(|p| p.hosts.len()).sum();
    let rules_source = match &opts.rules {
        Some(p) => p.display().to_string(),
        None => format!("内置规则 + {}", tr_proxy::config_dir().join("proxy-rules.json").display()),
    };

    let handler = Handler::new(
        Arc::new(rules),
        Arc::clone(&recorder),
        opts.port,
        upstream.clone(),
        bypass.clone(),
    );
    let connector = UpstreamConnector::new(upstream.clone());

    // 运行时规则热加载：改 proxy-rules.json（或 --rules 指定的文件）后自动生效
    let watch_path = opts
        .rules
        .clone()
        .unwrap_or_else(|| tr_proxy::config_dir().join("proxy-rules.json"));
    tokio::spawn(watch_rules(watch_path, opts.rules.is_some(), handler.clone()));

    let addr = SocketAddr::from(([127, 0, 0, 1], opts.port));
    let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| {
        format!("无法监听 {addr}: {e}（端口可能被占用，或已有 trproxy 在运行）")
    })?;

    let proxy = hudsucker::Proxy::builder()
        .with_listener(listener)
        .with_ca(authority)
        .with_http_connector(connector)
        .with_http_handler(handler)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            eprintln!("[trproxy] 收到退出信号，正在优雅关闭…");
        })
        .build()
        .map_err(|e| format!("创建代理失败: {e}"))?;

    println!(
        "[trproxy] 已监听 http://127.0.0.1:{}    PAC: {}",
        opts.port,
        system_proxy::pac_url_for(opts.port)
    );
    println!(
        "[trproxy] 上游代理：{}",
        upstream
            .as_deref()
            .map(|u| format!("{u}（CONNECT 隧道，失败自动直连）"))
            .unwrap_or_else(|| "直连".to_string())
    );
    println!("[trproxy] 白名单：{provider_count} 个 provider / {host_count} 个 host；规则来源：{rules_source}（规则文件改动自动热加载）");
    println!("[trproxy] PAC 绕过项：{} 条", bypass.len());
    println!(
        "[trproxy] 本地 CA：{}（{}）",
        files.cert_pem.display(),
        if loaded_ca.generated { "新生成" } else { "复用已有" }
    );
    println!("[trproxy] 用量输出：{}", usage_path.display());

    proxy.start().await.map_err(|e| format!("代理运行出错: {e}"))
}

fn cmd_install(opts: &Options) -> Result<(), String> {
    let loaded = ca::load_or_generate()?;
    let files = ca::ca_files();
    if loaded.generated {
        println!("[trproxy] 已生成新的本地 CA：{}", files.cert_pem.display());
    }
    let report = system_proxy::install(opts.port)?;
    println!(
        "[trproxy] 本地 CA（SHA1 {}）{}",
        report.ca_sha1,
        if report.ca_newly_trusted {
            "已加入当前用户受信任根证书"
        } else {
            "此前已在当前用户受信任根证书中，无需重复添加"
        }
    );
    println!("[trproxy] 已设置当前用户 PAC：{}", report.pac_url);
    if report.backup_created {
        match &report.original_auto_config_url {
            Some(v) => println!(
                "[trproxy] 已把原 AutoConfigURL 备份到 {}（原值：{v}）",
                report.backup_path.display()
            ),
            None => println!(
                "[trproxy] 已把原设置备份到 {}（原本没有 AutoConfigURL）",
                report.backup_path.display()
            ),
        }
    } else {
        println!("[trproxy] 沿用已有备份：{}", report.backup_path.display());
    }
    if !system_proxy::port_in_use(opts.port) {
        println!(
            "[trproxy] 提示：trproxy 目前未在 127.0.0.1:{} 监听。请运行 `trproxy run`（或用 start-proxy.vbs 后台启动）；未运行时仅 AI 域名会回退到原代理/直连，不影响其他网络。",
            opts.port
        );
    }
    println!("[trproxy] 提示：系统/浏览器通常几秒内识别新 PAC；若未生效，请重启浏览器或重新打开“代理设置”。");
    Ok(())
}

fn cmd_uninstall() -> Result<(), String> {
    let report = system_proxy::uninstall()?;
    if report.auto_config_changed_externally {
        println!("[trproxy] 当前 AutoConfigURL 已不是 trproxy 的 PAC（可能被其他软件修改），未改动它。");
    } else {
        match &report.restored_auto_config_url {
            Some(v) => println!("[trproxy] 已恢复原 AutoConfigURL：{v}"),
            None => println!("[trproxy] 已清除 trproxy 设置的 AutoConfigURL（原本没有 PAC 设置）。"),
        }
    }
    println!(
        "[trproxy] 本地 CA：{}",
        if report.ca_removed {
            "已从当前用户受信任根证书移除"
        } else {
            "未在受信任根证书中找到，无需移除"
        }
    );
    println!("[trproxy] 已删除 PAC 备份文件（如有）。");
    Ok(())
}

fn cmd_status(opts: &Options) -> Result<(), String> {
    let state = system_proxy::SystemProxyState::read();
    println!("系统代理设置（当前用户）：");
    println!(
        "  ProxyEnable = {}",
        state.proxy_enable.as_deref().unwrap_or("（未设置）")
    );
    println!(
        "  ProxyServer = {}",
        state.proxy_server.as_deref().unwrap_or("（未设置）")
    );
    println!(
        "  ProxyOverride = {}",
        state.proxy_override.as_deref().unwrap_or("（未设置）")
    );
    let pac_cur = state.auto_config_url.clone().unwrap_or_default();
    println!(
        "  AutoConfigURL = {}",
        if pac_cur.trim().is_empty() { "（未设置）" } else { pac_cur.as_str() }
    );

    let expected_pac = system_proxy::pac_url_for(opts.port);
    let points_to_us = !pac_cur.trim().is_empty()
        && pac_cur
            .to_ascii_lowercase()
            .starts_with("http://127.0.0.1:")
        && pac_cur.to_ascii_lowercase().ends_with("/proxy.pac");
    println!(
        "  → PAC 当前{}指向本机代理（按端口 {} 应为 {}）",
        if points_to_us { "" } else { "未" },
        opts.port,
        expected_pac
    );

    println!(
        "trproxy 端口 127.0.0.1:{}：{}",
        opts.port,
        if system_proxy::port_in_use(opts.port) {
            "有服务在监听"
        } else {
            "未监听"
        }
    );

    let files = ca::ca_files();
    let sha1 = if files.cert_der.exists() {
        system_proxy::ca_sha1(&files.cert_der)
    } else {
        None
    };
    match &sha1 {
        Some(sha1) => println!(
            "本地 CA：{}  （SHA1 {}，当前用户受信任根证书：{}）",
            files.cert_der.display(),
            sha1,
            if system_proxy::is_ca_trusted(sha1) { "已信任" } else { "未信任" }
        ),
        None => println!(
            "本地 CA：{}（不存在或无法读取，可运行 trproxy print-ca 生成）",
            files.cert_der.display()
        ),
    }

    match system_proxy::read_backup() {
        Some(b) => {
            println!("PAC 备份文件：{}", tr_proxy::config_dir().join("pac-backup.json").display());
            println!(
                "  原 AutoConfigURL = {}",
                b.auto_config_url.as_deref().unwrap_or("（原本没有）")
            );
            println!("  安装时 PAC = {}", b.pac_url.as_deref().unwrap_or("（无记录）"));
            println!("  安装时 CA SHA1 = {}", b.ca_sha1.as_deref().unwrap_or("（无记录）"));
        }
        None => println!("PAC 备份文件：无（尚未执行过 install）"),
    }

    println!(
        "探测到的上游代理（按端口 {} 自动排除自身）：{}",
        opts.port,
        system_proxy::detect_upstream(opts.port).unwrap_or_else(|| "未探测到（将直连）".to_string())
    );
    Ok(())
}

fn cmd_print_ca() -> Result<(), String> {
    let loaded = ca::load_or_generate()?;
    let files = ca::ca_files();
    println!("本地 CA 文件（{}）：", if loaded.generated { "新生成" } else { "复用已有" });
    println!("  PEM 证书：{}", files.cert_pem.display());
    println!("  DER 证书：{}", files.cert_der.display());
    println!("  私钥：{}", files.key_pem.display());
    if let Some(sha1) = system_proxy::ca_sha1(&files.cert_der) {
        println!("  SHA1：{sha1}");
    }
    println!("说明：只有本机代理（trproxy）用它为白名单模型 API 域名签发临时证书；执行 trproxy install 才会把 DER 证书加入当前用户受信任根证书。");
    Ok(())
}

fn cmd_print_rules(opts: &Options) -> Result<(), String> {
    let rules = load_rules(opts)?;
    let json = serde_json::to_string_pretty(&rules).map_err(|e| format!("序列化规则失败: {e}"))?;
    println!("{json}");
    Ok(())
}

fn cmd_print_pac(opts: &Options) -> Result<(), String> {
    let rules = load_rules(opts)?;
    let upstream = resolve_upstream(opts)?;
    let bypass = system_proxy::detect_bypass();
    print!("{}", rules.pac_script(opts.port, upstream.as_deref(), &bypass));
    Ok(())
}
