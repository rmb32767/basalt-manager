//! 系统托盘图标与气泡通知（Shell_NotifyIconW）。
//!
//! 独立线程创建隐藏消息窗口并常驻托盘：
//!   - 左键单击/双击：请求显示主窗口（界面线程在 update 里读取 take_show）；
//!   - 右键：弹出菜单「显示主窗口 / 退出」；
//!   - toast()：发送气泡通知（Win10 显示为系统吐司）。

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, Once};

static HWND: AtomicIsize = AtomicIsize::new(0);
static SHOW_REQ: AtomicBool = AtomicBool::new(false);
static QUIT_REQ: AtomicBool = AtomicBool::new(false);
static WAKE_CB: Mutex<Option<Arc<dyn Fn() + Send + Sync>>> = Mutex::new(None);
static STARTED: Once = Once::new();

const WM_TRAY: u32 = 0x8000 + 0x51; // WM_APP + 0x51
const WM_TRAY_TOAST: u32 = 0x8000 + 0x52; // WM_APP + 0x52：托盘线程内发送气泡通知

static TOAST_DATA: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn fill_w(dst: &mut [u16], s: &str) {
    for v in dst.iter_mut() {
        *v = 0;
    }
    if dst.is_empty() {
        return;
    }
    for (i, u) in s.encode_utf16().take(dst.len() - 1).enumerate() {
        dst[i] = u;
    }
}

fn notify() {
    let cb = match WAKE_CB.lock() {
        Ok(g) => g.clone(),
        Err(e) => e.into_inner().clone(),
    };
    if let Some(f) = cb {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f()));
    }
}

/// 注册托盘事件唤醒回调（一般是 egui Context::request_repaint）。
pub fn set_wake<F: Fn() + Send + Sync + 'static>(f: F) {
    {
        let mut g = match WAKE_CB.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        *g = Some(Arc::new(f));
    }
    ensure_init();
}

/// 启动托盘线程（幂等）。测试模式下不调用。
pub fn ensure_init() {
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("tray".into()).spawn(tray_thread);
    });
}

/// 是否有“显示主窗口”请求（读取后清除）。
pub fn take_show() -> bool {
    SHOW_REQ.swap(false, Ordering::SeqCst)
}

/// 是否有“退出程序”请求（读取后清除）。
pub fn take_quit() -> bool {
    QUIT_REQ.swap(false, Ordering::SeqCst)
}

/// 发送气泡通知（Win10 显示为系统吐司）。托盘未初始化时静默忽略。
/// 通过 PostMessage 交给托盘线程调用 Shell_NotifyIconW，调用方（如智能启动管理器）
/// 不会被 Shell 调用阻塞。
pub fn toast(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
    let h = HWND.load(Ordering::SeqCst);
    if h == 0 {
        return;
    }
    {
        let mut g = match TOAST_DATA.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        *g = (title.to_string(), text.to_string());
    }
    unsafe {
        PostMessageW(h as windows_sys::Win32::Foundation::HWND, WM_TRAY, 0, WM_TRAY_TOAST as isize);
    }
}

/// 在托盘线程内真正调用 Shell_NotifyIconW 显示气泡。
fn toast_now() {
    use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, NIF_INFO, NIIF_INFO, NIM_MODIFY, NOTIFYICONDATAW};
    let h = HWND.load(Ordering::SeqCst);
    if h == 0 {
        return;
    }
    let (title, text) = {
        let g = match TOAST_DATA.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        g.clone()
    };
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = h as windows_sys::Win32::Foundation::HWND;
        nid.uID = 1;
        nid.uFlags = NIF_INFO;
        fill_w(&mut nid.szInfo, &text);
        fill_w(&mut nid.szInfoTitle, &title);
        nid.dwInfoFlags = NIIF_INFO;
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// 移除托盘图标（退出前调用，避免残留幽灵图标）。
pub fn remove() {
    use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, NIM_DELETE, NOTIFYICONDATAW};
    let h = HWND.swap(0, Ordering::SeqCst);
    if h == 0 {
        return;
    }
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = h as windows_sys::Win32::Foundation::HWND;
        nid.uID = 1;
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DefWindowProcW, DestroyMenu, GetCursorPos, SetForegroundWindow,
        TrackPopupMenu, MF_SEPARATOR, MF_STRING, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
        WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP,
    };
    if msg == WM_TRAY {
        let ev = (lparam & 0xFFFF) as u32;
        if ev == WM_TRAY_TOAST {
            toast_now();
        } else if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
            SHOW_REQ.store(true, Ordering::SeqCst);
            notify();
        } else if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
            unsafe {
                let menu = CreatePopupMenu();
                if !menu.is_null() {
                    let s1 = wide("显示主窗口");
                    let s2 = wide("退出");
                    AppendMenuW(menu, MF_STRING, 1, s1.as_ptr());
                    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                    AppendMenuW(menu, MF_STRING, 2, s2.as_ptr());
                    let mut pt = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut pt);
                    SetForegroundWindow(hwnd);
                    let cmd = TrackPopupMenu(
                        menu,
                        TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_BOTTOMALIGN,
                        pt.x,
                        pt.y,
                        0,
                        hwnd,
                        std::ptr::null(),
                    );
                    DestroyMenu(menu);
                    if cmd == 1 {
                        SHOW_REQ.store(true, Ordering::SeqCst);
                        notify();
                    } else if cmd == 2 {
                        QUIT_REQ.store(true, Ordering::SeqCst);
                        notify();
                    }
                }
            }
        }
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn tray_thread() {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, GetMessageW, LoadIconW, RegisterClassW, TranslateMessage,
        IDI_APPLICATION, MSG, WNDCLASSW, WS_POPUP,
    };
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls_name = wide("BasaltLauncherTrayWnd");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_name.as_ptr(),
        };
        RegisterClassW(&wc);
        let title = wide("BasaltLauncherTray");
        let hwnd = CreateWindowExW(
            0,
            cls_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }
        HWND.store(hwnd as isize, Ordering::SeqCst);
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        fill_w(&mut nid.szTip, "Basalt 启动器");
        Shell_NotifyIconW(NIM_ADD, &nid);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
