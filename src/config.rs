//! 配置存储：config.json（与 VB 版完全兼容）、launch.ini 兼容读取、模型注册表。

use crate::params::*;
use crate::util::*;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub fn config_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|x| x.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub struct Store {
    pub root: Map<String, Value>,
    pub created: bool,
}

impl Store {
    pub fn load() -> Self {
        let path = config_path();
        let mut created = false;
        let mut root = Map::new();
        if let Ok(raw) = fs::read_to_string(&path) {
            let raw = raw.trim_start_matches('\u{feff}');
            if !raw.trim().is_empty() {
                if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(raw) {
                    root = m;
                }
            }
        }
        if root.is_empty() && !path.exists() {
            created = true;
        }
        Store { root, created }
    }

    pub fn section(&mut self, name: &str) -> &mut Map<String, Value> {
        let entry = self.root.entry(name.to_string()).or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        entry.as_object_mut().unwrap()
    }

    pub fn get_section(&self, name: &str) -> Option<&Map<String, Value>> {
        self.root.get(name).and_then(|v| v.as_object())
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let json = serde_json::to_string(&Value::Object(self.root.clone())).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| e.to_string())?;
        let _ = fs::remove_file(&path);
        fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }
}

pub fn cfg_str(d: Option<&Map<String, Value>>, key: &str, fallback: &str) -> String {
    let Some(m) = d else { return fallback.to_string() };
    match m.get(key) {
        None | Some(Value::Null) => fallback.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

pub fn cfg_bool(d: Option<&Map<String, Value>>, key: &str, fallback: bool) -> bool {
    let Some(m) = d else { return fallback };
    match m.get(key) {
        None | Some(Value::Null) => fallback,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => {
            if s.eq_ignore_ascii_case("true") || s == "1" {
                true
            } else if s.eq_ignore_ascii_case("false") || s == "0" {
                false
            } else {
                fallback
            }
        }
        Some(Value::Number(n)) => n.as_i64().map(|x| x != 0).unwrap_or(fallback),
        _ => fallback,
    }
}

pub fn cfg_int(d: Option<&Map<String, Value>>, key: &str, fallback: i64) -> i64 {
    let Some(m) = d else { return fallback };
    match m.get(key) {
        None | Some(Value::Null) => fallback,
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(fallback),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(fallback),
        _ => fallback,
    }
}

pub fn cfg_f64(d: Option<&Map<String, Value>>, key: &str, fallback: f64) -> f64 {
    let Some(m) = d else { return fallback };
    match m.get(key) {
        None | Some(Value::Null) => fallback,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(fallback),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(fallback),
        _ => fallback,
    }
}

pub fn cfg_str_array(d: Option<&Map<String, Value>>, key: &str) -> Vec<String> {
    let Some(m) = d else { return Vec::new() };
    match m.get(key) {
        Some(Value::Array(arr)) => arr.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect(),
        _ => Vec::new(),
    }
}

#[derive(Clone, Debug)]
pub struct AppSettings {
    pub root_dir: String,
    pub engine_dir: String,
    pub models_dir: String,
    pub hf_endpoint: String,
    pub github_proxy: String,
    pub proxy_url: String,
    pub use_system_proxy: bool,
    pub timeout_sec: i64,
    pub default_port: i32,
    pub last_model: String,
    pub auto_check: bool,
    pub dark_mode: bool,
    pub auto_start_run: bool,
    pub auto_open_web: bool,
    pub web_open_mode: String,
    pub api_host: String,
    pub api_key: String,
    pub api_model: String,
    pub smart_start: bool,
    pub smart_sleep_minutes: i64,
}

impl Default for AppSettings {
    fn default() -> Self {
        let home = home_dir();
        let root = format!("{}\\Basalt", home);
        AppSettings {
            engine_dir: format!("{}\\engine", root),
            models_dir: format!("{}\\models", root),
            root_dir: root,
            hf_endpoint: HF_MIRROR.into(),
            github_proxy: String::new(),
            proxy_url: String::new(),
            use_system_proxy: true,
            timeout_sec: 60,
            default_port: DEFAULT_PORT,
            last_model: String::new(),
            auto_check: true,
            dark_mode: false,
            auto_start_run: false,
            auto_open_web: false,
            web_open_mode: "browser".into(),
            api_host: DEFAULT_LISTEN_HOST.into(),
            api_key: String::new(),
            api_model: "basalt".into(),
            smart_start: false,
            smart_sleep_minutes: 5,
        }
    }
}

impl AppSettings {
    pub fn load(store: &Store) -> Self {
        let mut s = Self::default();
        let d = store.get_section("settings");
        s.root_dir = cfg_str(d, "RootDir", &s.root_dir);
        if is_blank(&s.root_dir) {
            s.root_dir = format!("{}\\Basalt", home_dir());
        }
        s.engine_dir = cfg_str(d, "EngineDir", &format!("{}\\engine", s.root_dir));
        s.models_dir = cfg_str(d, "ModelsDir", &format!("{}\\models", s.root_dir));
        s.hf_endpoint = cfg_str(d, "HfEndpoint", &s.hf_endpoint);
        s.github_proxy = cfg_str(d, "GithubProxy", "");
        s.proxy_url = cfg_str(d, "ProxyUrl", "");
        s.use_system_proxy = cfg_bool(d, "UseSystemProxy", true);
        s.timeout_sec = cfg_int(d, "TimeoutSec", 60);
        s.default_port = cfg_int(d, "DefaultPort", DEFAULT_PORT as i64) as i32;
        s.last_model = cfg_str(d, "LastModel", "");
        s.auto_check = cfg_bool(d, "AutoCheck", true);
        s.dark_mode = cfg_bool(d, "DarkMode", false);
        s.auto_start_run = cfg_bool(d, "AutoStartRun", false);
        s.auto_open_web = cfg_bool(d, "AutoOpenWeb", false);
        s.web_open_mode = cfg_str(d, "WebOpenMode", "browser");
        if !s.web_open_mode.eq_ignore_ascii_case("edge") {
            s.web_open_mode = "browser".into();
        }
        s.api_host = cfg_str(d, "ApiHost", DEFAULT_LISTEN_HOST);
        if !s.api_host.eq_ignore_ascii_case(LOOPBACK_HOST) {
            s.api_host = DEFAULT_LISTEN_HOST.into();
        }
        s.api_key = cfg_str(d, "ApiKey", "");
        s.api_model = cfg_str(d, "ApiModel", "basalt");
        s.smart_start = cfg_bool(d, "SmartStart", false);
        s.smart_sleep_minutes = cfg_int(d, "SmartSleepMinutes", 5).clamp(1, 1440);
        if is_blank(&s.api_model) {
            s.api_model = "basalt".into();
        }
        if is_blank(&s.engine_dir) {
            s.engine_dir = format!("{}\\engine", s.root_dir);
        }
        if is_blank(&s.models_dir) {
            s.models_dir = format!("{}\\models", s.root_dir);
        }
        if is_blank(&s.hf_endpoint) {
            s.hf_endpoint = HF_MIRROR.into();
        }
        s
    }

    pub fn save(&self, store: &mut Store) {
        let d = store.section("settings");
        d.clear();
        d.insert("RootDir".into(), json!(self.root_dir));
        d.insert("EngineDir".into(), json!(self.engine_dir));
        d.insert("ModelsDir".into(), json!(self.models_dir));
        d.insert("HfEndpoint".into(), json!(self.hf_endpoint));
        d.insert("GithubProxy".into(), json!(self.github_proxy));
        d.insert("ProxyUrl".into(), json!(self.proxy_url));
        d.insert("UseSystemProxy".into(), json!(self.use_system_proxy));
        d.insert("TimeoutSec".into(), json!(self.timeout_sec));
        d.insert("DefaultPort".into(), json!(self.default_port));
        d.insert("LastModel".into(), json!(self.last_model));
        d.insert("AutoCheck".into(), json!(self.auto_check));
        d.insert("DarkMode".into(), json!(self.dark_mode));
        d.insert("AutoStartRun".into(), json!(self.auto_start_run));
        d.insert("AutoOpenWeb".into(), json!(self.auto_open_web));
        d.insert("WebOpenMode".into(), json!(if self.web_open_mode.eq_ignore_ascii_case("edge") { "edge" } else { "browser" }));
        d.insert("ApiHost".into(), json!(if self.api_host.eq_ignore_ascii_case(LOOPBACK_HOST) { LOOPBACK_HOST } else { DEFAULT_LISTEN_HOST }));
        d.insert("ApiKey".into(), json!(self.api_key));
        d.insert("ApiModel".into(), json!(if is_blank(&self.api_model) { "basalt" } else { &self.api_model }));
        d.insert("SmartStart".into(), json!(self.smart_start));
        d.insert("SmartSleepMinutes".into(), json!(self.smart_sleep_minutes.clamp(1, 1440)));
    }

    pub fn http(&self) -> HttpConfig {
        HttpConfig {
            github_proxy: self.github_proxy.clone(),
            proxy_url: self.proxy_url.clone(),
            use_system_proxy: self.use_system_proxy,
            timeout_sec: self.timeout_sec.max(5) as u64,
        }
    }

    pub fn engine_exe(&self) -> String {
        format!("{}\\bin\\basalt.exe", self.engine_dir)
    }

    pub fn engine_installed(&self) -> bool {
        Path::new(&self.engine_exe()).is_file()
    }

    pub fn venv_python(&self) -> String {
        let p = format!("{}\\.venv\\Scripts\\python.exe", self.engine_dir);
        if Path::new(&p).is_file() {
            return p;
        }
        let ptr = format!("{}\\.basalt-python", self.engine_dir);
        if let Ok(ver) = fs::read_to_string(&ptr) {
            let ver = ver.trim();
            if !ver.is_empty() {
                let q = format!("{}\\.basalt-runtime\\{}\\Scripts\\python.exe", self.engine_dir, ver);
                if Path::new(&q).is_file() {
                    return q;
                }
            }
        }
        let rt = format!("{}\\.basalt-runtime", self.engine_dir);
        if let Ok(rd) = fs::read_dir(&rt) {
            for e in rd.flatten() {
                let q = e.path().join("Scripts\\python.exe");
                if q.is_file() {
                    return q.to_string_lossy().to_string();
                }
            }
        }
        p
    }

    pub fn cuda_bin_dir(&self) -> String {
        let own = format!("{}\\cuda\\bin\\x64", self.root_dir);
        if Path::new(&own).is_dir() {
            return own;
        }
        find_cublas_dir(&self.root_dir)
    }
}

/// 启动参数值集合：key -> value（switch 为 "true"/"false"）。
#[derive(Clone, Debug)]
pub struct LaunchValues {
    pub values: BTreeMap<String, String>,
    pub use_python: bool,
    pub mock: bool,
}

impl LaunchValues {
    pub fn defaults() -> Self {
        let mut values = BTreeMap::new();
        for p in build() {
            values.insert(p.key.to_string(), p.default_value.to_string());
        }
        LaunchValues { values, use_python: false, mock: false }
    }

    pub fn load(store: &Store) -> Self {
        let mut lv = Self::defaults();
        let Some(d) = store.get_section("launch") else {
            // 兼容旧 launch.ini
            let ini = config_dir().join("launch.ini");
            if ini.is_file() {
                let m = read_ini(&ini);
                for p in build() {
                    if let Some(v) = m.get(p.key) {
                        lv.values.insert(p.key.to_string(), v.clone());
                    }
                }
            }
            return lv;
        };
        for p in build() {
            if d.contains_key(p.key) {
                lv.values.insert(p.key.to_string(), cfg_str(Some(d), p.key, p.default_value));
            }
        }
        lv.use_python = cfg_bool(Some(d), "_use_python", false);
        lv.mock = cfg_bool(Some(d), "_mock", false);
        lv
    }

    pub fn save(&self, store: &mut Store) {
        let d = store.section("launch");
        d.clear();
        for (k, v) in &self.values {
            d.insert(k.clone(), json!(v));
        }
        d.insert("_use_python".into(), json!(self.use_python));
        d.insert("_mock".into(), json!(self.mock));
    }

    pub fn get(&self, key: &str) -> String {
        self.values.get(key).cloned().unwrap_or_default()
    }

    pub fn set(&mut self, key: &str, value: &str) {
        self.values.insert(key.to_string(), value.to_string());
    }

    pub fn set_switch(&mut self, key: &str, on: bool) {
        self.values.insert(key.to_string(), if on { "true".into() } else { "false".into() });
    }

    pub fn is_on(&self, key: &str) -> bool {
        self.get(key).eq_ignore_ascii_case("true")
    }

    /// 与 LaunchPage.BuildCommandArgs 完全一致的参数拼接。
    pub fn build_args(&self, model: &str, venv_python: &str) -> String {
        let mut sb = String::new();
        if !self.mock {
            let m = model.trim();
            if m.is_empty() {
                return String::new();
            }
            sb.push_str(&quote(m));
        }
        for p in build() {
            if p.key == "custom-args" {
                continue;
            }
            let value = self.get(p.key);
            if p.kind == Kind::Switch {
                let is_on = value.eq_ignore_ascii_case("true");
                let default_on = p.default_value == "true";
                if is_on && !default_on {
                    sb.push_str(&format!(" --{}", p.key));
                } else if !is_on && default_on {
                    sb.push_str(&format!(" --no-{}", p.key));
                }
            } else if !value.trim().is_empty() {
                let mut v = value.trim().to_string();
                if p.kind == Kind::Int {
                    let norm = normalize_count(&v);
                    if !norm.is_empty() {
                        v = norm;
                    }
                }
                if p.kind == Kind::Multi {
                    for part in v.replace("\r\n", ";").replace('\r', ";").replace('\n', ";").split(';') {
                        let item = part.trim();
                        if !item.is_empty() {
                            sb.push_str(&format!(" --{} {}", p.key, quote(item)));
                        }
                    }
                } else {
                    sb.push_str(&format!(" --{} {}", p.key, quote(&v)));
                }
            }
        }
        if self.mock {
            sb.push_str(" --mock-engine");
        }
        if self.use_python && Path::new(venv_python).is_file() {
            sb.push_str(&format!(" --python {}", quote(venv_python)));
        }
        // 自定义参数：原样追加到启动命令末尾，多行按行以空格拼接
        for line in self.get("custom-args").lines() {
            let t = line.trim();
            if !t.is_empty() {
                sb.push(' ');
                sb.push_str(t);
            }
        }
        sb.trim().to_string()
    }

    /// 与 LaunchPage.ExportJson 一致的 config v2 JSON 结构。
    pub fn export_json(&self, model: &str) -> Value {
        let mut model_dict = Map::new();
        let mut engine_dict = Map::new();
        let mut server_dict = Map::new();
        let mp = model.trim();
        if !mp.is_empty() {
            model_dict.insert("model".into(), json!(mp));
        }
        for p in build() {
            if p.command_only() || p.key == "model" {
                continue;
            }
            let raw = self.get(p.key);
            let raw = raw.trim().to_string();
            let target = match p.scope {
                Scope::Entry => &mut model_dict,
                Scope::Engine => &mut engine_dict,
                _ => &mut server_dict,
            };
            if p.kind == Kind::Switch {
                if raw.eq_ignore_ascii_case("true") {
                    target.insert(p.key.into(), json!(true));
                }
            } else if !raw.is_empty() {
                if p.kind == Kind::Multi {
                    let items: Vec<Value> = raw.split(';').map(|s| s.trim()).filter(|s| !s.is_empty()).map(|s| json!(s)).collect();
                    if !items.is_empty() {
                        target.insert(p.key.into(), Value::Array(items));
                    }
                } else if p.kind == Kind::Int {
                    let norm = normalize_count(&raw);
                    if let Ok(n) = norm.parse::<i64>() {
                        target.insert(p.key.into(), json!(n));
                    } else {
                        target.insert(p.key.into(), json!(raw));
                    }
                } else if p.kind == Kind::Num {
                    if let Ok(f) = raw.parse::<f64>() {
                        target.insert(p.key.into(), json!(f));
                    } else {
                        target.insert(p.key.into(), json!(raw));
                    }
                } else {
                    target.insert(p.key.into(), json!(raw));
                }
            }
        }
        let mut models = Vec::new();
        if !model_dict.is_empty() {
            models.push(Value::Object(model_dict));
        }
        let mut root = Map::new();
        root.insert("version".into(), json!(2));
        root.insert("models".into(), Value::Array(models));
        if !engine_dict.is_empty() {
            root.insert("engine".into(), Value::Object(engine_dict));
        }
        if !server_dict.is_empty() {
            root.insert("server".into(), Value::Object(server_dict));
        }
        Value::Object(root)
    }

    /// 低显存通用预设。
    pub fn apply_low_preset(&mut self) {
        self.set("max-context", "4096");
        self.set("kv", "int8");
        self.set("max-running", "1");
        self.set("spec", "0");
        self.set("vram-reserve-mib", "512");
        self.set("ram-reserve-mib", "4096");
    }

    /// 按硬件自动补全（不覆盖已保存值）。
    pub fn auto_configure(&mut self, nv: &NvidiaInfo) {
        let mode = self.get("gpu-mode").trim().to_lowercase();
        if !mode.is_empty() && !["peer", "split", "tensor"].contains(&mode.as_str()) {
            self.set("gpu-mode", "");
        }
        let kv = self.get("kv").trim().to_lowercase();
        if !kv.is_empty() && !["fp16", "int8", "nvfp4", "q4_0", "k8v4", "k8v5", "fp8"].contains(&kv.as_str()) {
            self.set("kv", "");
        }
        if nv.found {
            if self.get("gpu").trim().is_empty() {
                if nv.count >= 2 {
                    self.set("gpu", "all");
                    if self.get("gpu-mode").trim().is_empty() {
                        self.set("gpu-mode", "peer");
                    }
                } else {
                    self.set("gpu", "0");
                }
            }
            if nv.count == 1 && self.get("gpu").split(',').count() <= 1 {
                self.set("gpu-mode", "");
            }
        }
        if self.get("max-context").trim().is_empty() {
            self.set("max-context", "524288");
        }
    }
}

/// 模型注册表（config.json 的 models 段）。
#[derive(Clone, Debug, Default)]
pub struct ModelRegistry {
    pub registered: Vec<String>,
    pub hidden: Vec<String>,
}

impl ModelRegistry {
    pub fn load(store: &Store) -> Self {
        let d = store.get_section("models");
        let mut r = ModelRegistry::default();
        for p in cfg_str_array(d, "registered") {
            add_unique(&mut r.registered, &p);
        }
        for p in cfg_str_array(d, "hidden") {
            add_unique(&mut r.hidden, &p);
        }
        r
    }

    pub fn save(&self, store: &mut Store) {
        let d = store.section("models");
        d.insert("registered".into(), json!(self.registered));
        d.insert("hidden".into(), json!(self.hidden));
    }
}

pub fn norm_path(p: &str) -> String {
    let t = p.trim().trim_end_matches(['\\', '/']);
    if t.is_empty() {
        return String::new();
    }
    let path = Path::new(t);
    match fs::canonicalize(path) {
        Ok(c) => {
            let s = c.to_string_lossy().to_string();
            s.trim_start_matches("\\\\?\\").trim_end_matches(['\\', '/']).to_string()
        }
        Err(_) => t.to_string(),
    }
}

pub fn same_path(a: &str, b: &str) -> bool {
    norm_path(a).eq_ignore_ascii_case(&norm_path(b))
}

pub fn add_unique(list: &mut Vec<String>, path: &str) {
    let n = norm_path(path);
    if n.is_empty() {
        return;
    }
    if !list.iter().any(|x| same_path(x, &n)) {
        list.push(n);
    }
}

pub fn remove_path(list: &mut Vec<String>, path: &str) {
    list.retain(|x| !same_path(x, path));
}

/// 从 config.json 读取对话持久化数据（原样保留给 chat 模块）。
pub fn load_chat_section(store: &Store) -> Option<Map<String, Value>> {
    store.get_section("chat").cloned()
}
