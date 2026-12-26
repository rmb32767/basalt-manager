//! 引擎指标解析、版本仓库、WebUI 打开、GPU 方案探测与推荐预设。

use crate::config::{norm_path, same_path, AppSettings};
use crate::params::*;
use crate::util::*;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, Default)]
pub struct EngineSnapshot {
    pub online: bool,
    pub status_text: String,
    pub model: String,
    pub state: String,
    pub max_context: i64,
    pub decode_tps: f64,
    pub has_decode: bool,
    pub prefill_tps: f64,
    pub has_prefill: bool,
    pub running: i32,
    pub waiting: i32,
    pub requests_total: i64,
    pub gen_tokens_total: i64,
    pub draft_ok: i32,
    pub draft_total: i32,
    pub prefix_hit_pct: f64,
    pub expert_slots: i32,
    pub expert_total: i32,
    pub has_last_request: bool,
    pub last_prompt_tokens: i32,
    pub last_reused: i32,
    pub last_output_tokens: i32,
    pub last_prompt_ms: f64,
    pub last_decode_tok_s: f64,
    pub last_ttft_s: f64,
    pub last_hit_rate: f64,
    pub last_draft_offered: i32,
    pub last_draft_accepted: i32,
    pub last_finish: String,
    pub has_map: bool,
    pub map_kind: String,
    pub map_tier: Vec<i32>,
    pub map_routed: Vec<i32>,
    pub map_total: i32,
    pub map_window_s: f64,
}

impl EngineSnapshot {
    pub fn state_label(&self) -> String {
        match self.state.to_lowercase().as_str() {
            "generating" => "生成中".into(),
            "prefill" => "预填充".into(),
            "loading" => "加载模型".into(),
            "unloaded" => "未加载".into(),
            "asleep" => "休眠".into(),
            "idle" => "空闲".into(),
            "" => {
                if self.online {
                    "在线".into()
                } else {
                    "离线".into()
                }
            }
            _ => self.state.clone(),
        }
    }
}

pub fn normalize_base(raw: &str) -> String {
    let mut u = raw.trim().trim_end_matches('/').to_string();
    if u.to_lowercase().ends_with("/v1") {
        u.truncate(u.len() - 3);
    }
    u.trim_end_matches('/').to_string()
}

fn num(d: Option<&serde_json::Map<String, Value>>, key: &str) -> Option<f64> {
    let v = d?.get(key)?;
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn as_int(d: Option<&serde_json::Map<String, Value>>, key: &str, fallback: i32) -> i32 {
    num(d, key).map(|v| v.round() as i32).unwrap_or(fallback)
}

fn as_long(d: Option<&serde_json::Map<String, Value>>, key: &str, fallback: i64) -> i64 {
    num(d, key).map(|v| v.round() as i64).unwrap_or(fallback)
}

fn sval(d: Option<&serde_json::Map<String, Value>>, key: &str, fallback: &str) -> String {
    match d.and_then(|m| m.get(key)) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => fallback.to_string(),
        Some(v) => v.to_string(),
    }
}

pub fn parse_metrics_json(body: &str, snap: &mut EngineSnapshot) {
    let Ok(root) = serde_json::from_str::<Value>(body) else {
        snap.status_text = "响应格式无法解析".into();
        return;
    };
    let root = root.as_object();
    let live = root.and_then(|r| r.get("live")).and_then(|v| v.as_object());
    let totals = root.and_then(|r| r.get("totals")).and_then(|v| v.as_object());
    let eng = root.and_then(|r| r.get("engine")).and_then(|v| v.as_object());
    let slots = live.and_then(|l| l.get("slots")).and_then(|v| v.as_object());
    snap.state = sval(live, "state", "");
    let last = root
        .and_then(|r| r.get("requests"))
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|v| v.as_object());
    let last_decode = num(last, "decode_tok_s");
    let live_decode = num(live, "tok_s");
    if let Some(v) = live_decode {
        snap.decode_tps = v;
        snap.has_decode = true;
    } else if let Some(v) = last_decode {
        snap.decode_tps = v;
        snap.has_decode = true;
    }
    let live_prefill = num(live, "prefill_tok_s_mean");
    let prompt_tokens = num(last, "prompt_tokens");
    let prompt_ms = num(last, "prompt_ms");
    if let (Some(pt), Some(pm)) = (prompt_tokens, prompt_ms) {
        if pm > 0.0 {
            snap.prefill_tps = pt / (pm / 1000.0);
            snap.has_prefill = true;
        }
    } else if let Some(v) = live_prefill {
        snap.prefill_tps = v;
        snap.has_prefill = true;
    }
    snap.running = as_int(slots, "active", as_int(live, "active", 0));
    snap.waiting = as_int(slots, "queue_depth", as_int(live, "queued", 0));
    snap.requests_total = as_long(totals, "requests", 0);
    snap.gen_tokens_total = as_long(totals, "written", 0);
    snap.model = sval(eng, "model", "");
    snap.max_context = as_long(eng, "max_context", 0);
    snap.expert_slots = as_int(eng, "expert_slots", 0);
    snap.expert_total = as_int(eng, "expert_total", 0);
    if let Some(l) = last {
        snap.has_last_request = true;
        snap.last_prompt_tokens = as_int(Some(l), "prompt_tokens", 0);
        snap.last_reused = as_int(Some(l), "reused", 0);
        snap.last_output_tokens = as_int(Some(l), "output_tokens", 0);
        snap.last_prompt_ms = prompt_ms.unwrap_or(0.0);
        snap.last_decode_tok_s = last_decode.unwrap_or(0.0);
        snap.last_draft_offered = as_int(Some(l), "drafts_offered", 0);
        snap.last_draft_accepted = as_int(Some(l), "drafts_accepted", 0);
        snap.draft_total = snap.last_draft_offered;
        snap.draft_ok = snap.last_draft_accepted;
        if let Some(t) = num(Some(l), "ttft_s") {
            snap.last_ttft_s = t;
        }
        if let Some(h) = num(Some(l), "hit_rate") {
            snap.last_hit_rate = h;
            snap.prefix_hit_pct = h * 100.0;
        }
        snap.last_finish = sval(Some(l), "finish", "");
    }
    if let Some(emap) = root.and_then(|r| r.get("experts_map")).and_then(|v| v.as_object()) {
        snap.map_kind = sval(Some(emap), "kind", "");
        if let Some(tl) = emap.get("tier").and_then(|v| v.as_array()) {
            if !tl.is_empty() && !snap.map_kind.eq_ignore_ascii_case("weights") {
                let rl = emap.get("routed").and_then(|v| v.as_array());
                let mut tiers = Vec::with_capacity(tl.len());
                let mut routed = Vec::with_capacity(tl.len());
                for (i, t) in tl.iter().enumerate() {
                    let tv = t.as_i64().or_else(|| t.as_f64().map(|f| f as i64)).unwrap_or(0).clamp(0, 3) as i32;
                    tiers.push(tv);
                    let rv = rl
                        .and_then(|r| r.get(i))
                        .and_then(|x| x.as_f64().or_else(|| x.as_str().and_then(|s| s.parse::<f64>().ok())))
                        .unwrap_or(0.0);
                    routed.push(if rv > 0.005 { 1 } else { 0 });
                }
                snap.map_tier = tiers;
                snap.map_routed = routed;
                snap.map_total = as_int(Some(emap), "total", 0).max(snap.map_tier.len() as i32);
                if let Some(w) = num(Some(emap), "window_s") {
                    if w > 0.0 {
                        snap.map_window_s = w;
                    }
                }
                snap.has_map = true;
            }
        }
    }
}

pub fn parse_metrics_prometheus(text: &str, snap: &mut EngineSnapshot) {
    let mut vals: HashMap<String, f64> = HashMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(sp) = line.rfind(' ') else { continue };
        let head = line[..sp].trim();
        let tail = line[sp + 1..].trim();
        let Ok(value) = tail.parse::<f64>() else { continue };
        let name = head.split('{').next().unwrap_or(head).trim();
        if name.is_empty() || name.ends_with("_bucket") {
            continue;
        }
        *vals.entry(name.to_string()).or_insert(0.0) += value;
    }
    let get = |k: &str| -> f64 { vals.get(k).copied().unwrap_or(0.0) };
    snap.state.clear();
    snap.decode_tps = get("basalt_decode_tokens_per_second");
    snap.has_decode = true;
    snap.prefill_tps = get("basalt_prefill_tokens_per_second");
    snap.has_prefill = true;
    snap.running = get("basalt_requests_running").round() as i32;
    snap.waiting = get("basalt_requests_waiting").round() as i32;
    snap.requests_total = get("basalt_request_duration_seconds_count").round() as i64;
    snap.gen_tokens_total = get("basalt_generated_tokens_total").round() as i64;
    snap.draft_total = get("basalt_draft_tokens_total").round() as i32;
    snap.draft_ok = get("basalt_draft_tokens_accepted_total").round() as i32;
    let pq = get("basalt_prefix_cache_query_tokens_total");
    let ph = get("basalt_prefix_cache_hit_tokens_total");
    if pq > 0.0 {
        snap.prefix_hit_pct = 100.0 * ph / pq;
        snap.last_hit_rate = ph / pq;
    }
    let es = get("basalt_expert_slots");
    if es > 0.0 {
        snap.expert_slots = es.round() as i32;
    }
    let mc = get("basalt_max_context");
    if mc > 0.0 {
        snap.max_context = mc.round() as i64;
    }
}

pub fn fetch_metrics(base_url: &str, http: &HttpConfig, timeout_sec: u64) -> EngineSnapshot {
    let mut snap = EngineSnapshot::default();
    let base = normalize_base(base_url);
    if base.is_empty() {
        snap.status_text = "未配置服务器地址".into();
        return snap;
    }
    let body = match http_get(&format!("{}/metrics", base), http, timeout_sec) {
        Ok(b) => b,
        Err(e) => {
            let t = timeout_sec.clamp(1, 2);
            if let Ok(h) = http_get(&format!("{}/health", base), http, t) {
                if !h.trim().is_empty() {
                    snap.online = true;
                    snap.status_text = "引擎在线，但 /metrics 暂不可用".into();
                    return snap;
                }
            }
            snap.status_text = format!("无法连接引擎：{}", e);
            return snap;
        }
    };
    if body.trim().is_empty() {
        snap.status_text = "引擎返回了空的 /metrics".into();
        return snap;
    }
    if body.trim_start().starts_with('{') {
        parse_metrics_json(&body, &mut snap);
    } else {
        parse_metrics_prometheus(&body, &mut snap);
    }
    snap.online = true;
    if snap.status_text.is_empty() {
        snap.status_text = "在线".into();
    }
    snap
}

// ---------------- 引擎版本仓库 ----------------

#[derive(Clone, Debug, Default)]
pub struct EngineVersionInfo {
    pub dir: String,
    pub version: String,
    pub display_name: String,
    pub active: bool,
    pub has_venv: bool,
    pub is_legacy: bool,
}

pub fn engines_root(root_dir: &str) -> String {
    format!("{}\\engines", root_dir)
}

pub fn extract_version(text: &str) -> String {
    let re = regex::Regex::new(r"(?i)v?\d+\.\d+(?:\.\d+)?").unwrap();
    match re.find(text) {
        Some(m) => {
            let v = m.as_str();
            if v.to_lowercase().starts_with('v') { v.to_string() } else { format!("v{}", v) }
        }
        None => String::new(),
    }
}

fn parse_version(text: &str) -> Option<(i32, i32, i32, i32)> {
    let v = extract_version(text);
    if v.is_empty() {
        return None;
    }
    let parts: Vec<&str> = v.trim_start_matches('v').split('.').collect();
    if parts.len() < 2 || parts.len() > 4 {
        return None;
    }
    let mut nums = [0i32; 4];
    for (i, p) in parts.iter().enumerate() {
        nums[i] = p.parse::<i32>().ok()?;
        if nums[i] < 0 {
            return None;
        }
    }
    Some((nums[0], nums[1], nums[2], nums[3]))
}

pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    match (parse_version(a), parse_version(b)) {
        (Some(va), Some(vb)) => va.cmp(&vb),
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

pub fn list_versions(settings: &AppSettings) -> Vec<EngineVersionInfo> {
    let mut list: Vec<EngineVersionInfo> = Vec::new();
    let root = engines_root(&settings.root_dir);
    if let Ok(rd) = fs::read_dir(&root) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with("basalt-") {
                continue;
            }
            let dir = e.path();
            if !dir.join("bin\\basalt.exe").is_file() {
                continue;
            }
            let ver = extract_version(&name);
            list.push(EngineVersionInfo {
                dir: dir.to_string_lossy().to_string(),
                display_name: if ver.is_empty() { name.clone() } else { ver.clone() },
                version: ver,
                active: same_path(&dir.to_string_lossy(), &settings.engine_dir),
                has_venv: dir.join(".venv\\Scripts\\python.exe").is_file(),
                is_legacy: false,
            });
        }
    }
    if !settings.engine_dir.is_empty() && Path::new(&settings.engine_exe()).is_file() {
        if !list.iter().any(|x| same_path(&x.dir, &settings.engine_dir)) {
            let name = Path::new(&settings.engine_dir).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let ver = extract_version(&name);
            list.push(EngineVersionInfo {
                dir: settings.engine_dir.clone(),
                display_name: if ver.is_empty() { "当前引擎目录".into() } else { ver.clone() },
                version: ver,
                active: true,
                has_venv: Path::new(&format!("{}\\.venv\\Scripts\\python.exe", settings.engine_dir)).is_file(),
                is_legacy: true,
            });
        }
    }
    list.sort_by(|a, b| {
        if a.active && !b.active {
            std::cmp::Ordering::Less
        } else if b.active && !a.active {
            std::cmp::Ordering::Greater
        } else {
            compare_versions(&b.version, &a.version)
        }
    });
    list
}

pub fn target_dir_for_tag(root_dir: &str, tag: &str) -> String {
    let mut safe: String = tag.trim().chars().map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    if safe.to_lowercase().starts_with("basalt-") {
        safe = safe[7..].to_string();
    }
    if safe.is_empty() {
        safe = format!("local-{}", chrono_stamp());
    }
    format!("{}\\basalt-{}", engines_root(root_dir), safe)
}

pub fn chrono_stamp() -> String {
    let (y, mo, d, h, mi, se) = crate::selfcheck::local_now();
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", y, mo, d, h, mi, se)
}

/// 当前引擎目录对应的版本号：先看目录名，再看 version.txt（对应 VB EngineRepo.CurrentTag）。
pub fn current_tag(settings: &AppSettings) -> String {
    let name = Path::new(settings.engine_dir.trim_end_matches(['\\', '/']))
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let v = extract_version(&name);
    if !v.is_empty() {
        return v;
    }
    let marker = Path::new(&settings.engine_dir).join("version.txt");
    if let Ok(text) = fs::read_to_string(marker) {
        return extract_version(&text);
    }
    String::new()
}

pub fn find_engine_root(folder: &Path) -> Option<PathBuf> {
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(rd) = fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case("basalt.exe")).unwrap_or(false) {
                    if let Some(parent) = p.parent() {
                        if parent.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case("bin")).unwrap_or(false) {
                            return parent.parent().map(|x| x.to_path_buf());
                        }
                    }
                }
            }
        }
    }
    None
}

pub fn import_zip(root_dir: &str, zip_path: &str) -> Result<String, String> {
    if !Path::new(zip_path).is_file() {
        return Err(format!("找不到安装包：{}", zip_path));
    }
    let downloads = format!("{}\\downloads", root_dir);
    let _ = fs::create_dir_all(&downloads);
    let stamp = chrono_stamp();
    let staging = format!("{}\\import-{}", downloads, stamp);
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let tar = std::env::var("SystemRoot").map(|s| format!("{}\\System32\\tar.exe", s)).unwrap_or_else(|_| "tar.exe".into());
    let tar = if Path::new(&tar).is_file() { tar } else { "tar.exe".into() };
    let (code, out) = run_capture(&tar, &["-xf", zip_path, "-C", &staging], "", 300_000);
    if code != 0 {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("解压失败：{}", out));
    }
    let Some(engine_root) = find_engine_root(Path::new(&staging)) else {
        let _ = fs::remove_dir_all(&staging);
        return Err("压缩包中找不到 bin\\basalt.exe".into());
    };
    let stem = Path::new(zip_path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let mut tag = extract_version(&stem);
    if tag.is_empty() {
        tag = format!("local-{}", stamp);
    }
    let mut target = target_dir_for_tag(root_dir, &tag);
    if Path::new(&target).exists() {
        target = format!("{}-{}", target, stamp);
    }
    copy_dir_all(&engine_root, Path::new(&target)).map_err(|e| e.to_string())?;
    let _ = fs::remove_dir_all(&staging);
    Ok(target)
}

pub fn delete_version(root_dir: &str, engine_dir: &str, dir: &str) -> String {
    if dir.trim().is_empty() {
        return "未选择版本".into();
    }
    if same_path(dir, engine_dir) {
        return "正在使用的版本不能删除，请先切换到其它版本。".into();
    }
    let root = norm_path(&engines_root(root_dir));
    let target = norm_path(dir);
    if !target.to_lowercase().starts_with(&format!("{}\\", root.to_lowercase())) {
        return "只能删除由启动器安装在 engines 目录下的版本。".into();
    }
    match fs::remove_dir_all(&target) {
        Ok(_) => String::new(),
        Err(e) => e.to_string(),
    }
}

pub fn latest_release(http: &HttpConfig, include_prerelease: bool) -> Result<Value, String> {
    if include_prerelease {
        if let Ok(v) = http_get_json(&format!("{}/repos/{}/releases?per_page=20", GITHUB_API, BASALT_REPO), http, 20) {
            if let Some(arr) = v.as_array() {
                for item in arr {
                    if let Some(d) = item.as_object() {
                        if d.get("draft").and_then(|x| x.as_bool()).unwrap_or(false) {
                            continue;
                        }
                        return Ok(item.clone());
                    }
                }
            }
        }
    }
    http_get_json(&format!("{}/repos/{}/releases/latest", GITHUB_API, BASALT_REPO), http, 30)
}

pub fn find_asset<'a>(release: &'a Value, suffix: &str) -> Option<&'a Value> {
    release.get("assets")?.as_array()?.iter().find(|a| {
        a.get("name").and_then(|n| n.as_str()).map(|n| n.to_lowercase().ends_with(&suffix.to_lowercase())).unwrap_or(false)
    })
}

// ---------------- WebUI ----------------

pub fn find_edge() -> String {
    let mut candidates = Vec::new();
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        candidates.push(format!("{}\\Microsoft\\Edge\\Application\\msedge.exe", pf86));
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        candidates.push(format!("{}\\Microsoft\\Edge\\Application\\msedge.exe", pf));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(format!("{}\\Microsoft\\Edge\\Application\\msedge.exe", local));
    }
    candidates.into_iter().find(|c| Path::new(c).is_file()).unwrap_or_default()
}

pub fn open_web(url: &str, mode: &str) -> Result<(), String> {
    if url.trim().is_empty() {
        return Ok(());
    }
    if mode.eq_ignore_ascii_case("edge") {
        let edge = find_edge();
        if !edge.is_empty() {
            if Command::new(&edge).arg(format!("--app={}", url)).spawn().is_ok() {
                return Ok(());
            }
        }
    }
    Command::new("cmd")
        .args(["/c", "start", "", url])
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

// ---------------- GPU 方案探测 ----------------

#[derive(Clone, Debug, Default)]
pub struct GpuPlanResult {
    pub ok: bool,
    pub error_text: String,
    pub warning_text: String,
    pub notes_text: String,
    pub mode: String,
    pub devices: String,
    pub raw: String,
}

pub fn query_gpu_plan(settings: &AppSettings, model_path: &str, gpu: &str, gpu_mode: &str) -> GpuPlanResult {
    let mut r = GpuPlanResult::default();
    let exe = settings.engine_exe();
    if !Path::new(&exe).is_file() {
        r.error_text = "未安装 Basalt 引擎".into();
        return r;
    }
    if model_path.trim().is_empty() || !Path::new(model_path).is_file() {
        r.error_text = "未选择模型文件".into();
        return r;
    }
    let py = settings.venv_python();
    if !Path::new(&py).is_file() {
        r.error_text = "未找到引擎 Python 环境".into();
        return r;
    }
    let mut probe_port = find_free_port();
    if probe_port <= 0 {
        probe_port = settings.default_port;
    }
    let mut args: Vec<String> = vec!["serve".into(), "--model".into(), quote(model_path), "--python".into(), quote(&py)];
    if !gpu.trim().is_empty() {
        args.push("--gpu".into());
        args.push(quote(gpu));
    }
    if !gpu_mode.trim().is_empty() {
        args.push("--gpu-mode".into());
        args.push(quote(gpu_mode));
    }
    args.extend(["--gpu-plan".into(), "--host".into(), LOOPBACK_HOST.into(), "--port".into(), probe_port.to_string()]);
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (_code, output) = run_capture(&exe, &arg_refs, &settings.engine_dir, 60_000);
    r.raw = output.clone();
    let marker = "{\"arch\":";
    if let Some(idx) = output.rfind(marker) {
        let tail = &output[idx..];
        let line = tail.lines().next().unwrap_or("").trim();
        match serde_json::from_str::<Value>(line) {
            Ok(v) => {
                let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
                r.error_text = s("error");
                r.warning_text = s("warning");
                r.mode = s("mode");
                r.devices = s("devices");
                if let Some(notes) = v.get("notes").and_then(|x| x.as_array()) {
                    r.notes_text = notes.iter().filter_map(|n| n.as_str()).collect::<Vec<_>>().join("；");
                }
                r.ok = r.error_text.is_empty();
                return r;
            }
            Err(e) => {
                r.error_text = format!("解析 GPU 方案失败：{}", e);
                return r;
            }
        }
    }
    // 取最后一条 [server] error:
    for line in output.lines() {
        if let Some(pos) = line.find("[server] error:") {
            r.error_text = line[pos + "[server] error:".len()..].trim().to_string();
        }
    }
    if r.error_text.is_empty() {
        r.error_text = "引擎未返回 GPU 方案，请查看日志".into();
        crate::app::log_line(&format!("gpu-plan 输出：{}", output));
    }
    r
}

// ---------------- 推荐预设（presets.json） ----------------

#[derive(Clone, Debug, Default)]
pub struct RecommendedPreset {
    pub matched: bool,
    pub id: String,
    pub label: String,
    pub measured: String,
    pub note: String,
    pub settings: Vec<(String, String)>,
}

pub fn suggest_preset(model_name: &str, vram_gib: f64, ram_total_gib: f64) -> RecommendedPreset {
    let mut p = RecommendedPreset::default();
    let file = crate::config::config_dir().join("presets.json");
    let Ok(raw) = fs::read_to_string(&file) else { return p };
    let raw = raw.trim_start_matches('\u{feff}');
    let Ok(Value::Array(rules)) = serde_json::from_str::<Value>(raw) else { return p };
    let nm = model_name.to_lowercase();
    for rule in rules {
        let Some(d) = rule.as_object() else { continue };
        let key = d.get("modelKey").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
        if key.is_empty() || !nm.contains(&key) {
            continue;
        }
        let numf = |k: &str, fb: f64| d.get(k).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).unwrap_or(fb);
        if vram_gib < numf("vramMin", 0.0) || vram_gib > numf("vramMax", f64::MAX) {
            continue;
        }
        let ram_min = numf("ramMinGB", 0.0);
        if ram_min > 0.0 && ram_total_gib < ram_min {
            continue;
        }
        p.matched = true;
        let s = |k: &str| d.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        p.id = if s("id").is_empty() { key } else { s("id") };
        p.label = if s("label").is_empty() { p.id.clone() } else { s("label") };
        p.measured = s("measured");
        p.note = s("note").replace("{0}", &format!("{:.1}", ram_total_gib));
        if let Some(settings) = d.get("settings").and_then(|v| v.as_object()) {
            for (k, v) in settings {
                let val = match v {
                    Value::String(x) => x.clone(),
                    Value::Bool(b) => b.to_string(),
                    Value::Number(n) => n.to_string(),
                    _ => v.to_string(),
                };
                p.settings.push((k.clone(), val));
            }
        }
        return p;
    }
    p
}

/// 读取模型包 JSON 头（尽力而为）。
pub fn read_pack_info(model_path: &str) -> (String, String) {
    // 返回 (name, error)
    let p = Path::new(model_path);
    if !p.is_file() {
        return (String::new(), "模型文件不存在".into());
    }
    let _ = fs::metadata(p);
    (String::new(), String::new())
}
