//! 主配置（config/config.toml），首次启动自动生成默认文件。

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DockSide {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Auto,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DefaultMode {
    #[default]
    Auto,
    File,
    Web,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FileSortMode {
    #[default]
    MtimeDesc,
    MtimeAsc,
    SizeDesc,
    SizeAsc,
}

impl FileSortMode {
    pub const ALL: [FileSortMode; 4] = [
        FileSortMode::MtimeDesc,
        FileSortMode::MtimeAsc,
        FileSortMode::SizeDesc,
        FileSortMode::SizeAsc,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FileSortMode::MtimeDesc => "修改时间 ↓",
            FileSortMode::MtimeAsc => "修改时间 ↑",
            FileSortMode::SizeDesc => "大小 ↓",
            FileSortMode::SizeAsc => "大小 ↑",
        }
    }

    pub fn menu_label(self) -> &'static str {
        match self {
            FileSortMode::MtimeDesc => "修改时间（新到旧）",
            FileSortMode::MtimeAsc => "修改时间（旧到新）",
            FileSortMode::SizeDesc => "大小（大到小）",
            FileSortMode::SizeAsc => "大小（小到大）",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// 停靠在任务栏左侧还是右侧空白区域
    pub side: DockSide,
    /// 输入框宽度（逻辑像素）
    pub width: f32,
    /// 输入框高度（逻辑像素）
    pub height: f32,
    /// 距离任务栏边缘/邻近区域的额外偏移（逻辑像素）
    pub offset_x: f32,
    /// 垂直方向微调偏移（逻辑像素，正值向下、负值向上）
    pub offset_y: f32,
    /// 主题：auto / light / dark（弹窗与设置页）
    pub theme: ThemeMode,
    /// 输入框独立主题：auto / light / dark（适配 Win10/11 深色任务栏 + 浅色弹窗）
    #[serde(default = "default_theme_mode")]
    pub bar_theme: ThemeMode,
    /// 启用全局唤醒热键
    pub hotkey_alt_space: bool,
    /// 自定义全局唤醒热键（如 "Alt+Space"、"Ctrl+Shift+F"、"Ctrl+Q"）
    #[serde(default = "default_hotkey_text")]
    pub hotkey_text: String,
    /// 可选：Arke 的 AppData 目录（如 "E:\\Programs\\Arke\\AppData"）。
    /// 配置后直接复用该目录下所有 index*.bin（ARKEIDX8/ARKEIDX9），免扫盘秒加载。
    pub arke_data_dir: String,
    /// 文件搜索根目录（留空则自动枚举本地磁盘，仅在未启用 arke_data_dir 时生效）
    pub search_roots: Vec<String>,
    /// 跳过构建目录和包缓存（node_modules、.git、__pycache__、target[旁有Cargo.toml]、bin/obj[旁有.csproj等]）
    /// 目录本身保留可搜（标 FLAG_PRUNED），只不索引其内容
    #[serde(alias = "exclude_dev_dirs")]
    pub skip_build_dirs: bool,
    /// 排除系统目录（Windows、$RECYCLE.BIN 等）
    pub exclude_system_dirs: bool,
    /// 自定义排除目录（目录名或绝对路径前缀）
    pub exclude_dirs: Vec<String>,
    /// 最大返回文件数
    pub max_file_results: usize,
    /// 索引最大文件数上限（0 表示不限制；默认 500 万，避免截断漏盘）
    pub max_index_entries: usize,
    /// 自建索引自动重建周期（小时，0 表示不自动重建，默认 0）
    #[serde(default)]
    pub index_rebuild_interval_hours: u32,
    /// 终端命令（用于 ssh / ping / telnet 等，留空优先 wt.exe 再回退 cmd.exe）
    pub terminal: String,
    /// 默认 SSH 用户名（可选，输入纯 IP 时自动补全）
    pub default_ssh_user: String,
    /// 可选：PuTTY 目录或 putty.exe 路径；配置后 SSH 动作优先使用 PuTTY 连接
    pub putty_path: String,
    /// 文件搜索结果排序方式（持久化在 config.json）
    pub file_sort: FileSortMode,
    /// 最近一次使用的网页搜索引擎标识（BING / BD / GOOG / GH），用于 WEB 搜索结果置顶
    #[serde(default)]
    pub last_web_engine: String,
    /// 启动默认模式（自动识别 / 文件搜索 / 网页搜索）
    pub default_mode: DefaultMode,
    /// 空输入框聚焦时是否自动展开模式选项（默认 false）
    pub expand_on_focus: bool,
    /// 是否隐藏系统托盘图标（默认 true，隐藏不显示）
    #[serde(default = "default_hide_tray_icon")]
    pub hide_tray_icon: bool,
    /// 输入框背景不透明度（0.0–1.0，边框最低保留 0.2，文字保持不透明）
    #[serde(default = "default_bar_opacity")]
    pub bar_opacity: f32,
    /// 自定义输入框边框颜色（如 `#C6CAD3`，留空则跟随主题默认色）
    #[serde(default)]
    pub bar_border_color: String,
    /// 工具快速切换字符（单字符 + 空格切换），键为模式名（如 auto / file / web / qr / base64）
    #[serde(default = "default_mode_shortcuts")]
    pub mode_shortcuts: std::collections::HashMap<String, String>,
}

fn default_theme_mode() -> ThemeMode {
    ThemeMode::Auto
}

fn default_bar_opacity() -> f32 {
    0.50
}

fn default_mode_shortcuts() -> std::collections::HashMap<String, String> {
    let mut m = std::collections::HashMap::new();
    m.insert("auto".to_string(), "0".to_string());
    m.insert("file".to_string(), "1".to_string());
    m.insert("web".to_string(), "2".to_string());
    m.insert("qr".to_string(), "3".to_string());
    m.insert("base64".to_string(), "4".to_string());
    m.insert("translate".to_string(), "5".to_string());
    m
}

fn default_hotkey_text() -> String {
    "Alt+Space".to_string()
}

fn default_hide_tray_icon() -> bool {
    true
}

fn is_windows_11() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Registry::{
            HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
        };
        let subkey: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let value: Vec<u16> = "CurrentBuildNumber"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut buf = [0u16; 32];
        let mut size = (buf.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut _,
                &mut size,
            )
        };
        if status == 0 {
            let len = (size as usize / 2).min(buf.len());
            let s = String::from_utf16_lossy(&buf[..len]);
            let build = s.trim_end_matches('\0').trim().parse::<u32>().unwrap_or(0);
            return build >= 22000;
        }
        false
    }
    #[cfg(not(windows))]
    {
        false
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            // 首次启动按系统版本决定默认停靠侧：Win11(build>=22000) 放左侧，Win10 放右侧
            side: if is_windows_11() {
                DockSide::Left
            } else {
                DockSide::Right
            },
            width: 280.0,
            height: 32.0,
            offset_x: 0.0,
            offset_y: 0.0,
            theme: ThemeMode::Auto,
            bar_theme: if is_windows_11() {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            },
            hotkey_alt_space: true,
            hotkey_text: default_hotkey_text(),
            arke_data_dir: "~\\AppData\\Local\\Arke".to_string(),
            search_roots: Vec::new(),
            skip_build_dirs: true,
            exclude_system_dirs: true,
            exclude_dirs: vec![
                // 示例：用户可自由增删自定义目录名或完整路径
                "AppData\\Local\\Temp".to_string(),
                "AppData\\Roaming\\Microsoft\\Windows\\Recent".to_string(),
            ],
            max_file_results: 100,
            max_index_entries: 0,
            index_rebuild_interval_hours: 0,
            terminal: String::new(),
            default_ssh_user: String::new(),
            putty_path: String::new(),
            file_sort: FileSortMode::default(),
            last_web_engine: String::new(),
            default_mode: DefaultMode::default(),
            expand_on_focus: false,
            hide_tray_icon: true,
            bar_opacity: default_bar_opacity(),
            bar_border_color: String::new(),
            mode_shortcuts: default_mode_shortcuts(),
        }
    }
}

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 展开路径中的 `~`（用户主目录）与 `%ENV%` 环境变量（大小写不敏感）。
pub fn expand_user_path(raw: &str) -> PathBuf {
    let mut s = raw.trim().trim_matches('"').to_string();
    if s.contains('%') {
        let mut out = String::with_capacity(s.len());
        let mut rest = s.as_str();
        while let Some(start) = rest.find('%') {
            out.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            if let Some(end) = after.find('%') {
                let name = &after[..end];
                if !name.is_empty() {
                    let val = std::env::var(name).ok().or_else(|| {
                        let lower = name.to_ascii_lowercase();
                        std::env::vars()
                            .find(|(k, _)| k.to_ascii_lowercase() == lower)
                            .map(|(_, v)| v)
                    });
                    if let Some(v) = val {
                        out.push_str(&v);
                    } else {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                    rest = &after[end + 1..];
                    continue;
                }
            }
            out.push('%');
            rest = after;
        }
        out.push_str(rest);
        s = out;
    }
    if s == "~" || s.starts_with("~/") || s.starts_with("~\\") {
        if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
            let tail = s[1..].trim_start_matches(['/', '\\']);
            return if tail.is_empty() {
                PathBuf::from(home)
            } else {
                PathBuf::from(home).join(tail)
            };
        }
    }
    PathBuf::from(s)
}

pub fn data_dir() -> PathBuf {
    let dir = exe_dir().join("data");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn config_json_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.toml")
}

pub fn rules_path() -> PathBuf {
    data_dir().join("rules.toml")
}

pub fn translate_config_path() -> PathBuf {
    data_dir().join("translate.json")
}

fn default_translate_max_chars() -> usize {
    300
}

/// 独立翻译 API 配置（`data\translate.json`），便于单独分发或替换。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslateConfig {
    /// 单次翻译最大字数（字符数，0 表示不限制，默认 300）
    #[serde(default = "default_translate_max_chars")]
    pub max_chars: usize,
    /// 火山翻译（Volcengine）Access Key ID
    pub volc_access_key: String,
    /// 火山翻译（Volcengine）Secret Access Key
    pub volc_secret_key: String,
    /// 百度翻译（Baidu）APP ID
    pub baidu_app_id: String,
    /// 百度翻译（Baidu）密钥（Secret Key）
    pub baidu_secret_key: String,
    /// 阿里云翻译（Aliyun）AccessKey ID
    pub aliyun_access_key_id: String,
    /// 阿里云翻译（Aliyun）AccessKey Secret
    pub aliyun_access_key_secret: String,
}

impl Default for TranslateConfig {
    fn default() -> Self {
        Self {
            max_chars: default_translate_max_chars(),
            volc_access_key: String::new(),
            volc_secret_key: String::new(),
            baidu_app_id: String::new(),
            baidu_secret_key: String::new(),
            aliyun_access_key_id: String::new(),
            aliyun_access_key_secret: String::new(),
        }
    }
}

impl TranslateConfig {
    pub fn load() -> Self {
        let path = translate_config_path();
        if !path.exists() {
            return Self::default();
        }
        match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                crate::log::warn(format!("解析 translate.json 失败，使用默认空配置: {e}"));
                Self::default()
            }),
            Err(e) => {
                crate::log::warn(format!("读取 translate.json 失败: {e}"));
                Self::default()
            }
        }
    }

    pub fn save(&self) {
        let path = translate_config_path();
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, text);
        }
    }
}

impl AppConfig {
    /// 优先级：data\config.json > data\config.toml > 默认配置
    pub fn load() -> Self {
        let json_path = config_json_path();
        if json_path.exists() {
            match fs::read_to_string(&json_path) {
                Ok(text) => {
                    return serde_json::from_str(&text).unwrap_or_else(|e| {
                        crate::log::warn(format!("解析 config.json 失败，回退 config.toml/默认: {e}"));
                        Self::load_toml_or_default()
                    });
                }
                Err(e) => {
                    crate::log::warn(format!("读取 config.json 失败: {e}"));
                }
            }
        }
        Self::load_toml_or_default()
    }

    fn load_toml_or_default() -> Self {
        let path = config_path();
        if !path.exists() {
            let cfg = Self::default();
            if let Ok(text) = toml::to_string_pretty(&cfg) {
                let _ = fs::write(&path, text);
            }
            return cfg;
        }
        match fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).unwrap_or_else(|e| {
                crate::log::warn(format!("解析 config.toml 失败，使用默认配置: {e}"));
                Self::default()
            }),
            Err(e) => {
                crate::log::warn(format!("读取 config.toml 失败: {e}"));
                Self::default()
            }
        }
    }

    /// 保存至高优先级 data\config.json（设置界面与右键切换统一写入）。
    pub fn save(&self) {
        let path = config_json_path();
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, text);
        }
    }
}
