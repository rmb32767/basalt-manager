//! GPU 实时指标采样。
//!
//! 优先直接调用 NVIDIA 管理库 NVML（nvml.dll）：不需要启动任何子进程，采样开销极低；
//! 旧实现每 2 秒启动一次 nvidia-smi，在系统虚拟内存（提交内存）紧张时 nvidia-smi 会启动失败
//! （0xc0000142 / 0xc000012d），Windows 还会弹出“nvidia-smi.exe - 应用程序错误”对话框。
//! 只有 NVML 不可用时才低频（最多每 10 秒一次）回退到 nvidia-smi。

use std::ffi::{c_char, c_void, CString};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct GpuSample {
    pub has_gpu: bool,
    pub count: i32,
    pub name: String,
    pub util: f64,
    pub vram_used_mib: i64,
    pub vram_total_mib: i64,
    pub temp: f64,
    pub power: f64,
}

#[repr(C)]
struct NvmlUtilization {
    gpu: u32,
    memory: u32,
}

#[repr(C)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

type FnHandle = unsafe extern "system" fn(u32, *mut *mut c_void) -> i32;
type FnName = unsafe extern "system" fn(*mut c_void, *mut c_char, u32) -> i32;
type FnUtil = unsafe extern "system" fn(*mut c_void, *mut NvmlUtilization) -> i32;
type FnMem = unsafe extern "system" fn(*mut c_void, *mut NvmlMemory) -> i32;
type FnTemp = unsafe extern "system" fn(*mut c_void, u32, *mut u32) -> i32;
type FnPower = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;

struct Nvml {
    devices: Vec<*mut c_void>,
    name: FnName,
    util: FnUtil,
    mem: FnMem,
    temp: FnTemp,
    power: FnPower,
}

// 设备句柄只在采样时只读使用，NVML 内部线程安全。
unsafe impl Send for Nvml {}
unsafe impl Sync for Nvml {}

impl Nvml {
    fn sample(&self) -> GpuSample {
        let mut s = GpuSample::default();
        for (idx, &dev) in self.devices.iter().enumerate() {
            unsafe {
                if idx == 0 {
                    let mut buf = [0 as c_char; 96];
                    if (self.name)(dev, buf.as_mut_ptr(), buf.len() as u32) == 0 {
                        let bytes: Vec<u8> = buf
                            .iter()
                            .take_while(|&&c| c != 0)
                            .map(|&c| c as u8)
                            .collect();
                        s.name = String::from_utf8_lossy(&bytes).trim().to_string();
                    }
                }
                let mut u = NvmlUtilization { gpu: 0, memory: 0 };
                if (self.util)(dev, &mut u) == 0 {
                    let v = u.gpu as f64;
                    if v > s.util {
                        s.util = v;
                    }
                }
                let mut m = NvmlMemory { total: 0, free: 0, used: 0 };
                if (self.mem)(dev, &mut m) == 0 {
                    s.vram_used_mib += (m.used / 1_048_576) as i64;
                    s.vram_total_mib += (m.total / 1_048_576) as i64;
                }
                let mut t: u32 = 0;
                if (self.temp)(dev, 0, &mut t) == 0 {
                    let v = t as f64;
                    if v > s.temp {
                        s.temp = v;
                    }
                }
                let mut p: u32 = 0;
                if (self.power)(dev, &mut p) == 0 {
                    s.power += p as f64 / 1000.0;
                }
            }
            s.count += 1;
        }
        s.has_gpu = s.count > 0;
        s
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn load_nvml() -> Option<Nvml> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let mut h = LoadLibraryW(wide("nvml.dll").as_ptr());
        if h.is_null() {
            let sys = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
            let p = format!("{}\\System32\\nvml.dll", sys);
            h = LoadLibraryW(wide(&p).as_ptr());
        }
        if h.is_null() {
            return None;
        }
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                let c = CString::new($name).ok()?;
                let p = GetProcAddress(h, c.as_ptr() as *const u8)?;
                std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(p)
            }};
        }
        let init: unsafe extern "system" fn() -> i32 =
            sym!("nvmlInit_v2", unsafe extern "system" fn() -> i32);
        let count: unsafe extern "system" fn(*mut u32) -> i32 =
            sym!("nvmlDeviceGetCount_v2", unsafe extern "system" fn(*mut u32) -> i32);
        let handle: FnHandle = sym!("nvmlDeviceGetHandleByIndex_v2", FnHandle);
        let name: FnName = sym!("nvmlDeviceGetName", FnName);
        let util: FnUtil = sym!("nvmlDeviceGetUtilizationRates", FnUtil);
        let mem: FnMem = sym!("nvmlDeviceGetMemoryInfo", FnMem);
        let temp: FnTemp = sym!("nvmlDeviceGetTemperature", FnTemp);
        let power: FnPower = sym!("nvmlDeviceGetPowerUsage", FnPower);
        if init() != 0 {
            return None;
        }
        let mut n: u32 = 0;
        if count(&mut n) != 0 || n == 0 {
            return None;
        }
        let mut devices = Vec::new();
        for i in 0..n {
            let mut dev: *mut c_void = std::ptr::null_mut();
            if handle(i, &mut dev) == 0 && !dev.is_null() {
                devices.push(dev);
            }
        }
        if devices.is_empty() {
            return None;
        }
        Some(Nvml { devices, name, util, mem, temp, power })
    }
}

#[cfg(not(windows))]
fn load_nvml() -> Option<Nvml> {
    None
}

/// 采样一次 GPU 指标（NVML 优先；不可用时低频回退 nvidia-smi）。
pub fn sample() -> GpuSample {
    static NVML: std::sync::OnceLock<Option<Nvml>> = std::sync::OnceLock::new();
    if let Some(nv) = NVML.get_or_init(load_nvml).as_ref() {
        return nv.sample();
    }
    fallback_smi()
}

fn fallback_smi() -> GpuSample {
    static LAST: Mutex<Option<(Instant, GpuSample)>> = Mutex::new(None);
    let now = Instant::now();
    {
        let g = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((t, s)) = g.as_ref() {
            if now.duration_since(*t) < Duration::from_secs(10) {
                return s.clone();
            }
        }
    }
    let s = smi_sample();
    {
        let mut g = LAST.lock().unwrap_or_else(|e| e.into_inner());
        *g = Some((now, s.clone()));
    }
    s
}

fn smi_sample() -> GpuSample {
    let mut s = GpuSample::default();
    let exe = crate::util::nvidia_smi_path();
    if exe.is_empty() {
        return s;
    }
    let (code, out) = crate::util::run_capture(
        &exe,
        &[
            "--query-gpu=utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw,name",
            "--format=csv,noheader,nounits",
        ],
        "",
        3000,
    );
    if code != 0 || out.trim().is_empty() {
        return s;
    }
    for raw in out.lines() {
        let parts: Vec<&str> = raw.split(',').map(|x| x.trim()).collect();
        if parts.len() < 6 {
            continue;
        }
        if !s.has_gpu {
            s.name = parts[5..].join(",").trim().to_string();
        }
        s.has_gpu = true;
        s.count += 1;
        let f = |i: usize| parts[i].parse::<f64>().unwrap_or(0.0);
        s.util = s.util.max(f(0));
        s.vram_used_mib += f(1) as i64;
        s.vram_total_mib += f(2) as i64;
        s.temp = s.temp.max(f(3));
        s.power += f(4);
    }
    s
}
