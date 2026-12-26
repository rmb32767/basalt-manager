//! 基础工具：文本、INI、HTTP（GitHub 代理回退）、断点续传下载、进程、硬件查询。

use crate::params::*;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn is_blank(s: &str) -> bool {
    s.trim().is_empty()
}

pub fn human_size(bytes: i64) -> String {
    if bytes < 0 {
        return "-".into();
    }
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut idx = 0usize;
    while value >= 1024.0 && idx < units.len() - 1 {
        value /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{} B", bytes)
    } else {
        let s = format!("{:.2}", value);
        let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
        format!("{} {}", s, units[idx])
    }
}

pub fn human_speed(bps: f64) -> String {
    if bps <= 0.0 {
        String::new()
    } else {
        format!("{}/s", human_size(bps as i64))
    }
}

pub fn human_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return String::new();
    }
    if seconds < 60.0 {
        return format!("{}s", seconds as i64);
    }
    let m = (seconds / 60.0).floor() as i64;
    let s = (seconds % 60.0).floor() as i64;
    if m < 60 {
        format!("{}m {}s", m, s)
    } else {
        format!("{}h {}m", m / 60, m % 60)
    }
}

/// 与 VB TextUtil.CleanMarkdown 一致。
pub fn clean_markdown(text: &str) -> String {
    let norm = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out: Vec<String> = Vec::new();
    for line in norm.split('\n') {
        let s = line.trim_end();
        if s.starts_with("```") {
            continue;
        }
        if s.starts_with('<') && s.contains('>') {
            continue;
        }
        out.push(s.replace("**", "").replace("__", ""));
    }
    out.join("\n").trim().to_string()
}

// ---------------- INI ----------------

pub fn read_ini(path: &Path) -> BTreeMap<String, String> {
    let mut d = BTreeMap::new();
    let Ok(raw) = fs::read_to_string(path) else { return d };
    let raw = raw.trim_start_matches('\u{feff}');
    for line in raw.lines() {
        let s = line.trim();
        if s.is_empty() || s.starts_with('#') || s.starts_with(';') {
            continue;
        }
        if let Some(pos) = s.find('=') {
            let k = s[..pos].trim();
            let v = s[pos + 1..].trim();
            if !k.is_empty() {
                d.insert(k.to_string(), v.to_string());
            }
        }
    }
    d
}

pub fn write_ini(path: &Path, values: &BTreeMap<String, String>) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut s = String::new();
    for (k, v) in values {
        s.push_str(&format!("{}={}\r\n", k, v));
    }
    fs::write(path, s)
}

// ---------------- 进程 ----------------

pub fn find_on_path(file_name: &str) -> String {
    if file_name.is_empty() {
        return String::new();
    }
    let p = Path::new(file_name);
    if p.is_absolute() && p.exists() {
        return file_name.to_string();
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for part in path_var.split(';') {
            let dir = part.trim();
            if dir.is_empty() {
                continue;
            }
            let cand = Path::new(dir).join(file_name);
            if cand.is_file() {
                return cand.to_string_lossy().to_string();
            }
        }
    }
    String::new()
}

/// 运行命令并收集 stdout+stderr（带超时）。
pub fn run_capture(exe: &str, args: &[&str], work_dir: &str, timeout_ms: u64) -> (i32, String) {
    if exe.is_empty() || !Path::new(exe).exists() {
        return (-1, format!("找不到程序：{}", exe));
    }
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    if !work_dir.is_empty() && Path::new(work_dir).is_dir() {
        cmd.current_dir(work_dir);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (-1, format!("启动失败：{}", e)),
    };
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let out_thread = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(s) = stdout.as_mut() {
            let mut raw = Vec::new();
            let _ = s.read_to_end(&mut raw);
            buf = String::from_utf8_lossy(&raw).to_string();
        }
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(s) = stderr.as_mut() {
            let mut raw = Vec::new();
            let _ = s.read_to_end(&mut raw);
            buf = String::from_utf8_lossy(&raw).to_string();
        }
        buf
    });
    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if start.elapsed().as_millis() as u64 > timeout_ms {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(_) => break None,
        }
    };
    let out = out_thread.join().unwrap_or_default();
    let err = err_thread.join().unwrap_or_default();
    let mut text = out;
    if !err.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push_str("\r\n");
        }
        text.push_str(&err);
    }
    if timed_out {
        text.push_str("\r\n[超时，已结束进程]");
        return (-1, text);
    }
    (status.and_then(|s| s.code()).unwrap_or(-1), text)
}

pub fn kill_tree(pid: u32) {
    if pid == 0 {
        return;
    }
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

/// 异步结束进程树：只投递 taskkill 进程，不等待其结束（界面线程/退出路径绝不阻塞）。
pub fn kill_tree_async(pid: u32) {
    if pid == 0 {
        return;
    }
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// 直接结束指定 PID（TerminateProcess，不依赖 taskkill 子进程，内存紧张时也可靠）。
pub fn terminate_pid(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            let _ = TerminateProcess(h, 1);
            CloseHandle(h);
        }
    }
}

/// 把子进程加入全局 Job Object（KILL_ON_JOB_CLOSE）。
/// 启动器无论正常退出、被强杀还是崩溃，只要进程句柄关闭，系统就会自动结束 Job 内
/// 的全部进程（引擎及其派生的 python 等子进程），不会留下占用大量内存的孤儿引擎。
pub fn job_assign(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(windows)]
    unsafe {
        use std::ffi::c_void;
        use std::mem::size_of;
        use std::sync::OnceLock;
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

        static JOB: OnceLock<usize> = OnceLock::new();
        let job = *JOB.get_or_init(|| {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return 0usize;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                CloseHandle(h);
                return 0usize;
            }
            h as usize
        });
        if job == 0 {
            return;
        }
        let ph = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
        if !ph.is_null() {
            let _ = AssignProcessToJobObject(job as HANDLE, ph);
            CloseHandle(ph);
        }
    }
}

// ---------------- HTTP ----------------

#[derive(Clone, Debug, Default)]
pub struct HttpConfig {
    pub github_proxy: String,
    pub proxy_url: String,
    pub use_system_proxy: bool,
    pub timeout_sec: u64,
}

pub fn is_github_url(url: &str) -> bool {
    let l = url.to_lowercase();
    ["https://api.github.com/", "https://github.com/", "https://raw.githubusercontent.com/",
     "https://objects.githubusercontent.com/", "https://codeload.github.com/",
     "https://release-assets.githubusercontent.com/"]
        .iter()
        .any(|p| l.starts_with(p))
}

pub fn via_github_proxy(url: &str, proxy: &str) -> String {
    if url.is_empty() || proxy.trim().is_empty() || !is_github_url(url) {
        return url.to_string();
    }
    let p = proxy.trim().trim_end_matches('/');
    if p.is_empty() {
        return url.to_string();
    }
    if url.to_lowercase().starts_with(&format!("{}/", p.to_lowercase())) {
        return url.to_string();
    }
    format!("{}/{}", p, url)
}

fn system_proxy() -> String {
    let out = Command::new("reg")
        .args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings", "/v", "ProxyServer"])
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    if let Ok(o) = out {
        let s = String::from_utf8_lossy(&o.stdout);
        for line in s.lines() {
            if let Some(idx) = line.find("REG_SZ") {
                let v = line[idx + 6..].trim();
                if !v.is_empty() {
                    if v.contains("://") {
                        return v.to_string();
                    }
                    return format!("http://{}", v);
                }
            }
        }
    }
    String::new()
}

pub fn make_agent(cfg: &HttpConfig, timeout_sec: u64) -> ureq::Agent {
    let t = if timeout_sec > 0 { timeout_sec } else { cfg.timeout_sec.max(5) };
    let mut b = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(t))
        .redirects(10)
        .user_agent(&format!("BasaltLauncher/{}", APP_VERSION));
    // ureq 的 native-tls 特性只提供适配器，必须显式注入 TlsConnector 才能访问 HTTPS。
    if let Ok(conn) = native_tls::TlsConnector::new() {
        b = b.tls_connector(std::sync::Arc::new(conn));
    }
    let proxy = if !cfg.use_system_proxy {
        cfg.proxy_url.trim().to_string()
    } else if !cfg.proxy_url.trim().is_empty() {
        cfg.proxy_url.trim().to_string()
    } else {
        system_proxy()
    };
    if !proxy.is_empty() {
        if let Ok(p) = ureq::Proxy::new(&proxy) {
            b = b.proxy(p);
        }
    }
    b.build()
}

fn get_string_once(url: &str, cfg: &HttpConfig, timeout_sec: u64) -> Result<String, String> {
    let agent = make_agent(cfg, timeout_sec);
    match agent.get(url).set("Accept", "application/json, text/plain, */*").call() {
        Ok(resp) => resp.into_string().map_err(|e| e.to_string()),
        Err(ureq::Error::Status(code, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            Err(format!("HTTP {} {}", code, body.chars().take(200).collect::<String>()))
        }
        Err(e) => Err(e.to_string()),
    }
}

/// GET 文本；GitHub 地址失败时自动改用内置镜像重试。
pub fn http_get(url: &str, cfg: &HttpConfig, timeout_sec: u64) -> Result<String, String> {
    let primary = via_github_proxy(url, &cfg.github_proxy);
    match get_string_once(&primary, cfg, timeout_sec) {
        Ok(s) => Ok(s),
        Err(e) => {
            if is_github_url(url) {
                let fb = via_github_proxy(url, GITHUB_PROXY_FALLBACK);
                if fb != url && fb != primary {
                    return get_string_once(&fb, cfg, timeout_sec);
                }
            }
            Err(e)
        }
    }
}

pub fn http_get_json(url: &str, cfg: &HttpConfig, timeout_sec: u64) -> Result<serde_json::Value, String> {
    let s = http_get(url, cfg, timeout_sec)?;
    serde_json::from_str(&s).map_err(|e| format!("解析 JSON 失败：{}", e))
}

pub fn http_post_json(url: &str, body: &str, cfg: &HttpConfig, timeout_sec: u64) -> Result<String, String> {
    http_post_json_bearer(url, body, cfg, timeout_sec, "")
}

pub fn http_post_json_bearer(url: &str, body: &str, cfg: &HttpConfig, timeout_sec: u64, bearer: &str) -> Result<String, String> {
    let agent = make_agent(cfg, timeout_sec);
    let mut req = agent.post(url).set("Content-Type", "application/json").set("Accept", "application/json");
    if !bearer.trim().is_empty() {
        req = req.set("Authorization", &format!("Bearer {}", bearer.trim()));
    }
    match req.send_string(body) {
        Ok(resp) => resp.into_string().map_err(|e| e.to_string()),
        Err(ureq::Error::Status(code, resp)) => {
            let detail = resp.into_string().unwrap_or_default();
            Err(format!("HTTP {} {}", code, detail))
        }
        Err(e) => Err(e.to_string()),
    }
}

/// 探测 URL 是否可达；可达返回空串，否则返回错误描述。
fn ping_once(url: &str, cfg: &HttpConfig, timeout_sec: u64) -> String {
    let agent = make_agent(cfg, timeout_sec);
    match agent.get(url).set("Accept", "application/json").call() {
        Ok(resp) => {
            let code = resp.status();
            if (200..400).contains(&code) { String::new() } else { format!("HTTP {}", code) }
        }
        Err(ureq::Error::Status(code, _)) => format!("HTTP {}", code),
        Err(e) => e.to_string(),
    }
}

pub fn http_ping(url: &str, cfg: &HttpConfig, timeout_sec: u64) -> String {
    let target = via_github_proxy(url, &cfg.github_proxy);
    let err = ping_once(&target, cfg, timeout_sec);
    if err.is_empty() {
        return String::new();
    }
    if is_github_url(url) {
        let fb = via_github_proxy(url, GITHUB_PROXY_FALLBACK);
        if fb != url && fb != target && ping_once(&fb, cfg, timeout_sec).is_empty() {
            return String::new();
        }
    }
    err
}

// ---------------- 下载（断点续传） ----------------

pub struct DownloadOutcome {
    pub path: String,
    pub bytes: u64,
}

/// 断点续传下载。取消/中断时保留 `.part` 文件。进度回调参数：已下载、总大小、速度 B/s。
pub fn download<F: FnMut(u64, u64, f64)>(
    url: &str,
    dest: &Path,
    expected_size: u64,
    accept: &str,
    cfg: &HttpConfig,
    progress: &mut F,
    cancel: &Arc<AtomicBool>,
) -> Result<DownloadOutcome, String> {
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let part = PathBuf::from(format!("{}.part", dest.display()));
    let mut have: u64 = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if expected_size > 0 && have == expected_size && part.exists() {
        let _ = fs::remove_file(dest);
        fs::rename(&part, dest).map_err(|e| e.to_string())?;
        progress(have, expected_size, 0.0);
        return Ok(DownloadOutcome { path: dest.to_string_lossy().to_string(), bytes: have });
    }
    if expected_size > 0 && have > expected_size {
        let _ = fs::remove_file(&part);
        have = 0;
    }
    let primary = via_github_proxy(url, &cfg.github_proxy);
    let mut candidates = vec![primary.clone()];
    if is_github_url(url) {
        let fb = via_github_proxy(url, GITHUB_PROXY_FALLBACK);
        if fb != primary {
            candidates.push(fb);
        }
    }
    let agent = make_agent(cfg, 0);
    let mut last_err = String::new();
    let mut resp_opt = None;
    for cand in &candidates {
        let mut req = agent.get(cand).set("Accept", if accept.is_empty() { "*/*" } else { accept });
        if have > 0 {
            req = req.set("Range", &format!("bytes={}-", have));
        }
        match req.call() {
            Ok(r) => {
                resp_opt = Some(r);
                break;
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    let resp = resp_opt.ok_or_else(|| if last_err.is_empty() { "下载失败".to_string() } else { last_err })?;
    let status = resp.status();
    let mut total = expected_size;
    if status == 206 {
        if let Some(cr) = resp.header("Content-Range") {
            if let Some(tail) = cr.rsplit('/').next() {
                if let Ok(n) = tail.trim().parse::<u64>() {
                    if n > 0 {
                        total = n;
                    }
                }
            }
        }
    } else if status == 200 {
        have = 0;
        if let Some(cl) = resp.header("Content-Length").and_then(|v| v.parse::<u64>().ok()) {
            if cl > 0 {
                total = cl;
            }
        }
    } else {
        return Err(format!("HTTP {}", status));
    }
    let mut file = if have > 0 {
        OpenOptions::new().append(true).open(&part)
    } else {
        File::create(&part)
    }
    .map_err(|e| e.to_string())?;
    let mut reader = resp.into_reader();
    let mut buf = [0u8; 65536];
    let mut got = have;
    let start = Instant::now();
    let mut last_bytes = have;
    let mut last_ms: u128 = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = file.flush();
            return Err("下载已取消".into());
        }
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        let elapsed = start.elapsed().as_millis();
        if elapsed.saturating_sub(last_ms) >= 250 {
            let dt = (elapsed - last_ms).max(1) as f64 / 1000.0;
            let bps = (got.saturating_sub(last_bytes)) as f64 / dt;
            progress(got, total, bps);
            last_ms = elapsed;
            last_bytes = got;
        }
    }
    let _ = file.flush();
    drop(file);
    progress(got, total, 0.0);
    if total > 0 && got != total {
        return Err(format!("下载不完整：{}/{}", got, total));
    }
    let _ = fs::remove_file(dest);
    fs::rename(&part, dest).map_err(|e| e.to_string())?;
    Ok(DownloadOutcome { path: dest.to_string_lossy().to_string(), bytes: got })
}

// ---------------- 硬件查询 ----------------

#[repr(C)]
struct MemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalMemoryStatusEx(buf: *mut MemoryStatusEx) -> i32;
    fn IsProcessorFeaturePresent(feature: u32) -> i32;
    fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    fn GetDiskFreeSpaceExW(path: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    fn GetTickCount64() -> u64;
}

#[repr(C)]
struct OsVersionInfoExW {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    csd: [u16; 128],
    sp_major: u16,
    sp_minor: u16,
    suite: u16,
    product_type: u8,
    reserved: u8,
}

#[link(name = "ntdll")]
extern "system" {
    fn RtlGetVersion(info: *mut OsVersionInfoExW) -> i32;
}

pub fn os_version() -> (u32, u32, u32) {
    let mut info: OsVersionInfoExW = unsafe { std::mem::zeroed() };
    info.size = std::mem::size_of::<OsVersionInfoExW>() as u32;
    let rc = unsafe { RtlGetVersion(&mut info) };
    if rc == 0 {
        (info.major, info.minor, info.build)
    } else {
        (10, 0, 19045)
    }
}

pub fn os_version_text() -> String {
    let (a, b, c) = os_version();
    format!("{}.{}.{}", a, b, c)
}

pub fn total_ram_bytes() -> u64 {
    let mut m: MemoryStatusEx = unsafe { std::mem::zeroed() };
    m.dw_length = std::mem::size_of::<MemoryStatusEx>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
        m.ull_total_phys
    } else {
        0
    }
}

pub fn used_ram_bytes() -> u64 {
    let mut m: MemoryStatusEx = unsafe { std::mem::zeroed() };
    m.dw_length = std::mem::size_of::<MemoryStatusEx>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
        m.ull_total_phys - m.ull_avail_phys
    } else {
        0
    }
}

pub fn commit_bytes() -> (u64, u64) {
    let mut m: MemoryStatusEx = unsafe { std::mem::zeroed() };
    m.dw_length = std::mem::size_of::<MemoryStatusEx>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
        (m.ull_total_page_file - m.ull_avail_page_file, m.ull_total_page_file)
    } else {
        (0, 0)
    }
}

pub fn has_avx2() -> bool {
    unsafe { IsProcessorFeaturePresent(40) != 0 }
}

pub fn is_64bit() -> bool {
    cfg!(target_pointer_width = "64")
}

pub fn free_disk_bytes(folder: &str) -> u64 {
    let p = Path::new(folder);
    let root = if p.exists() {
        p.to_path_buf()
    } else {
        match p.ancestors().find(|a| a.exists()) {
            Some(a) => a.to_path_buf(),
            None => PathBuf::from("C:\\"),
        }
    };
    let wide: Vec<u16> = root.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
    if ok != 0 { avail } else { 0 }
}

pub fn disk_space(folder: &str) -> (u64, u64) {
    let p = Path::new(folder);
    let root = if p.exists() { p.to_path_buf() } else { match p.ancestors().find(|a| a.exists()) { Some(a) => a.to_path_buf(), None => PathBuf::from("C:\\") } };
    let wide: Vec<u16> = root.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
    if ok != 0 { (total, avail) } else { (0, 0) }
}

pub fn port_free(port: i32) -> bool {
    TcpListener::bind((LOOPBACK_HOST, port as u16)).is_ok()
}

pub fn find_free_port() -> i32 {
    TcpListener::bind((LOOPBACK_HOST, 0))
        .ok()
        .and_then(|l| l.local_addr().ok())
        .map(|a| a.port() as i32)
        .unwrap_or(0)
}

// ---------------- 进程采样 ----------------

#[derive(Default)]
pub struct SysSampler {
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
    has_cpu: bool,
    prev_rx: u64,
    prev_tx: u64,
    prev_net_ms: u64,
    has_net: bool,
}

impl SysSampler {
    pub fn sample_cpu(&mut self) -> f64 {
        let (mut idle, mut kernel, mut user) = (0u64, 0u64, 0u64);
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return 0.0;
        }
        let mut pct = 0.0;
        if self.has_cpu {
            let di = idle.wrapping_sub(self.prev_idle);
            let dk = kernel.wrapping_sub(self.prev_kernel);
            let du = user.wrapping_sub(self.prev_user);
            let total = dk + du;
            if total > 0 {
                let busy = (dk.saturating_sub(di)) + du;
                pct = (busy as f64 * 100.0 / total as f64).clamp(0.0, 100.0);
            }
        }
        self.prev_idle = idle;
        self.prev_kernel = kernel;
        self.prev_user = user;
        self.has_cpu = true;
        pct
    }

    fn net_bytes() -> Option<(u64, u64)> {
        let out = Command::new("netstat")
            .arg("-e")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with("Bytes") || t.starts_with("字节") {
                let nums: Vec<u64> = t.split_whitespace().filter_map(|x| x.parse::<u64>().ok()).collect();
                if nums.len() >= 2 {
                    return Some((nums[0], nums[1]));
                }
            }
        }
        None
    }

    pub fn sample_net(&mut self) -> (f64, f64) {
        let Some((rx, tx)) = Self::net_bytes() else { return (0.0, 0.0) };
        let now = unsafe { GetTickCount64() };
        let mut down = 0.0;
        let mut up = 0.0;
        if self.has_net && now > self.prev_net_ms {
            let dt = (now - self.prev_net_ms) as f64 / 1000.0;
            if dt > 0.05 {
                down = rx.saturating_sub(self.prev_rx) as f64 / dt;
                up = tx.saturating_sub(self.prev_tx) as f64 / dt;
            }
        }
        self.prev_rx = rx;
        self.prev_tx = tx;
        self.prev_net_ms = now;
        self.has_net = true;
        (down, up)
    }
}

// ---------------- NVIDIA ----------------

#[derive(Clone, Debug, Default)]
pub struct NvidiaInfo {
    pub found: bool,
    pub name: String,
    pub driver: String,
    pub vram_mib: i64,
    pub compute_cap: String,
    pub count: i32,
    pub error_text: String,
}

#[derive(Clone, Debug, Default)]
pub struct GpuCardInfo {
    pub index: i32,
    pub name: String,
    pub vram_mib: i64,
    pub compute_cap: String,
}

pub fn nvidia_smi_path() -> String {
    let exe = find_on_path("nvidia-smi.exe");
    if !exe.is_empty() {
        return exe;
    }
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let p = format!("{}\\System32\\nvidia-smi.exe", sys);
    if Path::new(&p).exists() { p } else { String::new() }
}

pub fn query_nvidia() -> NvidiaInfo {
    let mut info = NvidiaInfo::default();
    let exe = nvidia_smi_path();
    if exe.is_empty() {
        info.error_text = "未找到 nvidia-smi.exe，未检测到 NVIDIA 驱动".into();
        return info;
    }
    let (code, output) = run_capture(
        &exe,
        &["--query-gpu=name,driver_version,memory.total,compute_cap", "--format=csv,noheader,nounits"],
        "",
        10000,
    );
    if code != 0 || output.trim().is_empty() {
        info.error_text = format!("nvidia-smi 调用失败：{}", output.trim());
        return info;
    }
    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
        if parts.len() < 4 {
            continue;
        }
        let n = parts.len();
        if info.count == 0 {
            info.name = parts[..n - 3].join(", ");
            info.driver = parts[n - 3].to_string();
            info.vram_mib = parts[n - 2].parse().unwrap_or(0);
            info.compute_cap = parts[n - 1].to_string();
        }
        info.count += 1;
    }
    info.found = info.count > 0;
    if !info.found {
        info.error_text = "nvidia-smi 未返回 GPU".into();
    }
    info
}

pub fn query_gpu_cards() -> Vec<GpuCardInfo> {
    let mut list = Vec::new();
    let exe = nvidia_smi_path();
    if exe.is_empty() {
        return list;
    }
    let (code, output) = run_capture(&exe, &["--query-gpu=index,name,memory.total,compute_cap", "--format=csv,noheader,nounits"], "", 10000);
    if code != 0 || output.trim().is_empty() {
        return list;
    }
    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
        if parts.len() < 3 {
            continue;
        }
        let n = parts.len();
        let mut card = GpuCardInfo::default();
        card.index = parts[0].parse().unwrap_or(0);
        if n >= 4 {
            card.compute_cap = parts[n - 1].to_string();
            card.vram_mib = parts[n - 2].parse().unwrap_or(0);
            card.name = parts[1..n - 2].join(", ");
        } else {
            card.vram_mib = parts[n - 1].parse().unwrap_or(0);
            card.name = parts[1..n - 1].join(", ");
        }
        list.push(card);
    }
    list
}

pub fn gpu_memory_used_mib() -> i64 {
    let exe = nvidia_smi_path();
    if exe.is_empty() {
        return 0;
    }
    let (code, output) = run_capture(&exe, &["--query-gpu=memory.used", "--format=csv,noheader,nounits"], "", 4000);
    if code != 0 {
        return 0;
    }
    output.lines().filter_map(|l| l.trim().parse::<i64>().ok()).sum()
}

pub fn driver_major(driver: &str) -> i32 {
    driver.split('.').next().unwrap_or("").trim().parse().unwrap_or(0)
}

pub fn find_cublas_dir(root_dir: &str) -> String {
    let mut candidates: Vec<String> = vec![format!("{}\\cuda\\bin\\x64", root_dir)];
    if let Ok(cp) = std::env::var("CUDA_PATH") {
        if !cp.trim().is_empty() {
            candidates.push(format!("{}\\bin\\x64", cp.trim()));
        }
    }
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".into());
    let toolkit = format!("{}\\NVIDIA GPU Computing Toolkit\\CUDA", pf);
    if let Ok(rd) = fs::read_dir(&toolkit) {
        for e in rd.flatten() {
            candidates.push(format!("{}\\bin\\x64", e.path().display()));
        }
    }
    for dir in candidates {
        let p = Path::new(&dir);
        if !p.is_dir() {
            continue;
        }
        if let Ok(rd) = fs::read_dir(p) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_lowercase();
                if name == "cublas64_13.dll" || (name.starts_with("cublas64_") && name.ends_with(".dll")) {
                    return dir;
                }
            }
        }
    }
    String::new()
}

pub fn has_vc_runtime() -> bool {
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    Path::new(&format!("{}\\System32\\vcruntime140.dll", sys)).exists()
        && Path::new(&format!("{}\\System32\\msvcp140.dll", sys)).exists()
}

/// 是否已写入当前用户的开机自启 Run 项（与 VB 版同名 BasaltLauncher）。
pub fn autostart_enabled() -> bool {
    let (code, out) = run_capture(
        "reg.exe",
        &["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "BasaltLauncher"],
        "",
        5000,
    );
    code == 0 && out.to_lowercase().contains("basaltlauncher")
}

/// 写入 / 删除当前用户 Run 项：`"<exe>" --autostart`。
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().to_string();
        let val = format!("\"{}\" --autostart", exe);
        let (code, out) = run_capture(
            "reg.exe",
            &[
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "BasaltLauncher",
                "/t",
                "REG_SZ",
                "/d",
                &val,
                "/f",
            ],
            "",
            5000,
        );
        if code != 0 {
            let _ = out;
            return Err("无法打开注册表 Run 项（可能被策略限制）。".to_string());
        }
    } else {
        let _ = run_capture(
            "reg.exe",
            &["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "BasaltLauncher", "/f"],
            "",
            5000,
        );
    }
    Ok(())
}

pub fn find_uv() -> String {
    let found = find_on_path("uv.exe");
    if !found.is_empty() {
        return found;
    }
    let home = home_dir();
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let root = Path::new(&home).join("Basalt");
    let candidates = [
        Path::new(&home).join(".local\\bin\\uv.exe"),
        Path::new(&home).join(".cargo\\bin\\uv.exe"),
        Path::new(&local).join("Programs\\uv\\uv.exe"),
        root.join("tools\\uv\\uv.exe"),
    ];
    for c in candidates {
        if c.is_file() {
            return c.to_string_lossy().to_string();
        }
    }
    String::new()
}

pub fn home_dir() -> String {
    std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into())
}

pub fn python_version(python_exe: &str) -> String {
    if python_exe.is_empty() || !Path::new(python_exe).is_file() {
        return String::new();
    }
    let (code, out) = run_capture(python_exe, &["-c", "import sys;print(sys.version.split()[0])"], "", 10000);
    if code == 0 { out.trim().to_string() } else { String::new() }
}

pub fn find_uv_python(uv_exe: &str, version: &str) -> String {
    if uv_exe.is_empty() {
        return String::new();
    }
    let (code, out) = run_capture(uv_exe, &["python", "find", version], "", 15000);
    if code == 0 {
        let p = out.trim().to_string();
        if Path::new(&p).is_file() {
            return p;
        }
    }
    String::new()
}

// ---------------- 模型信息 ----------------

#[derive(Clone, Debug, Default)]
pub struct ModelInfo {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub is_moe: bool,
    pub params_label: String,
}

impl ModelInfo {
    pub fn size_gib(&self) -> f64 {
        self.size_bytes as f64 / 1073741824.0
    }
}

pub fn get_model_info(path: &str) -> ModelInfo {
    let mut info = ModelInfo { path: path.to_string(), ..Default::default() };
    if path.is_empty() {
        return info;
    }
    info.name = Path::new(path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if let Ok(m) = fs::metadata(path) {
        info.size_bytes = m.len();
    }
    let upper = info.name.to_uppercase();
    info.is_moe = ["-A4B", "-A3B", "-A22B", "-A10B", "-A1.5B"].iter().any(|s| upper.contains(s));
    if let Ok(re) = regex::Regex::new(r"(\d+(?:\.\d+)?B)(?:-A(\d+(?:\.\d+)?B))?") {
        if let Some(c) = re.captures(&upper) {
            info.params_label = c.get(1).map(|m| m.as_str().to_string()).unwrap_or_default();
        }
    }
    if info.params_label.is_empty() {
        info.params_label = "未知参数量".into();
    }
    info
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CheckStatus {
    Pass,
    Warn,
    Fail,
    Info,
}

#[derive(Clone, Debug)]
pub struct CheckItem {
    pub title: String,
    pub status: CheckStatus,
    pub detail: String,
}

pub fn model_verdict(model: &ModelInfo, gpu: &NvidiaInfo, ram_bytes: u64) -> CheckItem {
    let mut item = CheckItem { title: "模型与显存".into(), status: CheckStatus::Info, detail: String::new() };
    if model.path.is_empty() {
        item.detail = "尚未选择模型。可在「模型下载」页下载 -Basalt 模型，再到「模型列表」中选择。".into();
        return item;
    }
    if !Path::new(&model.path).is_file() {
        item.status = CheckStatus::Warn;
        item.detail = format!("模型文件不存在：{}", model.path);
        return item;
    }
    if !gpu.found {
        item.status = CheckStatus::Warn;
        item.detail = "无 NVIDIA GPU 信息，无法判断显存是否足够。".into();
        return item;
    }
    let size = model.size_gib();
    let vram = gpu.vram_mib as f64 / 1024.0;
    let ram = ram_bytes as f64 / 1073741824.0;
    if model.is_moe {
        item.status = CheckStatus::Warn;
        if vram + ram * 0.75 < size {
            item.detail = format!("MoE 模型 {:.1} GB，显存 {:.1} GB + 可用内存 {:.1} GB 可能不足以容纳全部权重。引擎会尝试把部分专家放到内存/SSD，加载会更慢；若启动失败请释放内存或换更小的模型。", size, vram, ram);
        } else {
            item.detail = format!("MoE 模型 {:.1} GB，显存 {:.1} GB。未驻留的专家会占用系统内存（共 {:.1} GB），首轮加载较慢。", size, vram, ram);
        }
    } else {
        let need = size + 1.5;
        if need > vram - 0.5 {
            item.status = CheckStatus::Fail;
            item.detail = format!("Dense 模型 {:.1} GB，需要约 {:.1} GB 显存；本机仅 {:.1} GB。Basalt 的 Dense 模型必须完整驻留单卡显存，无法启动。", size, need, vram);
        } else if need > vram - 2.0 {
            item.status = CheckStatus::Warn;
            item.detail = format!("Dense 模型 {:.1} GB，显存 {:.1} GB 余量偏紧，建议降低 --max-context 或 KV 精度。", size, vram);
        } else {
            item.status = CheckStatus::Pass;
            item.detail = format!("Dense 模型 {:.1} GB，显存 {:.1} GB，可完整驻留。", size, vram);
        }
    }
    item
}

/// 读取 .basalt 文件头（UTF-8 JSON 或魔数），返回 (version, error)。
pub fn read_model_header(path: &Path) -> Result<i32, String> {
    // 与 VB ModelListPage.ReadHeader 一致：16 字节头，前 8 字节 "BASALTMF"，偏移 8 处 int32 版本号必须为 2。
    let mut f = File::open(path).map_err(|e| format!("读取文件头失败：{}", e))?;
    let mut head = [0u8; 16];
    let mut total = 0usize;
    while total < 16 {
        match f.read(&mut head[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(e) => return Err(format!("读取文件头失败：{}", e)),
        }
    }
    if total < 16 {
        return Err("文件过短，不是 Basalt 模型文件".into());
    }
    if &head[0..8] != b"BASALTMF" {
        return Err("缺少 BASALTMF 文件头".into());
    }
    let version = i32::from_le_bytes([head[8], head[9], head[10], head[11]]);
    if version != 2 {
        return Err(format!("文件格式版本 v{}，引擎只读版本 2", version));
    }
    Ok(version)
}

pub fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

/// 逐段转义 URL 路径但保留斜杠（对应 VB TextUtil.EscapeUrlPath）。
pub fn escape_url_path(s: &str) -> String {
    s.split('/')
        .map(|part| {
            let mut out = String::new();
            for b in part.bytes() {
                if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                    out.push(b as char);
                } else {
                    out.push_str(&format!("%{:02X}", b));
                }
            }
            out
        })
        .collect::<Vec<_>>()
        .join("/")
}

pub fn open_folder_res(path: &str) -> Result<(), String> {
    let _ = fs::create_dir_all(path);
    Command::new("explorer.exe")
        .arg(format!("\"{}\"", path))
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn open_folder(path: &str) {
    let _ = open_folder_res(path);
}

/// 用系统默认程序打开 URL（Markdown 链接点击）。仅允许 http/https/mailto，避免打开本地文件。
pub fn open_url_external(url: &str) {
    let u = url.trim();
    if u.is_empty() {
        return;
    }
    let low = u.to_lowercase();
    if !(low.starts_with("http://") || low.starts_with("https://") || low.starts_with("mailto:")) {
        return;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let op: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
        let file: Vec<u16> = u.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}

/// 在资源管理器中打开并选中指定文件（explorer /select,"path"）。
pub fn open_folder_select(path: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path))
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn read_lines_tail(path: &Path, max_lines: usize) -> Vec<String> {
    let Ok(f) = File::open(path) else { return Vec::new() };
    let reader = BufReader::new(f);
    let lines: Vec<String> = reader.lines().map_while(|l| l.ok()).collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].to_vec()
}

/// 本机局域网 IPv4（跳过回环与 169.254 链路本地地址），无则返回空串。
pub fn lan_ipv4() -> String {
    use std::sync::OnceLock;
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
                if sock.connect("8.8.8.8:80").is_ok() {
                    if let Ok(addr) = sock.local_addr() {
                        if let std::net::IpAddr::V4(v4) = addr.ip() {
                            let s = v4.to_string();
                            if !s.starts_with("127.") && !s.starts_with("169.254.") {
                                return s;
                            }
                        }
                    }
                }
            }
            String::new()
        })
        .clone()
}

/// 局域网访问地址；无内网 IP 时返回空串。
pub fn lan_url(port: i32) -> String {
    let ip = lan_ipv4();
    if ip.is_empty() {
        String::new()
    } else {
        format!("http://{}:{}/", ip, port)
    }
}
