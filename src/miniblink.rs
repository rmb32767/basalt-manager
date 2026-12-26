//! miniblink（mb.dll）C API 动态加载封装，对应 VB 版 MbApi 模块。
//! 全部导出函数均为 __stdcall；在 x64 下与 system 调用约定一致。
//!
//! 内置 WebUI 采用“无窗口离屏渲染”：mbCreateWebView 创建不创建真实窗口的视图，
//! mbSetAutoDrawToHwnd(FALSE) + mbOnPaintBitUpdated 回调拿到 BGRA 帧缓冲，
//! 由 egui 上传为纹理绘制；鼠标/键盘事件通过 mbFire* 系列函数转发给内核。
//!
//! 线程模型：所有可能阻塞或回调重入的 miniblink 调用都经 channel 交给独立的
//! `mb-host` 工作线程顺序执行；界面线程只投递命令（永不等待内核），
//! 内核回调/唤醒线程/工作线程中的 panic 都被捕获，Mutex 中毒自动恢复。

#![allow(dead_code)]

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, Once, OnceLock};

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(lp_lib_file_name: *const u16, h_file: *mut c_void, dw_flags: u32) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
    fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
    fn GetLastError() -> u32;
}

const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;
const MB_WINDOW_TYPE_CONTROL: i32 = 2;

/// miniblink 矩形（mbRect）
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MbRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// 位图更新回调：webView, param, buffer(BGRA 全帧), dirty rect, width, height
type PaintBitCb = unsafe extern "system" fn(isize, *mut c_void, *const c_void, *const MbRect, i32, i32);

pub struct MbApi {
    init: unsafe extern "system" fn(*mut c_void),
    create_web_window: unsafe extern "system" fn(i32, *mut c_void, i32, i32, i32, i32) -> *mut c_void,
    create_web_view: unsafe extern "system" fn() -> *mut c_void,
    destroy_web_view: unsafe extern "system" fn(*mut c_void),
    show_window: unsafe extern "system" fn(*mut c_void, i32),
    resize: unsafe extern "system" fn(*mut c_void, i32, i32),
    move_window: unsafe extern "system" fn(*mut c_void, i32, i32, i32, i32),
    load_url: unsafe extern "system" fn(*mut c_void, *const u8),
    reload: unsafe extern "system" fn(*mut c_void),
    stop_loading: unsafe extern "system" fn(*mut c_void),
    set_navigation_to_new_window_enable: unsafe extern "system" fn(*mut c_void, i32),
    set_context_menu_enabled: unsafe extern "system" fn(*mut c_void, i32),
    set_handle: unsafe extern "system" fn(*mut c_void, *mut c_void),
    set_auto_draw_to_hwnd: unsafe extern "system" fn(*mut c_void, i32),
    on_paint_bit_updated: unsafe extern "system" fn(*mut c_void, PaintBitCb, *mut c_void),
    set_zoom_factor: unsafe extern "system" fn(*mut c_void, f32),
    fire_mouse_event: unsafe extern "system" fn(*mut c_void, u32, i32, i32, u32) -> i32,
    fire_mouse_wheel_event: unsafe extern "system" fn(*mut c_void, i32, i32, i32, u32) -> i32,
    fire_context_menu_event: unsafe extern "system" fn(*mut c_void, i32, i32, u32) -> i32,
    fire_key_down: unsafe extern "system" fn(*mut c_void, u32, u32, i32) -> i32,
    fire_key_up: unsafe extern "system" fn(*mut c_void, u32, u32, i32) -> i32,
    fire_key_press: unsafe extern "system" fn(*mut c_void, u32, u32, i32) -> i32,
    set_focus: unsafe extern "system" fn(*mut c_void),
    kill_focus: unsafe extern "system" fn(*mut c_void),
    get_cursor_info_type: unsafe extern "system" fn(*mut c_void) -> i32,
    set_mouse_enabled: unsafe extern "system" fn(*mut c_void, i32),
    editor_select_all: unsafe extern "system" fn(*mut c_void),
    editor_copy: unsafe extern "system" fn(*mut c_void),
    editor_cut: unsafe extern "system" fn(*mut c_void),
    editor_paste: unsafe extern "system" fn(*mut c_void),
}

unsafe fn sym<T: Copy>(h: *mut c_void, name: &str) -> Result<T, String> {
    let c = std::ffi::CString::new(name).map_err(|e| format!("miniblink 初始化失败：{}", e))?;
    let p = GetProcAddress(h, c.as_ptr() as *const u8);
    if p.is_null() {
        return Err(format!("miniblink 初始化失败：缺少导出函数 {}", name));
    }
    let slot = p as usize;
    Ok(std::mem::transmute_copy::<usize, T>(&slot))
}

fn load_and_init() -> Result<MbApi, String> {
    let path = crate::config::config_dir().join("mb.dll");
    if !path.is_file() {
        return Err("缺少 mb.dll（请放在程序目录）".to_string());
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let h = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    if h.is_null() {
        let code = unsafe { GetLastError() };
        return Err(format!("miniblink 初始化失败：无法加载 mb.dll（错误码 {}）", code));
    }
    let build = || -> Result<MbApi, String> {
        unsafe {
            Ok(MbApi {
                init: sym(h, "mbInit")?,
                create_web_window: sym(h, "mbCreateWebWindow")?,
                create_web_view: sym(h, "mbCreateWebView")?,
                destroy_web_view: sym(h, "mbDestroyWebView")?,
                show_window: sym(h, "mbShowWindow")?,
                resize: sym(h, "mbResize")?,
                move_window: sym(h, "mbMoveWindow")?,
                load_url: sym(h, "mbLoadURL")?,
                reload: sym(h, "mbReload")?,
                stop_loading: sym(h, "mbStopLoading")?,
                set_navigation_to_new_window_enable: sym(h, "mbSetNavigationToNewWindowEnable")?,
                set_context_menu_enabled: sym(h, "mbSetContextMenuEnabled")?,
                set_handle: sym(h, "mbSetHandle")?,
                set_auto_draw_to_hwnd: sym(h, "mbSetAutoDrawToHwnd")?,
                on_paint_bit_updated: sym(h, "mbOnPaintBitUpdated")?,
                set_zoom_factor: sym(h, "mbSetZoomFactor")?,
                fire_mouse_event: sym(h, "mbFireMouseEvent")?,
                fire_mouse_wheel_event: sym(h, "mbFireMouseWheelEvent")?,
                fire_context_menu_event: sym(h, "mbFireContextMenuEvent")?,
                fire_key_down: sym(h, "mbFireKeyDownEvent")?,
                fire_key_up: sym(h, "mbFireKeyUpEvent")?,
                fire_key_press: sym(h, "mbFireKeyPressEvent")?,
                set_focus: sym(h, "mbSetFocus")?,
                kill_focus: sym(h, "mbKillFocus")?,
                get_cursor_info_type: sym(h, "mbGetCursorInfoType")?,
                set_mouse_enabled: sym(h, "mbSetMouseEnabled")?,
                editor_select_all: sym(h, "mbEditorSelectAll")?,
                editor_copy: sym(h, "mbEditorCopy")?,
                editor_cut: sym(h, "mbEditorCut")?,
                editor_paste: sym(h, "mbEditorPaste")?,
            })
        }
    };
    match build() {
        Ok(api) => {
            unsafe { (api.init)(std::ptr::null_mut()) };
            Ok(api)
        }
        Err(e) => {
            unsafe { FreeLibrary(h) };
            Err(e)
        }
    }
}

static API: OnceLock<Result<MbApi, String>> = OnceLock::new();

/// 加载内核一次；缺库或架构不匹配时返回错误文字，不抛给 UI。
/// 注意：仅由 mb-host 工作线程调用，界面线程不要直接调用（会触发 mbInit）。
pub fn api() -> Result<&'static MbApi, String> {
    match API.get_or_init(load_and_init) {
        Ok(a) => Ok(a),
        Err(e) => Err(e.clone()),
    }
}

// ---------------- 失败信息（工作线程 → 界面线程） ----------------

static FAIL: Mutex<Option<String>> = Mutex::new(None);

fn set_fail(msg: impl Into<String>) {
    let mut g = match FAIL.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    if g.is_none() {
        *g = Some(msg.into());
    }
}

fn clear_fail() {
    let mut g = match FAIL.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    *g = None;
}

/// 取走工作线程报告的最近一次错误（没有则返回 None）。
pub fn take_fail() -> Option<String> {
    let mut g = match FAIL.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    g.take()
}

// ---------------- 离屏帧缓冲 ----------------

struct FrameState {
    width: usize,
    height: usize,
    /// 当前写入缓冲（BGRA 全帧）
    bgra: Vec<u8>,
    /// 空闲缓冲（与 bgra 交换，避免每帧克隆/分配）
    spare: Vec<u8>,
    dirty: bool,
    full: bool,
    rx: usize,
    ry: usize,
    rw: usize,
    rh: usize,
    seq: u64,
}

static FRAME: Mutex<FrameState> = Mutex::new(FrameState {
    width: 0,
    height: 0,
    bgra: Vec::new(),
    spare: Vec::new(),
    dirty: false,
    full: false,
    rx: 0,
    ry: 0,
    rw: 0,
    rh: 0,
    seq: 0,
});

/// 当前存在的离屏视图（回调只接受它的帧，销毁后旧回调直接忽略）
static VIEW: AtomicIsize = AtomicIsize::new(0);
/// 是否有页面正在显示 WebUI：只有此时才唤醒 egui 重绘，离开页面后不再后台刷新界面
static ACTIVE_ON: AtomicBool = AtomicBool::new(false);
/// 有帧被 try_lock 跳过时置位，下一次回调整帧拷贝
static NEED_FULL: AtomicBool = AtomicBool::new(false);
/// 当前光标类型（工作线程更新，界面线程原子读取，绝不跨线程调用内核）
static CURSOR: AtomicI32 = AtomicI32::new(0);

// 唤醒机制：绘制回调可能运行在内核渲染线程上，绝不能在里面直接调用 egui（会抢 egui 的上下文锁，
// 而界面线程此时可能正同步调用 miniblink 等待渲染线程 → 死锁挂起）。
// 因此回调只置位并通知独立的唤醒线程，由唤醒线程去调用 egui 的 request_repaint。
static WAKE_FLAG: Mutex<bool> = Mutex::new(false);
static WAKE_CV: Condvar = Condvar::new();
static WAKE_CB: Mutex<Option<Arc<dyn Fn() + Send + Sync>>> = Mutex::new(None);

/// 设置当前活跃（正在显示）的离屏视图；传 0 表示没有页面在显示 WebUI。
pub fn set_active(view: isize) {
    ACTIVE_ON.store(view != 0, Ordering::Relaxed);
}

/// 取消唤醒回调（退出销毁视图前调用，避免销毁过程中回调重入 egui）。
pub fn clear_wake() {
    let mut g = match WAKE_CB.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    *g = None;
}

/// 退出时与视图“脱钩”：之后到达的绘制回调立即返回，且不再唤醒 egui。
/// 不调用任何可能阻塞的 miniblink 接口，避免剪贴板/渲染线程状态导致退出卡死。
pub fn detach() {
    VIEW.store(0, Ordering::Relaxed);
    ACTIVE_ON.store(false, Ordering::Relaxed);
    NEED_FULL.store(false, Ordering::Relaxed);
    CURSOR.store(0, Ordering::Relaxed);
    clear_wake();
    reset_frame();
}

fn wake() {
    let mut g = match WAKE_FLAG.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    *g = true;
    WAKE_CV.notify_one();
}

fn ensure_notifier() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("mb-wake".into()).spawn(|| loop {
            let mut g = match WAKE_FLAG.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            while !*g {
                g = match WAKE_CV.wait(g) {
                    Ok(g) => g,
                    Err(e) => e.into_inner(),
                };
            }
            *g = false;
            drop(g);
            let cb = match WAKE_CB.lock() {
                Ok(g) => g.clone(),
                Err(e) => e.into_inner().clone(),
            };
            if let Some(f) = cb {
                // 回调异常不能弄死唤醒线程（否则后续新帧再也不会触发重绘）
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f()));
            }
        });
    });
}

/// 注册“有新帧/需要重绘”时的唤醒回调（一般是 egui Context::request_repaint）。
/// 实际调用在独立线程中进行，绘制回调不会因此阻塞。
pub fn set_wake<F: Fn() + Send + Sync + 'static>(f: F) {
    {
        let mut g = match WAKE_CB.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        *g = Some(Arc::new(f));
    }
    ensure_notifier();
}

unsafe extern "system" fn on_paint_bit(
    view: isize,
    _param: *mut c_void,
    buffer: *const c_void,
    rect: *const MbRect,
    width: i32,
    height: i32,
) {
    // 回调运行在内核线程：任何异常都必须就地吞掉，不能向外展开
    let _ = std::panic::catch_unwind(|| {
        on_paint_bit_inner(view, buffer, rect, width, height);
    });
}

fn on_paint_bit_inner(view: isize, buffer: *const c_void, rect: *const MbRect, width: i32, height: i32) {
    if view == 0 || VIEW.load(Ordering::Relaxed) != view {
        return;
    }
    if buffer.is_null() || width <= 0 || height <= 0 {
        return;
    }
    let (w, h) = (width as usize, height as usize);
    let len = match w.checked_mul(h).and_then(|n| n.checked_mul(4)) {
        Some(n) => n,
        None => return,
    };
    if len == 0 || len > 512 * 1024 * 1024 {
        return;
    }
    // 脏矩形（内核 buffer 始终是整帧，r 标出本次变化的区域）
    let mut x0 = 0usize;
    let mut y0 = 0usize;
    let mut x1 = w;
    let mut y1 = h;
    let mut is_full = true;
    if !rect.is_null() {
        let r = unsafe { *rect };
        if r.w > 0 && r.h > 0 {
            let ax0 = r.x.max(0) as usize;
            let ay0 = r.y.max(0) as usize;
            let ax1 = ((r.x.saturating_add(r.w)).max(0) as usize).min(w);
            let ay1 = ((r.y.saturating_add(r.h)).max(0) as usize).min(h);
            if ax1 > ax0 && ay1 > ay0 {
                x0 = ax0;
                y0 = ay0;
                x1 = ax1;
                y1 = ay1;
                is_full = x0 == 0 && y0 == 0 && x1 == w && y1 == h;
            }
        }
    }
    // 只尝试加锁，绝不阻塞等待界面线程（界面线程可能正持有/等待任何锁）
    let Ok(mut f) = FRAME.try_lock() else {
        NEED_FULL.store(true, Ordering::Relaxed);
        if ACTIVE_ON.load(Ordering::Relaxed) {
            wake();
        }
        return;
    };
    let resized = f.width != w || f.height != h || f.bgra.len() != len;
    if resized {
        f.width = w;
        f.height = h;
        f.bgra.resize(len, 0);
    }
    let need_full = NEED_FULL.swap(false, Ordering::Relaxed);
    let src = unsafe { std::slice::from_raw_parts(buffer as *const u8, len) };
    if is_full || resized || need_full {
        f.bgra.copy_from_slice(src);
        is_full = true;
    } else {
        let stride = w * 4;
        let n = (x1 - x0) * 4;
        for row in y0..y1 {
            let off = row * stride + x0 * 4;
            f.bgra[off..off + n].copy_from_slice(&src[off..off + n]);
        }
    }
    if resized || is_full {
        f.dirty = true;
        f.full = true;
        f.rx = 0;
        f.ry = 0;
        f.rw = w;
        f.rh = h;
    } else if !f.dirty {
        f.dirty = true;
        f.full = false;
        f.rx = x0;
        f.ry = y0;
        f.rw = x1 - x0;
        f.rh = y1 - y0;
    } else if !f.full {
        let ux0 = f.rx.min(x0);
        let uy0 = f.ry.min(y0);
        let ux1 = (f.rx + f.rw).max(x1);
        let uy1 = (f.ry + f.rh).max(y1);
        f.rx = ux0;
        f.ry = uy0;
        f.rw = ux1 - ux0;
        f.rh = uy1 - uy0;
        if f.rx == 0 && f.ry == 0 && f.rw == w && f.rh == h {
            f.full = true;
        }
    }
    f.seq = f.seq.wrapping_add(1);
    drop(f);
    if ACTIVE_ON.load(Ordering::Relaxed) {
        wake();
    }
}

/// 一帧更新：BGRA 全帧缓冲 + 自上次以来变化的矩形（x/y/w/h，像素单位）。
pub struct FrameUpdate {
    pub width: usize,
    pub height: usize,
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub full: bool,
    pub bgra: Vec<u8>,
}

/// 取走最新帧（零拷贝：与内部空闲缓冲交换）。用完请调用 recycle_frame 归还缓冲。
pub fn take_frame() -> Option<FrameUpdate> {
    let mut f = match FRAME.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    if !f.dirty || f.width == 0 || f.height == 0 {
        return None;
    }
    f.dirty = false;
    {
        let fs = &mut *f;
        std::mem::swap(&mut fs.bgra, &mut fs.spare);
    }
    let bgra = std::mem::take(&mut f.spare);
    Some(FrameUpdate {
        width: f.width,
        height: f.height,
        x: f.rx,
        y: f.ry,
        w: f.rw,
        h: f.rh,
        full: f.full,
        bgra,
    })
}

/// 归还 take_frame 取走的缓冲，避免反复分配大块内存。
pub fn recycle_frame(buf: Vec<u8>) {
    let mut f = match FRAME.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    if f.spare.is_empty() {
        f.spare = buf;
    }
}

/// 清空帧缓存（销毁视图/切换页面时调用）。
pub fn reset_frame() {
    {
        let mut f = match FRAME.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        f.width = 0;
        f.height = 0;
        f.bgra.clear();
        f.spare.clear();
        f.dirty = false;
        f.full = false;
        f.rx = 0;
        f.ry = 0;
        f.rw = 0;
        f.rh = 0;
    }
    NEED_FULL.store(false, Ordering::Relaxed);
}

/// 最近一次收到的帧尺寸（无帧时为 None）。
pub fn frame_size() -> Option<(usize, usize)> {
    let f = match FRAME.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    if f.width == 0 || f.height == 0 {
        None
    } else {
        Some((f.width, f.height))
    }
}

// ---------------- 输入事件常量 ----------------

pub const MB_LBUTTON: u32 = 0x01;
pub const MB_RBUTTON: u32 = 0x02;
pub const MB_SHIFT: u32 = 0x04;
pub const MB_CONTROL: u32 = 0x08;
pub const MB_MBUTTON: u32 = 0x10;

pub const MB_EXTENDED: u32 = 0x0100;
pub const MB_REPEAT: u32 = 0x4000;

pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_RBUTTONDBLCLK: u32 = 0x0206;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_MBUTTONDBLCLK: u32 = 0x0209;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_MOUSELEAVE: u32 = 0x02A3;

impl MbApi {
    pub fn create_control(&self, parent: isize, x: i32, y: i32, width: i32, height: i32) -> isize {
        unsafe {
            (self.create_web_window)(
                MB_WINDOW_TYPE_CONTROL,
                parent as *mut c_void,
                x,
                y,
                width.max(1),
                height.max(1),
            ) as isize
        }
    }

    /// 创建无窗口视图（离屏渲染用，不创建真实窗口）。
    pub fn create_windowless(&self, hwnd: isize) -> isize {
        let view = unsafe { (self.create_web_view)() as isize };
        if view == 0 {
            return 0;
        }
        VIEW.store(view, Ordering::Relaxed);
        unsafe {
            (self.set_handle)(view as *mut c_void, hwnd as *mut c_void);
            (self.set_auto_draw_to_hwnd)(view as *mut c_void, 0);
            (self.on_paint_bit_updated)(view as *mut c_void, on_paint_bit, std::ptr::null_mut());
        }
        view
    }

    pub fn destroy_web_view(&self, view: isize) {
        if view == 0 {
            return;
        }
        // 先摘除视图标记，销毁过程中到达的旧回调会被直接忽略
        if VIEW.load(Ordering::Relaxed) == view {
            VIEW.store(0, Ordering::Relaxed);
        }
        unsafe { (self.destroy_web_view)(view as *mut c_void) };
    }

    pub fn show_window(&self, view: isize, show: bool) {
        if view == 0 {
            return;
        }
        unsafe { (self.show_window)(view as *mut c_void, if show { 1 } else { 0 }) };
    }

    pub fn resize(&self, view: isize, width: i32, height: i32) {
        if view == 0 {
            return;
        }
        unsafe { (self.resize)(view as *mut c_void, width.max(1), height.max(1)) };
    }

    pub fn move_window(&self, view: isize, x: i32, y: i32, width: i32, height: i32) {
        if view == 0 {
            return;
        }
        unsafe { (self.move_window)(view as *mut c_void, x, y, width.max(1), height.max(1)) };
    }

    pub fn load_url(&self, view: isize, url: &str) {
        if view == 0 {
            return;
        }
        let Ok(c) = std::ffi::CString::new(url) else { return };
        unsafe { (self.load_url)(view as *mut c_void, c.as_ptr() as *const u8) };
    }

    pub fn reload(&self, view: isize) {
        if view == 0 {
            return;
        }
        unsafe { (self.reload)(view as *mut c_void) };
    }

    pub fn stop_loading(&self, view: isize) {
        if view == 0 {
            return;
        }
        unsafe { (self.stop_loading)(view as *mut c_void) };
    }

    pub fn set_navigation_to_new_window_enable(&self, view: isize, enable: bool) {
        if view == 0 {
            return;
        }
        unsafe { (self.set_navigation_to_new_window_enable)(view as *mut c_void, if enable { 1 } else { 0 }) };
    }

    pub fn set_context_menu_enabled(&self, view: isize, enable: bool) {
        if view == 0 {
            return;
        }
        unsafe { (self.set_context_menu_enabled)(view as *mut c_void, if enable { 1 } else { 0 }) };
    }

    pub fn set_zoom_factor(&self, view: isize, factor: f32) {
        if view == 0 {
            return;
        }
        unsafe { (self.set_zoom_factor)(view as *mut c_void, factor) };
    }

    pub fn set_mouse_enabled(&self, view: isize, enable: bool) {
        if view == 0 {
            return;
        }
        unsafe { (self.set_mouse_enabled)(view as *mut c_void, if enable { 1 } else { 0 }) };
    }

    pub fn fire_mouse(&self, view: isize, msg: u32, x: i32, y: i32, flags: u32) -> bool {
        if view == 0 {
            return false;
        }
        unsafe { (self.fire_mouse_event)(view as *mut c_void, msg, x, y, flags) != 0 }
    }

    pub fn fire_wheel(&self, view: isize, x: i32, y: i32, delta: i32, flags: u32) -> bool {
        if view == 0 {
            return false;
        }
        unsafe { (self.fire_mouse_wheel_event)(view as *mut c_void, x, y, delta, flags) != 0 }
    }

    pub fn fire_context_menu(&self, view: isize, x: i32, y: i32, flags: u32) -> bool {
        if view == 0 {
            return false;
        }
        unsafe { (self.fire_context_menu_event)(view as *mut c_void, x, y, flags) != 0 }
    }

    pub fn fire_key_down(&self, view: isize, vk: u32, flags: u32, system_key: bool) -> bool {
        if view == 0 {
            return false;
        }
        unsafe { (self.fire_key_down)(view as *mut c_void, vk, flags, if system_key { 1 } else { 0 }) != 0 }
    }

    pub fn fire_key_up(&self, view: isize, vk: u32, flags: u32, system_key: bool) -> bool {
        if view == 0 {
            return false;
        }
        unsafe { (self.fire_key_up)(view as *mut c_void, vk, flags, if system_key { 1 } else { 0 }) != 0 }
    }

    pub fn fire_key_press(&self, view: isize, ch: u32, flags: u32, system_key: bool) -> bool {
        if view == 0 {
            return false;
        }
        unsafe { (self.fire_key_press)(view as *mut c_void, ch, flags, if system_key { 1 } else { 0 }) != 0 }
    }

    pub fn set_focus(&self, view: isize) {
        if view == 0 {
            return;
        }
        unsafe { (self.set_focus)(view as *mut c_void) };
    }

    pub fn kill_focus(&self, view: isize) {
        if view == 0 {
            return;
        }
        unsafe { (self.kill_focus)(view as *mut c_void) };
    }

    pub fn editor_select_all(&self, view: isize) {
        if view == 0 {
            return;
        }
        unsafe { (self.editor_select_all)(view as *mut c_void) };
    }

    pub fn editor_copy(&self, view: isize) {
        if view == 0 {
            return;
        }
        unsafe { (self.editor_copy)(view as *mut c_void) };
    }

    pub fn editor_cut(&self, view: isize) {
        if view == 0 {
            return;
        }
        unsafe { (self.editor_cut)(view as *mut c_void) };
    }

    pub fn editor_paste(&self, view: isize) {
        if view == 0 {
            return;
        }
        unsafe { (self.editor_paste)(view as *mut c_void) };
    }

    pub fn cursor_type(&self, view: isize) -> i32 {
        if view == 0 {
            return 0;
        }
        unsafe { (self.get_cursor_info_type)(view as *mut c_void) }
    }
}

// ---------------- mb-host 工作线程 ----------------
//
// 界面线程只往 channel 投递命令（O(1) 非阻塞），真正的 miniblink 调用全部在
// 独立线程顺序执行：即使内核在 mbCreateWebView / mbLoadURL / mbDestroyWebView /
// mbFire* / 编辑接口里等待渲染线程或剪贴板，也绝不会卡住界面。

enum Cmd {
    Create { hwnd: isize, w: i32, h: i32, zoom: f32 },
    Resize { w: i32, h: i32, zoom: f32 },
    Load(String),
    Reload,
    Stop,
    Focus(bool),
    Mouse { msg: u32, x: i32, y: i32, flags: u32 },
    Wheel { x: i32, y: i32, delta: i32, flags: u32 },
    ContextMenu { x: i32, y: i32, flags: u32 },
    KeyDown { vk: u32, flags: u32, sys: bool },
    KeyUp { vk: u32, flags: u32, sys: bool },
    KeyPress { ch: u32, flags: u32, sys: bool },
    EditorCopy,
    EditorCut,
    EditorPaste,
    EditorSelectAll,
    Destroy,
}

static CMD_TX: Mutex<Option<Sender<Cmd>>> = Mutex::new(None);

struct WorkerState {
    view: isize,
    w: i32,
    h: i32,
    zoom: f32,
}

fn refresh_cursor(api: &MbApi, st: &WorkerState) {
    let c = if st.view != 0 { api.cursor_type(st.view) } else { 0 };
    CURSOR.store(c, Ordering::Relaxed);
}

fn destroy_current(api: &MbApi, st: &mut WorkerState) {
    let view = st.view;
    if view == 0 {
        return;
    }
    st.view = 0;
    VIEW.store(0, Ordering::Relaxed);
    CURSOR.store(0, Ordering::Relaxed);
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        api.stop_loading(view);
        api.kill_focus(view);
        api.destroy_web_view(view);
    }));
    reset_frame();
}

fn handle_cmd(api: &MbApi, st: &mut WorkerState, cmd: Cmd) {
    match cmd {
        Cmd::Create { hwnd, w, h, zoom } => {
            if st.view != 0 {
                destroy_current(api, st);
            }
            reset_frame();
            let view = api.create_windowless(hwnd);
            if view == 0 {
                set_fail("miniblink 创建失败");
                return;
            }
            api.set_navigation_to_new_window_enable(view, false);
            api.set_context_menu_enabled(view, true);
            api.set_mouse_enabled(view, true);
            api.resize(view, w.max(1), h.max(1));
            if zoom > 0.0 {
                api.set_zoom_factor(view, zoom);
            }
            st.view = view;
            st.w = w;
            st.h = h;
            st.zoom = zoom;
            CURSOR.store(0, Ordering::Relaxed);
        }
        Cmd::Resize { w, h, zoom } => {
            if st.view == 0 {
                return;
            }
            api.resize(st.view, w.max(1), h.max(1));
            if zoom > 0.0 {
                api.set_zoom_factor(st.view, zoom);
                st.zoom = zoom;
            }
            st.w = w;
            st.h = h;
        }
        Cmd::Load(url) => {
            if st.view != 0 {
                api.load_url(st.view, &url);
            }
        }
        Cmd::Reload => {
            if st.view != 0 {
                api.reload(st.view);
            }
        }
        Cmd::Stop => {
            if st.view != 0 {
                api.stop_loading(st.view);
            }
        }
        Cmd::Focus(true) => {
            if st.view != 0 {
                api.set_focus(st.view);
            }
        }
        Cmd::Focus(false) => {
            if st.view != 0 {
                api.kill_focus(st.view);
            }
        }
        Cmd::Mouse { msg, x, y, flags } => {
            if st.view != 0 {
                api.fire_mouse(st.view, msg, x, y, flags);
                refresh_cursor(api, st);
            }
        }
        Cmd::Wheel { x, y, delta, flags } => {
            if st.view != 0 {
                api.fire_wheel(st.view, x, y, delta, flags);
                refresh_cursor(api, st);
            }
        }
        Cmd::ContextMenu { x, y, flags } => {
            if st.view != 0 {
                api.fire_context_menu(st.view, x, y, flags);
                refresh_cursor(api, st);
            }
        }
        Cmd::KeyDown { vk, flags, sys } => {
            if st.view != 0 {
                api.fire_key_down(st.view, vk, flags, sys);
                refresh_cursor(api, st);
            }
        }
        Cmd::KeyUp { vk, flags, sys } => {
            if st.view != 0 {
                api.fire_key_up(st.view, vk, flags, sys);
                refresh_cursor(api, st);
            }
        }
        Cmd::KeyPress { ch, flags, sys } => {
            if st.view != 0 {
                api.fire_key_press(st.view, ch, flags, sys);
                refresh_cursor(api, st);
            }
        }
        Cmd::EditorCopy => {
            if st.view != 0 {
                api.editor_copy(st.view);
            }
        }
        Cmd::EditorCut => {
            if st.view != 0 {
                api.editor_cut(st.view);
            }
        }
        Cmd::EditorPaste => {
            if st.view != 0 {
                api.editor_paste(st.view);
            }
        }
        Cmd::EditorSelectAll => {
            if st.view != 0 {
                api.editor_select_all(st.view);
            }
        }
        Cmd::Destroy => {
            destroy_current(api, st);
        }
    }
}

/// 在当前线程抽取并派发窗口消息。miniblink 在创建视图的线程上会创建隐藏窗口/定时器，
/// 必须由该线程持续泵消息，否则页面不会触发绘制回调（离屏帧永远不来）。
fn pump_messages() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE};
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn worker_main(rx: Receiver<Cmd>) {
    let api = match api() {
        Ok(a) => a,
        Err(e) => {
            set_fail(e);
            // 内核不可用：排空命令队列后退出（界面线程经 take_fail 得知原因）
            while rx.recv().is_ok() {}
            return;
        }
    };
    let mut st = WorkerState { view: 0, w: 0, h: 0, zoom: 0.0 };
    loop {
        pump_messages();
        match rx.recv_timeout(std::time::Duration::from_millis(4)) {
            Ok(cmd) => {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    handle_cmd(api, &mut st, cmd);
                }));
                if r.is_err() {
                    set_fail("miniblink 工作线程异常");
                    // 状态可能已损坏：脱钩并停止处理后续命令，避免在半坏状态上继续调用内核
                    VIEW.store(0, Ordering::Relaxed);
                    CURSOR.store(0, Ordering::Relaxed);
                    reset_frame();
                    st.view = 0;
                    break;
                }
                pump_messages();
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn cmd_sender() -> Option<Sender<Cmd>> {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let (tx, rx) = channel::<Cmd>();
        {
            let mut g = match CMD_TX.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            *g = Some(tx);
        }
        let _ = std::thread::Builder::new().name("mb-host".into()).spawn(move || worker_main(rx));
    });
    let g = match CMD_TX.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    g.clone()
}

fn send(cmd: Cmd) -> bool {
    match cmd_sender() {
        Some(tx) => match tx.send(cmd) {
            Ok(()) => true,
            Err(_) => {
                set_fail("miniblink 工作线程已退出");
                false
            }
        },
        None => false,
    }
}

// ---------------- 界面线程可调用的非阻塞接口 ----------------

/// 请求创建离屏视图（异步，在 mb-host 线程执行）。返回命令是否成功投递。
pub fn create_view(hwnd: isize, w: i32, h: i32, zoom: f32) -> bool {
    if hwnd == 0 {
        return false;
    }
    clear_fail();
    send(Cmd::Create { hwnd, w, h, zoom })
}

/// 请求调整离屏视图尺寸与缩放（异步）。
pub fn resize(w: i32, h: i32, zoom: f32) -> bool {
    send(Cmd::Resize { w, h, zoom })
}

/// 请求加载 URL（异步）。
pub fn load_url(url: &str) -> bool {
    send(Cmd::Load(url.to_string()))
}

pub fn reload() -> bool {
    send(Cmd::Reload)
}

pub fn stop_loading() -> bool {
    send(Cmd::Stop)
}

/// 请求销毁离屏视图（异步，绝不阻塞界面线程）。
pub fn destroy_view() -> bool {
    send(Cmd::Destroy)
}

/// 便捷函数：隐藏/显示原生浏览器窗口（离屏模式无原生窗口，保留为空操作）。
pub fn show_window(_view: isize, _show: bool) {}

/// 便捷函数：移动并调整原生浏览器窗口大小（离屏模式为空操作）。
pub fn move_resize(_view: isize, _x: i32, _y: i32, _width: i32, _height: i32) {}

// ---------------- 便捷输入转发（离屏模式，全部非阻塞投递） ----------------

pub fn fire_mouse(view: isize, msg: u32, x: i32, y: i32, flags: u32) -> bool {
    if view == 0 {
        return false;
    }
    send(Cmd::Mouse { msg, x, y, flags })
}

pub fn fire_wheel(view: isize, x: i32, y: i32, delta: i32, flags: u32) -> bool {
    if view == 0 {
        return false;
    }
    send(Cmd::Wheel { x, y, delta, flags })
}

pub fn fire_context_menu(view: isize, x: i32, y: i32, flags: u32) -> bool {
    if view == 0 {
        return false;
    }
    send(Cmd::ContextMenu { x, y, flags })
}

pub fn fire_key_down(view: isize, vk: u32, flags: u32, system_key: bool) -> bool {
    if view == 0 {
        return false;
    }
    send(Cmd::KeyDown { vk, flags, sys: system_key })
}

pub fn fire_key_up(view: isize, vk: u32, flags: u32, system_key: bool) -> bool {
    if view == 0 {
        return false;
    }
    send(Cmd::KeyUp { vk, flags, sys: system_key })
}

pub fn fire_key_press(view: isize, ch: u32, flags: u32, system_key: bool) -> bool {
    if view == 0 {
        return false;
    }
    send(Cmd::KeyPress { ch, flags, sys: system_key })
}

pub fn set_focus(view: isize) {
    if view == 0 {
        return;
    }
    send(Cmd::Focus(true));
}

pub fn kill_focus(view: isize) {
    if view == 0 {
        return;
    }
    send(Cmd::Focus(false));
}

pub fn editor_select_all(view: isize) {
    if view == 0 {
        return;
    }
    send(Cmd::EditorSelectAll);
}

pub fn editor_copy(view: isize) {
    if view == 0 {
        return;
    }
    send(Cmd::EditorCopy);
}

pub fn editor_cut(view: isize) {
    if view == 0 {
        return;
    }
    send(Cmd::EditorCut);
}

pub fn editor_paste(view: isize) {
    if view == 0 {
        return;
    }
    send(Cmd::EditorPaste);
}

/// 光标类型：直接读工作线程缓存（原子读，不触碰内核）。
pub fn cursor_type(view: isize) -> i32 {
    if view == 0 {
        return 0;
    }
    CURSOR.load(Ordering::Relaxed)
}
