//! 独立进程原生 CPUI 设置窗口（`oneinput.exe --settings`）。
//! 设计亮点：
//! - 主进程（任务栏常驻输入框）完全不启动 winit / 隐藏设置窗，常驻内存压到极致（< 15 MB）
//! - 点「设置...」时派生 `oneinput.exe --settings` 子进程，设置窗口运行在子进程主线程（绝无 winit panic），
//!   关闭即彻底释放 100% 内存
//! - 视觉样式参考 TaskMan/src/views/settings.rs（分组圆角卡片 + 左标题说明 / 右控件行）
//! - 配置保存至高优先级 `data\config.json`，并通过 FindWindowW + PostMessageW 即时通知主输入框重载。

use cpui::{App, Appearance, Bitmap, Color, Locale, Options, Theme, Ui};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_USER};

use crate::actions::{
    GITHUB_REPO_URL, check_update_with_dialog, is_autostart_enabled, set_autostart_enabled,
    shell_open,
};
use crate::config::{AppConfig, DefaultMode, DockSide, ThemeMode, TranslateConfig, data_dir};

pub const WM_CONFIG_RELOAD: u32 = WM_USER + 15;
pub const WM_REBUILD_INDEX_REQ: u32 = WM_USER + 16;
pub const WM_CLEAR_INDEX_REQ: u32 = WM_USER + 17;

const APP_ICON_PNG: &[u8] = include_bytes!("../icons/app-64.png");

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn settings_pids() -> &'static std::sync::Mutex<Vec<u32>> {
    static PIDS: std::sync::OnceLock<std::sync::Mutex<Vec<u32>>> = std::sync::OnceLock::new();
    PIDS.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

fn settings_pid_file() -> std::path::PathBuf {
    data_dir().join("settings.pid")
}

fn record_settings_pid(pid: u32) {
    if pid == 0 {
        return;
    }
    if let Ok(mut list) = settings_pids().lock() {
        if !list.contains(&pid) {
            list.push(pid);
        }
    }
    let path = settings_pid_file();
    let mut pids: Vec<u32> = std::fs::read_to_string(&path)
        .map(|s| s.lines().filter_map(|l| l.trim().parse().ok()).collect())
        .unwrap_or_default();
    if !pids.contains(&pid) {
        pids.push(pid);
        let text = pids
            .iter()
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let _ = std::fs::write(&path, text);
    }
}

fn remove_settings_pid(pid: u32) {
    if let Ok(mut list) = settings_pids().lock() {
        list.retain(|&p| p != pid);
    }
    let path = settings_pid_file();
    if let Ok(s) = std::fs::read_to_string(&path) {
        let remain: Vec<String> = s
            .lines()
            .filter_map(|l| l.trim().parse::<u32>().ok())
            .filter(|&p| p != pid)
            .map(|p| p.to_string())
            .collect();
        if remain.is_empty() {
            let _ = std::fs::remove_file(&path);
        } else {
            let _ = std::fs::write(&path, remain.join("\n"));
        }
    }
}

/// 由主进程调用：若已有设置窗口则激活前置，否则启动独立 `--settings` 子进程。
pub fn open_settings_window(_cfg: AppConfig, _notify_hwnd: isize) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SW_RESTORE, SetForegroundWindow, ShowWindow};
        let existing = FindWindowW(std::ptr::null(), wide("OneInput 设置").as_ptr());
        if !existing.is_null() {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
            return;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Ok(child) = std::process::Command::new(exe).arg("--settings").spawn() {
            record_settings_pid(child.id());
        }
    }
}

/// 主进程退出时调用：一并结束所有 `--settings` 子进程（含历史遗留 PID），避免进程残留。
pub fn close_settings_window() {
    let self_pid = std::process::id();
    let mut pids: Vec<u32> = settings_pids()
        .lock()
        .map(|mut list| std::mem::take(&mut *list))
        .unwrap_or_default();
    let path = settings_pid_file();
    if let Ok(s) = std::fs::read_to_string(&path) {
        for line in s.lines() {
            if let Ok(p) = line.trim().parse::<u32>() {
                if !pids.contains(&p) {
                    pids.push(p);
                }
            }
        }
    }
    let _ = std::fs::remove_file(&path);

    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_TERMINATE, TerminateProcess,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE;
        for pid in pids {
            if pid == 0 || pid == self_pid {
                continue;
            }
            let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !handle.is_null() {
                TerminateProcess(handle, 0);
                CloseHandle(handle);
            }
        }
        // 兜底：若存在上一次运行遗留的「OneInput 设置」窗口，也发送 WM_CLOSE 关闭
        let leftover = FindWindowW(std::ptr::null(), wide("OneInput 设置").as_ptr());
        if !leftover.is_null() {
            PostMessageW(leftover, WM_CLOSE, 0, 0);
        }
    }
}

fn find_bar_hwnd() -> HWND {
    unsafe { FindWindowW(wide("OneInputBarWnd").as_ptr(), std::ptr::null()) }
}

pub fn run_settings_process() {
    let self_pid = std::process::id();
    record_settings_pid(self_pid);
    let cfg = AppConfig::load();
    let appearance = match cfg.theme {
        ThemeMode::Auto => Appearance::System,
        ThemeMode::Light => Appearance::Light,
        ThemeMode::Dark => Appearance::Dark,
    };
    let mut options = Options::new("OneInput 设置")
        .size(600.0, 620.0)
        .min_size(520.0, 480.0)
        .centered()
        .appearance(appearance)
        .themes(light_theme(), dark_theme())
        .locale(Locale::zh_cn())
        .app_id("io.oneinput.settings");
    if let Ok(bmp) = Bitmap::from_png(APP_ICON_PNG) {
        options = options.icon(bmp);
    }
    let _ = cpui::run(options, SettingsApp::new(cfg));
    remove_settings_pid(self_pid);
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        TerminateProcess(GetCurrentProcess(), 0);
    }
}

#[derive(Clone, Copy)]
struct Pal {
    canvas_bg: Color,
    card_bg: Color,
    card_border: Color,
    divider: Color,
    text_primary: Color,
    text_muted: Color,
}

fn pal_for(dark: bool) -> Pal {
    if dark {
        Pal {
            canvas_bg: Color::hex(0x141416),
            card_bg: Color::hex(0x1E1E22),
            card_border: Color::hex(0xFFFFFF).alpha(0.10),
            divider: Color::hex(0xFFFFFF).alpha(0.08),
            text_primary: Color::hex(0xF5F5F7),
            text_muted: Color::hex(0x98989F),
        }
    } else {
        Pal {
            canvas_bg: Color::hex(0xF5F5F7),
            card_bg: Color::hex(0xFFFFFF),
            card_border: Color::hex(0x000000).alpha(0.08),
            divider: Color::hex(0x000000).alpha(0.07),
            text_primary: Color::hex(0x1D1D1F),
            text_muted: Color::hex(0x6E6E73),
        }
    }
}

fn light_theme() -> Theme {
    Theme {
        accent: Color::hex(0x007AFF),
        radius_sm: 6.0,
        radius: 8.0,
        radius_lg: 12.0,
        motion: 0.0,
        ..Theme::light()
    }
}

fn dark_theme() -> Theme {
    Theme {
        accent: Color::hex(0x0A84FF),
        radius_sm: 6.0,
        radius: 8.0,
        radius_lg: 12.0,
        motion: 0.0,
        ..Theme::dark()
    }
}

fn inspect_arke_dir(raw: &str) -> (u8, String) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (
            0,
            "留空则使用本地自建 data\\index.bin（Arke 默认在 ~\\AppData\\Local\\Arke）".to_string(),
        );
    }
    let dir = crate::config::expand_user_path(trimmed);
    if !dir.is_dir() {
        return (2, "目录不存在，请检查路径是否正确".to_string());
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (2, "无法读取该目录（权限不足或路径异常）".to_string());
    };
    let mut bins = 0usize;
    let mut deltas = 0usize;
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name.starts_with("index") && name.ends_with(".bin") {
            bins += 1;
        } else if name.starts_with("index") && name.ends_with(".delta") {
            deltas += 1;
        }
    }
    if bins == 0 {
        (2, "目录存在，但未找到 index*.bin 索引文件".to_string())
    } else if deltas > 0 {
        (1, format!("有效：识别到 {bins} 个主索引（.bin），{deltas} 个增量（.delta）"))
    } else {
        (1, format!("有效：识别到 {bins} 个主索引（.bin）"))
    }
}

fn read_index_status_summary() -> (String, String) {
    let status_path = data_dir().join("index_status.json");
    if let Ok(text) = std::fs::read_to_string(&status_path) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            let st = v
                .get("status")
                .and_then(|x| x.as_str())
                .unwrap_or("未知")
                .to_string();
            let source = v
                .get("source")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let entries = v.get("entries").and_then(|x| x.as_u64()).unwrap_or(0);
            let bytes = v.get("bytes").and_then(|x| x.as_u64()).unwrap_or(0);
            let pruned = v.get("pruned_dirs").and_then(|x| x.as_u64()).unwrap_or(0);
            let elapsed_ms = v.get("elapsed_ms").and_then(|x| x.as_u64()).unwrap_or(0);
            let updated_at = v.get("updated_at").and_then(|x| x.as_i64()).unwrap_or(0);
            let mb = bytes as f64 / (1024.0 * 1024.0);
            let ts = format_unix_cst_short(updated_at);
            let dur = if elapsed_ms >= 1000 {
                format!("{:.2}s", elapsed_ms as f64 / 1000.0)
            } else if elapsed_ms > 0 {
                format!("{elapsed_ms}ms")
            } else {
                String::new()
            };
            let detail = if st == "索引中" {
                "正在后台扫描构建 data\\index.bin...".to_string()
            } else if entries > 0 {
                let mut parts = Vec::new();
                if !source.is_empty() {
                    parts.push(format!("来源：{source}"));
                }
                parts.push(format!("{entries} 项"));
                parts.push(format!("{mb:.1} MB"));
                if !dur.is_empty() {
                    parts.push(format!("耗时 {dur}"));
                }
                if pruned > 0 {
                    parts.push(format!("剪枝 {pruned} 目录"));
                }
                parts.push(ts);
                parts.join(" · ")
            } else {
                "暂无索引文件".to_string()
            };
            return (st, detail);
        }
    }
    let bin = data_dir().join("index.bin");
    if let Ok(meta) = std::fs::metadata(&bin) {
        let mb = meta.len() as f64 / (1024.0 * 1024.0);
        let ts = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| format_unix_cst_short(d.as_secs() as i64))
            .unwrap_or_default();
        return ("索引完成".to_string(), format!("{mb:.1} MB · {ts}"));
    }
    ("未建索引".to_string(), "暂无索引文件".to_string())
}

fn format_unix_cst_short(secs: i64) -> String {
    if secs <= 0 {
        return String::new();
    }
    let cst = secs + 8 * 3600;
    let days = cst.div_euclid(86_400);
    let sod = cst.rem_euclid(86_400);
    let hh = sod / 3600;
    let mm = (sod % 3600) / 60;
    let ss = sod % 60;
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
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}")
}

fn available_drives() -> Vec<String> {
    let mut drives = Vec::new();
    for letter in b'C'..=b'Z' {
        let s = format!("{}:\\", letter as char);
        if std::path::Path::new(&s).exists() {
            drives.push(s);
        }
    }
    drives
}

struct SettingsApp {
    cfg: AppConfig,
    tr_cfg: TranslateConfig,
    tr_max_chars_text: String,
    all_drives: Vec<String>,
    selected_drives: Vec<String>,
    last_preview_at: Option<std::time::Instant>,
    opacity_text: String,
    border_color_text: String,
    shortcut_inputs: Vec<(String, String, String)>,
    max_entries_text: String,
    max_results_text: String,
    rebuild_interval_text: String,
    exclude_dirs_text: String,
    autostart: bool,
    status: String,
}

impl SettingsApp {
    fn new(cfg: AppConfig) -> Self {
        let all_drives = available_drives();
        let tr_cfg = TranslateConfig::load();
        let selected_drives = if cfg.search_roots.is_empty() {
            all_drives.clone()
        } else {
            cfg.search_roots.clone()
        };
        Self {
            last_preview_at: None,
            opacity_text: format!("{:.2}", cfg.bar_opacity),
            border_color_text: cfg.bar_border_color.clone(),
            shortcut_inputs: [
                ("auto", "自动识别"),
                ("file", "文件搜索"),
                ("web", "网页搜索"),
                ("qr", "二维码"),
                ("base64", "Base64"),
                ("ping", "Ping"),
                ("ssh", "SSH"),
                ("rdp", "RDP"),
                ("tcp", "TCP"),
                ("calc", "计算器"),
                ("hash", "哈希"),
                ("translate", "翻译"),
            ]
            .into_iter()
            .map(|(k, label)| {
                let val = cfg.mode_shortcuts.get(k).cloned().unwrap_or_default();
                (k.to_string(), label.to_string(), val)
            })
            .collect(),
            max_entries_text: format!("{}", cfg.max_index_entries),
            max_results_text: format!("{}", cfg.max_file_results),
            rebuild_interval_text: format!("{}", cfg.index_rebuild_interval_hours),
            exclude_dirs_text: cfg.exclude_dirs.join("\n"),
            autostart: is_autostart_enabled(),
            all_drives,
            selected_drives,
            cfg,
            tr_max_chars_text: format!("{}", tr_cfg.max_chars),
            tr_cfg,
            status: "保存至 data\\config.json（翻译密钥保存至 data\\translate.json）".to_string(),
        }
    }

    fn preview_geometry_now(&mut self) {
        let now = std::time::Instant::now();
        if let Some(prev) = self.last_preview_at {
            if now.duration_since(prev).as_millis() < 35 {
                return;
            }
        }
        self.last_preview_at = Some(now);
        self.cfg.width = self.cfg.width.round().clamp(160.0, 800.0);
        self.cfg.height = self.cfg.height.round().clamp(24.0, 48.0);
        self.cfg.offset_x = self.cfg.offset_x.round().clamp(-400.0, 1200.0);
        self.cfg.offset_y = self.cfg.offset_y.round().clamp(-100.0, 100.0);
        self.cfg.save();
        let hwnd = find_bar_hwnd();
        if !hwnd.is_null() {
            unsafe {
                PostMessageW(hwnd, WM_CONFIG_RELOAD, 0, 0);
            }
        }
    }

    fn save_and_notify(&mut self) {
        self.cfg.width = self.cfg.width.round().clamp(160.0, 800.0);
        self.cfg.height = self.cfg.height.round().clamp(24.0, 48.0);
        self.cfg.offset_x = self.cfg.offset_x.round().clamp(-400.0, 1200.0);
        self.cfg.offset_y = self.cfg.offset_y.round().clamp(-100.0, 100.0);
        if let Ok(v) = self.opacity_text.trim().parse::<f32>() {
            let norm = if v > 1.0 && v <= 100.0 { v / 100.0 } else { v };
            self.cfg.bar_opacity = norm.clamp(0.0, 1.0);
            self.opacity_text = format!("{:.2}", self.cfg.bar_opacity);
        }
        let raw_bc = self.border_color_text.trim();
        if raw_bc.is_empty() {
            self.cfg.bar_border_color.clear();
            self.border_color_text.clear();
        } else if let Some(rgb) = crate::theme::parse_hex_rgb(raw_bc) {
            let norm = format!("#{rgb:06X}");
            self.cfg.bar_border_color = norm.clone();
            self.border_color_text = norm;
        }
        let mut new_shortcuts = std::collections::HashMap::new();
        for (k, _label, val) in &mut self.shortcut_inputs {
            if let Some(ch) = val.trim().chars().next() {
                let s = ch.to_lowercase().to_string();
                *val = s.clone();
                new_shortcuts.insert(k.clone(), s);
            } else {
                val.clear();
            }
        }
        self.cfg.mode_shortcuts = new_shortcuts;
        if let Ok(v) = self.max_entries_text.trim().parse::<usize>() {
            self.cfg.max_index_entries = v;
        }
        if let Ok(v) = self.max_results_text.trim().parse::<usize>() {
            self.cfg.max_file_results = v.clamp(10, 2000);
            self.max_results_text = format!("{}", self.cfg.max_file_results);
        }
        let ri = self.rebuild_interval_text.trim();
        if ri.is_empty() {
            self.cfg.index_rebuild_interval_hours = 0;
            self.rebuild_interval_text = "0".to_string();
        } else if let Ok(v) = ri.parse::<u32>() {
            self.cfg.index_rebuild_interval_hours = v.min(720);
            self.rebuild_interval_text = format!("{}", self.cfg.index_rebuild_interval_hours);
        }
        if self.selected_drives.len() == self.all_drives.len() || self.selected_drives.is_empty() {
            self.cfg.search_roots.clear();
        } else {
            self.cfg.search_roots = self.selected_drives.clone();
        }
        self.cfg.exclude_dirs = self
            .exclude_dirs_text
            .split([',', ';', '\n'])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if let Ok(v) = self.tr_max_chars_text.trim().parse::<usize>() {
            self.tr_cfg.max_chars = v.min(5000);
            self.tr_max_chars_text = format!("{}", self.tr_cfg.max_chars);
        }
        self.cfg.save();
        self.tr_cfg.save();
        let hwnd = find_bar_hwnd();
        if !hwnd.is_null() {
            unsafe {
                PostMessageW(hwnd, WM_CONFIG_RELOAD, 0, 0);
            }
            self.status = "已保存并实时生效".to_string();
        } else {
            self.status = "已保存至 data\\config.json".to_string();
        }
    }
}

fn section_card(ui: &mut Ui<'_>, pal: Pal, title: &str, body: impl FnOnce(&mut Ui<'_>)) {
    ui.column()
        .w_fill()
        .p(16)
        .gap(12)
        .rounded(12.0)
        .bg(pal.card_bg)
        .border(1.0, pal.card_border)
        .children(|ui| {
            ui.text(title)
                .text_size(13)
                .font_bold()
                .text_color(pal.text_primary);
            body(ui);
        });
}

fn row_item(
    ui: &mut Ui<'_>,
    pal: Pal,
    title: &str,
    desc: &str,
    right: impl FnOnce(&mut Ui<'_>),
) {
    ui.row()
        .w_fill()
        .items_center()
        .gap(12)
        .children(|ui| {
            ui.column().w_fill().gap(2).children(|ui| {
                ui.text(title).text_size(13).text_color(pal.text_primary);
                if !desc.is_empty() {
                    ui.text(desc).text_size(12).text_color(pal.text_muted);
                }
            });
            ui.row().gap(6).items_center().children(right);
        });
}

impl App for SettingsApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let dark = matches!(self.cfg.theme, ThemeMode::Dark);
        let pal = pal_for(dark);

        ui.column()
            .w_fill()
            .h_fill()
            .bg(pal.canvas_bg)
            .children(|ui| {
                ui.scroll()
                    .w_fill()
                    .h_fill()
                    .p(20)
                    .children(|ui| {
                        ui.column().w_fill().gap(14).children(|ui| {
                    // 1. 外观与停靠
                    section_card(ui, pal, "外观与停靠", |ui| {
                        row_item(ui, pal, "停靠位置", "", |ui| {
                            for (side, label) in [
                                (DockSide::Left, "左侧"),
                                (DockSide::Right, "右侧"),
                            ] {
                                if self.cfg.side == side {
                                    if ui.button(label).primary().small().clicked() {
                                        self.cfg.side = side;
                                    }
                                } else if ui.button(label).ghost().small().clicked() {
                                    self.cfg.side = side;
                                }
                            }
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "界面主题", "", |ui| {
                            for (mode, label) in [
                                (ThemeMode::Auto, "跟随系统"),
                                (ThemeMode::Light, "浅色"),
                                (ThemeMode::Dark, "深色"),
                            ] {
                                if self.cfg.theme == mode {
                                    if ui.button(label).primary().small().clicked() {
                                        self.cfg.theme = mode;
                                    }
                                } else if ui.button(label).ghost().small().clicked() {
                                    self.cfg.theme = mode;
                                }
                            }
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        ui.column().w_fill().gap(8.0).children(|ui| {
                            ui.row().w_fill().items_center().justify_between().children(|ui| {
                                ui.text("输入框尺寸与位置")
                                    .text_size(13)
                                    .text_color(pal.text_primary);
                                ui.text("拖动滑块实时预览")
                                    .text_size(11.5)
                                    .text_color(pal.text_muted);
                            });

                            let mut changed = false;
                            let specs: [(&str, f32, f32, &mut f32); 4] = [
                                ("宽度", 160.0, 800.0, &mut self.cfg.width),
                                ("高度", 24.0, 48.0, &mut self.cfg.height),
                                ("X 偏移", -400.0, 1200.0, &mut self.cfg.offset_x),
                                ("Y 偏移", -100.0, 100.0, &mut self.cfg.offset_y),
                            ];
                            for (label, min, max, val) in specs {
                                ui.row().w_fill().items_center().gap(10.0).children(|ui| {
                                    ui.row().w(48.0).children(|ui| {
                                        ui.text(label)
                                            .text_size(12.0)
                                            .text_color(pal.text_muted);
                                    });
                                    ui.row().w_fill().children(|ui| {
                                        if ui.slider(val, min..=max).step(1.0).changed() {
                                            *val = val.round();
                                            changed = true;
                                        }
                                    });
                                    ui.row().w(56.0).justify_end().children(|ui| {
                                        ui.text(format!("{} px", val.round() as i32))
                                            .text_size(12.0)
                                            .text_color(pal.text_primary);
                                    });
                                });
                            }
                            if changed {
                                self.preview_geometry_now();
                            }
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "全局唤醒快捷键", "例如 Alt+Space / Ctrl+Space / Ctrl+Q", |ui| {
                            ui.row().w(120.0).children(|ui| {
                                ui.text_input(&mut self.cfg.hotkey_text)
                                    .placeholder("Alt+Space");
                            });
                            ui.switch(&mut self.cfg.hotkey_alt_space, "");
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        let mut autostart_val = self.autostart;
                        row_item(ui, pal, "开机自启", "随 Windows 登录自动启动", |ui| {
                            ui.switch(&mut autostart_val, "");
                        });
                        if autostart_val != self.autostart {
                            match set_autostart_enabled(autostart_val) {
                                Ok(()) => {
                                    self.autostart = is_autostart_enabled();
                                    self.status = if self.autostart {
                                        "已开启开机自启".to_string()
                                    } else {
                                        "已关闭开机自启".to_string()
                                    };
                                }
                                Err(e) => {
                                    self.autostart = is_autostart_enabled();
                                    self.status = e;
                                }
                            }
                        }

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(
                            ui,
                            pal,
                            "隐藏托盘图标",
                            "默认开启，隐藏系统托盘图标（右键输入框仍可打开菜单）",
                            |ui| {
                                ui.switch(&mut self.cfg.hide_tray_icon, "");
                            },
                        );

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "自动模式优先", "启动始终为「自动」，通用关键词优先", |ui| {
                            let is_web = self.cfg.default_mode == DefaultMode::Web;
                            for (m, label, active) in [
                                (DefaultMode::File, "文件", !is_web),
                                (DefaultMode::Web, "网页", is_web),
                            ] {
                                if active {
                                    if ui.button(label).primary().small().clicked() {
                                        self.cfg.default_mode = m;
                                    }
                                } else if ui.button(label).outline().small().clicked() {
                                    self.cfg.default_mode = m;
                                }
                            }
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "输入框主题", "可独立适配深/浅色任务栏", |ui| {
                            for (mode, label) in [
                                (ThemeMode::Auto, "跟随系统"),
                                (ThemeMode::Light, "浅色"),
                                (ThemeMode::Dark, "深色"),
                            ] {
                                if self.cfg.bar_theme == mode {
                                    if ui.button(label).primary().small().clicked() {
                                        self.cfg.bar_theme = mode;
                                    }
                                } else if ui.button(label).outline().small().clicked() {
                                    self.cfg.bar_theme = mode;
                                }
                            }
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "输入框背景不透明度", "0.0–1.0（边框最低 0.2，文字不透明）", |ui| {
                            ui.row().w(80.0).children(|ui| {
                                ui.text_input(&mut self.opacity_text).placeholder("0.50");
                            });
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "输入框边框颜色", "留空跟随主题（浅色默认 #C6CAD3）", |ui| {
                            ui.row().gap(6.0).center().children(|ui| {
                                let preview = crate::theme::parse_hex_rgb(&self.border_color_text)
                                    .map(cpui::Color::hex)
                                    .unwrap_or_else(|| cpui::Color::hex(0xC6CAD3));
                                ui.row()
                                    .w(18.0)
                                    .h(18.0)
                                    .rounded(4.0)
                                    .bg(preview)
                                    .border(1.0, pal.divider);
                                ui.row().w(96.0).children(|ui| {
                                    ui.text_input(&mut self.border_color_text).placeholder("#C6CAD3");
                                });
                            });
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "聚焦时自动展开", "空输入框聚焦时展开模式选项", |ui| {
                            ui.switch(&mut self.cfg.expand_on_focus, "");
                        });
                    });

                    // 1.5 工具快速切换字符（单字符 + 空格）
                    section_card(ui, pal, "工具快捷字符（输入单字符 + 空格直接切换）", |ui| {
                        let len = self.shortcut_inputs.len();
                        let mut i = 0;
                        while i < len {
                            ui.row().w_fill().gap(16.0).children(|ui| {
                                for j in 0..2 {
                                    let idx = i + j;
                                    if idx < len {
                                        let label = self.shortcut_inputs[idx].1.clone();
                                        ui.row().w_fill().items_center().justify_between().children(|ui| {
                                            ui.text(label)
                                                .text_size(12.5)
                                                .text_color(pal.text_primary);
                                            ui.row().w(46.0).children(|ui| {
                                                ui.text_input(&mut self.shortcut_inputs[idx].2)
                                                    .placeholder("无");
                                            });
                                        });
                                    } else {
                                        ui.row().w_fill();
                                    }
                                }
                            });
                            i += 2;
                        }
                    });

                    // 2. 文件索引
                    section_card(ui, pal, "文件索引（ARKEIDX8 + mmap）", |ui| {
                        let (idx_state, idx_detail) = read_index_status_summary();
                        row_item(ui, pal, &format!("当前状态：{idx_state}"), &idx_detail, |ui| {
                            if ui.button("刷新").ghost().small().clicked() {}
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "跳过构建目录", "node_modules / .git / target / bin / obj", |ui| {
                            ui.switch(&mut self.cfg.skip_build_dirs, "");
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "排除系统目录", "Windows / WinSxS / Prefetch", |ui| {
                            ui.switch(&mut self.cfg.exclude_system_dirs, "");
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "索引上限", "0 表示不限制（建库时生效）", |ui| {
                            ui.row().w(110.0).children(|ui| {
                                ui.text_input(&mut self.max_entries_text)
                                    .placeholder("0");
                            });
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "结果最大展示数", "默认 100（范围 10–2000）", |ui| {
                            ui.row().w(110.0).children(|ui| {
                                ui.text_input(&mut self.max_results_text)
                                    .placeholder("100");
                            });
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "自动重建周期（小时）", "仅自建索引生效，0 表示不自动重建", |ui| {
                            ui.row().w(110.0).children(|ui| {
                                ui.text_input(&mut self.rebuild_interval_text)
                                    .placeholder("0");
                            });
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        ui.column().w_fill().gap(4).children(|ui| {
                            ui.text("Arke 数据目录（可选，填后直接复用 index*.bin）")
                                .text_size(13)
                                .text_color(pal.text_primary);
                            ui.text_input(&mut self.cfg.arke_data_dir)
                                .placeholder(r"例如 ~\AppData\Local\Arke");
                            let (level, hint) = inspect_arke_dir(&self.cfg.arke_data_dir);
                            let hint_color = match level {
                                1 => Color::hex(0x28CD41),
                                2 => Color::hex(0xFF453A),
                                _ => pal.text_muted,
                            };
                            ui.text(hint).text_size(11.5).text_color(hint_color);
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "索引盘符", "点击选中或取消", |ui| {
                            let drives = self.all_drives.clone();
                            for d in drives {
                                let selected = self.selected_drives.iter().any(|x| x.eq_ignore_ascii_case(&d));
                                let short = d.trim_end_matches('\\');
                                let clicked = if selected {
                                    ui.button(short).primary().small().clicked()
                                } else {
                                    ui.button(short).ghost().small().clicked()
                                };
                                if clicked {
                                    if selected {
                                        self.selected_drives.retain(|x| !x.eq_ignore_ascii_case(&d));
                                    } else {
                                        self.selected_drives.push(d);
                                        self.selected_drives.sort();
                                    }
                                }
                            }
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        ui.column().w_fill().gap(4).children(|ui| {
                            ui.text("自定义排除目录（一行一个，也兼容逗号/分号分隔）")
                                .text_size(13)
                                .text_color(pal.text_primary);
                            ui.text_input(&mut self.exclude_dirs_text)
                                .multiline(4)
                                .placeholder("AppData\\Local\\Temp\nD:\\Cache");
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "索引操作", "data\\index.bin", |ui| {
                            if ui.button("重建索引").primary().small().clicked() {
                                self.save_and_notify();
                                let hwnd = find_bar_hwnd();
                                if !hwnd.is_null() {
                                    unsafe {
                                        PostMessageW(hwnd, WM_REBUILD_INDEX_REQ, 0, 0);
                                    }
                                    self.status = "已触发后台重建 data\\index.bin".to_string();
                                }
                            }
                            if ui.button("删除索引").ghost().small().clicked() {
                                let hwnd = find_bar_hwnd();
                                if !hwnd.is_null() {
                                    unsafe {
                                        PostMessageW(hwnd, WM_CLEAR_INDEX_REQ, 0, 0);
                                    }
                                    self.status = "已删除本地 data\\index.bin".to_string();
                                } else {
                                    let p = data_dir().join("index.bin");
                                    let _ = std::fs::remove_file(p);
                                    self.status = "已删除 data\\index.bin".to_string();
                                }
                            }
                        });
                    });

                    // 3. 网络默认
                    section_card(ui, pal, "网络动作", |ui| {
                        row_item(ui, pal, "默认 SSH 用户名", "输入纯 IP 时自动补全", |ui| {
                            ui.row().w(140.0).children(|ui| {
                                ui.text_input(&mut self.cfg.default_ssh_user)
                                    .placeholder("root");
                            });
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        ui.column().w_fill().gap(4).children(|ui| {
                            ui.text("PuTTY 目录（配置后 SSH 自动使用 PuTTY 连接）")
                                .text_size(13)
                                .text_color(pal.text_primary);
                            ui.text_input(&mut self.cfg.putty_path)
                                .placeholder(r"例如 D:\Tools\PuTTY 或 D:\Tools\PuTTY\putty.exe");
                        });
                    });

                    // 3.5 翻译 API（可选，独立保存至 data\translate.json）
                    section_card(ui, pal, "翻译 API（data\\translate.json，留空仅使用免 Key 翻译）", |ui| {
                        row_item(ui, pal, "单次翻译字数上限", "默认 300 字（0 表示不限制，范围 0–5000）", |ui| {
                            ui.row().w(96.0).children(|ui| {
                                ui.text_input(&mut self.tr_max_chars_text)
                                    .placeholder("300");
                            });
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        ui.column().w_fill().gap(4).children(|ui| {
                            ui.text("火山翻译（Volcengine）")
                                .text_size(13)
                                .text_color(pal.text_primary);
                            ui.text("docs.volcengine.com/docs/machine-translation/text-translation-api")
                                .text_size(11.5)
                                .text_color(pal.text_muted);
                            ui.row().w_fill().gap(8).children(|ui| {
                                ui.row().w_fill().children(|ui| {
                                    ui.text_input(&mut self.tr_cfg.volc_access_key)
                                        .placeholder("Access Key ID (AK)");
                                });
                                ui.row().w_fill().children(|ui| {
                                    ui.text_input(&mut self.tr_cfg.volc_secret_key)
                                        .placeholder("Secret Access Key (SK)");
                                });
                            });
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        ui.column().w_fill().gap(4).children(|ui| {
                            ui.text("百度翻译（通用文本翻译）")
                                .text_size(13)
                                .text_color(pal.text_primary);
                            ui.text("fanyi-api.baidu.com/product/113")
                                .text_size(11.5)
                                .text_color(pal.text_muted);
                            ui.row().w_fill().gap(8).children(|ui| {
                                ui.row().w_fill().children(|ui| {
                                    ui.text_input(&mut self.tr_cfg.baidu_app_id)
                                        .placeholder("APP ID");
                                });
                                ui.row().w_fill().children(|ui| {
                                    ui.text_input(&mut self.tr_cfg.baidu_secret_key)
                                        .placeholder("密钥 (Secret Key)");
                                });
                            });
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        ui.column().w_fill().gap(4).children(|ui| {
                            ui.text("阿里云翻译（机器翻译通用版）")
                                .text_size(13)
                                .text_color(pal.text_primary);
                            ui.text("mt.aliyuncs.com · TranslateGeneral")
                                .text_size(11.5)
                                .text_color(pal.text_muted);
                            ui.row().w_fill().gap(8).children(|ui| {
                                ui.row().w_fill().children(|ui| {
                                    ui.text_input(&mut self.tr_cfg.aliyun_access_key_id)
                                        .placeholder("AccessKey ID");
                                });
                                ui.row().w_fill().children(|ui| {
                                    ui.text_input(&mut self.tr_cfg.aliyun_access_key_secret)
                                        .placeholder("AccessKey Secret");
                                });
                            });
                        });
                    });

                    // 4. 关于与更新
                    section_card(ui, pal, "关于与更新", |ui| {
                        row_item(
                            ui,
                            pal,
                            &format!("OneInput v{}", env!("CARGO_PKG_VERSION")),
                            "github.com/dhjz/oneinput",
                            |ui| {
                                if ui.button("检查更新").primary().small().clicked() {
                                    self.status = "正在检查 GitHub 更新...".to_string();
                                    check_update_with_dialog();
                                }
                                if ui.button("GitHub").ghost().small().clicked() {
                                    shell_open(GITHUB_REPO_URL);
                                }
                            },
                        );
                    });
                });
            });

                // 固定底部操作栏
                ui.row().w_fill().h(1).bg(pal.divider);
                ui.row()
                    .w_fill()
                    .bg(pal.card_bg)
                    .px(20)
                    .py(12)
                    .items_center()
                    .gap(8)
                    .children(|ui| {
                        if ui.button("保存并生效").primary().clicked() {
                            self.save_and_notify();
                        }
                        if ui.button("打开 data 目录").ghost().clicked() {
                            shell_open(&data_dir().to_string_lossy());
                        }
                        ui.column().w_fill();
                        ui.text(self.status.clone())
                            .text_size(12)
                            .text_color(pal.text_muted);
                    });
            });
    }
}
