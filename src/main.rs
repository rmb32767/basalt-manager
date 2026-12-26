#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod chat;
mod config;
mod engine;
mod gpu;
mod markdown;
mod miniblink;
mod params;
mod planner;
mod selfcheck;
mod smart;
mod theme;
mod tray;
mod ui;
mod util;
mod widgets;

use app::BasaltApp;
use config::{AppSettings, Store};
use params::{APP_NAME, APP_VERSION};
use std::io::Write;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::CreateMutexW;
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn load_icon() -> Option<eframe::egui::IconData> {
    let bytes = include_bytes!("../app.ico");
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Ico).ok()?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(eframe::egui::IconData { rgba: rgba.into_raw(), width, height })
}

fn main() -> eframe::Result<()> {
    // 禁止系统弹出“xxx.exe - 应用程序错误 / 找不到 xxx”等模态对话框。
    // 子进程（引擎、nvidia-smi、python 等）会继承该错误模式；当系统内存紧张导致
    // 子进程加载 DLL 失败（0xc0000142 / 0xc000012d）时，只在内部失败，不再弹框打断用户。
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX,
        };
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
        // 固定 AUMID：Win10/11 现代吐司通知需要进程级 AppUserModelID，
        // 与 MSI 开始菜单快捷方式的 System.AppUserModel.ID 一致。
        use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
        let aumid = wide("BasaltManager.Launcher");
        let _ = SetCurrentProcessExplicitAppUserModelID(aumid.as_ptr());
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args
        .first()
        .map(|s| s.trim_start_matches(['/', '-']).to_lowercase())
        .unwrap_or_default();

    // 无界面模式：selfcheck / apitest
    if first == "selfcheck" {
        let settings = AppSettings::load(&Store::load());
        let report = selfcheck::run_check(&settings);
        let text = report.to_text();
        let _ = std::io::stdout().write_all(text.as_bytes());
        if let Some(out) = args.get(1) {
            if !out.trim().is_empty() {
                let _ = std::fs::write(out, text.as_bytes());
            }
        }
        return Ok(());
    }
    if first == "apitest" {
        let settings = AppSettings::load(&Store::load());
        let out = args.get(1).cloned().unwrap_or_default();
        selfcheck::run_api_test(&settings, &out);
        return Ok(());
    }

    let autostart = args
        .iter()
        .any(|a| a.trim_start_matches(['/', '-']).eq_ignore_ascii_case("autostart"));

    // 单实例互斥量（与 VB 版同名，便于互相激活）；测试模式（chattest/uitest/runmock）不占互斥量
    let win_title = format!("{} {}", APP_NAME, APP_VERSION);
    let is_test_mode = matches!(first.as_str(), "chattest" | "uitest" | "runmock" | "webuitest" | "smarttest" | "mdtest");
    // 调试/录制用途：设置 BASALT_MULTI_INSTANCE=1 可跳过单实例互斥量，启动独立实例。
    let skip_single_instance = is_test_mode || std::env::var_os("BASALT_MULTI_INSTANCE").is_some();
    if !is_test_mode {
        tray::ensure_init();
    }
    #[cfg(windows)]
    let mutex = {
        let mut h: windows_sys::Win32::Foundation::HANDLE = std::ptr::null_mut();
        if !skip_single_instance {
            unsafe {
                let name = wide("Local\\BasaltLauncher_SingleInstance");
                let m = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
                if !m.is_null() {
                    let err = GetLastError();
                    if err == ERROR_ALREADY_EXISTS {
                        let title = wide(&win_title);
                        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
                        if !hwnd.is_null() {
                            ShowWindow(hwnd, SW_RESTORE);
                            SetForegroundWindow(hwnd);
                        }
                        CloseHandle(m);
                        return Ok(());
                    }
                }
                h = m;
            }
        }
        h
    };

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([1260.0, 880.0])
        .with_min_inner_size([1060.0, 720.0])
        .with_title(win_title.clone())
        .with_app_id(APP_NAME);
    if let Some(icon) = load_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let result = eframe::run_native(
        &win_title,
        options,
        Box::new(move |cc| {
            let mut app = BasaltApp::new(cc);
            app.handle_startup(autostart);
            Ok(Box::new(app))
        }),
    );

    #[cfg(windows)]
    unsafe {
        if !mutex.is_null() {
            CloseHandle(mutex);
        }
    }
    result
}
