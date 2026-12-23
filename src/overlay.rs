//! Win32 宿主层：任务栏置顶贴合输入框、弹出下拉结果面板、托盘图标、全局热键 Alt+Space。

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use cpui::{Context, Offscreen};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, ScreenToClient,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, MOD_ALT, MOD_NOREPEAT, RegisterHotKey, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    UnregisterHotKey, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, HDROP, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD,
    NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    FindWindowW, FindWindowExW, GetCursorPos, GetForegroundWindow, GetMessageW, GetSystemMetrics,
    GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_IBEAM, IDI_APPLICATION,
    IMAGE_ICON, KillTimer, LoadCursorW, LoadIconW, LoadImageW, MF_SEPARATOR, MF_STRING,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SM_CXSCREEN,
    SM_CYSCREEN, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, TranslateMessage, WA_INACTIVE, WM_ACTIVATE, WM_CHAR, WM_DESTROY, WM_HOTKEY,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WM_USER,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
const WM_MOUSEWHEEL: u32 = 0x020A;

use crate::actions::{
    copy_to_clipboard, execute_action, handle_native_context_menu_msg, read_clipboard_text,
    show_native_context_menu, tcp_probe,
};
use crate::arke_index::{FileCategory, FileSizeFilter, FileTimeFilter};
use crate::config::{AppConfig, DefaultMode, DockSide, ThemeMode, data_dir};
use crate::indexer::FileIndex;
use crate::rules::{ActionKind, FileMeta, InputMode, ModeOption, ResultItem, RuleEngine};
use crate::shell_icon::ShellIconCache;
use crate::surface::DCompSurface;
use crate::theme::make_theme;
use crate::ui::{
    ActiveToolbarMenu, BarFrameApp, CLEAR_BTN_W, DROP_WIDTH_CONTEXT, DROP_WIDTH_MENU,
    DROP_WIDTH_RESULTS, DropdownFrameApp, FileRowAction, ProbeBadge, SELECT_BOX_W, ToolbarHit,
};

const WM_TRAY: u32 = WM_USER + 10;
const WM_INDEX_UPDATED: u32 = WM_USER + 11;
const WM_PROBE_DONE: u32 = WM_USER + 12;
const WM_TRANSLATE_DONE: u32 = WM_USER + 13;
const WM_HASH_DONE: u32 = WM_USER + 14;
const WM_SEARCH_DONE: u32 = WM_USER + 18;
const WM_DROPFILES: u32 = 0x0233;
const WM_MOUSELEAVE: u32 = 0x02A3;

const TIMER_CARET: usize = 1;
const TIMER_POSITION: usize = 2;
const TIMER_TOAST: usize = 3;
const TIMER_SEARCH: usize = 4;
const SEARCH_DEBOUNCE_MS: u32 = 250;

const HOTKEY_FOCUS: i32 = 1;

const MENU_SETTINGS: usize = 100;
const MENU_TOGGLE_SIDE: usize = 101;
const MENU_RELOAD_RULES: usize = 102;
const MENU_REBUILD_INDEX: usize = 103;
const MENU_OPEN_CONFIG: usize = 104;
const MENU_QUIT: usize = 105;

const WM_INITMENUPOPUP: u32 = 0x0117;
const WM_DRAWITEM: u32 = 0x002B;
const WM_MEASUREITEM: u32 = 0x002C;
const WM_MENUCHAR: u32 = 0x0120;

static TASKBAR_CREATED_MSG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn trim_memory() {
    unsafe {
        windows_sys::Win32::System::Threading::SetProcessWorkingSetSize(
            windows_sys::Win32::System::Threading::GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
        );
    }
}

fn default_input_mode(m: DefaultMode) -> InputMode {
    match m {
        DefaultMode::Auto => InputMode::Auto,
        DefaultMode::File => InputMode::File,
        DefaultMode::Web => InputMode::Web,
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn is_system_dark() -> bool {
    let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let value = wide("SystemUsesLightTheme");
    let mut data: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut _ as *mut _,
            &mut size,
        )
    };
    if status == 0 {
        data == 0
    } else {
        false
    }
}

#[allow(dead_code)]
fn is_foreground_fullscreen() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return false;
        }
        let tb = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
        if fg == tb {
            return false;
        }
        let mut wr: RECT = std::mem::zeroed();
        if GetWindowRect(fg, &mut wr) == 0 {
            return false;
        }
        let pt = POINT {
            x: wr.left + (wr.right - wr.left) / 2,
            y: wr.top + (wr.bottom - wr.top) / 2,
        };
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return false;
        }
        let mr = mi.rcMonitor;
        // 只在主屏真正全屏独占/覆盖任务栏时隐藏
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let on_primary = mr.left == 0 && mr.top == 0 && mr.right == sw && mr.bottom == sh;
        on_primary
            && wr.left <= mr.left
            && wr.top <= mr.top
            && wr.right >= mr.right
            && wr.bottom >= mr.bottom
            && (wr.right - wr.left) >= sw
            && (wr.bottom - wr.top) >= sh
    }
}

struct TranslateMsg {
    query: String,
    provider: String,
    text: String,
}

struct ProbeResult {
    query: String,
    badge: ProbeBadge,
}

struct AppState {
    cfg: AppConfig,
    rules: RuleEngine,
    index: FileIndex,
    dpi_scale: f32,
    dark: bool,

    bar_hwnd: HWND,
    bar_surface: Option<DCompSurface>,
    bar_ctx: Context,
    bar_off: Option<Offscreen>,

    drop_hwnd: HWND,
    drop_surface: Option<DCompSurface>,
    drop_ctx: Context,
    drop_off: Option<Offscreen>,

    focused: bool,
    bar_hovered: bool,
    select_hovered: bool,
    mode: InputMode,
    mode_options: Vec<ModeOption>,
    mode_menu_open: bool,
    context_menu_open: bool,
    caret_on: bool,
    drop_visible: bool,
    query: String,
    cursor: usize,
    select_all: bool,
    items: Vec<ResultItem>,
    selected: usize,
    scroll_offset: usize,
    drop_hovered: Option<usize>,
    file_category: FileCategory,
    file_size_filter: FileSizeFilter,
    file_time_filter: FileTimeFilter,
    active_menu: ActiveToolbarMenu,
    toolbar_hover: Option<ToolbarHit>,
    action_hover: Option<(usize, FileRowAction)>,
    native_menu_open: bool,
    icon_cache: ShellIconCache,

    probe_badge: Option<ProbeBadge>,
    probe_tx: Sender<ProbeResult>,
    probe_rx: Receiver<ProbeResult>,
    last_probed_query: String,
    tr_tx: Sender<TranslateMsg>,
    tr_rx: Receiver<TranslateMsg>,
    last_tr_query: String,
    tr_results: Vec<ResultItem>,
    hash_tx: Sender<Vec<ResultItem>>,
    hash_rx: Receiver<Vec<ResultItem>>,
    search_tx: Sender<(u64, Vec<ResultItem>)>,
    search_rx: Receiver<(u64, Vec<ResultItem>)>,
    search_seq: u64,
    base_items: Vec<ResultItem>,
    toast: Option<String>,

    last_bar_rect: RECT,
    #[allow(dead_code)]
    hidden_by_fullscreen: bool,
    #[allow(dead_code)]
    taskbar_created_msg: u32,
}

thread_local! {
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

impl AppState {
    fn resolve_dark(&self) -> bool {
        match self.cfg.theme {
            ThemeMode::Auto => is_system_dark(),
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        }
    }

    fn compute_bar_rect(&self) -> Option<RECT> {
        unsafe {
            let tb = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
            if tb.is_null() {
                return None;
            }
            let mut tr: RECT = std::mem::zeroed();
            if GetWindowRect(tb, &mut tr) == 0 {
                return None;
            }
            let tb_h = (tr.bottom - tr.top).max(32);
            let pill_w = (self.cfg.width * self.dpi_scale).round() as i32;
            let pill_h = ((self.cfg.height * self.dpi_scale).round() as i32)
                .clamp(24, (tb_h - 6).max(24));
            let offset_y = (self.cfg.offset_y * self.dpi_scale).round() as i32;
            let top = tr.top + (tb_h - pill_h) / 2 + offset_y;
            let offset = (self.cfg.offset_x * self.dpi_scale).round() as i32;

            let left = match self.cfg.side {
                DockSide::Right => {
                    // 尽量紧贴系统托盘 TrayNotifyWnd 左侧
                    let tray = FindWindowExW(
                        tb,
                        std::ptr::null_mut(),
                        wide("TrayNotifyWnd").as_ptr(),
                        std::ptr::null(),
                    );
                    let tray_left = if !tray.is_null() {
                        let mut r: RECT = std::mem::zeroed();
                        if GetWindowRect(tray, &mut r) != 0 {
                            r.left
                        } else {
                            tr.right - 220
                        }
                    } else {
                        tr.right - 220
                    };
                    (tray_left - pill_w - (10.0 * self.dpi_scale).round() as i32 - offset)
                        .max(tr.left + 8)
                }
                DockSide::Left => {
                    // 停靠在任务栏左侧空白区（默认留出一定距离避免挡住 TrafficMonitor 等组件）
                    let base_left = tr.left + (180.0 * self.dpi_scale).round() as i32;
                    (base_left + offset).min((tr.right - pill_w - 16).max(tr.left))
                }
            };

            Some(RECT {
                left,
                top,
                right: left + pill_w,
                bottom: top + pill_h,
            })
        }
    }

    fn sync_position(&mut self) {
        let Some(r) = self.compute_bar_rect() else {
            return;
        };
        let rect_changed = r.left != self.last_bar_rect.left
            || r.top != self.last_bar_rect.top
            || r.right != self.last_bar_rect.right
            || r.bottom != self.last_bar_rect.bottom;

        if rect_changed {
            self.last_bar_rect = r;
            let w = (r.right - r.left).max(1);
            let h = (r.bottom - r.top).max(1);
            crate::log::info(format!(
                "sync_position: bar=({},{})-({},{}) {}x{}",
                r.left, r.top, r.right, r.bottom, w, h
            ));
            unsafe {
                SetWindowPos(
                    self.bar_hwnd,
                    HWND_TOPMOST,
                    r.left,
                    r.top,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            if let Some(s) = &mut self.bar_surface {
                s.resize(w as u32, h as u32);
            }
            self.render_bar();
            if self.drop_visible {
                self.reposition_dropdown();
            }
        } else if !self.native_menu_open {
            // 始终把输入框维持在 Win11 任务栏（本身也是 HWND_TOPMOST）之上，点击其他窗口也不会被盖住
            // （原生右键菜单展开期间跳过，避免把菜单盖在下面）
            unsafe {
                SetWindowPos(
                    self.bar_hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    0x0001 | 0x0002 | SWP_NOACTIVATE | SWP_SHOWWINDOW, // SWP_NOSIZE | SWP_NOMOVE
                );
            }
        }
    }

    fn insert_text_at_cursor(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.select_all {
            self.query.clear();
            self.cursor = 0;
            self.select_all = false;
        }
        let mut chars: Vec<char> = self.query.chars().collect();
        let pos = self.cursor.min(chars.len());
        let insert_chars: Vec<char> = text.chars().collect();
        let added = insert_chars.len();
        chars.splice(pos..pos, insert_chars);
        self.query = chars.into_iter().collect();
        self.cursor = pos + added;
    }

    fn delete_char_before(&mut self) -> bool {
        if self.select_all {
            self.query.clear();
            self.cursor = 0;
            self.select_all = false;
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let mut chars: Vec<char> = self.query.chars().collect();
        let pos = self.cursor.min(chars.len());
        if pos > 0 {
            chars.remove(pos - 1);
            self.query = chars.into_iter().collect();
            self.cursor = pos - 1;
            return true;
        }
        false
    }

    fn delete_char_after(&mut self) -> bool {
        if self.select_all {
            self.query.clear();
            self.cursor = 0;
            self.select_all = false;
            return true;
        }
        let mut chars: Vec<char> = self.query.chars().collect();
        if self.cursor < chars.len() {
            chars.remove(self.cursor);
            self.query = chars.into_iter().collect();
            return true;
        }
        false
    }

    fn open_cpui_context_menu(&mut self) {
        self.mode_menu_open = false;
        self.context_menu_open = true;
        self.focused = true;
        self.selected = 0;
        self.drop_visible = true;
        unsafe {
            SetForegroundWindow(self.bar_hwnd);
        }
        let side_title = match self.cfg.side {
            DockSide::Right => "切换到左侧",
            DockSide::Left => "切换到右侧",
        };
        self.items = vec![
            ResultItem {
                title: "设置...".to_string(),
                subtitle: String::new(),
                badge: String::new(),
                is_file: false,
                action: ActionKind::Exec {
                    command: "__open_settings__".to_string(),
                },
                alt_action: None, file_meta: None,
            },
            ResultItem {
                title: side_title.to_string(),
                subtitle: String::new(),
                badge: String::new(),
                is_file: false,
                action: ActionKind::ToggleSide,
                alt_action: None, file_meta: None,
            },
            ResultItem {
                title: "重载规则".to_string(),
                subtitle: String::new(),
                badge: String::new(),
                is_file: false,
                action: ActionKind::Exec {
                    command: "__reload_rules__".to_string(),
                },
                alt_action: None, file_meta: None,
            },
            ResultItem {
                title: "重建索引".to_string(),
                subtitle: String::new(),
                badge: String::new(),
                is_file: false,
                action: ActionKind::RebuildIndex,
                alt_action: None, file_meta: None,
            },
            ResultItem {
                title: "打开数据目录".to_string(),
                subtitle: String::new(),
                badge: String::new(),
                is_file: false,
                action: ActionKind::OpenConfig,
                alt_action: None, file_meta: None,
            },
            ResultItem {
                title: "退出".to_string(),
                subtitle: String::new(),
                badge: String::new(),
                is_file: false,
                action: ActionKind::Exec {
                    command: "__quit__".to_string(),
                },
                alt_action: None, file_meta: None,
            },
        ];
        self.render_bar();
        self.reposition_dropdown();
    }

    fn should_show_file_toolbar(&self) -> bool {
        if self.mode_menu_open || self.context_menu_open {
            return false;
        }
        if self.mode == InputMode::File
            || self.file_category != FileCategory::All
            || self.file_size_filter != FileSizeFilter::Any
            || self.file_time_filter != FileTimeFilter::Any
        {
            return true;
        }
        self.items.iter().any(|it| it.file_meta.is_some())
    }

    fn current_drop_width(&self) -> f32 {
        if self.context_menu_open {
            DROP_WIDTH_CONTEXT
        } else if self.mode_menu_open {
            DROP_WIDTH_MENU
        } else if self.should_show_file_toolbar() {
            DROP_WIDTH_RESULTS
        } else {
            380.0
        }
    }

    fn refresh_results(&mut self) {
        if self.context_menu_open {
            return;
        }
        if self.mode_menu_open {
            let items: Vec<ResultItem> = self
                .mode_options
                .iter()
                .map(|o| ResultItem {
                    title: o.title.clone(),
                    subtitle: String::new(),
                    badge: o.badge.clone(),
                    is_file: false,
                    action: ActionKind::ToggleSide, // 占位，模式菜单确认走 select_mode_at
                    alt_action: None,
                    file_meta: None,
                })
                .collect();
            self.items = items;
            if self.selected >= self.items.len() {
                self.selected = 0;
            }
            return;
        }

        let (mut items, net, allow_files) =
            self.rules.evaluate_with_mode(&self.query, &self.cfg, &self.mode);
        let q = self.query.trim();

        // 若用户选择了具体文件分类或大小/日期筛选，仅展示匹配的文件结果
        if self.file_category != FileCategory::All
            || self.file_size_filter != FileSizeFilter::Any
            || self.file_time_filter != FileTimeFilter::Any
        {
            items.clear();
        }

        if allow_files && !q.is_empty() {
            // 后台线程执行文件索引检索（避免正则或大盘扫描阻塞 UI 线程）
            self.search_seq = self.search_seq.wrapping_add(1);
            let seq = self.search_seq;
            self.base_items = items.clone();
            let idx = self.index.clone();
            let q_owned = q.to_string();
            let cat = self.file_category;
            let szf = self.file_size_filter;
            let tmf = self.file_time_filter;
            let sort = self.cfg.file_sort;
            let limit = self.cfg.max_file_results;
            let tx = self.search_tx.clone();
            let hwnd = self.bar_hwnd as isize;
            std::thread::spawn(move || {
                let files = idx.search_filtered(&q_owned, cat, szf, tmf, sort, limit);
                let mut rows = Vec::with_capacity(files.len());
                for f in files {
                    let full_path =
                        PathBuf::from(&f.dir).join(&f.name).to_string_lossy().to_string();
                    let is_dir = f.is_dir;
                    rows.push(ResultItem {
                        title: f.name,
                        subtitle: f.dir,
                        badge: if is_dir { "DIR" } else { "FILE" }.to_string(),
                        is_file: true,
                        action: ActionKind::OpenFile {
                            path: full_path.clone(),
                        },
                        alt_action: Some(ActionKind::RevealFile {
                            path: full_path.clone(),
                        }),
                        file_meta: Some(FileMeta {
                            path: full_path,
                            is_dir,
                            size: f.size,
                            mtime: f.mtime,
                        }),
                    });
                }
                let _ = tx.send((seq, rows));
                unsafe {
                    PostMessageW(hwnd as HWND, WM_SEARCH_DONE, 0, 0);
                }
            });
        } else {
            self.search_seq = self.search_seq.wrapping_add(1);
            self.base_items.clear();
        }

        // 若处于翻译模式或输入了 `tr ` / `翻译 `，并发请求多平台免 Key 翻译并流式追加结果
        let tr_query = if self.mode == InputMode::Translate {
            let t = q.trim();
            if t.is_empty() { None } else { Some(t.to_string()) }
        } else {
            q.strip_prefix("tr ")
                .or_else(|| q.strip_prefix("翻译 "))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        if let Some(tq) = tr_query {
            if self.last_tr_query != tq {
                self.last_tr_query = tq.clone();
                self.tr_results.clear();
                let tx = self.tr_tx.clone();
                let hwnd = self.bar_hwnd as isize;
                let key = tq.clone();
                crate::tools::translate_concurrent(tq, move |hit| {
                    let _ = tx.send(TranslateMsg {
                        query: key.clone(),
                        provider: hit.provider,
                        text: hit.text,
                    });
                    unsafe {
                        PostMessageW(hwnd as HWND, WM_TRANSLATE_DONE, 0, 0);
                    }
                });
            }
            if self.tr_results.is_empty() {
                items.push(ResultItem {
                    title: "正在并发翻译...".to_string(),
                    subtitle: String::new(),
                    badge: "TR".to_string(),
                    is_file: false,
                    action: ActionKind::Copy { text: String::new() },
                    alt_action: None, file_meta: None,
                });
            } else {
                items.extend(self.tr_results.clone());
            }
        } else {
            self.last_tr_query.clear();
            self.tr_results.clear();
        }

        if self.mode == InputMode::Auto && items.is_empty() && !q.is_empty() {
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
            items.push(ResultItem {
                title: format!("Bing 搜索 {q}"),
                subtitle: String::new(),
                badge: "BING".to_string(),
                is_file: false,
                action: ActionKind::Url {
                    url: format!("https://www.bing.com/search?q={q}"),
                },
                alt_action: None, file_meta: None,
            });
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

        self.items = items;
        if self.selected >= self.items.len() {
            self.selected = 0;
        }
        let visible = DropdownFrameApp::visible_count_from(&self.items, self.scroll_offset).max(1);
        let max_scroll = self.items.len().saturating_sub(visible);
        if self.scroll_offset > max_scroll {
            self.scroll_offset = max_scroll;
        }

        // 若输入了 ip:port，后台异步探测 TCP 可达性并在角标显示
        if let Some(target) = net {
            if let Some(port) = target.port {
                let key = self.query.trim().to_string();
                if self.last_probed_query != key {
                    self.last_probed_query = key.clone();
                    self.probe_badge = Some(ProbeBadge::Checking(format!("{port}...")));
                    let tx = self.probe_tx.clone();
                    let hwnd = self.bar_hwnd as isize;
                    let host = target.host.clone();
                    std::thread::spawn(move || {
                        let badge = match tcp_probe(&host, port, 900) {
                            Ok(ms) => ProbeBadge::Ok(format!("{port} · {ms}ms")),
                            Err(_) => ProbeBadge::Err(format!("{port} ✕")),
                        };
                        let _ = tx.send(ProbeResult { query: key, badge });
                        unsafe {
                            PostMessageW(hwnd as HWND, WM_PROBE_DONE, 0, 0);
                        }
                    });
                }
            } else {
                self.last_probed_query.clear();
                self.probe_badge = None;
            }
        } else {
            self.last_probed_query.clear();
            self.probe_badge = None;
        }
    }

    fn toggle_mode_menu(&mut self) {
        self.context_menu_open = false;
        self.mode_menu_open = !self.mode_menu_open;
        if self.mode_menu_open {
            self.mode_options = self.rules.mode_options();
            self.selected = self
                .mode_options
                .iter()
                .position(|o| o.mode == self.mode)
                .unwrap_or(0);
            self.focused = true;
            self.caret_on = true;
            self.drop_visible = true;
            unsafe {
                SetForegroundWindow(self.bar_hwnd);
                SetTimer(self.bar_hwnd, TIMER_CARET, 520, None);
            }
            self.refresh_results();
            self.render_bar();
            self.reposition_dropdown();
        } else {
            self.render_bar();
            if !self.query.trim().is_empty() {
                self.refresh_results();
                self.drop_visible = true;
                self.reposition_dropdown();
            } else {
                self.drop_visible = false;
                unsafe { ShowWindow(self.drop_hwnd, SW_HIDE) };
            }
        }
    }

    fn select_mode_at(&mut self, idx: usize) {
        if let Some(opt) = self.mode_options.get(idx) {
            self.mode = opt.mode.clone();
        }
        self.mode_menu_open = false;
        self.selected = 0;
        self.focused = true;
        self.caret_on = true;
        unsafe {
            SetForegroundWindow(self.bar_hwnd);
            SetTimer(self.bar_hwnd, TIMER_CARET, 520, None);
        }
        self.render_bar();
        if !self.query.trim().is_empty() {
            self.refresh_results();
            self.drop_visible = true;
            self.reposition_dropdown();
        } else {
            self.drop_visible = false;
            unsafe { ShowWindow(self.drop_hwnd, SW_HIDE) };
        }
    }

    fn render_bar(&mut self) {
        let Some(r) = self.compute_bar_rect().or(Some(self.last_bar_rect)) else {
            return;
        };
        let pw = (r.right - r.left).max(1) as u32;
        let ph = (r.bottom - r.top).max(1) as u32;
        let lw = pw as f32 / self.dpi_scale;
        let lh = ph as f32 / self.dpi_scale;

        let mode_label = self.mode.short_label(self.rules.rules()).to_string();
        let placeholder = self.mode.placeholder().to_string();
        let mut frame = BarFrameApp {
            width: lw,
            height: lh,
            dark: self.dark,
            focused: self.focused,
            hovered: self.bar_hovered,
            select_hovered: self.select_hovered,
            mode_menu_open: self.mode_menu_open || self.context_menu_open,
            mode_label,
            placeholder,
            query: self.query.clone(),
            cursor: self.cursor,
            select_all: self.select_all,
            caret_on: self.caret_on,
            badge: self.probe_badge.clone(),
        };

        if self.bar_off.is_none() {
            self.bar_off = Offscreen::new_transparent(lw, lh, self.dpi_scale).ok();
        }
        let Some(off) = self.bar_off.as_mut() else {
            return;
        };
        let snap_size = off.snapshot();
        if snap_size.width != pw || snap_size.height != ph {
            if let Ok(new_off) = Offscreen::new_transparent(lw, lh, self.dpi_scale) {
                *off = new_off;
            }
        }
        self.bar_ctx.set_theme(make_theme(self.dark));
        self.bar_ctx.frame(off, &mut frame);

        if let Some(surface) = &self.bar_surface {
            surface.present(off);
        }
    }

    fn build_dropdown_frame(&mut self, lw: f32, lh: f32) -> DropdownFrameApp {
        let mut row_icons = Vec::with_capacity(self.items.len());
        let visible = DropdownFrameApp::visible_count_from(&self.items, self.scroll_offset);
        let vis_end = (self.scroll_offset + visible).min(self.items.len());
        for (i, item) in self.items.iter().enumerate() {
            if i >= self.scroll_offset && i < vis_end {
                if let Some(meta) = &item.file_meta {
                    row_icons.push(self.icon_cache.get(&meta.path, meta.is_dir));
                    continue;
                }
            }
            row_icons.push(None);
        }
        DropdownFrameApp {
            width: lw,
            height: lh,
            dark: self.dark,
            items: self.items.clone(),
            row_icons,
            selected: self.selected,
            hovered: self.drop_hovered,
            scroll_offset: self.scroll_offset,
            stats: self.index.stats(),
            toast: self.toast.clone(),
            mode_menu: self.mode_menu_open,
            context_menu: self.context_menu_open,
            show_toolbar: self.should_show_file_toolbar(),
            category: self.file_category,
            size_filter: self.file_size_filter,
            time_filter: self.file_time_filter,
            sort_mode: self.cfg.file_sort,
            active_menu: self.active_menu,
            toolbar_hover: self.toolbar_hover,
            action_hover: self.action_hover,
        }
    }

    fn reposition_dropdown(&mut self) {
        let show_footer = !(self.mode_menu_open || self.context_menu_open);
        let show_toolbar = self.should_show_file_toolbar();
        let lw = self.current_drop_width();
        let lh = DropdownFrameApp::desired_height(
            lw,
            &self.items,
            self.scroll_offset,
            show_toolbar,
            show_footer,
            self.active_menu,
            self.file_size_filter,
            self.file_time_filter,
            self.cfg.file_sort,
        );
        let pw = (lw * self.dpi_scale).round() as i32;
        let ph = (lh * self.dpi_scale).round() as i32;

        let br = self.last_bar_rect;
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let gap = (6.0 * self.dpi_scale).round() as i32;
        let x = if self.mode_menu_open {
            // 模式菜单紧贴左侧 Select 框左缘弹出
            br.left.clamp(8, (sw - pw - 8).max(8))
        } else {
            match self.cfg.side {
                DockSide::Right => (br.right - pw).clamp(8, (sw - pw - 8).max(8)),
                DockSide::Left => br.left.clamp(8, (sw - pw - 8).max(8)),
            }
        };
        let y = (br.top - ph - gap).max(8);

        unsafe {
            SetWindowPos(
                self.drop_hwnd,
                HWND_TOPMOST,
                x,
                y,
                pw,
                ph,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        if let Some(s) = &mut self.drop_surface {
            s.resize(pw as u32, ph as u32);
        }
        self.render_dropdown();
    }

    fn ensure_selected_visible(&mut self) {
        if self.selected < self.scroll_offset {
            self.scroll_offset = self.selected;
            return;
        }
        loop {
            let visible = DropdownFrameApp::visible_count_from(&self.items, self.scroll_offset).max(1);
            if self.selected < self.scroll_offset + visible || self.scroll_offset >= self.selected {
                break;
            }
            self.scroll_offset += 1;
        }
    }

    fn render_dropdown(&mut self) {
        let show_footer = !(self.mode_menu_open || self.context_menu_open);
        let show_toolbar = self.should_show_file_toolbar();
        let lw = self.current_drop_width();
        let lh = DropdownFrameApp::desired_height(
            lw,
            &self.items,
            self.scroll_offset,
            show_toolbar,
            show_footer,
            self.active_menu,
            self.file_size_filter,
            self.file_time_filter,
            self.cfg.file_sort,
        );
        let pw = (lw * self.dpi_scale).round() as u32;
        let ph = (lh * self.dpi_scale).round() as u32;

        let mut frame = self.build_dropdown_frame(lw, lh);

        if self.drop_off.is_none() {
            self.drop_off = Offscreen::new_transparent(lw, lh, self.dpi_scale).ok();
        }
        let Some(off) = self.drop_off.as_mut() else {
            return;
        };
        let snap_size = off.snapshot();
        if snap_size.width != pw || snap_size.height != ph {
            if let Ok(new_off) = Offscreen::new_transparent(lw, lh, self.dpi_scale) {
                *off = new_off;
            }
        }
        self.drop_ctx.set_theme(make_theme(self.dark));
        self.drop_ctx.frame(off, &mut frame);

        if let Some(surface) = &self.drop_surface {
            surface.present(off);
        }
    }

    fn show_focus(&mut self) {
        self.dark = self.resolve_dark();
        if !self.focused {
            // 重新唤起弹窗时筛选条件回到默认（排序方式仍沿用 config.json）
            self.file_category = FileCategory::All;
            self.file_size_filter = FileSizeFilter::Any;
            self.file_time_filter = FileTimeFilter::Any;
            self.active_menu = ActiveToolbarMenu::None;
            self.toolbar_hover = None;
            self.action_hover = None;
            self.scroll_offset = 0;
        }
        self.focused = true;
        self.caret_on = true;
        unsafe {
            SetWindowPos(
                self.bar_hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                0x0001 | 0x0002 | SWP_SHOWWINDOW,
            );
            SetForegroundWindow(self.bar_hwnd);
            SetTimer(self.bar_hwnd, TIMER_CARET, 520, None);
        }
        self.render_bar();
        // 空输入框点击时只聚焦，不弹菜单框；有输入内容时才展开结果面板
        if !self.query.trim().is_empty() {
            self.drop_visible = true;
            self.refresh_results();
            self.reposition_dropdown();
        } else {
            self.drop_visible = false;
            unsafe { ShowWindow(self.drop_hwnd, SW_HIDE) };
        }
    }

    fn schedule_search(&self) {
        unsafe {
            SetTimer(self.bar_hwnd, TIMER_SEARCH, SEARCH_DEBOUNCE_MS, None);
        }
    }

    fn cancel_search(&self) {
        unsafe {
            KillTimer(self.bar_hwnd, TIMER_SEARCH);
        }
    }

    fn hide_focus(&mut self) {
        self.cancel_search();
        self.focused = false;
        self.mode_menu_open = false;
        self.context_menu_open = false;
        self.active_menu = ActiveToolbarMenu::None;
        self.toolbar_hover = None;
        self.action_hover = None;
        self.file_category = FileCategory::All;
        self.file_size_filter = FileSizeFilter::Any;
        self.file_time_filter = FileTimeFilter::Any;
        self.select_all = false;
        self.drop_visible = false;
        self.drop_hovered = None;
        unsafe {
            KillTimer(self.bar_hwnd, TIMER_CARET);
            ShowWindow(self.drop_hwnd, SW_HIDE);
            // 失焦后仍保持输入框在任务栏之上可见，不随其他窗口点击而消失
            SetWindowPos(
                self.bar_hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                0x0001 | 0x0002 | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        self.render_bar();
        // 关闭下拉面板后主动修剪工作集内存，保持常驻 < 15 MB（对齐 TaskMan）
        trim_memory();
    }

    fn set_toast(&mut self, msg: String) {
        self.toast = Some(msg);
        unsafe {
            SetTimer(self.bar_hwnd, TIMER_TOAST, 2200, None);
        }
        if self.drop_visible {
            self.render_dropdown();
        }
    }

    fn run_selected(&mut self, use_alt: bool) {
        if self.mode_menu_open {
            self.select_mode_at(self.selected);
            return;
        }
        let Some(item) = self.items.get(self.selected).cloned() else {
            return;
        };
        let action = if use_alt {
            item.alt_action.unwrap_or(item.action)
        } else {
            item.action
        };

        match action {
            ActionKind::Exec { ref command } if command == "__open_settings__" => {
                self.context_menu_open = false;
                let cfg = self.cfg.clone();
                let hwnd = self.bar_hwnd as isize;
                self.hide_focus();
                crate::settings::open_settings_window(cfg, hwnd);
            }
            ActionKind::Exec { ref command } if command == "__reload_rules__" => {
                self.context_menu_open = false;
                self.rules = RuleEngine::load();
                self.mode_options = self.rules.mode_options();
                self.set_toast("规则已重载".to_string());
                self.hide_focus();
            }
            ActionKind::Exec { ref command } if command == "__quit__" => {
                remove_tray_icon(self.bar_hwnd);
                std::process::exit(0);
            }
            ActionKind::ToggleSide => {
                self.context_menu_open = false;
                self.cfg.side = match self.cfg.side {
                    DockSide::Left => DockSide::Right,
                    DockSide::Right => DockSide::Left,
                };
                self.cfg.save();
                self.last_bar_rect = unsafe { std::mem::zeroed() };
                self.sync_position();
                self.hide_focus();
            }
            ActionKind::RebuildIndex => {
                self.context_menu_open = false;
                self.trigger_rebuild_index();
                self.set_toast("正在后台重建索引...".to_string());
                self.hide_focus();
            }
            _ => {
                self.context_menu_open = false;
                let keep_open = matches!(action, ActionKind::TcpProbe { .. });
                if let Some(msg) = execute_action(&action, &self.cfg, self.bar_hwnd) {
                    self.set_toast(msg);
                    if keep_open {
                        return;
                    }
                }
                if !keep_open {
                    // 所有情况下回车确认后保留输入框内容（用户可点右侧 × 或按 Esc 清空）
                    self.hide_focus();
                }
            }
        }
    }

    fn trigger_rebuild_index(&self) {
        let hwnd = self.bar_hwnd as isize;
        self.index.rebuild_async(self.cfg.clone(), move || unsafe {
            PostMessageW(hwnd as HWND, WM_INDEX_UPDATED, 0, 0);
        });
    }

    fn handle_menu_cmd(&mut self, cmd: usize) {
        match cmd {
            MENU_SETTINGS => {
                crate::settings::open_settings_window(self.cfg.clone(), self.bar_hwnd as isize);
            }
            MENU_TOGGLE_SIDE => {
                self.cfg.side = match self.cfg.side {
                    DockSide::Left => DockSide::Right,
                    DockSide::Right => DockSide::Left,
                };
                self.cfg.save();
                self.last_bar_rect = unsafe { std::mem::zeroed() };
                self.sync_position();
            }
            MENU_RELOAD_RULES => {
                self.rules = RuleEngine::load();
                self.mode_options = self.rules.mode_options();
                self.refresh_results();
                self.set_toast("规则已重载".to_string());
            }
            MENU_REBUILD_INDEX => {
                self.trigger_rebuild_index();
                self.set_toast("正在重建文件索引...".to_string());
            }
            MENU_OPEN_CONFIG => {
                let dir = data_dir();
                crate::actions::shell_open(&dir.to_string_lossy());
            }
            MENU_QUIT => {
                remove_tray_icon(self.bar_hwnd);
                std::process::exit(0);
            }
            _ => {}
        }
    }
}

fn add_tray_icon(hwnd: HWND) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        let hinst = GetModuleHandleW(std::ptr::null());
        let hicon = LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, 16, 16, 0);
        nid.hIcon = if !hicon.is_null() {
            hicon as _
        } else {
            LoadIconW(std::ptr::null_mut(), IDI_APPLICATION)
        };
        let tip = wide("OneInput · 任务栏万能输入框 (Alt+Space)");
        let len = tip.len().min(nid.szTip.len());
        nid.szTip[..len].copy_from_slice(&tip[..len]);
        Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn remove_tray_icon(hwnd: HWND) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn open_context_menu_safe() {
    // 先取出所需只读信息并释放 RefCell 借用，避免 TrackPopupMenu 嵌套消息循环重入 panic
    let info = STATE.with(|cell| {
        cell.try_borrow().ok().and_then(|g| {
            g.as_ref().map(|st| (st.bar_hwnd, st.cfg.side))
        })
    });
    let Some((bar_hwnd, side)) = info else {
        return;
    };
    let cmd = unsafe {
        let menu = CreatePopupMenu();
        let side_label = match side {
            DockSide::Right => "切换到任务栏左侧",
            DockSide::Left => "切换到任务栏右侧",
        };
        AppendMenuW(menu, MF_STRING, MENU_SETTINGS, wide("设置...").as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_TOGGLE_SIDE, wide(side_label).as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_RELOAD_RULES, wide("重载自定义规则").as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_REBUILD_INDEX, wide("重建文件索引").as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_OPEN_CONFIG, wide("打开数据目录 (data)").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, MENU_QUIT, wide("退出 OneInput").as_ptr());

        let mut pt: POINT = std::mem::zeroed();
        GetCursorPos(&mut pt);
        SetForegroundWindow(bar_hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            bar_hwnd,
            std::ptr::null(),
        );
        DestroyMenu(menu);
        cmd as usize
    };
    STATE.with(|cell| {
        if let Ok(mut g) = cell.try_borrow_mut() {
            if let Some(st) = g.as_mut() {
                st.handle_menu_cmd(cmd);
            }
        }
    });
}

fn with_state<F: FnOnce(&mut AppState)>(f: F) {
    STATE.with(|cell| {
        if let Ok(mut g) = cell.try_borrow_mut() {
            if let Some(st) = g.as_mut() {
                f(st);
            }
        }
    });
}

fn with_state_ret<R, F: FnOnce(&mut AppState) -> R>(f: F) -> Option<R> {
    STATE.with(|cell| {
        if let Ok(mut g) = cell.try_borrow_mut() {
            if let Some(st) = g.as_mut() {
                return Some(f(st));
            }
        }
        None
    })
}

unsafe extern "system" fn bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED_MSG.load(std::sync::atomic::Ordering::Relaxed);
    if taskbar_created != 0 && msg == taskbar_created {
        add_tray_icon(hwnd);
        STATE.with(|cell| {
            if let Ok(mut g) = cell.try_borrow_mut() {
                if let Some(st) = g.as_mut() {
                    st.last_bar_rect = unsafe { std::mem::zeroed() };
                    st.sync_position();
                }
            }
        });
        return 0;
    }

    match msg {
        WM_SETCURSOR => {
            let mut is_hand = false;
            with_state(|st| {
                let mut pt: POINT = unsafe { std::mem::zeroed() };
                unsafe {
                    GetCursorPos(&mut pt);
                    ScreenToClient(hwnd, &mut pt);
                }
                let mx = pt.x as f32 / st.dpi_scale;
                let over_clear = !st.query.is_empty() && mx >= (st.cfg.width - CLEAR_BTN_W);
                is_hand = mx <= SELECT_BOX_W || over_clear;
            });
            unsafe {
                let cur = LoadCursorW(
                    std::ptr::null_mut(),
                    if is_hand { IDC_HAND } else { IDC_IBEAM },
                );
                SetCursor(cur);
            }
            1
        }
        WM_LBUTTONDOWN => {
            with_state(|st| {
                let mut pt: POINT = unsafe { std::mem::zeroed() };
                unsafe {
                    GetCursorPos(&mut pt);
                    ScreenToClient(hwnd, &mut pt);
                }
                let mx = pt.x as f32 / st.dpi_scale;
                if mx <= SELECT_BOX_W {
                    st.context_menu_open = false;
                    st.toggle_mode_menu();
                } else if !st.query.is_empty() && mx >= (st.cfg.width - CLEAR_BTN_W) {
                    st.query.clear();
                    st.cursor = 0;
                    st.select_all = false;
                    st.file_category = FileCategory::All;
                    st.file_size_filter = FileSizeFilter::Any;
                    st.file_time_filter = FileTimeFilter::Any;
                    st.active_menu = ActiveToolbarMenu::None;
                    st.scroll_offset = 0;
                    st.drop_visible = false;
                    st.last_probed_query.clear();
                    st.probe_badge = None;
                    st.last_tr_query.clear();
                    st.tr_results.clear();
                    unsafe { ShowWindow(st.drop_hwnd, SW_HIDE) };
                    st.show_focus();
                } else {
                    st.mode_menu_open = false;
                    st.context_menu_open = false;
                    st.cursor = st.query.chars().count();
                    st.select_all = false;
                    st.show_focus();
                }
            });
            0
        }
        WM_RBUTTONUP => {
            with_state(|st| st.open_cpui_context_menu());
            0
        }
        WM_MOUSEMOVE => {
            with_state(|st| {
                let mut pt: POINT = unsafe { std::mem::zeroed() };
                unsafe {
                    GetCursorPos(&mut pt);
                    ScreenToClient(hwnd, &mut pt);
                }
                let mx = pt.x as f32 / st.dpi_scale;
                let over_sel = mx <= SELECT_BOX_W;
                if !st.bar_hovered || st.select_hovered != over_sel {
                    st.bar_hovered = true;
                    st.select_hovered = over_sel;
                    st.render_bar();
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut tme) };
                }
            });
            0
        }
        WM_MOUSELEAVE => {
            with_state(|st| {
                st.bar_hovered = false;
                st.select_hovered = false;
                st.render_bar();
            });
            0
        }
        WM_ACTIVATE => {
            let state_code = (wparam & 0xFFFF) as u32;
            if state_code == WA_INACTIVE {
                let target = lparam as HWND;
                with_state(|st| {
                    if target != st.drop_hwnd && !st.native_menu_open {
                        st.hide_focus();
                    }
                });
            }
            0
        }
        WM_HOTKEY => {
            if wparam as i32 == HOTKEY_FOCUS {
                with_state(|st| {
                    if st.focused {
                        st.hide_focus();
                    } else {
                        st.show_focus();
                    }
                });
            }
            0
        }
        WM_CHAR => {
            let ch = char::from_u32(wparam as u32);
            with_state(|st| {
                if !st.focused {
                    return;
                }
                if let Some(c) = ch {
                    if c == '\r' || c == '\n' || c == '\t' || c == '\x1b' || c == '\x08' {
                        return;
                    }
                    if !c.is_control() {
                        st.context_menu_open = false;
                        st.mode_menu_open = false;
                        let mut buf = [0u8; 4];
                        let s = c.encode_utf8(&mut buf);
                        st.insert_text_at_cursor(s);
                        st.selected = 0;
                        st.caret_on = true;
                        st.render_bar();
                        st.schedule_search();
                    }
                }
            });
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            with_state(|st| {
                if !st.focused {
                    return;
                }
                let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) < 0 };
                match vk {
                    0x41 if ctrl => {
                        // Ctrl+A 全选
                        if !st.query.is_empty() {
                            st.select_all = true;
                            st.caret_on = true;
                            st.render_bar();
                        }
                    }
                    0x43 if ctrl => {
                        // Ctrl+C 复制
                        if !st.query.is_empty() {
                            crate::actions::copy_to_clipboard(hwnd, &st.query);
                        }
                    }
                    0x58 if ctrl => {
                        // Ctrl+X 剪切
                        if !st.query.is_empty() {
                            crate::actions::copy_to_clipboard(hwnd, &st.query);
                            st.query.clear();
                            st.cursor = 0;
                            st.select_all = false;
                            st.file_category = FileCategory::All;
                            st.file_size_filter = FileSizeFilter::Any;
                            st.file_time_filter = FileTimeFilter::Any;
                            st.active_menu = ActiveToolbarMenu::None;
                            st.scroll_offset = 0;
                            st.drop_visible = false;
                            unsafe { ShowWindow(st.drop_hwnd, SW_HIDE) };
                            st.render_bar();
                        }
                    }
                    0x56 if ctrl => {
                        // Ctrl+V 粘贴
                        if let Some(text) = read_clipboard_text(hwnd) {
                            st.mode_menu_open = false;
                            st.context_menu_open = false;
                            st.insert_text_at_cursor(&text);
                            st.selected = 0;
                            st.caret_on = true;
                            st.render_bar();
                            st.schedule_search();
                        }
                    }
                    VK_LEFT => {
                        if st.select_all {
                            st.cursor = 0;
                            st.select_all = false;
                        } else if st.cursor > 0 {
                            st.cursor -= 1;
                        }
                        st.caret_on = true;
                        st.render_bar();
                    }
                    VK_RIGHT => {
                        let len = st.query.chars().count();
                        if st.select_all {
                            st.cursor = len;
                            st.select_all = false;
                        } else if st.cursor < len {
                            st.cursor += 1;
                        }
                        st.caret_on = true;
                        st.render_bar();
                    }
                    VK_HOME => {
                        st.cursor = 0;
                        st.select_all = false;
                        st.caret_on = true;
                        st.render_bar();
                    }
                    VK_END => {
                        st.cursor = st.query.chars().count();
                        st.select_all = false;
                        st.caret_on = true;
                        st.render_bar();
                    }
                    VK_DELETE => {
                        st.mode_menu_open = false;
                        st.context_menu_open = false;
                        if st.delete_char_after() {
                            st.selected = 0;
                            st.caret_on = true;
                            st.render_bar();
                            if st.query.trim().is_empty() {
                                st.cancel_search();
                                st.file_category = FileCategory::All;
                                st.file_size_filter = FileSizeFilter::Any;
                                st.file_time_filter = FileTimeFilter::Any;
                                st.active_menu = ActiveToolbarMenu::None;
                                st.scroll_offset = 0;
                                st.drop_visible = false;
                                unsafe { ShowWindow(st.drop_hwnd, SW_HIDE) };
                            } else {
                                st.schedule_search();
                            }
                        }
                    }
                    VK_ESCAPE => {
                        if st.active_menu != ActiveToolbarMenu::None {
                            st.active_menu = ActiveToolbarMenu::None;
                            st.reposition_dropdown();
                        } else if st.mode_menu_open || st.context_menu_open {
                            st.mode_menu_open = false;
                            st.context_menu_open = false;
                            st.render_bar();
                            if !st.query.trim().is_empty() {
                                st.refresh_results();
                                st.drop_visible = true;
                                st.reposition_dropdown();
                            } else {
                                st.drop_visible = false;
                                unsafe { ShowWindow(st.drop_hwnd, SW_HIDE) };
                            }
                        } else if !st.query.is_empty() {
                            st.query.clear();
                            st.cursor = 0;
                            st.select_all = false;
                            st.file_category = FileCategory::All;
                            st.file_size_filter = FileSizeFilter::Any;
                            st.file_time_filter = FileTimeFilter::Any;
                            st.active_menu = ActiveToolbarMenu::None;
                            st.scroll_offset = 0;
                            st.drop_visible = false;
                            unsafe { ShowWindow(st.drop_hwnd, SW_HIDE) };
                            st.render_bar();
                        } else if st.mode != default_input_mode(st.cfg.default_mode) {
                            st.mode = default_input_mode(st.cfg.default_mode);
                            st.render_bar();
                        } else {
                            st.hide_focus();
                        }
                    }
                    VK_BACK => {
                        st.mode_menu_open = false;
                        st.context_menu_open = false;
                        if st.delete_char_before() {
                            st.selected = 0;
                            st.caret_on = true;
                            st.render_bar();
                            if st.query.trim().is_empty() {
                                st.cancel_search();
                                st.file_category = FileCategory::All;
                                st.file_size_filter = FileSizeFilter::Any;
                                st.file_time_filter = FileTimeFilter::Any;
                                st.active_menu = ActiveToolbarMenu::None;
                                st.scroll_offset = 0;
                                st.drop_visible = false;
                                unsafe { ShowWindow(st.drop_hwnd, SW_HIDE) };
                            } else {
                                st.schedule_search();
                            }
                        }
                    }
                    VK_UP => {
                        if !st.items.is_empty() {
                            if st.selected == 0 {
                                st.selected = st.items.len() - 1;
                            } else {
                                st.selected -= 1;
                            }
                            st.ensure_selected_visible();
                            st.render_dropdown();
                        }
                    }
                    VK_DOWN => {
                        if !st.items.is_empty() {
                            st.selected = (st.selected + 1) % st.items.len();
                            st.ensure_selected_visible();
                            st.render_dropdown();
                        }
                    }
                    VK_TAB => {
                        st.toggle_mode_menu();
                    }
                    VK_RETURN => {
                        st.run_selected(ctrl);
                    }
                    _ => {}
                }
            });
            0
        }
        WM_TIMER => {
            with_state(|st| match wparam {
                TIMER_CARET => {
                    if st.focused {
                        st.caret_on = !st.caret_on;
                        st.render_bar();
                    }
                }
                TIMER_POSITION => {
                    st.dark = st.resolve_dark();
                    st.sync_position();
                }
                TIMER_TOAST => {
                    st.toast = None;
                    unsafe { KillTimer(hwnd, TIMER_TOAST) };
                    if st.drop_visible {
                        st.render_dropdown();
                    }
                }
                TIMER_SEARCH => {
                    st.cancel_search();
                    if st.focused && !st.mode_menu_open && !st.context_menu_open {
                        if !st.query.trim().is_empty() {
                            st.refresh_results();
                            st.drop_visible = true;
                            st.reposition_dropdown();
                        } else {
                            st.drop_visible = false;
                            unsafe { ShowWindow(st.drop_hwnd, SW_HIDE) };
                        }
                    }
                }
                _ => {}
            });
            0
        }
        WM_INDEX_UPDATED => {
            with_state(|st| {
                if !st.query.trim().is_empty() {
                    st.refresh_results();
                }
                st.render_bar();
                if st.drop_visible {
                    st.reposition_dropdown();
                }
            });
            trim_memory();
            0
        }
        WM_TRANSLATE_DONE => {
            with_state(|st| {
                let mut changed = false;
                while let Ok(msg) = st.tr_rx.try_recv() {
                    if msg.query == st.last_tr_query {
                        st.tr_results.push(ResultItem {
                            title: msg.text.clone(),
                            subtitle: String::new(),
                            badge: msg.provider,
                            is_file: false,
                            action: ActionKind::Copy { text: msg.text },
                            alt_action: None, file_meta: None,
                        });
                        changed = true;
                    }
                }
                if changed && st.drop_visible {
                    st.refresh_results();
                    st.reposition_dropdown();
                }
            });
            0
        }
        WM_HASH_DONE => {
            with_state(|st| {
                while let Ok(rows) = st.hash_rx.try_recv() {
                    st.items = rows;
                    st.selected = 0;
                    st.drop_visible = true;
                    st.reposition_dropdown();
                }
            });
            0
        }
        WM_SEARCH_DONE => {
            with_state(|st| {
                let mut latest: Option<(u64, Vec<ResultItem>)> = None;
                while let Ok(msg) = st.search_rx.try_recv() {
                    latest = Some(msg);
                }
                if let Some((seq, file_rows)) = latest {
                    if seq != st.search_seq
                        || !st.focused
                        || st.mode_menu_open
                        || st.context_menu_open
                        || st.query.trim().is_empty()
                    {
                        return;
                    }
                    let mut merged = st.base_items.clone();
                    merged.extend(file_rows);
                    st.items = merged;
                    if st.selected >= st.items.len() {
                        st.selected = 0;
                    }
                    let visible =
                        DropdownFrameApp::visible_count_from(&st.items, st.scroll_offset).max(1);
                    let max_scroll = st.items.len().saturating_sub(visible);
                    if st.scroll_offset > max_scroll {
                        st.scroll_offset = max_scroll;
                    }
                    st.drop_visible = true;
                    st.reposition_dropdown();
                }
            });
            0
        }
        WM_DROPFILES => {
            let hdrop = wparam as HDROP;
            let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, std::ptr::null_mut(), 0) };
            let mut paths = Vec::new();
            for i in 0..count {
                let len = unsafe { DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0) } as usize;
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; len + 1];
                unsafe { DragQueryFileW(hdrop, i, buf.as_mut_ptr(), buf.len() as u32) };
                buf.truncate(len);
                paths.push(String::from_utf16_lossy(&buf));
            }
            unsafe { DragFinish(hdrop) };

            if !paths.is_empty() {
                with_state(|st| {
                    st.mode_menu_open = false;
                    st.context_menu_open = false;
                    st.focused = true;
                    st.drop_visible = true;
                    st.items = vec![ResultItem {
                        title: format!("正在计算 {} 个文件的 MD5 / SHA-256...", paths.len()),
                        subtitle: String::new(),
                        badge: "HASH".to_string(),
                        is_file: false,
                        action: ActionKind::Copy { text: String::new() },
                        alt_action: None, file_meta: None,
                    }];
                    st.reposition_dropdown();
                    let tx = st.hash_tx.clone();
                    let hwnd = st.bar_hwnd as isize;
                    std::thread::spawn(move || {
                        let mut rows = Vec::new();
                        for path_str in paths {
                            let p = std::path::Path::new(&path_str);
                            let fname = p
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(&path_str)
                                .to_string();
                            if let Ok(m) = crate::tools::md5_file(p) {
                                rows.push(ResultItem {
                                    title: m.clone(),
                                    subtitle: fname.clone(),
                                    badge: "MD5".to_string(),
                                    is_file: false,
                                    action: ActionKind::Copy { text: m },
                                    alt_action: None, file_meta: None,
                                });
                            }
                            if let Ok(s) = crate::tools::sha256_file(p) {
                                rows.push(ResultItem {
                                    title: s.clone(),
                                    subtitle: fname,
                                    badge: "SHA256".to_string(),
                                    is_file: false,
                                    action: ActionKind::Copy { text: s },
                                    alt_action: None, file_meta: None,
                                });
                            }
                        }
                        let _ = tx.send(rows);
                        unsafe {
                            PostMessageW(hwnd as HWND, WM_HASH_DONE, 0, 0);
                        }
                    });
                });
            }
            0
        }
        WM_PROBE_DONE => {
            with_state(|st| {
                while let Ok(res) = st.probe_rx.try_recv() {
                    if res.query == st.query.trim() {
                        st.probe_badge = Some(res.badge);
                        st.render_bar();
                    }
                }
            });
            0
        }
        crate::settings::WM_CONFIG_RELOAD => {
            with_state(|st| {
                st.cfg = AppConfig::load();
                st.dark = st.resolve_dark();
                if st.query.trim().is_empty() {
                    st.mode = default_input_mode(st.cfg.default_mode);
                }
                st.last_bar_rect = unsafe { std::mem::zeroed() };
                st.sync_position();
                st.render_bar();
            });
            0
        }
        crate::settings::WM_REBUILD_INDEX_REQ => {
            with_state(|st| {
                st.trigger_rebuild_index();
            });
            0
        }
        crate::settings::WM_CLEAR_INDEX_REQ => {
            with_state(|st| {
                st.index.clear_and_delete_local();
                st.render_bar();
                if st.drop_visible {
                    st.refresh_results();
                    st.render_dropdown();
                }
            });
            trim_memory();
            0
        }
        WM_TRAY => {
            let ev = (lparam & 0xFFFF) as u32;
            if ev == WM_RBUTTONUP {
                open_context_menu_safe();
            } else if ev == WM_LBUTTONDOWN {
                with_state(|st| st.show_focus());
            }
            0
        }
        WM_DESTROY => {
            unsafe {
                UnregisterHotKey(hwnd, HOTKEY_FOCUS);
                KillTimer(hwnd, TIMER_CARET);
                KillTimer(hwnd, TIMER_POSITION);
                remove_tray_icon(hwnd);
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn drop_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // 转发原生 Shell 右键菜单子菜单/自绘消息
    if matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        if let Some(res) = handle_native_context_menu_msg(msg, wparam, lparam) {
            return res;
        }
    }

    match msg {
        WM_ACTIVATE => {
            if (wparam & 0xFFFF) as u32 == WA_INACTIVE {
                let target = lparam as HWND;
                with_state(|st| {
                    if target != st.bar_hwnd && !st.native_menu_open {
                        st.hide_focus();
                    }
                });
            }
            0
        }
        WM_SETCURSOR => {
            unsafe {
                SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_HAND));
            }
            1
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) as i16) as i32;
            with_state(|st| {
                if st.active_menu != ActiveToolbarMenu::None {
                    st.active_menu = ActiveToolbarMenu::None;
                }
                let visible = DropdownFrameApp::visible_count_from(&st.items, st.scroll_offset);
                let max_scroll = st.items.len().saturating_sub(visible.max(1));
                if max_scroll == 0 && st.scroll_offset == 0 {
                    return;
                }
                if delta > 0 {
                    st.scroll_offset = st.scroll_offset.saturating_sub(2);
                } else if delta < 0 {
                    let next = (st.scroll_offset + 2).min(st.items.len().saturating_sub(1));
                    let next_vis = DropdownFrameApp::visible_count_from(&st.items, next);
                    if st.scroll_offset + visible < st.items.len() {
                        st.scroll_offset = next.min(st.items.len().saturating_sub(next_vis.max(1)));
                    }
                }
                st.render_dropdown();
            });
            0
        }
        WM_MOUSELEAVE => {
            with_state(|st| {
                if st.drop_hovered.is_some() || st.toolbar_hover.is_some() || st.action_hover.is_some() {
                    st.drop_hovered = None;
                    st.toolbar_hover = None;
                    st.action_hover = None;
                    st.render_dropdown();
                }
            });
            0
        }
        WM_MOUSEMOVE => {
            with_state(|st| {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe { TrackMouseEvent(&mut tme) };

                let mut pt: POINT = unsafe { std::mem::zeroed() };
                unsafe {
                    GetCursorPos(&mut pt);
                    ScreenToClient(hwnd, &mut pt);
                }
                let mx = pt.x as f32 / st.dpi_scale;
                let my = pt.y as f32 / st.dpi_scale;
                let show_footer = !(st.mode_menu_open || st.context_menu_open);
                let show_toolbar = st.should_show_file_toolbar();
                let lw = st.current_drop_width();
                let lh = DropdownFrameApp::desired_height(
                    lw,
                    &st.items,
                    st.scroll_offset,
                    show_toolbar,
                    show_footer,
                    st.active_menu,
                    st.file_size_filter,
                    st.file_time_filter,
                    st.cfg.file_sort,
                );
                let frame = DropdownFrameApp {
                    width: lw,
                    height: lh,
                    dark: st.dark,
                    items: st.items.clone(),
                    row_icons: Vec::new(),
                    selected: st.selected,
                    hovered: st.drop_hovered,
                    scroll_offset: st.scroll_offset,
                    stats: st.index.stats(),
                    toast: st.toast.clone(),
                    mode_menu: st.mode_menu_open,
                    context_menu: st.context_menu_open,
                    show_toolbar,
                    category: st.file_category,
                    size_filter: st.file_size_filter,
                    time_filter: st.file_time_filter,
                    sort_mode: st.cfg.file_sort,
                    active_menu: st.active_menu,
                    toolbar_hover: st.toolbar_hover,
                    action_hover: st.action_hover,
                };

                let thit = frame.hit_toolbar(mx, my);
                let ahit = if thit.is_none() {
                    frame.hit_row_action(mx, my)
                } else {
                    None
                };
                let rhit = if thit.is_none() && !frame.inside_popup_menu(mx, my) {
                    frame.hit_row(mx, my)
                } else {
                    None
                };

                let mut dirty = false;
                if thit != st.toolbar_hover {
                    st.toolbar_hover = thit;
                    dirty = true;
                }
                if ahit != st.action_hover {
                    st.action_hover = ahit;
                    dirty = true;
                }
                if rhit != st.drop_hovered {
                    st.drop_hovered = rhit;
                    if let Some(idx) = rhit {
                        st.selected = idx;
                    }
                    dirty = true;
                }
                if dirty {
                    st.render_dropdown();
                }
            });
            0
        }
        WM_LBUTTONDOWN => {
            with_state(|st| {
                let mut pt: POINT = unsafe { std::mem::zeroed() };
                unsafe {
                    GetCursorPos(&mut pt);
                    ScreenToClient(hwnd, &mut pt);
                }
                let mx = pt.x as f32 / st.dpi_scale;
                let my = pt.y as f32 / st.dpi_scale;
                let show_footer = !(st.mode_menu_open || st.context_menu_open);
                let show_toolbar = st.should_show_file_toolbar();
                let lw = st.current_drop_width();
                let lh = DropdownFrameApp::desired_height(
                    lw,
                    &st.items,
                    st.scroll_offset,
                    show_toolbar,
                    show_footer,
                    st.active_menu,
                    st.file_size_filter,
                    st.file_time_filter,
                    st.cfg.file_sort,
                );
                let frame = DropdownFrameApp {
                    width: lw,
                    height: lh,
                    dark: st.dark,
                    items: st.items.clone(),
                    row_icons: Vec::new(),
                    selected: st.selected,
                    hovered: st.drop_hovered,
                    scroll_offset: st.scroll_offset,
                    stats: st.index.stats(),
                    toast: st.toast.clone(),
                    mode_menu: st.mode_menu_open,
                    context_menu: st.context_menu_open,
                    show_toolbar,
                    category: st.file_category,
                    size_filter: st.file_size_filter,
                    time_filter: st.file_time_filter,
                    sort_mode: st.cfg.file_sort,
                    active_menu: st.active_menu,
                    toolbar_hover: st.toolbar_hover,
                    action_hover: st.action_hover,
                };

                // 1) 工具栏 / 筛选与排序菜单点击
                if let Some(hit) = frame.hit_toolbar(mx, my) {
                    match hit {
                        ToolbarHit::Category(cat) => {
                            st.active_menu = ActiveToolbarMenu::None;
                            if st.file_category != cat {
                                st.file_category = cat;
                                st.selected = 0;
                                st.scroll_offset = 0;
                                st.action_hover = None;
                                st.refresh_results();
                                st.reposition_dropdown();
                            }
                        }
                        ToolbarHit::SizeButton => {
                            st.active_menu = if st.active_menu == ActiveToolbarMenu::Size {
                                ActiveToolbarMenu::None
                            } else {
                                ActiveToolbarMenu::Size
                            };
                            st.reposition_dropdown();
                        }
                        ToolbarHit::SizeOption(f) => {
                            st.active_menu = ActiveToolbarMenu::None;
                            st.file_size_filter = f;
                            st.selected = 0;
                            st.scroll_offset = 0;
                            st.action_hover = None;
                            st.refresh_results();
                            st.reposition_dropdown();
                        }
                        ToolbarHit::TimeButton => {
                            st.active_menu = if st.active_menu == ActiveToolbarMenu::Time {
                                ActiveToolbarMenu::None
                            } else {
                                ActiveToolbarMenu::Time
                            };
                            st.reposition_dropdown();
                        }
                        ToolbarHit::TimeOption(f) => {
                            st.active_menu = ActiveToolbarMenu::None;
                            st.file_time_filter = f;
                            st.selected = 0;
                            st.scroll_offset = 0;
                            st.action_hover = None;
                            st.refresh_results();
                            st.reposition_dropdown();
                        }
                        ToolbarHit::SortButton => {
                            st.active_menu = if st.active_menu == ActiveToolbarMenu::Sort {
                                ActiveToolbarMenu::None
                            } else {
                                ActiveToolbarMenu::Sort
                            };
                            st.reposition_dropdown();
                        }
                        ToolbarHit::SortOption(mode) => {
                            st.active_menu = ActiveToolbarMenu::None;
                            st.cfg.file_sort = mode;
                            st.cfg.save();
                            st.selected = 0;
                            st.scroll_offset = 0;
                            st.action_hover = None;
                            st.refresh_results();
                            st.reposition_dropdown();
                        }
                    }
                    return;
                }

                // 若下拉菜单已展开且点在菜单外，先收起菜单
                if st.active_menu != ActiveToolbarMenu::None {
                    st.active_menu = ActiveToolbarMenu::None;
                    st.reposition_dropdown();
                    return;
                }

                // 2) 文件行右侧 3 个操作图标点击
                if let Some((idx, act)) = frame.hit_row_action(mx, my) {
                    if let Some(meta) = st.items.get(idx).and_then(|it| it.file_meta.clone()) {
                        match act {
                            FileRowAction::OpenFolder => {
                                let _ = execute_action(
                                    &ActionKind::RevealFile { path: meta.path },
                                    &st.cfg,
                                    st.bar_hwnd,
                                );
                                st.hide_focus();
                            }
                            FileRowAction::CopyFile => {
                                // 复制文件本身，保持弹窗打开且不弹 toast，确保焦点留在输入框以便点击外部关闭
                                let _ = execute_action(
                                    &ActionKind::CopyFile { path: meta.path },
                                    &st.cfg,
                                    st.bar_hwnd,
                                );
                                unsafe { SetForegroundWindow(st.bar_hwnd) };
                            }
                            FileRowAction::CopyPath => {
                                // 复制文件路径，保持弹窗打开且不弹 toast，确保焦点留在输入框以便点击外部关闭
                                copy_to_clipboard(st.bar_hwnd, &meta.path);
                                unsafe { SetForegroundWindow(st.bar_hwnd) };
                            }
                        }
                    }
                    return;
                }

                // 3) 行主体点击（文件/文件夹直接默认应用打开并收起弹窗）
                if let Some(idx) = frame.hit_row(mx, my) {
                    st.selected = idx;
                    let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) < 0 };
                    st.run_selected(ctrl);
                }
            });
            0
        }
        WM_RBUTTONUP => {
            // 纯原生 Windows Shell IContextMenu（仅针对文件/文件夹行，无自定义追加项）
            let target_path: Option<(String, i32, i32)> = with_state_ret(|st| {
                let mut screen_pt: POINT = unsafe { std::mem::zeroed() };
                unsafe { GetCursorPos(&mut screen_pt) };
                let mut client_pt = screen_pt;
                unsafe { ScreenToClient(hwnd, &mut client_pt) };
                let mx = client_pt.x as f32 / st.dpi_scale;
                let my = client_pt.y as f32 / st.dpi_scale;

                let show_footer = !(st.mode_menu_open || st.context_menu_open);
                let show_toolbar = st.should_show_file_toolbar();
                let lw = st.current_drop_width();
                let lh = DropdownFrameApp::desired_height(
                    lw,
                    &st.items,
                    st.scroll_offset,
                    show_toolbar,
                    show_footer,
                    st.active_menu,
                    st.file_size_filter,
                    st.file_time_filter,
                    st.cfg.file_sort,
                );
                let frame = DropdownFrameApp {
                    width: lw,
                    height: lh,
                    dark: st.dark,
                    items: st.items.clone(),
                    row_icons: Vec::new(),
                    selected: st.selected,
                    hovered: st.drop_hovered,
                    scroll_offset: st.scroll_offset,
                    stats: st.index.stats(),
                    toast: st.toast.clone(),
                    mode_menu: st.mode_menu_open,
                    context_menu: st.context_menu_open,
                    show_toolbar,
                    category: st.file_category,
                    size_filter: st.file_size_filter,
                    time_filter: st.file_time_filter,
                    sort_mode: st.cfg.file_sort,
                    active_menu: st.active_menu,
                    toolbar_hover: st.toolbar_hover,
                    action_hover: st.action_hover,
                };
                if let Some(idx) = frame.hit_row(mx, my) {
                    if let Some(meta) = st.items.get(idx).and_then(|it| it.file_meta.clone()) {
                        st.selected = idx;
                        st.drop_hovered = Some(idx);
                        st.active_menu = ActiveToolbarMenu::None;
                        st.native_menu_open = true;
                        st.render_dropdown();
                        return Some((meta.path, screen_pt.x, screen_pt.y));
                    }
                }
                None
            })
            .flatten();
            if let Some((path, sx, sy)) = target_path {
                unsafe {
                    // 临时取消 drop_hwnd 的 TOPMOST，确保系统右键菜单 (#32768) 始终显示在最上层
                    SetWindowPos(
                        hwnd,
                        HWND_NOTOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                show_native_context_menu(hwnd, &path, sx, sy);
                with_state(|st| {
                    st.native_menu_open = false;
                    let fg = unsafe { GetForegroundWindow() };
                    if fg != st.bar_hwnd && fg != st.drop_hwnd {
                        // 右键菜单期间焦点已切走（点击了外部空白处或触发了外部程序），同步收起搜索弹窗
                        st.hide_focus();
                    } else if st.drop_visible {
                        unsafe {
                            SetWindowPos(
                                st.drop_hwnd,
                                HWND_TOPMOST,
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                            SetForegroundWindow(st.bar_hwnd);
                        }
                    }
                });
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub fn run(cfg: AppConfig) {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let dpi = GetDpiForSystem().max(96) as f32;
        let dpi_scale = dpi / 96.0;

        let bar_cls = wide("OneInputBarWnd");
        let wc_bar = WNDCLASSW {
            lpfnWndProc: Some(bar_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            lpszClassName: bar_cls.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc_bar);

        let drop_cls = wide("OneInputDropWnd");
        let wc_drop = WNDCLASSW {
            lpfnWndProc: Some(drop_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            lpszClassName: drop_cls.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc_drop);

        let bar_w = (cfg.width * dpi_scale).round() as i32;
        let bar_h = (cfg.height * dpi_scale).round() as i32;
        let bar_hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            bar_cls.as_ptr(),
            wide("OneInput").as_ptr(),
            WS_POPUP,
            0,
            0,
            bar_w,
            bar_h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );

        let drop_w = (DROP_WIDTH_MENU * dpi_scale).round() as i32;
        let drop_h = (DropdownFrameApp::desired_height(
            DROP_WIDTH_MENU,
            &[],
            0,
            false,
            false,
            ActiveToolbarMenu::None,
            FileSizeFilter::Any,
            FileTimeFilter::Any,
            cfg.file_sort,
        ) * dpi_scale)
            .round() as i32;
        let drop_hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
            drop_cls.as_ptr(),
            wide("OneInputDropdown").as_ptr(),
            WS_POPUP,
            0,
            0,
            drop_w,
            drop_h,
            std::ptr::null_mut(), // 不绑定 bar_hwnd 为 owner，以便右键菜单时 HWND_NOTOPMOST 能真正生效
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );

        let bar_surface = DCompSurface::new(bar_hwnd, bar_w as u32, bar_h as u32)
            .map_err(|e| crate::log::warn(format!("bar DComp 初始化失败: {e}")))
            .ok();
        let drop_surface = DCompSurface::new(drop_hwnd, drop_w as u32, drop_h as u32)
            .map_err(|e| crate::log::warn(format!("drop DComp 初始化失败: {e}")))
            .ok();

        if cfg.hotkey_alt_space {
            RegisterHotKey(
                bar_hwnd,
                HOTKEY_FOCUS,
                MOD_ALT | MOD_NOREPEAT,
                VK_SPACE as u32,
            );
        }

        let taskbar_created_msg = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        TASKBAR_CREATED_MSG.store(taskbar_created_msg, std::sync::atomic::Ordering::Relaxed);
        add_tray_icon(bar_hwnd);

        let (probe_tx, probe_rx) = channel();
        let (tr_tx, tr_rx) = channel();
        let (hash_tx, hash_rx) = channel();
        let (search_tx, search_rx) = channel();
        DragAcceptFiles(bar_hwnd, 1);
        let dark = match cfg.theme {
            ThemeMode::Auto => is_system_dark(),
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        };

        let index = FileIndex::new();
        let rules = RuleEngine::load();
        let mode_options = rules.mode_options();

        let initial_mode = default_input_mode(cfg.default_mode);
        let state = AppState {
            cfg,
            rules,
            index,
            dpi_scale,
            dark,
            bar_hwnd,
            bar_surface,
            bar_ctx: Context::new(make_theme(dark)),
            bar_off: None,
            drop_hwnd,
            drop_surface,
            drop_ctx: Context::new(make_theme(dark)),
            drop_off: None,
            focused: false,
            bar_hovered: false,
            select_hovered: false,
            mode: initial_mode,
            mode_options,
            mode_menu_open: false,
            context_menu_open: false,
            caret_on: false,
            drop_visible: false,
            query: String::new(),
            cursor: 0,
            select_all: false,
            items: Vec::new(),
            selected: 0,
            scroll_offset: 0,
            drop_hovered: None,
            file_category: FileCategory::All,
            file_size_filter: FileSizeFilter::Any,
            file_time_filter: FileTimeFilter::Any,
            active_menu: ActiveToolbarMenu::None,
            toolbar_hover: None,
            action_hover: None,
            native_menu_open: false,
            icon_cache: ShellIconCache::default(),
            probe_badge: None,
            probe_tx,
            probe_rx,
            last_probed_query: String::new(),
            tr_tx,
            tr_rx,
            last_tr_query: String::new(),
            tr_results: Vec::new(),
            hash_tx,
            hash_rx,
            search_tx,
            search_rx,
            search_seq: 0,
            base_items: Vec::new(),
            toast: None,
            last_bar_rect: std::mem::zeroed(),
            hidden_by_fullscreen: false,
            taskbar_created_msg,
        };

        STATE.with(|cell| {
            *cell.borrow_mut() = Some(state);
        });

        STATE.with(|cell| {
            if let Some(st) = cell.borrow_mut().as_mut() {
                st.sync_position();
                st.render_bar();
                let hwnd = st.bar_hwnd as isize;
                st.index.ensure_loaded_or_build(st.cfg.clone(), move || {
                    PostMessageW(hwnd as HWND, WM_INDEX_UPDATED, 0, 0);
                });
            }
        });
        trim_memory();

        SetTimer(bar_hwnd, TIMER_POSITION, 250, None);

        let mut msg = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
