#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod arke_build;
mod arke_index;
mod config;
mod http_server;
mod indexer;
mod log;
mod overlay;
mod rules;
mod settings;
mod shell_icon;
mod surface;
mod theme;
mod tools;
mod ui;

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let msg = format!("PANIC: {info}");
        log::warn(&msg);
        let title = wide("OneInput 发生错误");
        let body = wide(&msg);
        unsafe {
            MessageBoxW(std::ptr::null_mut(), body.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
        }
    }));
    if std::env::args().any(|a| a == "--settings") {
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        settings::run_settings_process();
        return;
    }

    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mutex_name = wide("Local\\OneInput.SingleInstance");
        let _mutex = CreateMutexW(std::ptr::null(), 1, mutex_name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
    }

    log::info("OneInput 启动");
    let cfg = config::AppConfig::load();
    overlay::run(cfg);
}
