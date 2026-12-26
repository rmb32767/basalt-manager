//! 智能启动：空闲自动休眠 + 任意请求/输出自动唤醒。
//!
//! 启用后由本模块在前端端口（用户/局域网访问的端口）监听并做透明 TCP 代理，
//! 引擎实际只监听本机内部端口。这样：
//!   - 任意来源（本机/局域网）对 basalt / API 的任意请求、任意响应输出（含 AI 流式回复、
//!     浏览器任意 GET）都经过代理被精确感知为“活动”；
//!   - 运行中只要持续无任何字节进出超过「休眠时间」，就停止引擎并进入休眠（保留监听端口）；
//!   - 休眠中只要有连接进来（任意请求），立即自动启动引擎，待就绪后把该连接转发给引擎；
//!   - 休眠/恢复通过托盘气泡通知（Win10 显示为吐司）提示。

use crate::tray;
use crate::util::{kill_tree, CREATE_NO_WINDOW};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const STATE_OFF: u8 = 0;
pub const STATE_STARTING: u8 = 1;
pub const STATE_RUNNING: u8 = 2;
pub const STATE_SLEEPING: u8 = 3;

#[derive(Clone, Debug)]
pub enum SmartEvent {
    Log(String),
    State { state: u8, engine_port: i32, pid: u32 },
    /// 引擎子进程意外退出（停止/休眠时主动结束不会发此事件）
    Exited(i32),
}

#[derive(Clone)]
pub struct StartConfig {
    pub exe: String,
    pub args: String,
    pub engine_dir: String,
    pub cuda_dir: String,
    /// 前端监听地址：0.0.0.0（局域网+本机）或 127.0.0.1（仅本机）
    pub listen_host: String,
    /// 前端端口（用户配置的端口，浏览器/API 客户端访问的端口）
    pub user_port: i32,
    /// 引擎内部端口（仅本机回环）
    pub internal_port: i32,
    pub sleep_secs: u64,
}

enum Cmd {
    Start(Box<StartConfig>),
    Stop,
    Wake,
    SetSleepSecs(u64),
    Shutdown,
}

struct Shared {
    state: AtomicU8,
    engine_port: AtomicI32,
    child_pid: AtomicU32,
    sleep_secs: AtomicU64,
    last_activity_ms: AtomicU64,
    gen: AtomicU64,
    t0: Instant,
    wake_cb: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    tx: Sender<SmartEvent>,
}

impl Shared {
    fn now_ms(&self) -> u64 {
        self.t0.elapsed().as_millis() as u64
    }
    fn touch(&self) {
        self.last_activity_ms.store(self.now_ms(), Ordering::Relaxed);
    }
    fn notify(&self) {
        let cb = match self.wake_cb.lock() {
            Ok(g) => g.clone(),
            Err(e) => e.into_inner().clone(),
        };
        if let Some(f) = cb {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f()));
        }
    }
    fn emit(&self, ev: SmartEvent) {
        let _ = self.tx.send(ev);
        self.notify();
    }
    fn emit_log(&self, line: impl Into<String>) {
        self.emit(SmartEvent::Log(line.into()));
    }
    fn emit_state(&self) {
        self.emit(SmartEvent::State {
            state: self.state.load(Ordering::Relaxed),
            engine_port: self.engine_port.load(Ordering::Relaxed),
            pid: self.child_pid.load(Ordering::Relaxed),
        });
    }
}

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
static CMD_TX: OnceLock<Sender<Cmd>> = OnceLock::new();

/// 初始化智能启动管理器并返回事件接收端（只调用一次）。
pub fn init() -> Receiver<SmartEvent> {
    let (tx, rx) = channel();
    let sh = Arc::new(Shared {
        state: AtomicU8::new(STATE_OFF),
        engine_port: AtomicI32::new(0),
        child_pid: AtomicU32::new(0),
        sleep_secs: AtomicU64::new(300),
        last_activity_ms: AtomicU64::new(0),
        gen: AtomicU64::new(0),
        t0: Instant::now(),
        wake_cb: Mutex::new(None),
        tx,
    });
    let (cmd_tx, cmd_rx) = channel::<Cmd>();
    let _ = CMD_TX.set(cmd_tx);
    let _ = SHARED.set(sh.clone());
    let _ = std::thread::Builder::new().name("smart-host".into()).spawn(move || manager_main(sh, cmd_rx));
    rx
}

fn sh() -> Option<&'static Arc<Shared>> {
    SHARED.get()
}

/// 智能启动是否处于接管状态（启动中/运行中/休眠中）。
pub fn active() -> bool {
    sh().map(|s| s.state.load(Ordering::Relaxed) != STATE_OFF).unwrap_or(false)
}

pub fn state() -> u8 {
    sh().map(|s| s.state.load(Ordering::Relaxed)).unwrap_or(STATE_OFF)
}

pub fn sleeping() -> bool {
    state() == STATE_SLEEPING
}

/// 引擎内部端口（0 表示尚未分配/未启用）。
pub fn engine_port() -> i32 {
    sh().map(|s| s.engine_port.load(Ordering::Relaxed)).unwrap_or(0)
}

/// 智能启动托管的引擎子进程 PID（0 表示无）。
pub fn child_pid() -> u32 {
    sh().map(|s| s.child_pid.load(Ordering::Relaxed)).unwrap_or(0)
}

/// 本机探测应使用的端口：未启用智能启动时就是用户端口；启用时用引擎内部端口（0=尚未就绪）。
/// 这样启动器的健康检查/指标探测不会经过前端代理，不会被误判为“外部活动”。
pub fn probe_port(user_port: i32) -> i32 {
    match sh() {
        Some(s) => {
            if s.state.load(Ordering::Relaxed) == STATE_OFF {
                user_port
            } else {
                s.engine_port.load(Ordering::Relaxed)
            }
        }
        None => user_port,
    }
}

/// 注册事件唤醒回调（一般是 egui Context::request_repaint）。
pub fn set_wake<F: Fn() + Send + Sync + 'static>(f: F) {
    if let Some(s) = sh() {
        let mut g = match s.wake_cb.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        *g = Some(Arc::new(f));
    }
}

pub fn set_sleep_secs(secs: u64) {
    if let Some(s) = sh() {
        s.sleep_secs.store(secs, Ordering::Relaxed);
    }
    let _ = send(Cmd::SetSleepSecs(secs));
}

/// 以智能启动模式启动：监听用户端口 + 在内部端口启动引擎。
pub fn start(cfg: StartConfig) -> bool {
    send(Cmd::Start(Box::new(cfg)))
}

/// 停止服务（含休眠中的监听端口）。
pub fn stop() -> bool {
    send(Cmd::Stop)
}

/// 请求立即唤醒（休眠中会启动引擎并发送“服务已恢复”吐司）。
pub fn wake() -> bool {
    send(Cmd::Wake)
}

/// 退出程序时调用：结束引擎子进程并关闭监听。
pub fn shutdown() {
    let _ = send(Cmd::Shutdown);
}

fn send(cmd: Cmd) -> bool {
    match CMD_TX.get() {
        Some(tx) => tx.send(cmd).is_ok(),
        None => false,
    }
}

fn spawn_engine(cfg: &StartConfig, sh: &Arc<Shared>) -> Result<Child, String> {
    let mut cmd = Command::new(&cfg.exe);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.raw_arg(&cfg.args);
    cmd.current_dir(&cfg.engine_dir);
    let old_path = std::env::var("PATH").unwrap_or_default();
    let new_path = if cfg.cuda_dir.is_empty() { old_path } else { format!("{};{}", cfg.cuda_dir, old_path) };
    cmd.env("PATH", new_path);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    // 绑定到启动器的 Job Object：启动器退出/崩溃时系统自动结束引擎（含其派生子进程）
    crate::util::job_assign(child.id());
    if let Some(out) = child.stdout.take() {
        let sh = sh.clone();
        let _ = std::thread::Builder::new().name("smart-out".into()).spawn(move || {
            for line in BufReader::new(out).lines().map_while(|l| l.ok()) {
                sh.emit_log(line);
            }
        });
    }
    if let Some(err) = child.stderr.take() {
        let sh = sh.clone();
        let _ = std::thread::Builder::new().name("smart-err".into()).spawn(move || {
            for line in BufReader::new(err).lines().map_while(|l| l.ok()) {
                sh.emit_log(line);
            }
        });
    }
    Ok(child)
}

struct Manager {
    sh: Arc<Shared>,
    cmd_tx: Sender<Cmd>,
    child: Option<Child>,
    listener_stop: Option<Arc<AtomicBool>>,
    cfg: Option<StartConfig>,
}

impl Manager {
    fn stop_listener(&mut self) {
        if let Some(s) = self.listener_stop.take() {
            s.store(true, Ordering::Relaxed);
        }
    }

    fn kill_child(&mut self) {
        if let Some(mut c) = self.child.take() {
            let pid = c.id();
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                kill_tree(pid);
            }));
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn stop_all(&mut self) {
        self.stop_listener();
        self.kill_child();
        self.sh.gen.fetch_add(1, Ordering::Relaxed);
        self.sh.state.store(STATE_OFF, Ordering::Relaxed);
        self.sh.engine_port.store(0, Ordering::Relaxed);
        self.sh.child_pid.store(0, Ordering::Relaxed);
    }

    fn handle_start(&mut self, cfg: StartConfig) {
        self.stop_all();
        let gen = self.sh.gen.fetch_add(1, Ordering::Relaxed) + 1;
        self.sh.sleep_secs.store(cfg.sleep_secs, Ordering::Relaxed);
        // 1) 绑定前端监听端口（用户/局域网访问的端口）
        let addr = format!("{}:{}", cfg.listen_host, cfg.user_port);
        let listener = match TcpListener::bind(&addr) {
            Ok(l) => l,
            Err(e) => {
                self.sh.emit_log(format!("智能启动：监听 {} 失败：{}", addr, e));
                self.sh.emit_state();
                return;
            }
        };
        // 2) 启动引擎（仅本机内部端口）
        self.sh.engine_port.store(cfg.internal_port, Ordering::Relaxed);
        self.cfg = Some(cfg.clone());
        self.sh.state.store(STATE_STARTING, Ordering::Relaxed);
        match spawn_engine(&cfg, &self.sh) {
            Ok(child) => {
                self.sh.child_pid.store(child.id(), Ordering::Relaxed);
                self.child = Some(child);
                self.sh.touch();
                self.sh.emit_log(format!("=== 启动（智能启动）{} {}", cfg.exe, cfg.args));
                self.sh.emit_log(format!("=== 智能启动：前端监听 {}，引擎内部端口 {}", addr, cfg.internal_port));
                self.sh.emit_state();
                let _ = listener.set_nonblocking(true);
                let stop = Arc::new(AtomicBool::new(false));
                self.listener_stop = Some(stop.clone());
                let sh = self.sh.clone();
                let tx = self.cmd_tx.clone();
                let _ = std::thread::Builder::new()
                    .name("smart-accept".into())
                    .spawn(move || accept_loop(listener, sh, tx, stop));
                spawn_ready_waiter(self.sh.clone(), gen, cfg.internal_port, None);
            }
            Err(e) => {
                self.sh.state.store(STATE_OFF, Ordering::Relaxed);
                self.sh.engine_port.store(0, Ordering::Relaxed);
                self.cfg = None;
                drop(listener);
                self.sh.emit_log(format!("启动失败：{}", e));
                self.sh.emit_state();
            }
        }
    }

    fn handle_stop(&mut self) {
        self.stop_all();
        self.cfg = None;
        self.sh.emit_log("=== 服务器已停止");
        self.sh.emit_state();
    }

    fn handle_wake(&mut self) {
        let cur = self.sh.state.load(Ordering::Relaxed);
        if cur != STATE_SLEEPING {
            self.sh.emit_log(format!("=== 智能唤醒：当前状态 {} 无需唤醒", cur));
            self.sh.touch();
            return;
        }
        let Some(cfg) = self.cfg.clone() else {
            self.sh.emit_log("=== 智能唤醒失败：缺少启动配置");
            return;
        };
        let gen = self.sh.gen.fetch_add(1, Ordering::Relaxed) + 1;
        self.sh.state.store(STATE_STARTING, Ordering::Relaxed);
        match spawn_engine(&cfg, &self.sh) {
            Ok(child) => {
                self.sh.child_pid.store(child.id(), Ordering::Relaxed);
                self.child = Some(child);
                self.sh.touch();
                self.sh.emit_log("=== 智能唤醒：检测到请求，正在启动引擎…");
                self.sh.emit_state();
                spawn_ready_waiter(self.sh.clone(), gen, cfg.internal_port, Some("引擎已唤醒"));
            }
            Err(e) => {
                self.sh.state.store(STATE_SLEEPING, Ordering::Relaxed);
                self.sh.child_pid.store(0, Ordering::Relaxed);
                self.sh.emit_log(format!("智能唤醒失败：{}", e));
                self.sh.emit_state();
                tray::toast("Basalt 智能启动", "服务恢复失败，请手动启动");
            }
        }
    }

    fn sleep_inner(&mut self) {
        let secs = self.sh.sleep_secs.load(Ordering::Relaxed);
        self.kill_child();
        self.sh.gen.fetch_add(1, Ordering::Relaxed);
        self.sh.state.store(STATE_SLEEPING, Ordering::Relaxed);
        self.sh.child_pid.store(0, Ordering::Relaxed);
        let span = if secs >= 60 && secs % 60 == 0 { format!("{} 分钟", secs / 60) } else { format!("{} 秒", secs) };
        self.sh.emit_log(format!("=== 智能休眠：空闲达到 {}，已停止引擎", span));
        self.sh.emit_state();
        tray::toast("Basalt 智能启动", "引擎正在休眠中");
        self.sh.emit_log("=== 智能休眠：已发送“引擎正在休眠中”通知");
    }

    fn tick(&mut self) {
        // 引擎子进程意外退出
        let mut exited: Option<i32> = None;
        if let Some(c) = self.child.as_mut() {
            if let Ok(Some(status)) = c.try_wait() {
                exited = Some(status.code().unwrap_or(-1));
            }
        }
        if let Some(code) = exited {
            self.child = None;
            self.stop_listener();
            self.cfg = None;
            self.sh.gen.fetch_add(1, Ordering::Relaxed);
            self.sh.state.store(STATE_OFF, Ordering::Relaxed);
            self.sh.engine_port.store(0, Ordering::Relaxed);
            self.sh.child_pid.store(0, Ordering::Relaxed);
            self.sh.emit_log(format!("=== 服务器已退出，代码 {}", code));
            self.sh.emit(SmartEvent::Exited(code));
            self.sh.emit_state();
            return;
        }
        // 空闲休眠
        if self.sh.state.load(Ordering::Relaxed) == STATE_RUNNING {
            let secs = self.sh.sleep_secs.load(Ordering::Relaxed);
            if secs > 0 {
                let idle = self.sh.now_ms().saturating_sub(self.sh.last_activity_ms.load(Ordering::Relaxed));
                if idle >= secs.saturating_mul(1000) {
                    self.sleep_inner();
                }
            }
        }
    }
}

fn manager_main(sh: Arc<Shared>, cmd_rx: Receiver<Cmd>) {
    let cmd_tx = match CMD_TX.get() {
        Some(t) => t.clone(),
        None => return,
    };
    let mut m = Manager { sh: sh.clone(), cmd_tx, child: None, listener_stop: None, cfg: None };
    loop {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            match cmd_rx.recv_timeout(Duration::from_millis(150)) {
                Ok(Cmd::Start(cfg)) => m.handle_start(*cfg),
                Ok(Cmd::Stop) => m.handle_stop(),
                Ok(Cmd::Wake) => m.handle_wake(),
                Ok(Cmd::SetSleepSecs(s)) => sh.sleep_secs.store(s, Ordering::Relaxed),
                Ok(Cmd::Shutdown) => {
                    m.handle_stop();
                    return false;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    m.handle_stop();
                    return false;
                }
            }
            m.tick();
            true
        }));
        match r {
            Ok(true) => {}
            Ok(false) => break,
            Err(_) => {
                // 管理器异常：清理子进程与监听后退出，界面经通道断开得知
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    m.stop_all();
                    sh.emit_state();
                }));
                break;
            }
        }
    }
}

/// 检测引擎内部端口 HTTP /health 是否报告权重加载完成。
/// 引擎的 HTTP 监听在模型权重加载前就已开放，仅做 TCP 连接探测会把
/// “服务已恢复”吐司提前数十秒发出；/health 在加载期间返回 "loaded": false
/// （默认 200，或 --health-loading 503 时的 503），loaded=true 才是真正可用。
fn health_ready(port: i32) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port.max(1) as u16));
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
    let req = format!("GET /health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", port);
    if s.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut resp = Vec::new();
    if s.read_to_end(&mut resp).is_err() && resp.is_empty() {
        return false;
    }
    let text = String::from_utf8_lossy(&resp);
    let Some((_, body)) = text.split_once("\r\n\r\n") else { return false };
    if body.contains("\"loaded\"") {
        let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        return compact.contains("\"loaded\":true");
    }
    // 旧版引擎无 loaded 字段时回退为端口可达
    true
}

/// 等待引擎真正就绪（/health loaded=true）：之后才切到 RUNNING（可选发送“服务已恢复”吐司）。
fn spawn_ready_waiter(sh: Arc<Shared>, gen: u64, port: i32, toast_text: Option<&'static str>) {
    let _ = std::thread::Builder::new().name("smart-ready".into()).spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            if sh.gen.load(Ordering::Relaxed) != gen || sh.state.load(Ordering::Relaxed) != STATE_STARTING {
                return;
            }
            if health_ready(port) {
                if sh.gen.load(Ordering::Relaxed) == gen
                    && sh
                        .state
                        .compare_exchange(STATE_STARTING, STATE_RUNNING, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
                {
                    sh.touch();
                    sh.emit_state();
                    if let Some(t) = toast_text {
                        sh.emit_log(format!("=== 智能启动：{}", t));
                        tray::toast("Basalt 智能启动", t);
                    } else {
                        sh.emit_log("=== 智能启动：引擎已就绪");
                    }
                }
                return;
            }
            if Instant::now() >= deadline {
                if sh.gen.load(Ordering::Relaxed) == gen {
                    sh.emit_log("智能启动：等待引擎就绪超时");
                }
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });
}

fn accept_loop(listener: TcpListener, sh: Arc<Shared>, cmd_tx: Sender<Cmd>, stop: Arc<AtomicBool>) {
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match listener.accept() {
            Ok((conn, _peer)) => {
                sh.touch();
                let _ = conn.set_nonblocking(false);
                let _ = conn.set_nodelay(true);
                if sh.state.load(Ordering::Relaxed) == STATE_SLEEPING {
                    sh.emit_log("=== 智能启动：休眠中收到连接，正在唤醒…");
                    let _ = cmd_tx.send(Cmd::Wake);
                }
                let sh2 = sh.clone();
                let tx2 = cmd_tx.clone();
                let _ = std::thread::Builder::new().name("smart-conn".into()).spawn(move || {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle_conn(conn, sh2, tx2)));
                });
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    drop(listener);
}

fn handle_conn(client: TcpStream, sh: Arc<Shared>, cmd_tx: Sender<Cmd>) {
    sh.touch();
    let deadline = Instant::now() + Duration::from_secs(300);
    let mut upstream: Option<TcpStream> = None;
    loop {
        let st = sh.state.load(Ordering::Relaxed);
        if st == STATE_OFF {
            break;
        }
        if st == STATE_RUNNING {
            let p = sh.engine_port.load(Ordering::Relaxed);
            if p > 0 {
                let addr = SocketAddr::from(([127, 0, 0, 1], p as u16));
                if let Ok(u) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) {
                    let _ = u.set_nodelay(true);
                    upstream = Some(u);
                    break;
                }
            }
        } else if st == STATE_SLEEPING {
            let _ = cmd_tx.send(Cmd::Wake);
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    let Some(up) = upstream else {
        let body = "Basalt service is unavailable. Please retry shortly.";
        let resp = format!(
            "HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = (&client).write_all(resp.as_bytes());
        let _ = client.shutdown(Shutdown::Both);
        return;
    };
    sh.touch();
    let Ok(c2) = client.try_clone() else { return };
    let Ok(u2) = up.try_clone() else { return };
    let sh2 = sh.clone();
    // 方向一：客户端 -> 引擎（c2 读客户端，up 写引擎）
    let t = std::thread::Builder::new().name("smart-pipe".into()).spawn(move || {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pipe(c2, up, sh2)));
    });
    // 方向二：引擎 -> 客户端（u2 读引擎，client 写客户端）
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pipe(u2, client, sh.clone())));
    if let Ok(h) = t {
        let _ = h.join();
    }
}

fn pipe(mut from: TcpStream, mut to: TcpStream, sh: Arc<Shared>) {
    let mut buf = [0u8; 16384];
    loop {
        match from.read(&mut buf) {
            Ok(0) => {
                let _ = to.shutdown(Shutdown::Write);
                break;
            }
            Ok(n) => {
                // 任何方向的字节流动都算活动：请求、响应、AI 流式输出……
                sh.touch();
                if to.write_all(&buf[..n]).is_err() {
                    let _ = from.shutdown(Shutdown::Both);
                    let _ = to.shutdown(Shutdown::Both);
                    break;
                }
            }
            Err(_) => {
                let _ = to.shutdown(Shutdown::Both);
                break;
            }
        }
    }
}
