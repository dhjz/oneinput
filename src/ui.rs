//! 任务栏输入框（BarFrameApp）与弹出结果面板（DropdownFrameApp）的 CPUI 0.4.3 绘制。

use std::cell::RefCell;
use std::rc::Rc;

use cpui::{App, Bitmap, Color, Font, IconName, Path, Rect, StrokeStyle, Ui};

use crate::arke_index::{FileCategory, FileSizeFilter, FileTimeFilter};
use crate::config::FileSortMode;
use crate::indexer::{IndexStats, format_file_size, format_mtime};
use crate::rules::{ActionKind, ResultItem};
use crate::theme::palette;

pub const DROP_WIDTH_CONTEXT: f32 = 148.0;
pub const DROP_WIDTH_MENU: f32 = 176.0;
pub const DROP_WIDTH_RESULTS: f32 = 600.0;

pub const DROP_ROW_H: f32 = 30.0;
pub const DROP_FILE_ROW_H: f32 = 48.0;
pub const DROP_TOOLBAR_H: f32 = 36.0;
pub const DROP_PAD: f32 = 8.0;
pub const DROP_FOOTER_H: f32 = 26.0;
pub const DROP_MAX_ROWS: usize = 16;
pub const DROP_MAX_LIST_H: f32 = 432.0; // 9 * 48 = 432px
pub const SELECT_BOX_W: f32 = 48.0;
pub const CLEAR_BTN_W: f32 = 24.0;

const SORT_MENU_W: f32 = 168.0;
const FILTER_MENU_W: f32 = 128.0;
const SORT_MENU_ROW_H: f32 = 28.0;
const SORT_MENU_PAD: f32 = 5.0;
const ACTION_BTN_SIZE: f32 = 22.0;
const ACTION_BTN_GAP: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveToolbarMenu {
    #[default]
    None,
    Size,
    Time,
    Sort,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileRowAction {
    OpenFolder,
    CopyFile,
    CopyPath,
    CopyText,
    OpenUrl,
    HttpCopyLan,
    HttpStop,
}

impl FileRowAction {
    pub fn label(self) -> &'static str {
        match self {
            FileRowAction::OpenFolder => "打开所在文件夹",
            FileRowAction::CopyFile => "复制文件",
            FileRowAction::CopyPath => "复制路径",
            FileRowAction::CopyText => "复制内容",
            FileRowAction::OpenUrl => "打开链接",
            FileRowAction::HttpCopyLan => "复制局域网链接",
            FileRowAction::HttpStop => "停止服务",
        }
    }

    fn icon(self) -> IconName {
        match self {
            FileRowAction::OpenFolder => IconName::FolderOpen,
            FileRowAction::CopyFile => IconName::Copy,
            FileRowAction::CopyPath => IconName::Link,
            FileRowAction::CopyText => IconName::Copy,
            FileRowAction::OpenUrl => IconName::Link,
            FileRowAction::HttpCopyLan => IconName::Copy,
            FileRowAction::HttpStop => IconName::Close,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarHit {
    Category(FileCategory),
    SizeButton,
    SizeOption(FileSizeFilter),
    TimeButton,
    TimeOption(FileTimeFilter),
    SortButton,
    SortOption(FileSortMode),
}

#[derive(Debug, Clone, Copy)]
pub struct RowGeom {
    pub index: usize,
    pub rect: Rect,
    pub is_file_card: bool,
}

#[derive(Debug, Clone)]
pub enum ProbeBadge {
    Ok(String),
    Err(String),
    Checking(String),
}

#[derive(Debug, Clone, Default)]
pub struct BarTextMetrics {
    pub text_x: f32,
    pub win_start: usize,
    /// 可见字符相对于 text_x 的累积 X 坐标（长度为 visible_chars.len() + 1，第 0 项为 0.0）
    pub char_xs: Vec<f32>,
}

impl BarTextMetrics {
    pub fn hit_cursor(&self, mx: f32, total_chars: usize) -> usize {
        if self.char_xs.len() <= 1 {
            return total_chars;
        }
        let rel = mx - self.text_x;
        if rel <= 0.0 {
            return self.win_start.min(total_chars);
        }
        for i in 0..(self.char_xs.len() - 1) {
            let mid = (self.char_xs[i] + self.char_xs[i + 1]) * 0.5;
            if rel < mid {
                return (self.win_start + i).min(total_chars);
            }
        }
        (self.win_start + self.char_xs.len() - 1).min(total_chars)
    }
}

pub struct BarFrameApp {
    pub width: f32,
    pub height: f32,
    pub dark: bool,
    pub focused: bool,
    pub hovered: bool,
    pub select_hovered: bool,
    pub mode_menu_open: bool,
    pub mode_label: String,
    pub placeholder: String,
    pub query: String,
    pub anchor: usize,
    pub cursor: usize,
    pub caret_on: bool,
    pub bar_opacity: f32,
    pub bar_border_color: Option<u32>,
    pub badge: Option<ProbeBadge>,
    pub metrics: Rc<RefCell<BarTextMetrics>>,
}

impl App for BarFrameApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let pal = palette(self.dark);
        let w = self.width;
        let h = self.height;
        let focused = self.focused;
        let hovered = self.hovered;
        let select_hovered = self.select_hovered;
        let mode_menu_open = self.mode_menu_open;
        let mode_label = self.mode_label.clone();
        let placeholder = self.placeholder.clone();
        let query = self.query.clone();
        let anchor = self.anchor;
        let cursor = self.cursor;
        let caret_on = self.caret_on;
        let bar_opacity = self.bar_opacity.clamp(0.0, 1.0);
        let bar_border_color = self.bar_border_color;
        let badge = self.badge.clone();
        let metrics = self.metrics.clone();

        ui.canvas(w, h).paint(move |p| {
            let pill = Rect::new(1.0, 1.0, (w - 2.0).max(1.0), (h - 2.0).max(1.0));
            // 真 50% 胶囊圆角（与 Windows 11 任务栏搜索框一致）
            let r = pill.h * 0.5;

            let border = if focused || mode_menu_open {
                pal.pill_border_focus
            } else if hovered {
                if let Some(rgb) = bar_border_color {
                    Color::hex(rgb).alpha(1.0)
                } else if self.dark {
                    Color::hex(0xFFFFFF).alpha(0.32)
                } else {
                    Color::hex(0x9EA5B2).alpha(0.88)
                }
            } else if let Some(rgb) = bar_border_color {
                Color::hex(rgb).alpha(0.92)
            } else {
                pal.pill_border.alpha(bar_opacity.max(0.20))
            };
            let bg_alpha = if focused || mode_menu_open {
                if bar_opacity <= 0.01 {
                    0.0
                } else {
                    (bar_opacity + 0.12).min(1.0)
                }
            } else {
                bar_opacity
            };
            let bg = if focused || mode_menu_open {
                pal.pill_bg_focus.alpha(bg_alpha)
            } else {
                pal.pill_bg.alpha(bg_alpha)
            };

            // 先画背景填充，再画空心圆角边框（避免透明背景时露出实心蓝色底！）
            let inner = Rect::new(pill.x + 1.0, pill.y + 1.0, pill.w - 2.0, pill.h - 2.0);
            let inner_r = (r - 1.0).max(1.0);
            if bg.a > 0.001 {
                p.rounded(inner, inner_r, bg);
            }

            let sr = r - 0.6;
            let cx_l = pill.x + r;
            let cx_r = pill.x + pill.w - r;
            let cy = pill.y + r;
            let mut border_path = Path::new();
            border_path
                .move_to(cx_l, cy - sr)
                .line_to(cx_r, cy - sr)
                .arc((cx_r, cy), sr, -std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2)
                .line_to(cx_l, cy + sr)
                .arc((cx_l, cy), sr, std::f32::consts::FRAC_PI_2, std::f32::consts::PI * 1.5)
                .close();
            p.stroke_path(&border_path, StrokeStyle::new(1.2), border);

            // 左侧 Select 模式选择框：左半圆贴合外框，右边直角边贴合竖线，去掉小圆点节省空间
            let sel_w = SELECT_BOX_W;
            let sel_bg = if mode_menu_open {
                pal.accent.alpha(0.16)
            } else if select_hovered {
                pal.row_hover
            } else {
                Color::hex(0x000000).alpha(0.0)
            };
            if sel_bg.a > 0.001 {
                // 使用不重叠的圆角左端 + 矩形右端，避免半透明叠加出现双色接缝
                p.rounded(
                    Rect::new(inner.x, inner.y, sel_w, inner.h),
                    inner_r,
                    sel_bg,
                );
            }

            let sf = Font::ui(12.0);
            let label_color = if mode_menu_open {
                pal.accent
            } else {
                pal.text_primary
            };
            let shown_mode = truncate_fit(p, sf, &mode_label, sel_w - 10.0);
            let sw = p.measure(sf, &shown_mode);
            let label_x = inner.x + (sel_w - sw) * 0.5;
            p.text(
                sf,
                (label_x, inner.y + (inner.h - 14.0) * 0.5),
                &shown_mode,
                label_color,
            );

            // 中间细竖线（紧贴 Select 直角右边）
            let div_x = inner.x + sel_w;
            p.rounded(
                Rect::new(div_x, pill.y + 6.0, 1.0, pill.h - 12.0),
                0.0,
                pal.divider,
            );

            // 右侧清空 × 按钮（仅在有输入内容时显示） + 状态角标（仅显示 TCP 探测延迟/通断）
            let mut right_reserve = 12.0;
            if !query.is_empty() {
                let cx = pill.x + pill.w - CLEAR_BTN_W;
                let cy = pill.y + (pill.h - 16.0) * 0.5;
                let xf = Font::ui(13.0);
                p.text(xf, (cx + 5.0, cy), "×", pal.text_muted);
                right_reserve += CLEAR_BTN_W;
            }
            if let Some(b) = &badge {
                let (text, fg) = match b {
                    ProbeBadge::Ok(t) => (t.as_str(), pal.ok),
                    ProbeBadge::Err(t) => (t.as_str(), pal.err),
                    ProbeBadge::Checking(t) => (t.as_str(), pal.warn),
                };
                let bf = Font::ui(12.0);
                let bw = p.measure(bf, text) + 10.0;
                let bh = 19.0;
                let bx = pill.x + pill.w - right_reserve - bw;
                let by = pill.y + (pill.h - bh) * 0.5;
                p.rounded(Rect::new(bx, by, bw, bh), bh * 0.5, fg.alpha(0.18));
                p.text(bf, (bx + 5.0, by + 2.0), text, fg);
                right_reserve += bw + 8.0;
            }

            let text_x = div_x + 9.0;
            let text_max_w = (pill.x + pill.w - text_x - right_reserve).max(20.0);
            let font = Font::ui(12.5);
            let text_y = pill.y + (pill.h - 15.0) * 0.5;

            if query.is_empty() {
                if let Ok(mut m) = metrics.try_borrow_mut() {
                    m.text_x = text_x;
                    m.win_start = 0;
                    m.char_xs.clear();
                    m.char_xs.push(0.0);
                }
                let ph = truncate_fit(p, font, &placeholder, text_max_w);
                p.text(font, (text_x, text_y), &ph, pal.text_muted);
                if focused && caret_on {
                    p.rounded(
                        Rect::new(text_x - 3.0, pill.y + 7.0, 1.5, pill.h - 14.0),
                        0.75,
                        pal.accent,
                    );
                }
            } else {
                let chars: Vec<char> = query.chars().collect();
                let clamped_cursor = cursor.min(chars.len());
                let clamped_anchor = anchor.min(chars.len());
                let (shown, win_start, shown_cursor) =
                    window_fit(p, font, &chars, clamped_cursor, text_max_w);
                let shown_chars: Vec<char> = shown.chars().collect();
                let shown_end = win_start + shown_chars.len();

                // 计算每个可见字符边界 X 坐标，供鼠标拖选/点击定位复用
                let mut char_xs = Vec::with_capacity(shown_chars.len() + 1);
                char_xs.push(0.0);
                let mut prefix = String::with_capacity(shown.len());
                for ch in &shown_chars {
                    prefix.push(*ch);
                    char_xs.push(p.measure(font, &prefix));
                }
                if let Ok(mut m) = metrics.try_borrow_mut() {
                    m.text_x = text_x;
                    m.win_start = win_start;
                    m.char_xs = char_xs.clone();
                }

                let sel_lo = clamped_anchor.min(clamped_cursor);
                let sel_hi = clamped_anchor.max(clamped_cursor);
                let has_sel = sel_lo != sel_hi;

                if focused && has_sel {
                    let vis_lo = sel_lo.max(win_start).min(shown_end) - win_start;
                    let vis_hi = sel_hi.max(win_start).min(shown_end) - win_start;
                    if vis_hi > vis_lo {
                        let sx = text_x + char_xs[vis_lo];
                        let sw = (char_xs[vis_hi] - char_xs[vis_lo]).max(2.0);
                        p.rounded(
                            Rect::new(sx - 0.5, pill.y + 6.0, sw + 1.0, pill.h - 12.0),
                            3.0,
                            pal.accent.alpha(0.28),
                        );
                    }
                }

                p.text(font, (text_x, text_y), &shown, pal.text_primary);

                if focused && caret_on && !has_sel {
                    let cx = text_x + char_xs.get(shown_cursor).copied().unwrap_or(0.0);
                    p.rounded(
                        Rect::new(cx, pill.y + 7.0, 1.5, pill.h - 14.0),
                        0.75,
                        pal.accent,
                    );
                }
            }
        });
    }
}

/// 当文本超宽时，确保 cursor 始终落在可见窗口内。
/// 返回 `(可见文本, 窗口起始字符索引, 光标在可见文本内的字符偏移)`。
fn window_fit(
    p: &mut cpui::Painter<'_>,
    font: Font,
    chars: &[char],
    cursor: usize,
    max_w: f32,
) -> (String, usize, usize) {
    let full: String = chars.iter().collect();
    if p.measure(font, &full) <= max_w {
        return (full, 0, cursor);
    }
    let mut start = 0usize;
    let mut end = chars.len();
    while start < cursor {
        let cand: String = chars[start..end].iter().collect();
        if p.measure(font, &cand) <= max_w {
            return (cand, start, cursor - start);
        }
        start += 1;
    }
    while end > cursor {
        end -= 1;
        let cand: String = chars[start..end].iter().collect();
        if p.measure(font, &cand) <= max_w {
            return (cand, start, cursor - start);
        }
    }
    (String::new(), cursor, 0)
}

#[allow(dead_code)]
fn tail_fit(p: &mut cpui::Painter<'_>, font: Font, s: &str, max_w: f32) -> String {
    if p.measure(font, s) <= max_w {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    // 二分查找可容纳的最长尾部（O(log N)）
    let mut lo = 0usize;
    let mut hi = chars.len();
    let mut best = chars.len();
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let candidate: String = chars[mid..].iter().collect();
        if p.measure(font, &candidate) <= max_w {
            best = mid;
            if mid == 0 {
                break;
            }
            hi = mid - 1;
        } else {
            lo = mid + 1;
        }
    }
    chars[best..].iter().collect()
}

fn truncate_fit(p: &mut cpui::Painter<'_>, font: Font, s: &str, max_w: f32) -> String {
    if p.measure(font, s) <= max_w {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    // 二分查找可容纳的最长前缀（O(log N)）
    let mut lo = 0usize;
    let mut hi = chars.len();
    let mut best = 0usize;
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let mut candidate: String = chars[..mid].iter().collect();
        candidate.push('…');
        if p.measure(font, &candidate) <= max_w {
            best = mid;
            lo = mid + 1;
        } else {
            if mid == 0 {
                break;
            }
            hi = mid - 1;
        }
    }
    if best == 0 {
        return String::new();
    }
    let mut out: String = chars[..best].iter().collect();
    out.push('…');
    out
}

fn truncate_middle_fit(p: &mut cpui::Painter<'_>, font: Font, s: &str, max_w: f32) -> String {
    if p.measure(font, s) <= max_w {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= 6 {
        return truncate_fit(p, font, s, max_w);
    }
    // 保留盘符/开头与末级目录名，二分查找最长尾部
    let head_keep = chars.len().min(10);
    let tail_max = chars.len().saturating_sub(head_keep);
    if tail_max >= 4 {
        let mut lo = 4usize;
        let mut hi = tail_max;
        let mut best: Option<String> = None;
        while lo <= hi {
            let keep_tail = (lo + hi) / 2;
            let keep_head = head_keep.min(chars.len() - keep_tail);
            let head: String = chars[..keep_head].iter().collect();
            let tail: String = chars[chars.len() - keep_tail..].iter().collect();
            let cand = format!("{head}…{tail}");
            if p.measure(font, &cand) <= max_w {
                best = Some(cand);
                lo = keep_tail + 1;
            } else {
                if keep_tail <= 4 {
                    break;
                }
                hi = keep_tail - 1;
            }
        }
        if let Some(cand) = best {
            return cand;
        }
    }
    truncate_fit(p, font, s, max_w)
}

#[derive(Debug, Clone)]
pub struct DropdownLayout {
    pub row_x: f32,
    pub row_w: f32,
    pub toolbar_y: f32,
    pub list_top: f32,
    pub footer_y: f32,
    pub total_h: f32,
    pub cat_rects: Vec<(FileCategory, Rect)>,
    pub size_btn: Rect,
    pub time_btn: Rect,
    pub sort_btn: Rect,
    pub popup_menu_rect: Rect,
    pub size_opt_rects: Vec<(FileSizeFilter, Rect)>,
    pub time_opt_rects: Vec<(FileTimeFilter, Rect)>,
    pub sort_opt_rects: Vec<(FileSortMode, Rect)>,
    pub rows: Vec<RowGeom>,
}

impl DropdownLayout {
    #[allow(clippy::too_many_arguments)]
    pub fn compute(
        width: f32,
        items: &[ResultItem],
        scroll_offset: usize,
        show_toolbar: bool,
        show_footer: bool,
        active_menu: ActiveToolbarMenu,
        size_filter: FileSizeFilter,
        time_filter: FileTimeFilter,
        sort_mode: FileSortMode,
    ) -> Self {
        Self::compute_with_hover(
            width,
            items,
            scroll_offset,
            show_toolbar,
            show_footer,
            active_menu,
            size_filter,
            time_filter,
            sort_mode,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compute_with_hover(
        width: f32,
        items: &[ResultItem],
        scroll_offset: usize,
        show_toolbar: bool,
        show_footer: bool,
        active_menu: ActiveToolbarMenu,
        size_filter: FileSizeFilter,
        time_filter: FileTimeFilter,
        sort_mode: FileSortMode,
        hovered: Option<usize>,
    ) -> Self {
        let row_x = DROP_PAD + 2.0;
        let row_w = (width - DROP_PAD * 2.0 - 4.0).max(60.0);
        let toolbar_y = DROP_PAD + 1.0;

        let mut cat_rects = Vec::new();
        let mut size_btn = Rect::new(0.0, 0.0, 0.0, 0.0);
        let mut time_btn = Rect::new(0.0, 0.0, 0.0, 0.0);
        let mut sort_btn = Rect::new(0.0, 0.0, 0.0, 0.0);
        let mut popup_menu_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
        let mut size_opt_rects = Vec::new();
        let mut time_opt_rects = Vec::new();
        let mut sort_opt_rects = Vec::new();

        if show_toolbar {
            let mut cx = row_x + 4.0;
            let pill_h = 24.0;
            let pill_y = toolbar_y + (DROP_TOOLBAR_H - pill_h - 4.0) * 0.5;
            for cat in FileCategory::ALL {
                let pw = 40.0;
                cat_rects.push((cat, Rect::new(cx, pill_y, pw, pill_h)));
                cx += pw + 3.0;
            }

            // 右侧依次排列：[大小 v] [日期 v] [修改时间 ↓ v]
            let sb_w = match sort_mode {
                FileSortMode::MtimeDesc | FileSortMode::MtimeAsc => 92.0,
                FileSortMode::SizeDesc | FileSortMode::SizeAsc => 70.0,
            };
            let sb_x = row_x + row_w - sb_w - 4.0;
            sort_btn = Rect::new(sb_x, pill_y, sb_w, pill_h);

            let tb_w = 56.0;
            let tb_x = sb_x - 4.0 - tb_w;
            time_btn = Rect::new(tb_x, pill_y, tb_w, pill_h);

            let szb_w = match size_filter {
                FileSizeFilter::Any => 56.0,
                FileSizeFilter::Range0To5MB => 60.0,
                FileSizeFilter::Range0To10MB => 66.0,
                FileSizeFilter::Gt1MB => 66.0,
                FileSizeFilter::Gt10MB => 72.0,
                FileSizeFilter::Gt100MB => 78.0,
                FileSizeFilter::Gt1GB => 66.0,
                FileSizeFilter::Empty => 66.0,
            };
            let szb_x = tb_x - 4.0 - szb_w;
            size_btn = Rect::new(szb_x, pill_y, szb_w, pill_h);
            let _ = time_filter;

            let menu_y = pill_y + pill_h + 5.0;
            match active_menu {
                ActiveToolbarMenu::Size => {
                    let menu_h = SORT_MENU_PAD * 2.0 + FileSizeFilter::ALL.len() as f32 * SORT_MENU_ROW_H;
                    let menu_x = (szb_x + szb_w - FILTER_MENU_W).max(row_x + 4.0);
                    popup_menu_rect = Rect::new(menu_x, menu_y, FILTER_MENU_W, menu_h);
                    for (i, f) in FileSizeFilter::ALL.iter().enumerate() {
                        let ry = menu_y + SORT_MENU_PAD + i as f32 * SORT_MENU_ROW_H;
                        size_opt_rects.push((*f, Rect::new(menu_x + 4.0, ry, FILTER_MENU_W - 8.0, SORT_MENU_ROW_H)));
                    }
                }
                ActiveToolbarMenu::Time => {
                    let menu_h = SORT_MENU_PAD * 2.0 + FileTimeFilter::ALL.len() as f32 * SORT_MENU_ROW_H;
                    let menu_x = (tb_x + tb_w - FILTER_MENU_W).max(row_x + 4.0);
                    popup_menu_rect = Rect::new(menu_x, menu_y, FILTER_MENU_W, menu_h);
                    for (i, f) in FileTimeFilter::ALL.iter().enumerate() {
                        let ry = menu_y + SORT_MENU_PAD + i as f32 * SORT_MENU_ROW_H;
                        time_opt_rects.push((*f, Rect::new(menu_x + 4.0, ry, FILTER_MENU_W - 8.0, SORT_MENU_ROW_H)));
                    }
                }
                ActiveToolbarMenu::Sort => {
                    let menu_h = SORT_MENU_PAD * 2.0 + FileSortMode::ALL.len() as f32 * SORT_MENU_ROW_H;
                    let menu_x = (sb_x + sb_w - SORT_MENU_W).max(row_x + 4.0);
                    popup_menu_rect = Rect::new(menu_x, menu_y, SORT_MENU_W, menu_h);
                    for (i, mode) in FileSortMode::ALL.iter().enumerate() {
                        let ry = menu_y + SORT_MENU_PAD + i as f32 * SORT_MENU_ROW_H;
                        sort_opt_rects.push((*mode, Rect::new(menu_x + 4.0, ry, SORT_MENU_W - 8.0, SORT_MENU_ROW_H)));
                    }
                }
                ActiveToolbarMenu::None => {}
            }
        }

        let list_top = if show_toolbar {
            toolbar_y + DROP_TOOLBAR_H + 3.0
        } else {
            DROP_PAD + 2.0
        };

        let mut rows = Vec::new();
        let mut y = list_top;
        if items.is_empty() {
            y += DROP_ROW_H;
        } else {
            let mut shown = 0usize;
            for (idx, item) in items.iter().enumerate().skip(scroll_offset) {
                let is_file_card = item.file_meta.is_some();
                let rh = if is_file_card {
                    DROP_FILE_ROW_H
                } else if hovered == Some(idx) && is_qr_result_item(item) {
                    qr_expanded_row_height(&item.title).unwrap_or(DROP_ROW_H)
                } else if hovered == Some(idx) && is_translate_result_item(item) {
                    translate_expanded_row_height(&item.title).unwrap_or(DROP_ROW_H)
                } else {
                    DROP_ROW_H
                };
                if shown > 0 && (y - list_top + rh > DROP_MAX_LIST_H || shown >= DROP_MAX_ROWS) {
                    break;
                }
                rows.push(RowGeom {
                    index: idx,
                    rect: Rect::new(row_x, y + 1.0, row_w, rh - 2.0),
                    is_file_card,
                });
                y += rh;
                shown += 1;
            }
        }

        let footer_h = if show_footer { DROP_FOOTER_H } else { 0.0 };
        let mut total_h = y + 4.0 + footer_h + DROP_PAD;
        if show_toolbar && active_menu != ActiveToolbarMenu::None {
            total_h = total_h.max(popup_menu_rect.y + popup_menu_rect.h + DROP_PAD + 6.0);
        }
        let footer_y = total_h - DROP_FOOTER_H - DROP_PAD + 2.0;

        Self {
            row_x,
            row_w,
            toolbar_y,
            list_top,
            footer_y,
            total_h,
            cat_rects,
            size_btn,
            time_btn,
            sort_btn,
            popup_menu_rect,
            size_opt_rects,
            time_opt_rects,
            sort_opt_rects,
            rows,
        }
    }

    pub fn dir_copy_button(row_r: Rect) -> (FileRowAction, Rect) {
        let by = row_r.y + 4.0;
        let right = row_r.x + row_r.w - 8.0;
        (
            FileRowAction::CopyPath,
            Rect::new(right - ACTION_BTN_SIZE, by, ACTION_BTN_SIZE, ACTION_BTN_SIZE),
        )
    }

    pub fn qr_action_buttons(row_r: Rect, has_open: bool) -> Vec<(FileRowAction, Rect)> {
        let header_h = row_r.h.min(DROP_ROW_H);
        let by = row_r.y + (header_h - ACTION_BTN_SIZE) * 0.5;
        let right = row_r.x + row_r.w - 8.0;
        if has_open {
            let open_r = Rect::new(right - ACTION_BTN_SIZE, by, ACTION_BTN_SIZE, ACTION_BTN_SIZE);
            let copy_r = Rect::new(
                open_r.x - ACTION_BTN_GAP - ACTION_BTN_SIZE,
                by,
                ACTION_BTN_SIZE,
                ACTION_BTN_SIZE,
            );
            vec![(FileRowAction::CopyText, copy_r), (FileRowAction::OpenUrl, open_r)]
        } else {
            let copy_r = Rect::new(right - ACTION_BTN_SIZE, by, ACTION_BTN_SIZE, ACTION_BTN_SIZE);
            vec![(FileRowAction::CopyText, copy_r)]
        }
    }

    pub fn http_action_buttons(row_r: Rect) -> [(FileRowAction, Rect); 2] {
        let header_h = row_r.h.min(DROP_ROW_H);
        let by = row_r.y + (header_h - ACTION_BTN_SIZE) * 0.5;
        let right = row_r.x + row_r.w - 8.0;
        let stop_r = Rect::new(right - ACTION_BTN_SIZE, by, ACTION_BTN_SIZE, ACTION_BTN_SIZE);
        let copy_r = Rect::new(
            stop_r.x - ACTION_BTN_GAP - ACTION_BTN_SIZE,
            by,
            ACTION_BTN_SIZE,
            ACTION_BTN_SIZE,
        );
        [
            (FileRowAction::HttpCopyLan, copy_r),
            (FileRowAction::HttpStop, stop_r),
        ]
    }

    pub fn action_buttons(row_r: Rect) -> [(FileRowAction, Rect); 3] {
        let by = row_r.y + 4.0;
        let right = row_r.x + row_r.w - 8.0;
        let path_r = Rect::new(right - ACTION_BTN_SIZE, by, ACTION_BTN_SIZE, ACTION_BTN_SIZE);
        let copy_r = Rect::new(
            path_r.x - ACTION_BTN_GAP - ACTION_BTN_SIZE,
            by,
            ACTION_BTN_SIZE,
            ACTION_BTN_SIZE,
        );
        let open_r = Rect::new(
            copy_r.x - ACTION_BTN_GAP - ACTION_BTN_SIZE,
            by,
            ACTION_BTN_SIZE,
            ACTION_BTN_SIZE,
        );
        [
            (FileRowAction::OpenFolder, open_r),
            (FileRowAction::CopyFile, copy_r),
            (FileRowAction::CopyPath, path_r),
        ]
    }
}

pub fn is_http_server_item(item: &ResultItem) -> bool {
    item.badge == "HTTP"
        && matches!(item.action, ActionKind::Url { .. })
        && matches!(item.alt_action, Some(ActionKind::Copy { .. }))
}

pub fn is_qr_result_item(item: &ResultItem) -> bool {
    matches!(item.action, ActionKind::Copy { ref text } if !text.is_empty())
        && matches!(item.badge.as_str(), "QR" | "URL")
}

pub fn is_translate_result_item(item: &ResultItem) -> bool {
    matches!(item.action, ActionKind::Copy { ref text } if !text.is_empty())
        && matches!(
            item.badge.as_str(),
            "GOOGLE" | "MYMEM" | "有道" | "火山" | "百度" | "阿里"
        )
}

pub fn is_expandable_result_item(item: &ResultItem) -> bool {
    is_qr_result_item(item) || is_translate_result_item(item)
}

/// 按视觉宽度估算（ASCII=1, CJK=2）将长二维码文本换行，最多 `max_lines` 行。
fn wrap_qr_lines(s: &str, max_units: usize, max_lines: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    let mut units = 0usize;
    let mut truncated = false;
    for ch in s.chars() {
        if ch == '\r' || ch == '\n' {
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
                units = 0;
                if lines.len() >= max_lines {
                    truncated = true;
                    break;
                }
            }
            continue;
        }
        let w = if ch.is_ascii() { 1 } else { 2 };
        if units + w > max_units && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
            units = 0;
            if lines.len() >= max_lines {
                truncated = true;
                break;
            }
        }
        cur.push(ch);
        units += w;
    }
    if !truncated && !cur.is_empty() {
        lines.push(cur);
    } else if truncated {
        if let Some(last) = lines.last_mut() {
            last.push('…');
        }
    }
    lines
}

fn qr_expanded_row_height(title: &str) -> Option<f32> {
    let units: usize = title.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
    if units <= 30 {
        return None;
    }
    let lines = wrap_qr_lines(title, 48, 10);
    if lines.len() <= 1 && units <= 34 {
        return None;
    }
    Some(DROP_ROW_H + (lines.len() as f32) * 16.5 + 8.0)
}

fn translate_expanded_row_height(title: &str) -> Option<f32> {
    let lines = wrap_qr_lines(title, 38, 14);
    if lines.len() <= 1 {
        return None;
    }
    Some(DROP_ROW_H + ((lines.len() - 1) as f32) * 17.5 + 2.0)
}

fn rect_contains(r: Rect, x: f32, y: f32) -> bool {
    x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h
}

pub struct DropdownFrameApp {
    pub width: f32,
    pub height: f32,
    pub dark: bool,
    pub items: Vec<ResultItem>,
    pub row_icons: Vec<Option<Bitmap>>,
    pub selected: usize,
    pub hovered: Option<usize>,
    pub scroll_offset: usize,
    pub stats: IndexStats,
    pub toast: Option<String>,
    pub mode_menu: bool,
    pub context_menu: bool,
    pub show_toolbar: bool,
    pub category: FileCategory,
    pub size_filter: FileSizeFilter,
    pub time_filter: FileTimeFilter,
    pub sort_mode: FileSortMode,
    pub active_menu: ActiveToolbarMenu,
    pub toolbar_hover: Option<ToolbarHit>,
    pub action_hover: Option<(usize, FileRowAction)>,
}

impl DropdownFrameApp {
    pub fn layout(&self) -> DropdownLayout {
        let show_footer = self.show_toolbar && !(self.mode_menu || self.context_menu);
        DropdownLayout::compute_with_hover(
            self.width,
            &self.items,
            self.scroll_offset,
            self.show_toolbar && !(self.mode_menu || self.context_menu),
            show_footer,
            self.active_menu,
            self.size_filter,
            self.time_filter,
            self.sort_mode,
            if self.mode_menu || self.context_menu { None } else { self.hovered },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn desired_height_with_hover(
        width: f32,
        items: &[ResultItem],
        scroll_offset: usize,
        show_toolbar: bool,
        show_footer: bool,
        active_menu: ActiveToolbarMenu,
        size_filter: FileSizeFilter,
        time_filter: FileTimeFilter,
        sort_mode: FileSortMode,
        hovered: Option<usize>,
    ) -> f32 {
        DropdownLayout::compute_with_hover(
            width,
            items,
            scroll_offset,
            show_toolbar,
            show_footer,
            active_menu,
            size_filter,
            time_filter,
            sort_mode,
            hovered,
        )
        .total_h
    }

    #[allow(clippy::too_many_arguments)]
    pub fn desired_height(
        width: f32,
        items: &[ResultItem],
        scroll_offset: usize,
        show_toolbar: bool,
        show_footer: bool,
        active_menu: ActiveToolbarMenu,
        size_filter: FileSizeFilter,
        time_filter: FileTimeFilter,
        sort_mode: FileSortMode,
    ) -> f32 {
        DropdownLayout::compute(
            width,
            items,
            scroll_offset,
            show_toolbar,
            show_footer,
            active_menu,
            size_filter,
            time_filter,
            sort_mode,
        )
        .total_h
    }

    pub fn visible_count_from(items: &[ResultItem], scroll_offset: usize) -> usize {
        if items.is_empty() {
            return 0;
        }
        let mut h = 0.0f32;
        let mut count = 0usize;
        for item in items.iter().skip(scroll_offset) {
            let rh = if item.file_meta.is_some() { DROP_FILE_ROW_H } else { DROP_ROW_H };
            if count > 0 && (h + rh > DROP_MAX_LIST_H || count >= DROP_MAX_ROWS) {
                break;
            }
            h += rh;
            count += 1;
        }
        count
    }

    pub fn hit_toolbar(&self, mx: f32, my: f32) -> Option<ToolbarHit> {
        if !self.show_toolbar || self.mode_menu || self.context_menu {
            return None;
        }
        let lay = self.layout();
        match self.active_menu {
            ActiveToolbarMenu::Size => {
                for (f, r) in &lay.size_opt_rects {
                    if rect_contains(*r, mx, my) {
                        return Some(ToolbarHit::SizeOption(*f));
                    }
                }
            }
            ActiveToolbarMenu::Time => {
                for (f, r) in &lay.time_opt_rects {
                    if rect_contains(*r, mx, my) {
                        return Some(ToolbarHit::TimeOption(*f));
                    }
                }
            }
            ActiveToolbarMenu::Sort => {
                for (mode, r) in &lay.sort_opt_rects {
                    if rect_contains(*r, mx, my) {
                        return Some(ToolbarHit::SortOption(*mode));
                    }
                }
            }
            ActiveToolbarMenu::None => {}
        }
        if rect_contains(lay.sort_btn, mx, my) {
            return Some(ToolbarHit::SortButton);
        }
        if rect_contains(lay.time_btn, mx, my) {
            return Some(ToolbarHit::TimeButton);
        }
        if rect_contains(lay.size_btn, mx, my) {
            return Some(ToolbarHit::SizeButton);
        }
        for (cat, r) in &lay.cat_rects {
            if rect_contains(*r, mx, my) {
                return Some(ToolbarHit::Category(*cat));
            }
        }
        None
    }

    pub fn inside_popup_menu(&self, mx: f32, my: f32) -> bool {
        if self.active_menu == ActiveToolbarMenu::None || !self.show_toolbar {
            return false;
        }
        rect_contains(self.layout().popup_menu_rect, mx, my)
    }

    pub fn hit_row_action(&self, mx: f32, my: f32) -> Option<(usize, FileRowAction)> {
        if self.mode_menu || self.context_menu || self.active_menu != ActiveToolbarMenu::None {
            return None;
        }
        let lay = self.layout();
        for g in &lay.rows {
            let Some(item) = self.items.get(g.index) else {
                continue;
            };
            if !g.is_file_card {
                if is_qr_result_item(item) {
                    let has_open = matches!(item.alt_action, Some(ActionKind::Url { .. }));
                    for (act, br) in DropdownLayout::qr_action_buttons(g.rect, has_open) {
                        if rect_contains(br, mx, my) {
                            return Some((g.index, act));
                        }
                    }
                } else if is_http_server_item(item) {
                    for (act, br) in DropdownLayout::http_action_buttons(g.rect) {
                        if rect_contains(br, mx, my) {
                            return Some((g.index, act));
                        }
                    }
                }
                continue;
            }
            let Some(meta) = &item.file_meta else {
                continue;
            };
            if g.index != self.selected && self.hovered != Some(g.index) {
                continue;
            }
            if meta.is_dir {
                let (act, br) = DropdownLayout::dir_copy_button(g.rect);
                if rect_contains(br, mx, my) {
                    return Some((g.index, act));
                }
            } else {
                for (act, br) in DropdownLayout::action_buttons(g.rect) {
                    if rect_contains(br, mx, my) {
                        return Some((g.index, act));
                    }
                }
            }
        }
        None
    }

    pub fn hit_row(&self, mx: f32, my: f32) -> Option<usize> {
        let lay = self.layout();
        if self.active_menu != ActiveToolbarMenu::None && rect_contains(lay.popup_menu_rect, mx, my) {
            return None;
        }
        for g in &lay.rows {
            if rect_contains(g.rect, mx, my) {
                return Some(g.index);
            }
        }
        None
    }
}

impl App for DropdownFrameApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let pal = palette(self.dark);
        let w = self.width;
        let h = self.height;
        let dark = self.dark;
        let items = self.items.clone();
        let row_icons = self.row_icons.clone();
        let selected = self.selected;
        let hovered = self.hovered;
        let stats = self.stats.clone();
        let toast = self.toast.clone();
        let mode_menu = self.mode_menu;
        let context_menu = self.context_menu;
        let show_toolbar = self.show_toolbar && !(mode_menu || context_menu);
        let is_menu = mode_menu || context_menu;
        let category = self.category;
        let size_filter = self.size_filter;
        let time_filter = self.time_filter;
        let sort_mode = self.sort_mode;
        let active_menu = self.active_menu;
        let toolbar_hover = self.toolbar_hover;
        let action_hover = self.action_hover;
        let lay = self.layout();

        // 预先准备需要叠加渲染的系统文件小图标位置
        let mut icon_overlays: Vec<(f32, f32, Bitmap)> = Vec::new();
        for g in &lay.rows {
            if g.is_file_card {
                if let Some(Some(bmp)) = row_icons.get(g.index) {
                    let ix = g.rect.x + 11.0;
                    let iy = g.rect.y + (g.rect.h - 18.0) * 0.5;
                    icon_overlays.push((ix, iy, bmp.clone()));
                }
            }
        }

        let lay_bg = lay.clone();
        let lay_fg = lay.clone();
        let items_bg = items.clone();
        let row_icons_bg = row_icons.clone();

        ui.stack().size(w, h).children(|ui| {
            // 底层：面板边框阴影 + 工具栏 + 列表行 + 底栏
            ui.canvas(w, h).paint(move |p| {
                // 柔和双层阴影 + 精致 1px 描边 + 主体背景
                p.rounded(Rect::new(2.0, 4.0, w - 4.0, h - 4.0), 12.0, pal.shadow.alpha(pal.shadow.a * 0.65));
                p.rounded(Rect::new(2.0, 3.0, w - 4.0, h - 4.0), 11.0, pal.shadow);
                p.rounded(Rect::new(2.0, 2.0, w - 4.0, h - 5.0), 11.0, pal.drop_border);
                p.rounded(Rect::new(3.0, 3.0, w - 6.0, h - 7.0), 10.0, pal.drop_bg);

                // 顶部工具栏：分类标签胶囊 + 右侧排序下拉
                if show_toolbar {
                    let cf = Font::ui(12.0);
                    for (cat, r) in &lay_bg.cat_rects {
                        let is_sel = *cat == category;
                        let is_hov = toolbar_hover == Some(ToolbarHit::Category(*cat));
                        if is_sel {
                            p.rounded(*r, 7.0, pal.accent.alpha(if dark { 0.22 } else { 0.13 }));
                        } else if is_hov {
                            p.rounded(*r, 7.0, pal.row_hover);
                        }
                        let fg = if is_sel {
                            pal.accent
                        } else if is_hov {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        };
                        let label = cat.label();
                        let tw = p.measure(cf, label);
                        p.text(cf, (r.x + (r.w - tw) * 0.5, r.y + (r.h - 14.0) * 0.5), label, fg);
                    }

                    // 右侧 3 个筛选/排序下拉触发按钮：[大小 v] [日期 v] [修改时间 ↓ v]
                    let draw_dd = |p: &mut cpui::Painter<'_>, r: Rect, label: &str, active_val: bool, open: bool, hov: bool| {
                        let bg = if open || active_val {
                            pal.accent.alpha(if dark { 0.22 } else { 0.13 })
                        } else if hov {
                            pal.row_hover
                        } else {
                            pal.badge_bg
                        };
                        p.rounded(r, 7.0, bg);
                        let sf = Font::ui(11.5);
                        let fg = if open || active_val { pal.accent } else { pal.text_secondary };
                        p.text(sf, (r.x + 8.0, r.y + (r.h - 13.5) * 0.5), label, fg);
                        p.icon(
                            IconName::ChevronDown,
                            Rect::new(r.x + r.w - 16.0, r.y + (r.h - 11.0) * 0.5, 11.0, 11.0),
                            fg,
                        );
                    };
                    draw_dd(
                        p,
                        lay_bg.size_btn,
                        size_filter.label(),
                        size_filter != FileSizeFilter::Any,
                        active_menu == ActiveToolbarMenu::Size,
                        toolbar_hover == Some(ToolbarHit::SizeButton),
                    );
                    draw_dd(
                        p,
                        lay_bg.time_btn,
                        time_filter.label(),
                        time_filter != FileTimeFilter::Any,
                        active_menu == ActiveToolbarMenu::Time,
                        toolbar_hover == Some(ToolbarHit::TimeButton),
                    );
                    draw_dd(
                        p,
                        lay_bg.sort_btn,
                        sort_mode.label(),
                        false,
                        active_menu == ActiveToolbarMenu::Sort,
                        toolbar_hover == Some(ToolbarHit::SortButton),
                    );

                    // 精致分隔线
                    p.rounded(
                        Rect::new(lay_bg.row_x + 4.0, lay_bg.toolbar_y + DROP_TOOLBAR_H - 1.0, lay_bg.row_w - 8.0, 1.0),
                        0.0,
                        pal.divider,
                    );
                }

                // 列表内容
                if items_bg.is_empty() {
                    let has_filter = category != FileCategory::All
                        || size_filter != FileSizeFilter::Any
                        || time_filter != FileTimeFilter::Any;
                    let msg = if stats.total_entries == 0 && !stats.indexing {
                        "尚未建立索引：请在「设置」中选盘建索引，或配置 arke_data_dir"
                    } else if show_toolbar && has_filter {
                        "当前筛选条件下无匹配文件"
                    } else {
                        "无匹配项"
                    };
                    let mf = Font::ui(12.0);
                    let mw = p.measure(mf, msg);
                    let mx = if show_toolbar {
                        lay_bg.row_x + ((lay_bg.row_w - mw) * 0.5).max(8.0)
                    } else {
                        lay_bg.row_x + 12.0
                    };
                    let shown_msg = truncate_fit(p, mf, msg, (lay_bg.row_w - 16.0).max(40.0));
                    p.text(mf, (mx, lay_bg.list_top + 7.0), &shown_msg, pal.text_muted);
                } else {
                    for g in &lay_bg.rows {
                        let Some(item) = items_bg.get(g.index) else {
                            continue;
                        };
                        let row_r = g.rect;
                        let is_active = g.index == selected;
                        let is_hov = hovered == Some(g.index);

                        if is_active {
                            p.rounded(row_r, 7.0, pal.row_active);
                            if !is_menu {
                                // 左侧精致强调指示条
                                p.rounded(
                                    Rect::new(row_r.x + 2.0, row_r.y + 8.0, 2.5, row_r.h - 16.0),
                                    1.25,
                                    pal.accent,
                                );
                            }
                        } else if is_hov {
                            p.rounded(row_r, 7.0, pal.row_hover);
                        }

                        // 右键菜单最后一项前画一条细分隔线
                        if context_menu && g.index + 1 == items_bg.len() && items_bg.len() > 1 {
                            p.rounded(
                                Rect::new(row_r.x + 6.0, row_r.y - 1.0, row_r.w - 12.0, 1.0),
                                0.0,
                                pal.divider,
                            );
                        }

                        if g.is_file_card {
                            let meta = item.file_meta.as_ref().unwrap();
                            // 如果系统图标尚未加载成功，绘制优雅的矢量兜底图标
                            let has_bmp = matches!(row_icons_bg.get(g.index), Some(Some(_)));
                            if !has_bmp {
                                let fallback_icon = if meta.is_dir {
                                    IconName::Folder
                                } else {
                                    match FileCategory::ALL
                                        .iter()
                                        .copied()
                                        .find(|c| *c != FileCategory::All && c.matches(&item.title, false))
                                    {
                                        Some(FileCategory::Images) => IconName::Image,
                                        Some(FileCategory::Code) => IconName::Code,
                                        _ => IconName::FileText,
                                    }
                                };
                                let ic_col = if meta.is_dir { pal.accent } else { pal.text_secondary };
                                p.icon(
                                    fallback_icon,
                                    Rect::new(row_r.x + 11.0, row_r.y + (row_r.h - 18.0) * 0.5, 18.0, 18.0),
                                    ic_col,
                                );
                            }

                            let tx = row_r.x + 38.0;
                            let right_edge = row_r.x + row_r.w - 10.0;

                            // 判断是否显示右侧操作图标（悬停或选中时：文件 3 个图标，文件夹 1 个复制路径图标）
                            let show_actions = is_active || is_hov;
                            let mut line1_right = right_edge;

                            if show_actions {
                                if meta.is_dir {
                                    let (act, br) = DropdownLayout::dir_copy_button(row_r);
                                    let btn_hov = action_hover == Some((g.index, act));
                                    let bg = if btn_hov {
                                        pal.accent.alpha(if dark { 0.30 } else { 0.18 })
                                    } else if dark {
                                        Color::hex(0xFFFFFF).alpha(0.08)
                                    } else {
                                        Color::hex(0x000000).alpha(0.06)
                                    };
                                    let fg = if btn_hov { pal.accent } else { pal.text_secondary };
                                    p.rounded(br, 6.0, bg);
                                    p.icon(
                                        act.icon(),
                                        Rect::new(br.x + 4.5, br.y + 4.5, 13.0, 13.0),
                                        fg,
                                    );
                                    line1_right = right_edge - (ACTION_BTN_SIZE + 10.0);
                                } else {
                                    for (act, br) in DropdownLayout::action_buttons(row_r) {
                                        let btn_hov = action_hover == Some((g.index, act));
                                        let bg = if btn_hov {
                                            pal.accent.alpha(if dark { 0.30 } else { 0.18 })
                                        } else if dark {
                                            Color::hex(0xFFFFFF).alpha(0.08)
                                        } else {
                                            Color::hex(0x000000).alpha(0.06)
                                        };
                                        let fg = if btn_hov { pal.accent } else { pal.text_secondary };
                                        p.rounded(br, 6.0, bg);
                                        p.icon(
                                            act.icon(),
                                            Rect::new(br.x + 4.5, br.y + 4.5, 13.0, 13.0),
                                            fg,
                                        );
                                    }
                                    line1_right = right_edge - (ACTION_BTN_SIZE * 3.0 + ACTION_BTN_GAP * 2.0 + 10.0);
                                }
                            }

                            // 第一行右侧：文件大小（文件夹不显示大小）
                            let size_f = Font::ui(11.5);
                            if let Some(sz) = meta.size.filter(|_| !meta.is_dir) {
                                let sz_str = format_file_size(sz);
                                let sz_w = p.measure(size_f, &sz_str);
                                let sz_x = line1_right - sz_w;
                                p.text(size_f, (sz_x, row_r.y + 8.0), &sz_str, pal.text_secondary);
                                line1_right = sz_x - 10.0;
                            }

                            // 第一行左侧：文件名
                            let title_f = Font::ui(12.5);
                            let max_tw = (line1_right - tx).max(40.0);
                            let shown_title = truncate_fit(p, title_f, &item.title, max_tw);
                            p.text(title_f, (tx, row_r.y + 6.5), &shown_title, pal.text_primary);

                            // 第二行右侧：修改时间
                            let sub_f = Font::ui(11.0);
                            let mut line2_right = right_edge;
                            if let Some(mt) = meta.mtime {
                                let mt_str = format_mtime(mt);
                                if !mt_str.is_empty() {
                                    let mt_w = p.measure(sub_f, &mt_str);
                                    let mt_x = right_edge - mt_w;
                                    p.text(sub_f, (mt_x, row_r.y + 28.0), &mt_str, pal.text_muted);
                                    line2_right = mt_x - 12.0;
                                }
                            }

                            // 第二行左侧：所在目录路径（智能中间省略）
                            let max_pw = (line2_right - tx).max(40.0);
                            let shown_dir = truncate_middle_fit(p, sub_f, &item.subtitle, max_pw);
                            p.text(sub_f, (tx, row_r.y + 28.0), &shown_dir, pal.text_muted);
                        } else {
                            // 紧凑单行（规则 / 工具 / 模式菜单 / 上下文菜单）；长二维码结果在 hover 时自动展开多行
                            let title_f = Font::ui(12.5);
                            let is_qr_expanded = !is_menu
                                && is_qr_result_item(item)
                                && row_r.h > DROP_ROW_H + 2.0;
                            let header_h = row_r.h.min(DROP_ROW_H);
                            let tx = if context_menu {
                                row_r.x + 12.0
                            } else {
                                let bf = Font::ui(12.0);
                                let badge_bg = if is_active {
                                    pal.accent.alpha(0.90)
                                } else {
                                    pal.accent.alpha(0.14)
                                };
                                let badge_fg = if is_active {
                                    Color::hex(0xFFFFFF)
                                } else {
                                    pal.accent
                                };
                                let bw = (p.measure(bf, &item.badge) + 10.0).max(40.0);
                                let br = Rect::new(row_r.x + 8.0, row_r.y + 4.0, bw, header_h - 8.0);
                                p.rounded(br, 5.0, badge_bg);
                                let btw = p.measure(bf, &item.badge);
                                p.text(
                                    bf,
                                    (br.x + (br.w - btw) * 0.5, br.y + (br.h - 14.0) * 0.5),
                                    &item.badge,
                                    badge_fg,
                                );
                                br.x + br.w + 8.0
                            };

                            let is_qr = !is_menu && is_qr_result_item(item);
                            let is_http = !is_menu && is_http_server_item(item);
                            let qr_right_reserve = if is_qr {
                                let has_open = matches!(item.alt_action, Some(ActionKind::Url { .. }));
                                let btns = DropdownLayout::qr_action_buttons(row_r, has_open);
                                for (act, br) in &btns {
                                    let btn_hov = action_hover == Some((g.index, *act));
                                    let btn_bg = if btn_hov {
                                        pal.accent.alpha(0.18)
                                    } else if dark {
                                        Color::hex(0xFFFFFF).alpha(0.08)
                                    } else {
                                        Color::hex(0x000000).alpha(0.05)
                                    };
                                    let btn_fg = if btn_hov {
                                        pal.accent
                                    } else {
                                        pal.text_secondary
                                    };
                                    p.rounded(*br, 5.0, btn_bg);
                                    let ir = Rect::new(
                                        br.x + (br.w - 13.0) * 0.5,
                                        br.y + (br.h - 13.0) * 0.5,
                                        13.0,
                                        13.0,
                                    );
                                    p.icon(act.icon(), ir, btn_fg);
                                }
                                (btns.len() as f32) * (ACTION_BTN_SIZE + ACTION_BTN_GAP) + 8.0
                            } else if is_http {
                                let btns = DropdownLayout::http_action_buttons(row_r);
                                for (act, br) in &btns {
                                    let btn_hov = action_hover == Some((g.index, *act));
                                    let is_stop = *act == FileRowAction::HttpStop;
                                    let btn_bg = if btn_hov && is_stop {
                                        pal.err.alpha(0.24)
                                    } else if is_stop {
                                        pal.err.alpha(0.10)
                                    } else if btn_hov {
                                        pal.accent.alpha(0.18)
                                    } else if dark {
                                        Color::hex(0xFFFFFF).alpha(0.08)
                                    } else {
                                        Color::hex(0x000000).alpha(0.05)
                                    };
                                    let btn_fg = if is_stop {
                                        pal.err
                                    } else if btn_hov {
                                        pal.accent
                                    } else {
                                        pal.text_secondary
                                    };
                                    p.rounded(*br, 5.0, btn_bg);
                                    let ir = Rect::new(
                                        br.x + (br.w - 12.0) * 0.5,
                                        br.y + (br.h - 12.0) * 0.5,
                                        12.0,
                                        12.0,
                                    );
                                    p.icon(act.icon(), ir, btn_fg);
                                }
                                (btns.len() as f32) * (ACTION_BTN_SIZE + ACTION_BTN_GAP) + 8.0
                            } else {
                                0.0
                            };

                            let is_tr_expanded = !is_menu
                                && is_translate_result_item(item)
                                && row_r.h > DROP_ROW_H + 2.0;
                            if is_qr_expanded {
                                let tip_f = Font::ui(11.5);
                                p.text(
                                    tip_f,
                                    (tx, row_r.y + (header_h - 13.0) * 0.5),
                                    "点击复制完整内容",
                                    pal.text_muted,
                                );
                                let lines = wrap_qr_lines(&item.title, 48, 10);
                                let line_f = Font::ui(12.0);
                                let mut ly = row_r.y + DROP_ROW_H + 1.0;
                                for line in &lines {
                                    let shown = truncate_fit(p, line_f, line, (row_r.w - 20.0).max(40.0));
                                    p.text(line_f, (row_r.x + 10.0, ly), &shown, pal.text_primary);
                                    ly += 16.5;
                                }
                            } else if is_tr_expanded {
                                // 翻译结果原地向下展开：首行位置/字号与收起态完全一致，无提示文字和额外按钮，更丝滑
                                let lines = wrap_qr_lines(&item.title, 38, 14);
                                let avail_w = (row_r.x + row_r.w - 10.0 - tx).max(40.0);
                                let mut ly = row_r.y + (DROP_ROW_H - 14.0) * 0.5;
                                for line in &lines {
                                    let shown = truncate_fit(p, title_f, line, avail_w);
                                    p.text(title_f, (tx, ly), &shown, pal.text_primary);
                                    ly += 17.5;
                                }
                            } else {
                            let sub_f = Font::ui(11.5);
                            let right_text = if is_qr {
                                ""
                            } else if mode_menu
                                && (is_active || is_hov)
                                && !item.subtitle.is_empty()
                            {
                                item.subtitle.as_str()
                            } else if !is_menu && !item.subtitle.is_empty() {
                                item.subtitle.as_str()
                            } else {
                                ""
                            };

                            if !right_text.is_empty() {
                                let title_w = p.measure(title_f, &item.title);
                                let avail_total = (row_r.x + row_r.w - tx - 10.0 - qr_right_reserve).max(40.0);
                                let max_title_w = if is_menu {
                                    title_w.min(avail_total * 0.55)
                                } else {
                                    (avail_total * 0.52).min(title_w.max(80.0))
                                };
                                let shown_title = truncate_fit(p, title_f, &item.title, max_title_w);
                                let used_w = p.measure(title_f, &shown_title);
                                p.text(
                                    title_f,
                                    (tx, row_r.y + (row_r.h - 14.0) * 0.5),
                                    &shown_title,
                                    pal.text_primary,
                                );
                                let sub_avail = (avail_total - used_w - 10.0).max(0.0);
                                if sub_avail > 30.0 {
                                    let shown_sub = truncate_fit(p, sub_f, right_text, sub_avail);
                                    let sw = p.measure(sub_f, &shown_sub);
                                    p.text(
                                        sub_f,
                                        (
                                            row_r.x + row_r.w - sw - 10.0 - qr_right_reserve,
                                            row_r.y + (row_r.h - 14.0) * 0.5,
                                        ),
                                        &shown_sub,
                                        pal.text_muted,
                                    );
                                }
                            } else {
                                let max_tw = (row_r.x + row_r.w - tx - 10.0 - qr_right_reserve).max(40.0);
                                let shown_title = truncate_fit(p, title_f, &item.title, max_tw);
                                p.text(
                                    title_f,
                                    (tx, row_r.y + (row_r.h - 14.0) * 0.5),
                                    &shown_title,
                                    pal.text_primary,
                                );
                            }
                            }
                        }
                    }
                }

                // 底栏（仅文件搜索/筛选模式显示，避免与二维码/工具结果重叠）
                if show_toolbar {
                    let footer_y = lay_bg.footer_y;
                    p.rounded(
                        Rect::new(lay_bg.row_x + 4.0, footer_y, lay_bg.row_w - 8.0, 1.0),
                        0.0,
                        pal.divider,
                    );
                    let ff = Font::ui(11.0);
                    let left_status = if let Some(t) = toast {
                        t
                    } else if let Some((_, act)) = action_hover {
                        act.label().to_string()
                    } else if stats.indexing {
                        "索引构建中...".to_string()
                    } else if show_toolbar {
                        format!("{} 个结果", items_bg.len())
                    } else {
                        let mb = stats.total_bytes as f64 / (1024.0 * 1024.0);
                        format!("{} 项 · {:.1} MB", stats.total_entries, mb)
                    };
                    p.text(ff, (lay_bg.row_x + 8.0, footer_y + 6.0), &left_status, pal.text_muted);

                    if show_toolbar {
                        let hint = if !stats.has_meta && stats.total_entries > 0 {
                            "r:正则 · 建议重建索引 · 右键 菜单"
                        } else {
                            "r:正则 · ↵ 打开 · Ctrl+↵ 定位 · 右键 菜单"
                        };
                        let hw = p.measure(ff, hint);
                        p.text(
                            ff,
                            (lay_bg.row_x + lay_bg.row_w - hw - 8.0, footer_y + 6.0),
                            hint,
                            pal.text_muted,
                        );
                    }
                }
            });

            // 中间层：真实 Windows 系统文件/文件夹小图标（18×18）
            for (ix, iy, bmp) in &icon_overlays {
                ui.image(bmp).w(18.0).h(18.0).offset(*ix, *iy);
            }

            // 顶层：筛选 / 排序下拉菜单（展开时绘制在所有图标之上，100% 不透明）
            if show_toolbar && active_menu != ActiveToolbarMenu::None {
                ui.canvas(w, h).paint(move |p| {
                    let mr = lay_fg.popup_menu_rect;
                    p.rounded(Rect::new(mr.x, mr.y + 3.0, mr.w, mr.h), 9.0, pal.shadow);
                    p.rounded(
                        Rect::new(mr.x - 1.0, mr.y - 1.0, mr.w + 2.0, mr.h + 2.0),
                        9.0,
                        pal.drop_border,
                    );
                    let menu_bg = if dark {
                        Color::hex(0x26262C)
                    } else {
                        Color::hex(0xFFFFFF)
                    };
                    p.rounded(mr, 8.0, menu_bg);

                    let mf = Font::ui(12.0);
                    let draw_opt = |p: &mut cpui::Painter<'_>, r: Rect, label: &str, is_cur: bool, is_hov: bool| {
                        if is_hov {
                            p.rounded(r, 6.0, pal.row_hover);
                        } else if is_cur {
                            p.rounded(r, 6.0, pal.accent.alpha(if dark { 0.14 } else { 0.08 }));
                        }
                        if is_cur {
                            p.icon(
                                IconName::Check,
                                Rect::new(r.x + 8.0, r.y + (r.h - 12.0) * 0.5, 12.0, 12.0),
                                pal.accent,
                            );
                        }
                        let fg = if is_cur { pal.accent } else { pal.text_primary };
                        p.text(mf, (r.x + 26.0, r.y + (r.h - 14.0) * 0.5), label, fg);
                    };

                    match active_menu {
                        ActiveToolbarMenu::Size => {
                            for (f, r) in &lay_fg.size_opt_rects {
                                draw_opt(
                                    p,
                                    *r,
                                    f.menu_label(),
                                    *f == size_filter,
                                    toolbar_hover == Some(ToolbarHit::SizeOption(*f)),
                                );
                            }
                        }
                        ActiveToolbarMenu::Time => {
                            for (f, r) in &lay_fg.time_opt_rects {
                                draw_opt(
                                    p,
                                    *r,
                                    f.menu_label(),
                                    *f == time_filter,
                                    toolbar_hover == Some(ToolbarHit::TimeOption(*f)),
                                );
                            }
                        }
                        ActiveToolbarMenu::Sort => {
                            for (mode, r) in &lay_fg.sort_opt_rects {
                                draw_opt(
                                    p,
                                    *r,
                                    mode.menu_label(),
                                    *mode == sort_mode,
                                    toolbar_hover == Some(ToolbarHit::SortOption(*mode)),
                                );
                            }
                        }
                        ActiveToolbarMenu::None => {}
                    }
                });
            }
        });
    }
}
