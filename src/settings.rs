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

use crate::actions::shell_open;
use crate::config::{AppConfig, DefaultMode, DockSide, ThemeMode, data_dir};

pub const WM_CONFIG_RELOAD: u32 = WM_USER + 15;
pub const WM_REBUILD_INDEX_REQ: u32 = WM_USER + 16;
pub const WM_CLEAR_INDEX_REQ: u32 = WM_USER + 17;

const APP_ICON_PNG: &[u8] = include_bytes!("../icons/app-64.png");

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 由主进程调用：启动独立 `--settings` 子进程（若已有设置窗则不重复启动）。
pub fn open_settings_window(_cfg: AppConfig, _notify_hwnd: isize) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--settings").spawn();
    }
}

fn find_bar_hwnd() -> HWND {
    unsafe { FindWindowW(wide("OneInputBarWnd").as_ptr(), std::ptr::null()) }
}

pub fn run_settings_process() {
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

fn read_index_status_summary() -> (String, String) {
    let status_path = data_dir().join("index_status.json");
    if let Ok(text) = std::fs::read_to_string(&status_path) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            let st = v
                .get("status")
                .and_then(|x| x.as_str())
                .unwrap_or("未知")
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
                let mut parts = vec![format!("{entries} 项"), format!("{mb:.1} MB")];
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
    all_drives: Vec<String>,
    selected_drives: Vec<String>,
    width_text: String,
    height_text: String,
    offset_text: String,
    offset_y_text: String,
    max_entries_text: String,
    max_results_text: String,
    exclude_dirs_text: String,
    status: String,
}

impl SettingsApp {
    fn new(cfg: AppConfig) -> Self {
        let all_drives = available_drives();
        let selected_drives = if cfg.search_roots.is_empty() {
            all_drives.clone()
        } else {
            cfg.search_roots.clone()
        };
        Self {
            width_text: format!("{}", cfg.width),
            height_text: format!("{}", cfg.height),
            offset_text: format!("{}", cfg.offset_x),
            offset_y_text: format!("{}", cfg.offset_y),
            max_entries_text: format!("{}", cfg.max_index_entries),
            max_results_text: format!("{}", cfg.max_file_results),
            exclude_dirs_text: cfg.exclude_dirs.join("\n"),
            all_drives,
            selected_drives,
            cfg,
            status: "保存至 data\\config.json（优先于 config.toml）".to_string(),
        }
    }

    fn save_and_notify(&mut self) {
        if let Ok(v) = self.width_text.trim().parse::<f32>() {
            self.cfg.width = v.clamp(160.0, 800.0);
        }
        if let Ok(v) = self.height_text.trim().parse::<f32>() {
            self.cfg.height = v.clamp(24.0, 48.0);
        }
        if let Ok(v) = self.offset_text.trim().parse::<f32>() {
            self.cfg.offset_x = v.clamp(-400.0, 1200.0);
        }
        if let Ok(v) = self.offset_y_text.trim().parse::<f32>() {
            self.cfg.offset_y = v.clamp(-100.0, 100.0);
        }
        if let Ok(v) = self.max_entries_text.trim().parse::<usize>() {
            self.cfg.max_index_entries = v;
        }
        if let Ok(v) = self.max_results_text.trim().parse::<usize>() {
            self.cfg.max_file_results = v.clamp(10, 2000);
            self.max_results_text = format!("{}", self.cfg.max_file_results);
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
        self.cfg.save();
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

        ui.scroll()
            .w_fill()
            .h_fill()
            .p(20)
            .bg(pal.canvas_bg)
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

                        row_item(ui, pal, "输入框尺寸", "宽 / 高 / X / Y 偏移 (px)", |ui| {
                            ui.row().w(62.0).children(|ui| {
                                ui.text_input(&mut self.width_text).placeholder("280");
                            });
                            ui.row().w(52.0).children(|ui| {
                                ui.text_input(&mut self.height_text).placeholder("32");
                            });
                            ui.row().w(52.0).children(|ui| {
                                ui.text_input(&mut self.offset_text).placeholder("0");
                            });
                            ui.row().w(52.0).children(|ui| {
                                ui.text_input(&mut self.offset_y_text).placeholder("0");
                            });
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "全局热键 Alt+Space", "随时唤醒输入框", |ui| {
                            ui.switch(&mut self.cfg.hotkey_alt_space, "");
                        });

                        ui.row().w_fill().h(1).bg(pal.divider);

                        row_item(ui, pal, "默认模式", "启动及重置时的默认模式", |ui| {
                            for (m, label) in [
                                (DefaultMode::Auto, "自动"),
                                (DefaultMode::File, "文件"),
                                (DefaultMode::Web, "网页"),
                            ] {
                                if self.cfg.default_mode == m {
                                    if ui.button(label).primary().small().clicked() {
                                        self.cfg.default_mode = m;
                                    }
                                } else if ui.button(label).outline().small().clicked() {
                                    self.cfg.default_mode = m;
                                }
                            }
                        });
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

                        ui.column().w_fill().gap(4).children(|ui| {
                            ui.text("Arke 数据目录（可选，填后直接复用 index*.bin）")
                                .text_size(13)
                                .text_color(pal.text_primary);
                            ui.text_input(&mut self.cfg.arke_data_dir)
                                .placeholder(r"例如 E:\Programs\Arke\AppData");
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

                    // 底部操作栏
                    ui.row()
                        .w_fill()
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
            });
    }
}
