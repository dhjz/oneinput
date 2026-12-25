//! 自定义输入规则引擎（config/rules.toml）。
//! 内置 IP/端口识别（Ping、SSH、RDP、TCP 端口探测）、端口反查（:8080）、快捷计算器（=1+2），并支持用户自定义正则/前缀规则。

use std::fs;
use std::net::Ipv4Addr;

use regex_lite::Regex;
use serde::{Deserialize, Serialize};

use crate::config::{AppConfig, rules_path};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RulesFile {
    #[serde(default)]
    pub rules: Vec<RuleDef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleDef {
    pub name: String,
    #[serde(default)]
    pub subtitle: String,
    /// 匹配类型：prefix / regex / ip / host_port
    pub match_type: String,
    /// 前缀或正则表达式（ip/host_port 可留空）
    #[serde(default)]
    pub pattern: String,
    /// 动作类型：exec / url / copy / ping / ssh / rdp / tcp_probe
    pub action: String,
    /// 命令模板或 URL 模板，支持 {input} {host} {port} {user} {query}
    #[serde(default)]
    pub target: String,
    /// 图标/短标签
    #[serde(default)]
    pub badge: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

pub struct CompiledRule {
    pub def: RuleDef,
    pub regex: Option<Regex>,
}

#[derive(Debug, Clone)]
pub struct ParsedNet {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
    pub is_ip: bool,
}

#[derive(Debug, Clone)]
pub enum ActionKind {
    Ping { host: String },
    Ssh { user: Option<String>, host: String, port: Option<u16> },
    Rdp { host: String, port: Option<u16> },
    TcpProbe { host: String, port: u16 },
    PortLookup { port: u16 },
    Exec { command: String },
    Url { url: String },
    Copy { text: String },
    CopyFile { path: String },
    ShowQr { text: String },
    OpenFile { path: String },
    RevealFile { path: String },
    RebuildIndex,
    OpenConfig,
    ToggleSide,
    HttpStart { path: String },
    HttpStopAll,
}

#[derive(Debug, Clone)]
pub struct FileMeta {
    pub path: String,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub mtime: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct ResultItem {
    pub title: String,
    pub subtitle: String,
    pub badge: String,
    #[allow(dead_code)]
    pub is_file: bool,
    pub action: ActionKind,
    /// 文件或次级动作（Ctrl+Enter 触发，如资源管理器定位）
    pub alt_action: Option<ActionKind>,
    /// 文件搜索条目的元数据（仅文件/文件夹结果填充）
    pub file_meta: Option<FileMeta>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputMode {
    Auto,
    File,
    Ping,
    Ssh,
    Rdp,
    Tcp,
    Calc,
    Hash,
    Base64,
    Qr,
    Translate,
    Web,
    Http,
    Rule(usize),
}

#[derive(Debug, Clone)]
pub struct ModeOption {
    pub mode: InputMode,
    #[allow(dead_code)]
    pub label: String,
    pub title: String,
    #[allow(dead_code)]
    pub subtitle: String,
    pub badge: String,
}

impl InputMode {
    pub fn shortcut_key(&self) -> String {
        match self {
            InputMode::Auto => "auto".to_string(),
            InputMode::File => "file".to_string(),
            InputMode::Ping => "ping".to_string(),
            InputMode::Ssh => "ssh".to_string(),
            InputMode::Rdp => "rdp".to_string(),
            InputMode::Tcp => "tcp".to_string(),
            InputMode::Calc => "calc".to_string(),
            InputMode::Hash => "hash".to_string(),
            InputMode::Base64 => "base64".to_string(),
            InputMode::Qr => "qr".to_string(),
            InputMode::Translate => "translate".to_string(),
            InputMode::Web => "web".to_string(),
            InputMode::Http => "http".to_string(),
            InputMode::Rule(i) => format!("rule:{i}"),
        }
    }

    pub fn short_label<'a>(&'a self, rules: &'a [CompiledRule]) -> &'a str {
        match self {
            InputMode::Auto => "自动",
            InputMode::File => "文件",
            InputMode::Ping => "Ping",
            InputMode::Ssh => "SSH",
            InputMode::Rdp => "RDP",
            InputMode::Tcp => "TCP",
            InputMode::Calc => "计算",
            InputMode::Hash => "哈希",
            InputMode::Base64 => "B64",
            InputMode::Qr => "码",
            InputMode::Translate => "翻译",
            InputMode::Web => "WEB",
            InputMode::Http => "HTTP",
            InputMode::Rule(idx) => rules
                .get(*idx)
                .map(|r| {
                    if !r.def.badge.is_empty() {
                        r.def.badge.as_str()
                    } else {
                        r.def.name.as_str()
                    }
                })
                .unwrap_or("规则"),
        }
    }

    pub fn placeholder(&self) -> &'static str {
        match self {
            InputMode::Auto => "IP / 命令 / 文件...",
            InputMode::File => "搜索本地文件...",
            InputMode::Ping => "输入 IP 或域名...",
            InputMode::Ssh => "user@ip:port...",
            InputMode::Rdp => "ip 或 ip:port...",
            InputMode::Tcp => "ip:port 探测...",
            InputMode::Calc => "如 12*34+5...",
            InputMode::Hash => "文本/路径，或拖入文件...",
            InputMode::Base64 => "输入待编/解码文本...",
            InputMode::Qr => "输入生成或拖入识别二维码",
            InputMode::Translate => "输入中/英文翻译...",
            InputMode::Web => "输入搜索关键词...",
            InputMode::Http => "拖入文件/文件夹，或输入路径启动...",
            InputMode::Rule(_) => "输入规则参数...",
        }
    }
}

pub struct RuleEngine {
    rules: Vec<CompiledRule>,
}

impl Default for RulesFile {
    fn default() -> Self {
        Self {
            rules: vec![
                RuleDef {
                    name: "百度搜索".to_string(),
                    subtitle: String::new(),
                    match_type: "prefix".to_string(),
                    pattern: "bd ".to_string(),
                    action: "url".to_string(),
                    target: "https://www.baidu.com/s?wd={query}".to_string(),
                    badge: "BD".to_string(),
                    enabled: true,
                },
                RuleDef {
                    name: "GitHub 搜索".to_string(),
                    subtitle: String::new(),
                    match_type: "prefix".to_string(),
                    pattern: "gh ".to_string(),
                    action: "url".to_string(),
                    target: "https://github.com/search?q={query}".to_string(),
                    badge: "GH".to_string(),
                    enabled: true,
                },
                RuleDef {
                    name: "Bing 搜索".to_string(),
                    subtitle: String::new(),
                    match_type: "prefix".to_string(),
                    pattern: "b ".to_string(),
                    action: "url".to_string(),
                    target: "https://www.bing.com/search?q={query}".to_string(),
                    badge: "BING".to_string(),
                    enabled: true,
                },
                RuleDef {
                    name: "Google 搜索".to_string(),
                    subtitle: String::new(),
                    match_type: "prefix".to_string(),
                    pattern: "g ".to_string(),
                    action: "url".to_string(),
                    target: "https://www.google.com/search?q={query}".to_string(),
                    badge: "GOOG".to_string(),
                    enabled: true,
                },
                RuleDef {
                    name: "运行命令".to_string(),
                    subtitle: String::new(),
                    match_type: "prefix".to_string(),
                    pattern: "> ".to_string(),
                    action: "exec".to_string(),
                    target: "{query}".to_string(),
                    badge: "CMD".to_string(),
                    enabled: true,
                },
                RuleDef {
                    name: "打开网页".to_string(),
                    subtitle: String::new(),
                    match_type: "regex".to_string(),
                    pattern: r"^https?://\S+$".to_string(),
                    action: "url".to_string(),
                    target: "{input}".to_string(),
                    badge: "URL".to_string(),
                    enabled: true,
                },
            ],
        }
    }
}

impl RuleEngine {
    pub fn load() -> Self {
        let path = rules_path();
        if !path.exists() {
            let def = RulesFile::default();
            if let Ok(text) = toml::to_string_pretty(&def) {
                let _ = fs::write(&path, text);
            }
            return Self::compile(def);
        }
        let file = match fs::read_to_string(&path) {
            Ok(text) => toml::from_str::<RulesFile>(&text).unwrap_or_else(|e| {
                crate::log::warn(format!("解析 rules.toml 失败，使用默认规则: {e}"));
                RulesFile::default()
            }),
            Err(e) => {
                crate::log::warn(format!("读取 rules.toml 失败: {e}"));
                RulesFile::default()
            }
        };
        Self::compile(file)
    }

    fn compile(file: RulesFile) -> Self {
        let rules = file
            .rules
            .into_iter()
            .filter(|r| r.enabled)
            .map(|def| {
                let regex = if def.match_type.eq_ignore_ascii_case("regex") {
                    Regex::new(&def.pattern).ok()
                } else {
                    None
                };
                CompiledRule { def, regex }
            })
            .collect();
        Self { rules }
    }

    pub fn rules(&self) -> &[CompiledRule] {
        &self.rules
    }

    pub fn apply_mode_shortcuts(
    opts: &mut [ModeOption],
    shortcuts: &std::collections::HashMap<String, String>,
) {
    for opt in opts {
        let key = opt.mode.shortcut_key();
        if let Some(raw) = shortcuts.get(&key) {
            if let Some(ch) = raw.trim().chars().next() {
                opt.title = format!("{ch}:{}", opt.title);
            }
        }
    }
}

/// 供左侧 Select 框与 Tab 模式菜单使用的选项列表。
    pub fn mode_options(&self) -> Vec<ModeOption> {
        let mut opts = vec![
            ModeOption {
                mode: InputMode::Auto,
                label: "自动".to_string(),
                title: "自动识别".to_string(),
                subtitle: "按输入智能识别 IP / 规则 / 文件".to_string(),
                badge: "AUTO".to_string(),
            },
            ModeOption {
                mode: InputMode::File,
                label: "文件".to_string(),
                title: "文件搜索".to_string(),
                subtitle: "毫秒级检索 Arke / data\\index.bin 索引".to_string(),
                badge: "FILE".to_string(),
            },
            ModeOption {
                mode: InputMode::Ping,
                label: "Ping".to_string(),
                title: "Ping 连通性".to_string(),
                subtitle: "持续 ping -t 目标主机".to_string(),
                badge: "PING".to_string(),
            },
            ModeOption {
                mode: InputMode::Ssh,
                label: "SSH".to_string(),
                title: "SSH 连接".to_string(),
                subtitle: "支持 user@host:port".to_string(),
                badge: "SSH".to_string(),
            },
            ModeOption {
                mode: InputMode::Rdp,
                label: "RDP".to_string(),
                title: "RDP 远程桌面".to_string(),
                subtitle: "启动 mstsc /v:host[:port]".to_string(),
                badge: "RDP".to_string(),
            },
            ModeOption {
                mode: InputMode::Tcp,
                label: "TCP".to_string(),
                title: "TCP 端口探测".to_string(),
                subtitle: "毫秒级检测 host:port 可达性".to_string(),
                badge: "TCP".to_string(),
            },
            ModeOption {
                mode: InputMode::Calc,
                label: "计算".to_string(),
                title: "快捷计算器".to_string(),
                subtitle: String::new(),
                badge: "=".to_string(),
            },
            ModeOption {
                mode: InputMode::Hash,
                label: "哈希".to_string(),
                title: "MD5 / SHA-256".to_string(),
                subtitle: String::new(),
                badge: "HASH".to_string(),
            },
            ModeOption {
                mode: InputMode::Base64,
                label: "B64".to_string(),
                title: "Base64 编解码".to_string(),
                subtitle: String::new(),
                badge: "B64".to_string(),
            },
            ModeOption {
                mode: InputMode::Qr,
                label: "码".to_string(),
                title: "二维码".to_string(),
                subtitle: String::new(),
                badge: "QR".to_string(),
            },
            ModeOption {
                mode: InputMode::Translate,
                label: "翻译".to_string(),
                title: "多平台翻译".to_string(),
                subtitle: String::new(),
                badge: "TR".to_string(),
            },
            ModeOption {
                mode: InputMode::Web,
                label: "WEB".to_string(),
                title: "网页搜索".to_string(),
                subtitle: String::new(),
                badge: "WEB".to_string(),
            },
            ModeOption {
                mode: InputMode::Http,
                label: "HTTP".to_string(),
                title: "HTTP 静态服务".to_string(),
                subtitle: String::new(),
                badge: "HTTP".to_string(),
            },
        ];

        for (i, rule) in self.rules.iter().enumerate() {
            // 避免旧 rules.toml 里的 Bing/Google/百度/GitHub 重复出现在模式菜单（已统一收敛至 WEB 模式）
            if matches!(rule.def.pattern.as_str(), "b " | "g " | "bd " | "gh ") {
                continue;
            }
            let badge = if rule.def.badge.is_empty() {
                rule.def.action.to_uppercase()
            } else {
                rule.def.badge.clone()
            };
            opts.push(ModeOption {
                mode: InputMode::Rule(i),
                label: badge.clone(),
                title: rule.def.name.clone(),
                subtitle: if rule.def.subtitle.is_empty() {
                    rule.def.target.clone()
                } else {
                    rule.def.subtitle.clone()
                },
                badge,
            });
        }
        opts
    }

    /// 按指定模式评估用户输入；Auto 模式走完整智能识别。
    pub fn evaluate_with_mode(
        &self,
        raw_input: &str,
        cfg: &AppConfig,
        mode: &InputMode,
    ) -> (Vec<ResultItem>, Option<ParsedNet>, bool) {
        let input = raw_input.trim();
        if input.is_empty() {
            return (Vec::new(), None, false);
        }

        match mode {
            InputMode::Auto => {
                let q = input;
                let is_regex_file = q.starts_with("r:")
                    || q.starts_with("rg:")
                    || q.starts_with("re:")
                    || q.starts_with("regex:")
                    || (q.len() >= 2 && q.starts_with('/') && q.ends_with('/'));
                if is_regex_file {
                    return (Vec::new(), None, true);
                }

                let (items, net) = self.evaluate(raw_input, cfg);
                let allow_files = !q.starts_with('=')
                    && !q.starts_with(':')
                    && !q.starts_with("> ")
                    && !q.starts_with("g ")
                    && !q.starts_with("b ")
                    && !q.starts_with("bd ")
                    && !q.starts_with("gh ")
                    && !q.starts_with("百度 ")
                    && !q.starts_with("github ")
                    && !q.starts_with("tr ")
                    && !q.starts_with("翻译 ")
                    && !q.starts_with("qr ")
                    && !q.starts_with("二维码 ")
                    && !q.starts_with("md5 ")
                    && !q.starts_with("sha ")
                    && !q.starts_with("sha256 ")
                    && !q.starts_with("b64 ")
                    && !q.starts_with("base64 ")
                    && !is_known_cli_command(q);

                // 自动模式兜底偏好：当偏好为 Web 且无特定规则命中时，优先走网页搜索而非文件搜索
                if allow_files
                    && items.is_empty()
                    && cfg.default_mode == crate::config::DefaultMode::Web
                {
                    return self.evaluate_with_mode(raw_input, cfg, &InputMode::Web);
                }
                (items, net, allow_files)
            }
            InputMode::File => (Vec::new(), None, true),
            InputMode::Ping => {
                let net = parse_net_target(input);
                let host = net.as_ref().map(|n| n.host.clone()).unwrap_or_else(|| input.to_string());
                let items = vec![ResultItem {
                    title: format!("Ping {host}"),
                    subtitle: format!("持续 ping -t {host}"),
                    badge: "PING".to_string(),
                    is_file: false,
                    action: ActionKind::Ping { host },
                    alt_action: None, file_meta: None,
                }];
                (items, net, false)
            }
            InputMode::Ssh => {
                let net = parse_net_target(input);
                let host = net.as_ref().map(|n| n.host.clone()).unwrap_or_else(|| input.to_string());
                let port = net.as_ref().and_then(|n| n.port);
                let user = net.as_ref().and_then(|n| n.user.clone()).or_else(|| {
                    let u = cfg.default_ssh_user.trim();
                    if u.is_empty() { None } else { Some(u.to_string()) }
                });
                let desc = match (&user, port) {
                    (Some(u), Some(p)) => format!("ssh {u}@{host} -p {p}"),
                    (Some(u), None) => format!("ssh {u}@{host}"),
                    (None, Some(p)) => format!("ssh {host} -p {p}"),
                    (None, None) => format!("ssh {host}"),
                };
                let items = vec![ResultItem {
                    title: format!("SSH 连接 {host}"),
                    subtitle: desc,
                    badge: "SSH".to_string(),
                    is_file: false,
                    action: ActionKind::Ssh { user, host, port },
                    alt_action: None, file_meta: None,
                }];
                (items, net, false)
            }
            InputMode::Rdp => {
                let net = parse_net_target(input);
                let host = net.as_ref().map(|n| n.host.clone()).unwrap_or_else(|| input.to_string());
                let port = net.as_ref().and_then(|n| n.port);
                let items = vec![ResultItem {
                    title: format!("RDP 远程桌面 {host}"),
                    subtitle: match port {
                        Some(p) => format!("mstsc /v:{host}:{p}"),
                        None => format!("mstsc /v:{host}"),
                    },
                    badge: "RDP".to_string(),
                    is_file: false,
                    action: ActionKind::Rdp { host, port },
                    alt_action: None, file_meta: None,
                }];
                (items, net, false)
            }
            InputMode::Tcp => {
                let net = parse_net_target(input);
                if let Some(ref target) = net {
                    let port = target.port.unwrap_or(22);
                    let items = vec![ResultItem {
                        title: format!("TCP 探测 {}:{}", target.host, port),
                        subtitle: "毫秒级检测端口可达性".to_string(),
                        badge: "TCP".to_string(),
                        is_file: false,
                        action: ActionKind::TcpProbe {
                            host: target.host.clone(),
                            port,
                        },
                        alt_action: None, file_meta: None,
                    }];
                    (items, Some(ParsedNet { port: Some(port), ..target.clone() }), false)
                } else {
                    (Vec::new(), None, false)
                }
            }
            InputMode::Calc => {
                let expr = input.strip_prefix('=').unwrap_or(input).trim();
                let mut items = Vec::new();
                if let Some(val) = eval_expr(expr) {
                    let formatted = format_number(val);
                    items.push(ResultItem {
                        title: formatted.clone(),
                        subtitle: String::new(),
                        badge: "=".to_string(),
                        is_file: false,
                        action: ActionKind::Copy { text: formatted },
                        alt_action: None, file_meta: None,
                    });
                }
                (items, None, false)
            }
            InputMode::Hash => (hash_items(input), None, false),
            InputMode::Base64 => (base64_items(input), None, false),
            InputMode::Qr => {
                let items = vec![ResultItem {
                    title: format!("生成二维码: {input}"),
                    subtitle: String::new(),
                    badge: "QR".to_string(),
                    is_file: false,
                    action: ActionKind::ShowQr {
                        text: input.to_string(),
                    },
                    alt_action: None, file_meta: None,
                }];
                (items, None, false)
            }
            InputMode::Translate => (Vec::new(), None, false),
            InputMode::Http => (Vec::new(), None, false),
            InputMode::Web => {
                let mut items = vec![
                    ResultItem {
                        title: format!("Bing 搜索 {input}"),
                        subtitle: String::new(),
                        badge: "BING".to_string(),
                        is_file: false,
                        action: ActionKind::Url {
                            url: format!("https://www.bing.com/search?q={input}"),
                        },
                        alt_action: None, file_meta: None,
                    },
                    ResultItem {
                        title: format!("百度搜索 {input}"),
                        subtitle: String::new(),
                        badge: "BD".to_string(),
                        is_file: false,
                        action: ActionKind::Url {
                            url: format!("https://www.baidu.com/s?wd={input}"),
                        },
                        alt_action: None, file_meta: None,
                    },
                    ResultItem {
                        title: format!("Google 搜索 {input}"),
                        subtitle: String::new(),
                        badge: "GOOG".to_string(),
                        is_file: false,
                        action: ActionKind::Url {
                            url: format!("https://www.google.com/search?q={input}"),
                        },
                        alt_action: None, file_meta: None,
                    },
                    ResultItem {
                        title: format!("GitHub 搜索 {input}"),
                        subtitle: String::new(),
                        badge: "GH".to_string(),
                        is_file: false,
                        action: ActionKind::Url {
                            url: format!("https://github.com/search?q={input}"),
                        },
                        alt_action: None, file_meta: None,
                    },
                ];
                if !cfg.last_web_engine.is_empty() {
                    if let Some(pos) = items
                        .iter()
                        .position(|it| it.badge.eq_ignore_ascii_case(&cfg.last_web_engine))
                    {
                        if pos > 0 {
                            let recent = items.remove(pos);
                            items.insert(0, recent);
                        }
                    }
                }
                (items, None, false)
            }
            InputMode::Rule(idx) => {
                let mut items = Vec::new();
                if let Some(rule) = self.rules.get(*idx) {
                    let net = parse_net_target(input);
                    let host = net.as_ref().map(|n| n.host.as_str()).unwrap_or(input);
                    let port = net
                        .as_ref()
                        .and_then(|n| n.port)
                        .map(|p| p.to_string())
                        .unwrap_or_default();
                    let user = net
                        .as_ref()
                        .and_then(|n| n.user.as_deref())
                        .unwrap_or(&cfg.default_ssh_user);
                    let expand = |tpl: &str| {
                        tpl.replace("{input}", input)
                            .replace("{query}", input)
                            .replace("{host}", host)
                            .replace("{port}", &port)
                            .replace("{user}", user)
                    };
                    let target = expand(&rule.def.target);
                    let action = match rule.def.action.to_lowercase().as_str() {
                        "url" => Some(ActionKind::Url { url: target }),
                        "copy" => Some(ActionKind::Copy { text: target }),
                        "exec" => Some(ActionKind::Exec { command: target }),
                        "ping" => Some(ActionKind::Ping { host: host.to_string() }),
                        "ssh" => Some(ActionKind::Ssh {
                            user: if user.is_empty() { None } else { Some(user.to_string()) },
                            host: host.to_string(),
                            port: net.as_ref().and_then(|n| n.port),
                        }),
                        "rdp" => Some(ActionKind::Rdp {
                            host: host.to_string(),
                            port: net.as_ref().and_then(|n| n.port),
                        }),
                        _ => None,
                    };
                    if let Some(action) = action {
                        let badge = if rule.def.badge.is_empty() {
                            rule.def.action.to_uppercase()
                        } else {
                            rule.def.badge.clone()
                        };
                        items.push(ResultItem {
                            title: expand(&rule.def.name),
                            subtitle: if rule.def.subtitle.is_empty() {
                                expand(&rule.def.target)
                            } else {
                                expand(&rule.def.subtitle)
                            },
                            badge,
                            is_file: false,
                            action,
                            alt_action: None, file_meta: None,
                        });
                    }
                    (items, net, false)
                } else {
                    (items, None, false)
                }
            }
        }
    }

    /// 评估用户输入，返回命中的动作列表（不包含文件搜索结果）。
    pub fn evaluate(&self, raw_input: &str, cfg: &AppConfig) -> (Vec<ResultItem>, Option<ParsedNet>) {
        let input = raw_input.trim();
        let mut items = Vec::new();

        if input.is_empty() {
            items.push(ResultItem {
                title: "切换停靠位置（左 / 右）".to_string(),
                subtitle: "在任务栏左侧与右侧空白区之间切换".to_string(),
                badge: "UI".to_string(),
                is_file: false,
                action: ActionKind::ToggleSide,
                alt_action: None, file_meta: None,
            });
            items.push(ResultItem {
                title: "重建文件索引".to_string(),
                subtitle: "重新扫描磁盘并应用开发目录排除规则".to_string(),
                badge: "IDX".to_string(),
                is_file: false,
                action: ActionKind::RebuildIndex,
                alt_action: None, file_meta: None,
            });
            items.push(ResultItem {
                title: "打开配置目录".to_string(),
                subtitle: "编辑 config.toml 或 rules.toml 自定义作用规则".to_string(),
                badge: "CFG".to_string(),
                is_file: false,
                action: ActionKind::OpenConfig,
                alt_action: None, file_meta: None,
            });
            return (items, None);
        }

        // 1) 快捷计算器：=1+2*3 或直接输入四则表达式如 12*34 / (1+2)*3
        if let Some(expr) = input.strip_prefix('=') {
            if let Some(val) = eval_expr(expr.trim()) {
                let formatted = format_number(val);
                items.push(ResultItem {
                    title: formatted.clone(),
                    subtitle: String::new(),
                    badge: "=".to_string(),
                    is_file: false,
                    action: ActionKind::Copy { text: formatted },
                    alt_action: None, file_meta: None,
                });
            }
        } else if looks_like_math_expr(input) {
            if let Some(val) = eval_expr(input) {
                let formatted = format_number(val);
                items.push(ResultItem {
                    title: formatted.clone(),
                    subtitle: String::new(),
                    badge: "=".to_string(),
                    is_file: false,
                    action: ActionKind::Copy { text: formatted },
                    alt_action: None, file_meta: None,
                });
            }
        }

        // 1.1) 十六进制快速转十进制：0xff
        if let Some(hex) = input.strip_prefix("0x").or_else(|| input.strip_prefix("0X")) {
            if !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                if let Ok(val) = u128::from_str_radix(hex, 16) {
                    let s = val.to_string();
                    items.push(ResultItem {
                        title: s.clone(),
                        subtitle: String::new(),
                        badge: "HEX".to_string(),
                        is_file: false,
                        action: ActionKind::Copy { text: s },
                        alt_action: None, file_meta: None,
                    });
                }
            }
        }

        // 1.2) Unix 时间戳快速转本地时间 (UTC+8)：10 位秒 / 13 位毫秒
        if (input.len() == 10 || input.len() == 13) && input.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(raw) = input.parse::<i64>() {
                let secs = if input.len() == 13 { raw / 1000 } else { raw };
                if let Some(dt) = format_unix_cst(secs) {
                    items.push(ResultItem {
                        title: dt.clone(),
                        subtitle: String::new(),
                        badge: "TIME".to_string(),
                        is_file: false,
                        action: ActionKind::Copy { text: dt },
                        alt_action: None, file_meta: None,
                    });
                }
            }
        }

        // 1.3) CIDR 子网计算（如 192.168.1.0/24）
        if let Some(cidr) = crate::tools::parse_cidr(input) {
            for (badge, val) in [
                ("NET", cidr.network),
                ("MASK", cidr.netmask),
                ("BCAST", cidr.broadcast),
                ("RANGE", cidr.range),
                ("HOST", format!("{} 台可用主机", cidr.hosts)),
            ] {
                items.push(ResultItem {
                    title: val.clone(),
                    subtitle: String::new(),
                    badge: badge.to_string(),
                    is_file: false,
                    action: ActionKind::Copy { text: val },
                    alt_action: None, file_meta: None,
                });
            }
        }

        // 1.35) MD5 / SHA-256 / Base64 / QR 快捷前缀
        if let Some(rest) = input
            .strip_prefix("md5 ")
            .or_else(|| input.strip_prefix("sha "))
            .or_else(|| input.strip_prefix("sha256 "))
        {
            items.extend(hash_items(rest.trim()));
        }
        if let Some(rest) = input
            .strip_prefix("b64 ")
            .or_else(|| input.strip_prefix("base64 "))
        {
            items.extend(base64_items(rest.trim()));
        }
        if let Some(rest) = input
            .strip_prefix("qr ")
            .or_else(|| input.strip_prefix("二维码 "))
        {
            let rest = rest.trim();
            if !rest.is_empty() {
                items.push(ResultItem {
                    title: format!("生成二维码: {rest}"),
                    subtitle: String::new(),
                    badge: "QR".to_string(),
                    is_file: false,
                    action: ActionKind::ShowQr {
                        text: rest.to_string(),
                    },
                    alt_action: None, file_meta: None,
                });
            }
        }

        // 1.4) 本地路径 / UNC 路径直达（如 C:\Windows、E:\Downloads、\\192.168.1.1\share）
        if is_local_or_unc_path(input) {
            items.push(ResultItem {
                title: format!("打开 {input}"),
                subtitle: String::new(),
                badge: "PATH".to_string(),
                is_file: false,
                action: ActionKind::OpenFile {
                    path: input.to_string(),
                },
                alt_action: Some(ActionKind::RevealFile {
                    path: input.to_string(),
                }),
                file_meta: None,
            });
        }

        // 1.4) 常用系统命令自动识别（无需 > 前缀）：ping / ipconfig / curl / tracert / nslookup / netstat / ssh / git / docker 等
        if is_known_cli_command(input) {
            items.push(ResultItem {
                title: input.to_string(),
                subtitle: String::new(),
                badge: "CMD".to_string(),
                is_file: false,
                action: ActionKind::Exec {
                    command: input.to_string(),
                },
                alt_action: None, file_meta: None,
            });
        } else if is_system_shortcut(input) {
            items.push(ResultItem {
                title: format!("启动 {input}"),
                subtitle: String::new(),
                badge: "SYS".to_string(),
                is_file: false,
                action: ActionKind::Url {
                    url: input.to_string(),
                },
                alt_action: None, file_meta: None,
            });
        }

        // 1.5) 内置中文/缩写快捷搜索（即使旧 rules.toml 未配置也能直接用）
        if let Some(q) = input.strip_prefix("bd ").or_else(|| input.strip_prefix("百度 ")) {
            let q = q.trim();
            if !q.is_empty() {
                items.push(ResultItem {
                    title: format!("百度搜索 {q}"),
                    subtitle: String::new(),
                    badge: "BD".to_string(),
                    is_file: false,
                    action: ActionKind::Url {
                        url: format!("https://www.baidu.com/s?wd={q}"),
                    },
                    alt_action: None, file_meta: None,
                });
            }
        }
        if let Some(q) = input.strip_prefix("gh ").or_else(|| input.strip_prefix("github ")) {
            let q = q.trim();
            if !q.is_empty() {
                items.push(ResultItem {
                    title: format!("GitHub 搜索 {q}"),
                    subtitle: String::new(),
                    badge: "GH".to_string(),
                    is_file: false,
                    action: ActionKind::Url {
                        url: format!("https://github.com/search?q={q}"),
                    },
                    alt_action: None, file_meta: None,
                });
            }
        }

        // 2) 端口占用查询：:8080
        if let Some(port_str) = input.strip_prefix(':') {
            if let Ok(port) = port_str.trim().parse::<u16>() {
                if port > 0 {
                    items.push(ResultItem {
                        title: format!("查询端口 :{port} 占用进程"),
                        subtitle: "查看监听该端口的 PID 与程序名称".to_string(),
                        badge: "PORT".to_string(),
                        is_file: false,
                        action: ActionKind::PortLookup { port },
                        alt_action: None, file_meta: None,
                    });
                }
            }
        }

        // 3) IP / user@host[:port] 识别
        let net = parse_net_target(input);
        if let Some(ref target) = net {
            let host = target.host.clone();
            let user = target.user.clone().or_else(|| {
                let u = cfg.default_ssh_user.trim();
                if u.is_empty() { None } else { Some(u.to_string()) }
            });
            let port = target.port;

            let ssh_desc = match (&user, port) {
                (Some(u), Some(p)) => format!("ssh {u}@{host} -p {p}"),
                (Some(u), None) => format!("ssh {u}@{host}"),
                (None, Some(p)) => format!("ssh {host} -p {p}"),
                (None, None) => format!("ssh {host}"),
            };

            if let Some(p) = port {
                items.push(ResultItem {
                    title: format!("TCP 探测 {host}:{p}"),
                    subtitle: "毫秒级检测端口是否可达".to_string(),
                    badge: "TCP".to_string(),
                    is_file: false,
                    action: ActionKind::TcpProbe {
                        host: host.clone(),
                        port: p,
                    },
                    alt_action: None, file_meta: None,
                });
            }

            items.push(ResultItem {
                title: format!("Ping {host}"),
                subtitle: format!("持续 ping -t {host}"),
                badge: "PING".to_string(),
                is_file: false,
                action: ActionKind::Ping { host: host.clone() },
                alt_action: None, file_meta: None,
            });
            items.push(ResultItem {
                title: format!("SSH 连接 {host}"),
                subtitle: ssh_desc,
                badge: "SSH".to_string(),
                is_file: false,
                action: ActionKind::Ssh {
                    user,
                    host: host.clone(),
                    port,
                },
                alt_action: None, file_meta: None,
            });
            items.push(ResultItem {
                title: format!("RDP 远程桌面 {host}"),
                subtitle: match port {
                    Some(p) => format!("mstsc /v:{host}:{p}"),
                    None => format!("mstsc /v:{host}"),
                },
                badge: "RDP".to_string(),
                is_file: false,
                action: ActionKind::Rdp { host, port },
                alt_action: None, file_meta: None,
            });
        }

        // 4) 用户自定义规则（rules.toml）
        for rule in &self.rules {
            let mt = rule.def.match_type.to_lowercase();
            let mut matched = false;
            let mut query_val = input.to_string();

            match mt.as_str() {
                "prefix" => {
                    if let Some(rest) = input.strip_prefix(&rule.def.pattern) {
                        if !rest.trim().is_empty() {
                            matched = true;
                            query_val = rest.trim().to_string();
                        }
                    }
                }
                "regex" => {
                    if let Some(re) = &rule.regex {
                        if re.is_match(input) {
                            matched = true;
                        }
                    }
                }
                "ip" => {
                    matched = net.as_ref().map(|n| n.is_ip).unwrap_or(false);
                }
                "host_port" => {
                    matched = net.as_ref().and_then(|n| n.port).is_some();
                }
                _ => {}
            }

            if !matched {
                continue;
            }

            let expand = |tpl: &str| -> String {
                let host = net.as_ref().map(|n| n.host.as_str()).unwrap_or(input);
                let port = net
                    .as_ref()
                    .and_then(|n| n.port)
                    .map(|p| p.to_string())
                    .unwrap_or_default();
                let user = net
                    .as_ref()
                    .and_then(|n| n.user.as_deref())
                    .unwrap_or(&cfg.default_ssh_user);
                tpl.replace("{input}", input)
                    .replace("{query}", &query_val)
                    .replace("{host}", host)
                    .replace("{port}", &port)
                    .replace("{user}", user)
            };

            let target = expand(&rule.def.target);
            let action = match rule.def.action.to_lowercase().as_str() {
                "url" => ActionKind::Url { url: target },
                "copy" => ActionKind::Copy { text: target },
                "exec" => ActionKind::Exec { command: target },
                "ping" => ActionKind::Ping {
                    host: net.as_ref().map(|n| n.host.clone()).unwrap_or_else(|| input.to_string()),
                },
                "ssh" => ActionKind::Ssh {
                    user: net.as_ref().and_then(|n| n.user.clone()),
                    host: net.as_ref().map(|n| n.host.clone()).unwrap_or_else(|| input.to_string()),
                    port: net.as_ref().and_then(|n| n.port),
                },
                "rdp" => ActionKind::Rdp {
                    host: net.as_ref().map(|n| n.host.clone()).unwrap_or_else(|| input.to_string()),
                    port: net.as_ref().and_then(|n| n.port),
                },
                _ => continue,
            };

            let subtitle = if rule.def.subtitle.is_empty() {
                expand(&rule.def.target)
            } else {
                expand(&rule.def.subtitle)
            };
            let badge = if rule.def.badge.is_empty() {
                rule.def.action.to_uppercase()
            } else {
                rule.def.badge.clone()
            };

            items.push(ResultItem {
                title: expand(&rule.def.name),
                subtitle,
                badge,
                is_file: false,
                action,
                alt_action: None, file_meta: None,
            });
        }

        (items, net)
    }
}

/// 解析 `10.0.0.1`、`10.0.0.1:22`、`root@10.0.0.1:2222`、`example.com:6379` 等目标。
pub fn parse_net_target(input: &str) -> Option<ParsedNet> {
    let s = input.trim();
    if s.is_empty() || s.contains(' ') || s.contains('/') || s.contains('\\') {
        return None;
    }

    let (user, rest) = if let Some((u, r)) = s.split_once('@') {
        if u.is_empty() || r.is_empty() {
            return None;
        }
        (Some(u.to_string()), r)
    } else {
        (None, s)
    };

    let (host, port) = if let Some((h, p)) = rest.rsplit_once(':') {
        let port_num = p.parse::<u16>().ok()?;
        if port_num == 0 || h.is_empty() {
            return None;
        }
        (h, Some(port_num))
    } else {
        (rest, None)
    };

    if host.parse::<Ipv4Addr>().is_ok() {
        return Some(ParsedNet {
            user,
            host: host.to_string(),
            port,
            is_ip: true,
        });
    }

    // 带端口或带 user@ 时也允许域名/主机名
    if (port.is_some() || user.is_some())
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && host.contains('.')
    {
        return Some(ParsedNet {
            user,
            host: host.to_string(),
            port,
            is_ip: false,
        });
    }

    None
}

fn hash_items(input: &str) -> Vec<ResultItem> {
    if input.is_empty() {
        return Vec::new();
    }
    let trimmed = input.trim_matches('"');
    let p = std::path::Path::new(trimmed);
    if p.is_file() {
        let mut out = Vec::new();
        if let Ok(m) = crate::tools::md5_file(p) {
            out.push(ResultItem {
                title: m.clone(),
                subtitle: String::new(),
                badge: "MD5".to_string(),
                is_file: false,
                action: ActionKind::Copy { text: m },
                alt_action: None, file_meta: None,
            });
        }
        if let Ok(s) = crate::tools::sha256_file(p) {
            out.push(ResultItem {
                title: s.clone(),
                subtitle: String::new(),
                badge: "SHA256".to_string(),
                is_file: false,
                action: ActionKind::Copy { text: s },
                alt_action: None, file_meta: None,
            });
        }
        return out;
    }
    let md5 = crate::tools::md5_bytes(input.as_bytes());
    let sha = crate::tools::sha256_bytes(input.as_bytes());
    vec![
        ResultItem {
            title: md5.clone(),
            subtitle: String::new(),
            badge: "MD5".to_string(),
            is_file: false,
            action: ActionKind::Copy { text: md5 },
            alt_action: None, file_meta: None,
        },
        ResultItem {
            title: sha.clone(),
            subtitle: String::new(),
            badge: "SHA256".to_string(),
            is_file: false,
            action: ActionKind::Copy { text: sha },
            alt_action: None, file_meta: None,
        },
    ]
}

fn base64_items(input: &str) -> Vec<ResultItem> {
    if input.is_empty() {
        return Vec::new();
    }
    let enc = crate::tools::base64_encode(input.as_bytes());
    let mut out = vec![ResultItem {
        title: enc.clone(),
        subtitle: String::new(),
        badge: "ENC".to_string(),
        is_file: false,
        action: ActionKind::Copy { text: enc },
        alt_action: None, file_meta: None,
    }];
    if let Some(dec) = crate::tools::base64_decode_utf8(input) {
        out.push(ResultItem {
            title: dec.clone(),
            subtitle: String::new(),
            badge: "DEC".to_string(),
            is_file: false,
            action: ActionKind::Copy { text: dec },
            alt_action: None, file_meta: None,
        });
    }
    out
}

fn is_known_cli_command(input: &str) -> bool {
    const CMDS: &[&str] = &[
        "ping",
        "tracert",
        "pathping",
        "ipconfig",
        "netstat",
        "nslookup",
        "dig",
        "curl",
        "wget",
        "ssh",
        "scp",
        "sftp",
        "telnet",
        "nc",
        "arp",
        "route",
        "netsh",
        "whoami",
        "hostname",
        "systeminfo",
        "tasklist",
        "taskkill",
        "wmic",
        "powershell",
        "pwsh",
        "cmd",
        "git",
        "docker",
        "kubectl",
        "cargo",
        "rustc",
        "npm",
        "pnpm",
        "yarn",
        "node",
        "python",
        "py",
        "pip",
        "go",
        "reg",
        "sc",
        "choco",
        "winget",
        "wsl",
        "code",
        "mstsc",
    ];
    let first = input
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    let base = first.strip_suffix(".exe").unwrap_or(&first);
    CMDS.contains(&base)
}

fn is_system_shortcut(input: &str) -> bool {
    const SYS: &[&str] = &[
        "calc",
        "notepad",
        "mspaint",
        "control",
        "taskmgr",
        "regedit",
        "services.msc",
        "devmgmt.msc",
        "diskmgmt.msc",
        "ncpa.cpl",
        "sysdm.cpl",
        "appwiz.cpl",
        "compmgmt.msc",
        "eventvwr.msc",
    ];
    let s = input.trim().to_lowercase();
    SYS.contains(&s.as_str())
}

fn is_local_or_unc_path(input: &str) -> bool {
    let bytes = input.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/'))
        || input.starts_with(r"\\")
}

fn looks_like_math_expr(input: &str) -> bool {
    let has_op = input.bytes().any(|b| matches!(b, b'+' | b'-' | b'*' | b'/'));
    let has_digit = input.bytes().any(|b| b.is_ascii_digit());
    has_op
        && has_digit
        && input
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'*' | b'/' | b'(' | b')' | b'.' | b' '))
}

/// 将 Unix 秒级时间戳格式化为东八区 (UTC+8) `YYYY-MM-DD HH:MM:SS`。
fn format_unix_cst(secs: i64) -> Option<String> {
    if !(0..=4_102_444_800).contains(&secs) {
        return None;
    }
    let cst = secs + 8 * 3600;
    let days = cst.div_euclid(86_400);
    let sod = cst.rem_euclid(86_400);
    let hh = sod / 3600;
    let mm = (sod % 3600) / 60;
    let ss = sod % 60;
    // Howard Hinnant 算法转换 civil date
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);
    Some(format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}"))
}

// ── 轻量安全四则运算解析器（支持 + - * / ( )） ─────────────────────────────

fn eval_expr(expr: &str) -> Option<f64> {
    let mut p = ExprParser {
        bytes: expr.as_bytes(),
        pos: 0,
    };
    let val = p.parse_add()?;
    p.skip_ws();
    if p.pos == p.bytes.len() && val.is_finite() {
        Some(val)
    } else {
        None
    }
}

struct ExprParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> ExprParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn parse_add(&mut self) -> Option<f64> {
        let mut lhs = self.parse_mul()?;
        loop {
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b'+') => {
                    self.pos += 1;
                    lhs += self.parse_mul()?;
                }
                Some(b'-') => {
                    self.pos += 1;
                    lhs -= self.parse_mul()?;
                }
                _ => break,
            }
        }
        Some(lhs)
    }

    fn parse_mul(&mut self) -> Option<f64> {
        let mut lhs = self.parse_unary()?;
        loop {
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b'*') => {
                    self.pos += 1;
                    lhs *= self.parse_unary()?;
                }
                Some(b'/') => {
                    self.pos += 1;
                    let rhs = self.parse_unary()?;
                    if rhs == 0.0 {
                        return None;
                    }
                    lhs /= rhs;
                }
                _ => break,
            }
        }
        Some(lhs)
    }

    fn parse_unary(&mut self) -> Option<f64> {
        self.skip_ws();
        match self.bytes.get(self.pos) {
            Some(b'-') => {
                self.pos += 1;
                Some(-self.parse_unary()?)
            }
            Some(b'+') => {
                self.pos += 1;
                self.parse_unary()
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Option<f64> {
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'(') {
            self.pos += 1;
            let val = self.parse_add()?;
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b')') {
                return None;
            }
            self.pos += 1;
            return Some(val);
        }
        let start = self.pos;
        while self.pos < self.bytes.len()
            && (self.bytes[self.pos].is_ascii_digit() || self.bytes[self.pos] == b'.')
        {
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()?
            .parse::<f64>()
            .ok()
    }
}

fn format_number(val: f64) -> String {
    if (val.fract()).abs() < 1e-10 && val.abs() < 1e15 {
        format!("{}", val.round() as i64)
    } else {
        let s = format!("{val:.8}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}
