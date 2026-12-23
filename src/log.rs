//! 轻量文件日志（按工作区规范统一写入 <exe_dir>\data\oneinput.log）。

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static LOG_LOCK: Mutex<()> = Mutex::new(());

fn log_path() -> PathBuf {
    crate::config::data_dir().join("oneinput.log")
}

fn write_line(level: &str, msg: impl AsRef<str>) {
    let _guard = LOG_LOCK.lock().ok();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path()) {
        let _ = writeln!(f, "[{ts}] [{level}] {}", msg.as_ref());
    }
}

pub fn info(msg: impl AsRef<str>) {
    write_line("INFO", msg);
}

pub fn warn(msg: impl AsRef<str>) {
    write_line("WARN", msg);
}
