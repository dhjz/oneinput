//! 提取并缓存 Windows 系统自带文件/文件夹小图标（SHGetFileInfoW → cpui::Bitmap）。
//! - 文件夹统一复用 `"__DIR__"`（盘符根目录除外）
//! - `.exe` / `.lnk` / `.ico` / `.url` / `.msi` 按完整路径缓存以呈现真实独立图标
//! - 其余普通文件按扩展名 + `SHGFI_USEFILEATTRIBUTES` 缓存，零磁盘 IO、微秒级命中

use std::collections::HashMap;
use std::path::Path;

use cpui::Bitmap;

const MAX_CACHE_ENTRIES: usize = 256;

#[derive(Default)]
pub struct ShellIconCache {
    map: HashMap<String, Option<Bitmap>>,
}

impl ShellIconCache {
    pub fn get(&mut self, path: &str, is_dir: bool) -> Option<Bitmap> {
        let key = cache_key(path, is_dir);
        if let Some(cached) = self.map.get(&key) {
            return cached.clone();
        }
        if self.map.len() >= MAX_CACHE_ENTRIES {
            self.map.clear();
        }
        let bmp = load_shell_small_icon(path, is_dir)
            .and_then(|(w, h, rgba)| Bitmap::from_rgba(w, h, rgba));
        self.map.insert(key, bmp.clone());
        bmp
    }
}

fn cache_key(path: &str, is_dir: bool) -> String {
    if is_dir {
        // 盘符根目录如 C:\ 单独缓存以显示磁盘图标
        if path.len() <= 3 && path.as_bytes().get(1) == Some(&b':') {
            return format!("__ROOT__{}", path.to_lowercase());
        }
        return "__DIR__".to_string();
    }
    let lower = path.to_lowercase();
    let ext = Path::new(&lower)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if matches!(ext, "exe" | "lnk" | "ico" | "url" | "msi") {
        lower
    } else if ext.is_empty() {
        "__NOEXT__".to_string()
    } else {
        format!("__EXT__.{ext}")
    }
}

#[cfg(windows)]
fn load_shell_small_icon(path: &str, is_dir: bool) -> Option<(u32, u32, Vec<u8>)> {
    use windows_sys::Win32::Graphics::Gdi::{
        BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, DeleteObject, GetDC,
        GetDIBits, GetObjectW, ReleaseDC,
    };
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows_sys::Win32::UI::Shell::{
        SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

    let norm = path.replace('/', "\\");
    let ext_lower = Path::new(&norm)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    let is_root = is_dir && norm.len() <= 3 && norm.as_bytes().get(1) == Some(&b':');
    let use_attrs = !is_root && (is_dir || !matches!(ext_lower.as_str(), "exe" | "lnk" | "ico" | "url" | "msi"));

    let query_target = if use_attrs {
        if is_dir {
            "folder".to_string()
        } else if ext_lower.is_empty() {
            "file".to_string()
        } else {
            format!("file.{ext_lower}")
        }
    } else {
        norm
    };

    let wp: Vec<u16> = query_target
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let attrs = if is_dir {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_NORMAL
    };
    let flags = SHGFI_ICON | SHGFI_SMALLICON | if use_attrs { SHGFI_USEFILEATTRIBUTES } else { 0 };

    unsafe {
        let _ = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut sfi: SHFILEINFOW = std::mem::zeroed();
        let ok = SHGetFileInfoW(
            wp.as_ptr(),
            attrs,
            &mut sfi,
            std::mem::size_of::<SHFILEINFOW>() as u32,
            flags,
        );
        if ok == 0 || sfi.hIcon.is_null() {
            return None;
        }

        let mut ii: ICONINFO = std::mem::zeroed();
        if GetIconInfo(sfi.hIcon, &mut ii) == 0 {
            DestroyIcon(sfi.hIcon);
            return None;
        }

        let mut bm: BITMAP = std::mem::zeroed();
        let got_bm = !ii.hbmColor.is_null()
            && GetObjectW(
                ii.hbmColor as _,
                std::mem::size_of::<BITMAP>() as i32,
                &mut bm as *mut _ as *mut _,
            ) != 0;

        let result = if got_bm && bm.bmWidth > 0 && bm.bmHeight > 0 {
            let w = bm.bmWidth as u32;
            let h = bm.bmHeight as u32;
            let hdc = GetDC(std::ptr::null_mut());
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut buf = vec![0u8; (w * h * 4) as usize];
            let lines = GetDIBits(
                hdc,
                ii.hbmColor,
                0,
                h,
                buf.as_mut_ptr() as *mut _,
                &mut bi,
                DIB_RGB_COLORS,
            );
            let mut has_alpha = false;
            if lines > 0 {
                for px in buf.chunks_exact_mut(4) {
                    px.swap(0, 2); // BGRA -> RGBA
                    if px[3] != 0 {
                        has_alpha = true;
                    }
                }
                if !has_alpha && !ii.hbmMask.is_null() {
                    let mut mask = vec![0u8; (w * h * 4) as usize];
                    if GetDIBits(
                        hdc,
                        ii.hbmMask,
                        0,
                        h,
                        mask.as_mut_ptr() as *mut _,
                        &mut bi,
                        DIB_RGB_COLORS,
                    ) > 0
                    {
                        for (px, m) in buf.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                            px[3] = if m[0] == 0 { 255 } else { 0 };
                        }
                    } else {
                        for px in buf.chunks_exact_mut(4) {
                            px[3] = 255;
                        }
                    }
                }
            }
            ReleaseDC(std::ptr::null_mut(), hdc);
            if lines > 0 { Some((w, h, buf)) } else { None }
        } else {
            None
        };

        if !ii.hbmColor.is_null() {
            DeleteObject(ii.hbmColor as _);
        }
        if !ii.hbmMask.is_null() {
            DeleteObject(ii.hbmMask as _);
        }
        DestroyIcon(sfi.hIcon);
        result
    }
}

#[cfg(not(windows))]
fn load_shell_small_icon(_path: &str, _is_dir: bool) -> Option<(u32, u32, Vec<u8>)> {
    None
}
