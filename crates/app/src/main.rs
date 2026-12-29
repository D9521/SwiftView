#![windows_subsystem = "windows"]

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::panic;
use std::path::PathBuf;

use swiftview_core::config::AppConfig;

fn main() {
    install_crash_hook();

    let run_result = panic::catch_unwind(|| {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.first().map(String::as_str) == Some("--self-verify")
            && let (Some(bench_dir), Some(archive), Some(out_file)) =
                (args.get(1), args.get(2), args.get(3))
        {
            if let Err(err) = swiftview_win32_ui::run_self_verify(
                &PathBuf::from(bench_dir),
                &PathBuf::from(archive),
                &PathBuf::from(out_file),
            ) {
                write_crash_log(&format!("self-verify error: {err}"));
            }
            return;
        }

        let initial_path = args.first().map(PathBuf::from);
        if let Err(err) = swiftview_win32_ui::run_app(initial_path) {
            write_crash_log(&format!("fatal runtime error: {err}"));
        }
    });

    if let Err(payload) = run_result {
        let msg = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic payload".to_owned());
        write_crash_log(&format!("caught panic: {msg}"));
    }
}

fn install_crash_hook() {
    panic::set_hook(Box::new(|info| {
        write_crash_log(&format!("panic hook: {info}"));
    }));
}

const MAX_CRASH_LOG_BYTES: u64 = 512 * 1024;

fn write_crash_log(message: &str) {
    let Ok(dir) = AppConfig::app_data_dir() else {
        return;
    };
    let _mk = fs::create_dir_all(&dir);
    let path = dir.join("crash.log");
    // Bound crash.log size to <= 512 KiB via simple 1-generation rotation.
    if let Ok(meta) = fs::metadata(&path)
        && meta.len() >= MAX_CRASH_LOG_BYTES
    {
        let backup = dir.join("crash.log.old");
        let _rm = fs::remove_file(&backup);
        let _mv = fs::rename(&path, &backup);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let _w = writeln!(file, "[{ts}] {message}");
    }
}
