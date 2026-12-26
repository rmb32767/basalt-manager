//! 运行环境自检（CheckRunner）与 API 自测（ApiTest），对应 VB Core.vb 后半部分。

use crate::config::AppSettings;
use crate::engine::{find_asset, latest_release};
use crate::params::*;
use crate::util::*;
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct CheckReport {
    pub items: Vec<CheckItem>,
}

impl CheckReport {
    pub fn overall(&self) -> CheckStatus {
        let mut has_warn = false;
        for it in &self.items {
            if it.status == CheckStatus::Fail {
                return CheckStatus::Fail;
            }
            if it.status == CheckStatus::Warn {
                has_warn = true;
            }
        }
        if has_warn { CheckStatus::Warn } else { CheckStatus::Pass }
    }

    pub fn status_text(&self) -> &'static str {
        match self.overall() {
            CheckStatus::Pass => "满足 Basalt 运行要求",
            CheckStatus::Warn => "可以运行，但有警告",
            CheckStatus::Fail => "不满足 Basalt 运行要求",
            CheckStatus::Info => "检测未完成",
        }
    }

    pub fn to_text(&self) -> String {
        let mut s = String::new();
        s.push_str(&format!("BasaltManager 自检 - {}\n", now_text()));
        s.push_str(&format!("结论：{}\n\n", self.status_text()));
        for it in &self.items {
            let tag = match it.status {
                CheckStatus::Pass => "通过",
                CheckStatus::Warn => "警告",
                CheckStatus::Fail => "失败",
                CheckStatus::Info => "信息",
            };
            s.push_str(&format!("[{}] {}：{}\n", tag, it.title, it.detail));
        }
        s
    }
}

fn now_text() -> String {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() + 8 * 3600;
    let (y, mo, da, h, mi, se) = civil_from_unix(d as i64);
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, mo, da, h, mi, se)
}

/// 东八区本地时间。
pub fn local_now() -> (i64, u32, u32, u32, u32, u32) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64 + 8 * 3600;
    civil_from_unix(secs)
}

pub fn civil_from_unix(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400) as u32;
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if m <= 2 { y + 1 } else { y };
    (year, m, d, rem / 3600, (rem % 3600) / 60, rem % 60)
}

pub fn now_time_hms() -> String {
    let (_, _, _, h, m, s) = local_now();
    format!("{:02}:{:02}:{:02}", h, m, s)
}

fn item(title: &str, status: CheckStatus, detail: impl Into<String>) -> CheckItem {
    CheckItem { title: title.into(), status, detail: detail.into() }
}

pub fn run_check(settings: &AppSettings) -> CheckReport {
    let mut report = CheckReport::default();
    crate::app::log_line("自检：开始");
    let nv = query_nvidia();
    crate::app::log_line("自检：GPU 检测完成");
    let port = settings.default_port;
    let (_, _, build) = os_version();
    if build >= 18362 {
        report.items.push(item("Windows 版本", CheckStatus::Pass, format!("Windows {}（需要 10.0.1903 / Build 18362 或更高）", os_version_text())));
    } else {
        report.items.push(item("Windows 版本", CheckStatus::Fail, format!("当前 Windows {}，需要 Windows 10 1903+ x64", os_version_text())));
    }
    if is_64bit() {
        report.items.push(item("64 位系统", CheckStatus::Pass, "x64 进程，符合 Windows x64 版本要求"));
    } else {
        report.items.push(item("64 位系统", CheckStatus::Fail, "当前为 32 位进程，Basalt 仅提供 x64"));
    }
    if has_avx2() {
        report.items.push(item("CPU AVX2", CheckStatus::Pass, "CPU 支持 AVX2"));
    } else {
        report.items.push(item("CPU AVX2", CheckStatus::Fail, "CPU 不支持 AVX2，Windows 版 Basalt 无法运行"));
    }
    if nv.found {
        report.items.push(item("NVIDIA GPU", CheckStatus::Pass, format!("{} × {}", nv.name, nv.count)));
        if nv.compute_cap.starts_with("12.") {
            report.items.push(item("GPU 架构", CheckStatus::Pass, format!("Compute Capability {}（Blackwell sm_120/12.1）", nv.compute_cap)));
        } else {
            report.items.push(item("GPU 架构", CheckStatus::Fail, format!("Compute Capability {}，Basalt 仅支持 Blackwell 12.0/12.1", nv.compute_cap)));
        }
        let major = driver_major(&nv.driver);
        if major >= 580 {
            report.items.push(item("NVIDIA 驱动", CheckStatus::Pass, format!("驱动 {}（需要 R580 或更新）", nv.driver)));
        } else {
            report.items.push(item("NVIDIA 驱动", CheckStatus::Fail, format!("驱动 {} 过旧，需要 R580 或更新", nv.driver)));
        }
        let vram = nv.vram_mib as f64 / 1024.0;
        if vram < 12.0 {
            report.items.push(item("显存容量", CheckStatus::Warn, format!("{:.1} GB。Dense 12B F8 约需 16 GB；MoE 模型可向内存溢出。", vram)));
        } else {
            report.items.push(item("显存容量", CheckStatus::Pass, format!("{:.1} GB", vram)));
        }
    } else {
        report.items.push(item("NVIDIA GPU", CheckStatus::Fail, format!("{}。Basalt 需要 NVIDIA Blackwell（sm_120）", nv.error_text)));
        report.items.push(item("GPU 架构", CheckStatus::Fail, "未检测到可用 GPU"));
        report.items.push(item("NVIDIA 驱动", CheckStatus::Fail, "未检测到驱动"));
        report.items.push(item("显存容量", CheckStatus::Fail, "未检测到显存"));
    }
    crate::app::log_line("自检：GPU 信息项完成");
    let ram_bytes = total_ram_bytes();
    let ram_gib = ram_bytes as f64 / 1073741824.0;
    if ram_bytes == 0 {
        report.items.push(item("系统内存", CheckStatus::Warn, "无法读取系统内存"));
    } else if ram_gib < 16.0 {
        report.items.push(item("系统内存", CheckStatus::Warn, format!("{:.1} GB，建议 32 GB 以上（MoE 专家会溢出到内存）", ram_gib)));
    } else {
        report.items.push(item("系统内存", CheckStatus::Pass, format!("{:.1} GB", ram_gib)));
    }
    crate::app::log_line("自检：内存完成");
    let model = get_model_info(&settings.last_model);
    report.items.push(model_verdict(&model, &nv, ram_bytes));
    crate::app::log_line("自检：模型判断完成");

    let free_disk = free_disk_bytes(&settings.root_dir) as i64;
    let mut need_disk: i64 = 12 * 1024 * 1024 * 1024;
    if model.size_bytes > 0 {
        need_disk += model.size_bytes as i64;
    }
    if free_disk == 0 {
        report.items.push(item("磁盘空间", CheckStatus::Warn, format!("无法读取 {} 所在磁盘", settings.root_dir)));
    } else if free_disk < 5 * 1024 * 1024 * 1024 {
        report.items.push(item("磁盘空间", CheckStatus::Fail, format!("仅剩 {}，至少需要 12 GB（引擎 + 模型 + 余量）", human_size(free_disk))));
    } else if free_disk < need_disk {
        report.items.push(item("磁盘空间", CheckStatus::Warn, format!("剩余 {}，安装引擎并下载所选模型后可能不足", human_size(free_disk))));
    } else {
        report.items.push(item("磁盘空间", CheckStatus::Pass, format!("剩余 {}（安装目录 {}）", human_size(free_disk), settings.root_dir)));
    }
    crate::app::log_line("自检：磁盘完成");
    let cublas = find_cublas_dir(&settings.root_dir);
    crate::app::log_line("自检：CUDA 检测完成");
    if !cublas.is_empty() {
        report.items.push(item("CUDA 13 / cuBLAS", CheckStatus::Pass, format!("已找到 cuBLAS：{}", cublas)));
    } else {
        report.items.push(item("CUDA 13 / cuBLAS", CheckStatus::Fail, "未找到 cublas64_13.dll。需要 CUDA 13 或 cuBLAS 运行库；可在「一键安装」中下载 cuBLAS。"));
    }
    if has_vc_runtime() {
        report.items.push(item("VC++ 运行库", CheckStatus::Pass, "vcruntime140 / msvcp140 已安装"));
    } else {
        report.items.push(item("VC++ 运行库", CheckStatus::Warn, "缺少 VC++ 2015-2022 运行库，可在「一键安装」中安装"));
    }
    crate::app::log_line("自检：VC 完成");
    let uv = find_uv();
    crate::app::log_line(&format!("自检：uv 查找完成 {}", uv));
    if !uv.is_empty() {
        report.items.push(item("uv", CheckStatus::Pass, uv.clone()));
    } else {
        report.items.push(item("uv", CheckStatus::Warn, "未找到 uv；一键安装会下载 uv 用于创建 Python 环境"));
    }
    crate::app::log_line("自检：Python 环境检查开始");
    let venv_py = settings.venv_python();
    if Path::new(&venv_py).is_file() {
        let ver = python_version(&venv_py);
        report.items.push(item("Python 环境", CheckStatus::Pass, format!("引擎虚拟环境 Python {}", ver)));
    } else if !uv.is_empty() {
        let found = find_uv_python(&uv, "3.12");
        if !found.is_empty() {
            report.items.push(item("Python 环境", CheckStatus::Pass, format!("uv 可提供 Python 3.12：{}（安装引擎时创建 .venv）", found)));
        } else {
            report.items.push(item("Python 环境", CheckStatus::Info, "uv 会在安装时下载 Python 3.12 并创建 .venv"));
        }
    } else {
        report.items.push(item("Python 环境", CheckStatus::Warn, "未找到 Python 3.10+；一键安装会先安装 uv"));
    }
    crate::app::log_line("自检：Python 环境检查完成");
    if port_free(port) {
        report.items.push(item(&format!("端口 {}", port), CheckStatus::Pass, "端口空闲"));
    } else {
        let http = settings.http();
        let health = http_get(&format!("http://{}:{}/health", LOOPBACK_HOST, port), &http, 3).unwrap_or_default();
        if health.to_lowercase().contains("basalt") {
            report.items.push(item(&format!("端口 {}", port), CheckStatus::Pass, "端口上已有 Basalt 服务器在运行"));
        } else {
            report.items.push(item(&format!("端口 {}", port), CheckStatus::Warn, "端口已被占用，可在启动参数页更换 port"));
        }
    }
    if settings.engine_installed() {
        report.items.push(item("Basalt 引擎", CheckStatus::Pass, settings.engine_exe()));
    } else {
        report.items.push(item("Basalt 引擎", CheckStatus::Warn, "尚未安装。源码/发布包不会随启动器分发，请在「一键安装」中下载。"));
    }
    crate::app::log_line("自检：引擎/端口完成，开始连通性检测");
    let http = settings.http();
    let hf_err = http_ping(&format!("{}/api/models?limit=1", settings.hf_endpoint), &http, 8);
    crate::app::log_line(&format!("自检：模型源 Ping 完成 {}", hf_err));
    if hf_err.is_empty() {
        report.items.push(item("模型源连通性", CheckStatus::Pass, format!("{} 可访问", settings.hf_endpoint)));
    } else {
        report.items.push(item("模型源连通性", CheckStatus::Warn, format!("{} 不可访问：{}", settings.hf_endpoint, hf_err)));
    }
    let gh_err = http_ping(&format!("{}/repos/{}/releases/latest", GITHUB_API, BASALT_REPO), &http, 8);
    crate::app::log_line(&format!("自检：GitHub Ping 完成 {}", gh_err));
    if gh_err.is_empty() {
        report.items.push(item("引擎下载源连通性", CheckStatus::Pass, "GitHub API 可访问"));
    } else {
        report.items.push(item("引擎下载源连通性", CheckStatus::Warn, format!("GitHub API 不可访问：{}。可在设置中配置代理。", gh_err)));
    }
    crate::app::log_line("自检：全部完成");
    report
}

/// 无界面自测（/apitest 模式）。
pub fn run_api_test(settings: &AppSettings, out_file: &str) {
    let mut sb = String::new();
    sb.push_str(&format!("BasaltManager API test {}\n", now_text()));
    let http = settings.http();
    sb.push_str(&format!("OS={} 64={}\n", os_version_text(), is_64bit()));
    let nv = query_nvidia();
    sb.push_str(&format!("GPU={} driver={} vramMiB={} cc={}\n", nv.name, nv.driver, nv.vram_mib, nv.compute_cap));
    sb.push_str(&format!("RAM GiB={:.1}\n", total_ram_bytes() as f64 / 1073741824.0));
    sb.push_str(&format!("uv={}\n", find_uv()));
    sb.push_str(&format!("cublas={}\n", find_cublas_dir(&settings.root_dir)));
    sb.push_str(&format!("vc={}\n\n", has_vc_runtime()));

    sb.push_str("[release]\n");
    match latest_release(&http, false) {
        Ok(rel) => {
            sb.push_str(&format!("tag={}\n", rel.get("tag_name").and_then(|v| v.as_str()).unwrap_or("")));
            if let Some(a) = find_asset(&rel, "-windows-x64.zip") {
                sb.push_str(&format!(
                    "asset={} size={}\n",
                    a.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                    a.get("size").and_then(|v| v.as_i64()).unwrap_or(0)
                ));
                sb.push_str(&format!("digest={}\n", a.get("digest").and_then(|v| v.as_str()).unwrap_or("")));
            } else {
                sb.push_str("asset not found\n");
            }
        }
        Err(e) => sb.push_str(&format!("release error: {}\n", e)),
    }
    sb.push_str("\n[hf search]\n");
    match http_get_json(&format!("{}/api/models?search=basalt&limit=100", HF_MIRROR), &http, 30) {
        Ok(v) => {
            let arr = v.as_array().cloned().unwrap_or_default();
            sb.push_str(&format!("results={}\n", arr.len()));
            let mut shown = 0;
            for obj in arr {
                if let Some(id) = obj.get("id").and_then(|x| x.as_str()) {
                    if id.to_lowercase().ends_with("basalt") {
                        sb.push_str(&format!("  {} downloads={}\n", id, obj.get("downloads").and_then(|x| x.as_i64()).unwrap_or(0)));
                        shown += 1;
                        if shown >= 8 {
                            break;
                        }
                    }
                }
            }
        }
        Err(e) => sb.push_str(&format!("error: {}\n", e)),
    }
    sb.push_str("\n[tree] ");
    sb.push_str(SELF_CHECK_REPO);
    sb.push('\n');
    match http_get_json(&format!("{}/api/models/{}/tree/main?recursive=true", HF_MIRROR, SELF_CHECK_REPO), &http, 30) {
        Ok(v) => {
            if let Some(arr) = v.as_array() {
                for obj in arr {
                    if let Some(p) = obj.get("path").and_then(|x| x.as_str()) {
                        if p.to_lowercase().ends_with(".basalt") {
                            sb.push_str(&format!("  {} {}\n", p, human_size(obj.get("size").and_then(|x| x.as_i64()).unwrap_or(0))));
                        }
                    }
                }
            }
        }
        Err(e) => sb.push_str(&format!("error: {}\n", e)),
    }
    sb.push_str("\n[selfcheck]\n");
    sb.push_str(&run_check(settings).to_text());
    println!("{}", sb);
    if !out_file.trim().is_empty() {
        let _ = std::fs::write(out_file, sb);
    }
}
