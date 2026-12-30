//! 应用状态、后台任务与主循环。

use crate::chat::*;
use crate::config::*;
use crate::engine::*;
use crate::params::*;
use crate::selfcheck::*;
use crate::smart::SmartEvent;
use crate::theme;
use crate::util::*;
use eframe::egui::{self, Color32, RichText};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Home,
    Chat,
    WebUi,
    Download,
    ModelList,
    ModelDownload,
    Launch,
    Run,
    Settings,
    Check,
}

#[derive(Clone, Debug, Default)]
pub struct MonitorData {
    pub cpu_pct: f64,
    pub cpu_count: usize,
    pub ram_used: u64,
    pub ram_total: u64,
    pub has_gpu: bool,
    pub gpu_count: i32,
    pub gpu_name: String,
    pub gpu_util: f64,
    pub gpu_temp: f64,
    pub gpu_power: f64,
    pub vram_used_mib: i64,
    pub vram_total_mib: i64,
    pub disk_free: u64,
    pub disk_total: u64,
    pub net_down: f64,
    pub net_up: f64,
    /// 系统提交内存（虚拟内存）：总量 / 可用余量（字节）
    pub commit_total: u64,
    pub commit_avail: u64,
    pub engine: EngineSnapshot,
}

pub struct MonitorCfg {
    pub base_url: String,
    pub http: HttpConfig,
}

#[derive(Clone, Debug)]
pub struct ModelEntry {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub is_moe: bool,
    pub params: String,
    pub version: Option<i32>,
    pub header_err: String,
    pub registered: bool,
    pub missing: bool,
    pub modified: String,
}

#[derive(Debug)]
pub enum DlMsg {
    Progress(u64, u64, f64),
    Status(String),
    Done(Result<String, String>),
}

#[derive(Debug)]
pub enum InstMsg {
    Step(String, String, String),
    Progress(String, i32),
    Log(String),
    Done(Result<(), String>),
    Meta(Option<String>),
}

pub struct BasaltApp {
    pub store: Store,
    pub settings: AppSettings,
    pub launch: LaunchValues,
    pub registry: ModelRegistry,
    pub page: Page,
    pub prev_page: Page,
    pub launch_group: String,
    pub launch_search: String,
    pub models: Vec<ModelEntry>,
    pub model_path: String,
    pub dialog_queue: VecDeque<(String, String)>,
    pub allow_close: bool,
    pub confirm_title: String,
    pub confirm_text: String,
    pub confirm_action: String,
    pub log_path: String,

    // 监控
    pub mon: MonitorData,
    pub mon_rx: Receiver<MonitorData>,
    pub mon_hist: Vec<Vec<f64>>,
    pub mon_samples: u32,
    pub mon_cfg: Arc<Mutex<MonitorCfg>>,

    // 服务器
    pub child: Option<Child>,
    pub pid: Option<u32>,
    pub running: bool,
    pub stopping: bool,
    pub host: String,
    pub port: i32,
    pub alias: String,
    pub last_args: String,
    pub log_lines: Arc<Mutex<Vec<String>>>,
    pub log_rx: Receiver<String>,
    pub log_filter: String,
    pub log_auto_scroll: bool,
    pub srv_status: String,
    pub srv_status_color: Color32,
    pub external_pid: u32,
    pub auto_opened: bool,
    pub probe_rx: Option<Receiver<(u32, bool)>>,
    pub probe_at: Option<Instant>,
    pub health_rx: Option<Receiver<Result<(), String>>>,
    pub health_at: Option<Instant>,
    pub pending_kill_pid: Option<(i32, u32)>,
    /// 后台查端口占用 PID：(port, pid)；界面线程不做同步 netstat
    pub port_check_rx: Option<Receiver<(i32, i32)>>,
    /// 结束占用进程后的端口释放检查：(port, free)
    pub kill_wait_rx: Option<Receiver<(i32, bool)>>,
    pub api_prompt: String,
    pub api_answer: String,
    pub api_busy: bool,
    pub api_rx: Option<Receiver<String>>,

    // 自检
    pub report: Option<CheckReport>,
    pub check_rx: Option<Receiver<CheckReport>>,
    pub check_running: bool,

    // 对话
    pub convs: Vec<ChatConversation>,
    pub active_conv: usize,
    pub chat_ui: ChatUiState,
    pub chat_input: String,
    pub chat_sending: bool,
    pub chat_rx: Option<Receiver<ChatEvent>>,
    pub chat_cancel: Arc<AtomicBool>,
    pub chat_status: String,
    pub show_chat_params: bool,
    pub chat_turn_line: String,
    pub chat_session_line: String,
    pub chat_turns: i32,
    pub chat_first_sum: i64,
    pub chat_first_count: i32,
    pub chat_out_sum: i64,
    pub chat_sum_decode: f64,
    pub chat_decode_count: i32,
    pub chat_sum_prefill: f64,
    pub chat_prefill_count: i32,
    pub chat_pending_images: Vec<String>,
    pub chat_reply_len: usize,
    pub chat_ask: Option<Arc<AskState>>,
    pub chat_ask_custom: String,
    pub img_tex: HashMap<String, egui::TextureHandle>,
    pub api_dialog: bool,
    pub api_dialog_text: String,
    pub model_sel: String,

    // 模型下载
    pub dl_query: String,
    pub dl_results: Vec<(String, i64, String)>,
    pub dl_searching: bool,
    pub dl_search_rx: Option<Receiver<Result<(Vec<(String, i64, String)>, usize), String>>>,
    pub dl_repo: String,
    pub dl_loaded_repo: String,
    pub dl_files: Vec<(String, u64)>,
    pub dl_tree_loading: bool,
    pub dl_tree_rx: Option<Receiver<Result<(Vec<(String, u64)>, Vec<String>), String>>>,
    pub dl_selected: Option<usize>,
    pub dl_downloading: bool,
    pub dl_cancel: Arc<AtomicBool>,
    pub dl_progress: (u64, u64, f64),
    pub dl_rx: Option<Receiver<DlMsg>>,
    pub dl_status: String,
    pub dl_last: String,
    pub dl_oids: Vec<String>,
    pub dl_raw_count: usize,
    pub dl_source: String,
    pub dl_first_loaded: bool,
    pub dl_detail_msg: String,

    // 安装
    pub inst_steps: Vec<(String, String, String)>,
    pub inst_log: VecDeque<String>,
    pub inst_running: bool,
    pub inst_rx: Option<Receiver<InstMsg>>,
    pub inst_cancel: Arc<AtomicBool>,
    pub inst_progress: (String, i32),
    pub inst_versions: Vec<EngineVersionInfo>,
    pub inst_selected_ver: usize,
    pub inst_latest: String,
    pub inst_meta_rx: Option<Receiver<Result<(String, String), String>>>,

    // 其它页面
    pub reg_path: String,
    pub ml_status: String,
    pub ml_status_sel: String,
    pub web_url: String,
    pub web_mode: String,
    // WebUI 内嵌（miniblink）
    pub webui_view: isize,
    pub webui_hwnd: isize,
    pub webui_last_upstream: String,
    pub webui_service_up: Option<bool>,
    pub webui_load_url: String,
    pub webui_status: String,
    pub webui_fail: String,
    pub webui_visible: bool,
    pub webui_last_rect: [i32; 4],
    pub webui_mon_online: Option<bool>,
    pub webui_tex: Option<egui::TextureHandle>,
    pub webui_buttons: u32,
    pub webui_hover: bool,
    pub webui_focused: bool,
    pub webui_wheel_acc: f32,
    pub webui_zoom: f32,
    pub webui_mods: u32,
    pub webui_test_dir: String,
    pub webui_test_secs: f64,
    pub webui_test_started: Option<Instant>,
    pub webui_test_done: bool,
    pub webui_pump_count: u64,
    pub webui_pump_ms: f64,
    pub webui_probe_rx: Option<Receiver<(String, bool)>>,
    pub webui_force_load: bool,
    pub webui_test_step: u8,
    pub about_open: bool,
    pub preset: RecommendedPreset,
    pub show_gpu_cfg: bool,
    pub gpu_cards: Vec<GpuCardInfo>,
    pub gpu_plan: Option<GpuPlanResult>,
    pub gpu_cfg_states: Vec<u8>,
    pub gpu_cfg_mode: usize,
    pub gpu_cfg_status: String,
    pub gpu_cfg_status_err: bool,
    pub gpu_cfg_verifying: bool,
    pub gpu_cfg_rx: Option<Receiver<GpuPlanResult>>,
    pub gpu_cfg_pending: Option<(String, String)>,
    pub gpu_cfg_started: Option<Instant>,
    pub settings_search: String,
    pub autostart: bool,
    // 测试模式（chattest / runmock）
    pub test_out: String,
    pub test_png: String,
    pub shot_requested: bool,
    pub request_close: bool,
    /// 智能启动事件接收端
    pub smart_rx: Receiver<SmartEvent>,
    /// 关闭窗口询问（最小化到托盘 / 直接退出）
    pub close_ask: bool,
    /// 是否已最小化到托盘（窗口隐藏）
    pub tray_hidden: bool,
    /// smarttest 端到端测试状态
    pub smart_test_dir: String,
    pub smart_test_port: i32,
    pub smart_test_sleep_secs: u64,
    pub smart_test_started: Option<Instant>,
    pub smart_test_step: u8,
    pub smart_test_step_t: Option<Instant>,
    pub smart_test_last_state: u8,
    pub smart_test_log: Vec<String>,
    pub runmock_dir: String,
    pub runmock_port: i32,
    pub runmock_started: Option<Instant>,
    // 界面自测（uitest <dir>）
    pub ui_test_dir: String,
    pub ui_test_page: usize,
    pub ui_test_ticks: u32,
    pub ui_test_shot: bool,
    // Markdown 渲染自测（mdtest <dir>|1|2）
    pub md_test_dir: String,
    pub md_test_started: Option<Instant>,
    pub md_test_hold: f64,
    pub nav_settings_open: bool,
    pub nav_launch_open: bool,
    pub logo_tex: Option<egui::TextureHandle>,
}

fn load_logo(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let bytes = include_bytes!("../app_icon_512.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let resized = image::imageops::resize(&img, 96, 96, image::imageops::FilterType::Triangle);
    let ci = egui::ColorImage::from_rgba_unmultiplied([96, 96], &resized.into_raw());
    Some(ctx.load_texture("app_logo", ci, egui::TextureOptions::LINEAR))
}

impl BasaltApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let store = Store::load();
        let settings = AppSettings::load(&store);
        let store_created = store.created;
        let launch = LaunchValues::load(&store);
        let registry = ModelRegistry::load(&store);
        let _ = std::fs::create_dir_all(&settings.root_dir);
        let _ = std::fs::create_dir_all(&settings.models_dir);
        log_line(&format!("启动 {} {}", APP_NAME, APP_VERSION));
        let chat_ui = ChatUiState::load(&settings, &store);
        let (mut convs, active_id) = load_conversations(&store);
        let mut active_conv = 0;
        if let Some(pos) = convs.iter().position(|c| c.id == active_id) {
            active_conv = pos;
        }
        if convs.is_empty() {
            let id = new_id();
            let (y, mo, d, h, mi, s) = local_now();
            let now = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+08:00", y, mo, d, h, mi, s);
            convs.push(ChatConversation { id, title: "新对话".into(), created_at: now.clone(), updated_at: now, messages: Vec::new() });
            active_conv = 0;
        }
        let mut app = BasaltApp {
            store,
            settings,
            launch,
            registry,
            page: Page::Home,
            prev_page: Page::Home,
            launch_group: "常用".into(),
            launch_search: String::new(),
            models: Vec::new(),
            model_path: String::new(),
            dialog_queue: VecDeque::new(),
            allow_close: false,
            confirm_title: String::new(),
            confirm_text: String::new(),
            confirm_action: String::new(),
            log_path: String::new(),
            mon: MonitorData::default(),
            mon_rx: channel().1,
            mon_hist: vec![Vec::new(); 8],
            mon_samples: 0,
            mon_cfg: Arc::new(Mutex::new(MonitorCfg {
                base_url: format!("http://{}:{}", LOOPBACK_HOST, DEFAULT_PORT),
                http: HttpConfig { github_proxy: String::new(), proxy_url: String::new(), use_system_proxy: false, timeout_sec: 2 },
            })),
            child: None,
            pid: None,
            running: false,
            stopping: false,
            host: LOOPBACK_HOST.into(),
            port: DEFAULT_PORT,
            alias: String::new(),
            last_args: String::new(),
            log_lines: Arc::new(Mutex::new(Vec::new())),
            log_rx: channel().1,
            log_filter: String::new(),
            log_auto_scroll: true,
            srv_status: "服务器未运行".into(),
            srv_status_color: theme::MUTED,
            external_pid: 0,
            auto_opened: false,
            probe_rx: None,
            probe_at: None,
            health_rx: None,
            health_at: None,
            pending_kill_pid: None,
            port_check_rx: None,
            kill_wait_rx: None,
            api_prompt: "你好，请用一句话介绍你自己。".into(),
            api_answer: String::new(),
            api_busy: false,
            api_rx: None,
            report: None,
            check_rx: None,
            check_running: false,
            convs,
            active_conv,
            chat_ui,
            chat_input: String::new(),
            chat_sending: false,
            chat_rx: None,
            chat_cancel: Arc::new(AtomicBool::new(false)),
            chat_status: String::new(),
            show_chat_params: false,
            chat_turn_line: "最近一轮：发送消息后这里会显示首字延迟、解码与预填充速度、草稿接受率和 token 统计".into(),
            chat_session_line: "会话：尚无记录".into(),
            chat_turns: 0,
            chat_first_sum: 0,
            chat_first_count: 0,
            chat_out_sum: 0,
            chat_sum_decode: 0.0,
            chat_decode_count: 0,
            chat_sum_prefill: 0.0,
            chat_prefill_count: 0,
            chat_pending_images: Vec::new(),
            chat_reply_len: 0,
            chat_ask: None,
            chat_ask_custom: String::new(),
            img_tex: HashMap::new(),
            api_dialog: false,
            api_dialog_text: String::new(),
            model_sel: String::new(),
            dl_query: "basalt".into(),
            dl_results: Vec::new(),
            dl_searching: false,
            dl_search_rx: None,
            dl_repo: SELF_CHECK_REPO.into(),
            dl_loaded_repo: String::new(),
            dl_files: Vec::new(),
            dl_tree_loading: false,
            dl_tree_rx: None,
            dl_selected: None,
            dl_downloading: false,
            dl_cancel: Arc::new(AtomicBool::new(false)),
            dl_progress: (0, 0, 0.0),
            dl_rx: None,
            dl_status: String::new(),
            dl_last: String::new(),
            dl_oids: Vec::new(),
            dl_raw_count: 0,
            dl_source: String::new(),
            dl_first_loaded: false,
            dl_detail_msg: String::new(),
            inst_steps: Vec::new(),
            inst_log: VecDeque::new(),
            inst_running: false,
            inst_rx: None,
            inst_cancel: Arc::new(AtomicBool::new(false)),
            inst_progress: (String::new(), 0),
            inst_versions: Vec::new(),
            inst_selected_ver: 0,
            inst_latest: String::new(),
            inst_meta_rx: None,
            reg_path: String::new(),
            ml_status: String::new(),
            ml_status_sel: String::new(),
            web_url: format!("http://{}:{}/", LOOPBACK_HOST, DEFAULT_PORT),
            web_mode: "browser".into(),
            webui_view: 0,
            webui_hwnd: 0,
            webui_last_upstream: String::new(),
            webui_service_up: None,
            webui_load_url: String::new(),
            webui_status: String::new(),
            webui_fail: String::new(),
            webui_visible: false,
            webui_last_rect: [0; 4],
            webui_mon_online: None,
            webui_tex: None,
            webui_buttons: 0,
            webui_hover: false,
            webui_focused: false,
            webui_wheel_acc: 0.0,
            webui_zoom: 0.0,
            webui_mods: 0,
            webui_test_dir: {
                let args: Vec<String> = std::env::args().skip(1).collect();
                let is_wt = args
                    .first()
                    .map(|s| s.trim_start_matches(['/', '-']).eq_ignore_ascii_case("webuitest"))
                    .unwrap_or(false);
                if is_wt {
                    let dir = args.get(1).cloned().unwrap_or_else(|| "webuitest".into());
                    let _ = std::fs::create_dir_all(&dir);
                    dir
                } else {
                    String::new()
                }
            },
            webui_test_secs: {
                let args: Vec<String> = std::env::args().skip(1).collect();
                args.get(2).and_then(|s| s.parse::<f64>().ok()).unwrap_or(10.0)
            },
            webui_test_started: None,
            webui_test_done: false,
            webui_pump_count: 0,
            webui_pump_ms: 0.0,
            webui_probe_rx: None,
            webui_force_load: false,
            webui_test_step: 0,
            about_open: false,
            preset: RecommendedPreset::default(),
            show_gpu_cfg: false,
            gpu_cards: Vec::new(),
            gpu_plan: None,
            gpu_cfg_states: Vec::new(),
            gpu_cfg_mode: 0,
            gpu_cfg_status: String::new(),
            gpu_cfg_status_err: false,
            gpu_cfg_verifying: false,
            gpu_cfg_rx: None,
            gpu_cfg_pending: None,
            gpu_cfg_started: None,
            settings_search: String::new(),
            autostart: autostart_enabled(),
            test_out: String::new(),
            test_png: String::new(),
            shot_requested: false,
            request_close: false,
            smart_rx: crate::smart::init(),
            close_ask: false,
            tray_hidden: false,
            smart_test_dir: String::new(),
            smart_test_port: 0,
            smart_test_sleep_secs: 0,
            smart_test_started: None,
            smart_test_step: 0,
            smart_test_step_t: None,
            smart_test_last_state: 255,
            smart_test_log: Vec::new(),
            runmock_dir: String::new(),
            runmock_port: 0,
            runmock_started: None,
            ui_test_dir: {
                let args: Vec<String> = std::env::args().skip(1).collect();
                let is_ui = args
                    .first()
                    .map(|s| s.trim_start_matches(['/', '-']).eq_ignore_ascii_case("uitest"))
                    .unwrap_or(false);
                if is_ui {
                    let dir = args.get(1).cloned().unwrap_or_else(|| "uitest".into());
                    let _ = std::fs::create_dir_all(&dir);
                    dir
                } else {
                    String::new()
                }
            },
            ui_test_page: 0,
            ui_test_ticks: 0,
            ui_test_shot: false,
            md_test_dir: {
                let args: Vec<String> = std::env::args().skip(1).collect();
                let is_md = args
                    .first()
                    .map(|s| s.trim_start_matches(['/', '-']).eq_ignore_ascii_case("mdtest"))
                    .unwrap_or(false);
                if is_md {
                    let spec = args.get(1).cloned().unwrap_or_else(|| "mdtest".into());
                    let dir = spec.split('|').next().unwrap_or("mdtest").to_string();
                    let _ = std::fs::create_dir_all(&dir);
                    dir
                } else {
                    String::new()
                }
            },
            md_test_started: None,
            md_test_hold: std::env::var("BASALT_MDTEST_HOLD")
                .ok()
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0),
            nav_settings_open: false,
            nav_launch_open: false,
            logo_tex: load_logo(&cc.egui_ctx),
        };
        app.model_path = app.settings.last_model.clone();
        if !app.webui_test_dir.is_empty() {
            app.allow_close = true;
            app.page = Page::WebUi;
        }
        // 首帧先填充可立即取得的基础指标，避免界面初始为 0
        app.mon.cpu_count = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
        app.mon.ram_total = total_ram_bytes();
        app.mon.ram_used = used_ram_bytes();
        let disk_target = format!("{}\\Basalt", home_dir());
        let (dt, df) = disk_space(&disk_target);
        app.mon.disk_total = dt;
        app.mon.disk_free = df;
        if store_created {
            // 首次运行写出完整默认配置（settings / launch / models / chat）。
            app.settings.save(&mut app.store);
            app.launch.save(&mut app.store);
            app.registry.save(&mut app.store);
            app.chat_ui.save(&mut app.store);
            let _ = app.store.save();
        }
        app.host = LOOPBACK_HOST.into();
        app.port = app.settings.default_port;
        app.web_url = format!("http://{}:{}/", LOOPBACK_HOST, app.port);
        app.web_mode = app.settings.web_open_mode.clone();
        app.launch_group = groups().first().map(|s| s.to_string()).unwrap_or_default();
        // 调试/截图用途：设置 BASALT_START_GROUP 可直接打开启动参数页的指定分组
        if let Ok(g) = std::env::var("BASALT_START_GROUP") {
            if groups().iter().any(|x| *x == g.as_str()) {
                app.launch_group = g;
                app.page = Page::Launch;
            }
        }
        if app.launch.get("max-context").trim().is_empty() {
            app.launch.set("max-context", "524288");
        }
        app.launch.auto_configure(&query_nvidia());
        app.log(&format!("启动 {} {}", APP_NAME, APP_VERSION));
        {
            let (cu, ct) = commit_bytes();
            let phys = total_ram_bytes();
            if ct > 0 && phys > 0 && ct < phys + 8 * 1024 * 1024 * 1024 {
                app.log(&format!(
                    "警告：系统分页文件偏小，虚拟内存提交上限仅 {}（物理内存 {}）。运行大模型时容易内存不足导致程序闪退，建议把分页文件改为“自动管理”或设为 16GB 以上",
                    human_size(ct as i64),
                    human_size(phys as i64)
                ));
            }
        }
        app.log(&format!(
            "自动配置：GPU={} 多卡模式={} 上下文={}",
            app.launch.get("gpu"),
            app.launch.get("gpu-mode"),
            app.launch.get("max-context")
        ));
        app.refresh_models();
        app.update_monitor_cfg();
        app.spawn_monitor();
        // 与 VB MainForm.FormShown 一致：启动后立即执行一次环境自检。
        app.start_selfcheck();
        app
    }

    pub fn http(&self) -> HttpConfig {
        self.settings.http()
    }

    pub fn log(&mut self, msg: &str) {
        log_line(msg);
    }

    pub fn save_config(&mut self) {
        let s = self.settings.clone();
        s.save(&mut self.store);
        if let Err(e) = self.store.save() {
            self.log(&format!("保存配置失败：{}", e));
        }
    }

    pub fn dialog(&mut self, title: &str, text: &str) {
        self.dialog_queue.push_back((title.to_string(), text.to_string()));
    }

    /// 打开目录；失败时弹出「打开目录失败」提示（对应 VB MainForm.OpenFolder）。
    pub fn open_folder_checked(&mut self, path: &str) {
        if let Err(e) = open_folder_res(path) {
            self.dialog("打开目录失败", &e);
        }
    }

    pub fn update_monitor_cfg(&mut self) {
        let mut cfg = self.mon_cfg.lock().unwrap_or_else(|e| e.into_inner());
        cfg.base_url = self.engine_base_url();
        cfg.http = HttpConfig {
            github_proxy: self.settings.github_proxy.clone(),
            proxy_url: self.settings.proxy_url.clone(),
            use_system_proxy: self.settings.use_system_proxy,
            timeout_sec: 2,
        };
    }

    pub fn base_url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }

    /// 引擎本机探测地址：智能启动启用时指向引擎内部端口（不经过前端代理，避免被误判为活动）。
    pub fn engine_base_url(&self) -> String {
        if crate::smart::active() {
            let p = crate::smart::engine_port();
            if p > 0 {
                return format!("http://{}:{}", LOOPBACK_HOST, p);
            }
            return format!("http://{}:1", LOOPBACK_HOST);
        }
        format!("http://{}:{}", self.host, self.port)
    }

    /// 以智能启动模式启动：前端端口由智能启动模块监听并透明代理，引擎只监听本机内部端口。
    pub fn spawn_smart_server(&mut self, args: &str) {
        let exe = self.settings.engine_exe();
        let mut internal = find_free_port();
        if internal <= 0 || internal == self.port {
            internal = self.port + 1;
        }
        // 引擎参数：端口改为内部端口、只监听本机回环（前端端口由代理接管）
        let mut eargs = args.to_string();
        if let Ok(re) = regex::Regex::new(r#"--port\s+"?(\d+)"?"#) {
            if re.is_match(&eargs) {
                eargs = re.replace(&eargs, format!("--port {}", internal)).to_string();
            } else {
                eargs.push_str(&format!(" --port {}", internal));
            }
        } else {
            eargs.push_str(&format!(" --port {}", internal));
        }
        if let Ok(re) = regex::Regex::new(r#"--host\s+"?([^\s"]+)"?"#) {
            if re.is_match(&eargs) {
                eargs = re.replace(&eargs, "--host 127.0.0.1").to_string();
            } else {
                eargs.push_str(" --host 127.0.0.1");
            }
        } else {
            eargs.push_str(" --host 127.0.0.1");
        }
        let listen_host = if self.settings.api_host.eq_ignore_ascii_case(DEFAULT_LISTEN_HOST) {
            DEFAULT_LISTEN_HOST.to_string()
        } else {
            LOOPBACK_HOST.to_string()
        };
        let sleep_secs = (self.settings.smart_sleep_minutes.clamp(1, 1440) as u64) * 60;
        let cfg = crate::smart::StartConfig {
            exe: exe.clone(),
            args: eargs.clone(),
            engine_dir: self.settings.engine_dir.clone(),
            cuda_dir: self.settings.cuda_bin_dir(),
            listen_host,
            user_port: self.port,
            internal_port: internal,
            sleep_secs,
        };
        if !crate::smart::start(cfg) {
            self.push_log("智能启动模块未就绪，启动失败");
            self.dialog("启动失败", "智能启动模块未就绪，请重启启动器后重试。");
            return;
        }
        self.child = None;
        self.pid = None;
        self.running = true;
        self.stopping = false;
        self.external_pid = 0;
        self.auto_opened = false;
        self.health_at = None;
        self.srv_status = "正在启动…".into();
        self.srv_status_color = theme::WARN;
        self.last_args = args.to_string();
    }

    /// 收取智能启动模块事件（状态切换、日志、子进程退出）。
    pub fn poll_smart(&mut self) {
        loop {
            match self.smart_rx.try_recv() {
                Ok(SmartEvent::Log(l)) => self.push_log(&l),
                Ok(SmartEvent::State { state, engine_port, pid }) => {
                    let _ = engine_port;
                    if pid != 0 {
                        self.pid = Some(pid);
                    } else if state == crate::smart::STATE_OFF || state == crate::smart::STATE_SLEEPING {
                        self.pid = None;
                    }
                    match state {
                        crate::smart::STATE_STARTING => {
                            if self.running {
                                self.srv_status = "智能启动中（启动中）".into();
                                self.srv_status_color = theme::INFO;
                            }
                        }
                        crate::smart::STATE_RUNNING => {
                            if self.running {
                                self.srv_status = "智能启动中（运行中）".into();
                                self.srv_status_color = theme::INFO;
                            }
                        }
                        crate::smart::STATE_SLEEPING => {
                            if self.running {
                                self.srv_status = "智能启动中（休眠中）".into();
                                self.srv_status_color = theme::INFO;
                            }
                        }
                        crate::smart::STATE_OFF => {
                            if self.running {
                                self.running = false;
                                self.stopping = false;
                                if self.srv_status_color != theme::ERR {
                                    self.srv_status = "服务器已停止".into();
                                    self.srv_status_color = theme::TEXT;
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Ok(SmartEvent::Exited(code)) => {
                    self.running = false;
                    self.stopping = false;
                    self.pid = None;
                    self.srv_status = format!("服务器已退出（代码 {}）", code);
                    self.srv_status_color = theme::ERR;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    // 智能启动线程异常退出：复位状态，避免界面卡在“运行中”
                    if self.running {
                        self.running = false;
                        self.stopping = false;
                        self.srv_status = "智能启动模块异常终止".into();
                        self.srv_status_color = theme::ERR;
                    }
                    break;
                }
            }
        }
    }

    // ---------------- WebUI 内嵌（miniblink） ----------------

    /// 对外显示地址：跟随 ApiHost（含 0.0.0.0）。
    pub fn webui_endpoint(&self) -> String {
        let mut host = self.settings.api_host.clone();
        if host.is_empty() {
            host = LOOPBACK_HOST.to_string();
        }
        format!("http://{}:{}/", host, self.port)
    }

    /// 内置浏览器实际加载地址：0.0.0.0 不能作客户端目标，必须用回环。
    pub fn webui_load_endpoint(&self) -> String {
        format!("http://{}:{}/", LOOPBACK_HOST, self.port)
    }

    pub fn webui_ensure_view(&mut self) {
        if self.webui_view != 0 {
            return;
        }
        if self.webui_hwnd == 0 {
            return;
        }
        // 视图创建在 mb-host 工作线程异步执行：界面线程只投递命令，绝不等待内核。
        // 这里先清除旧错误并占用 webui_view 作为“已请求”标记（1 为占位句柄）。
        self.webui_fail.clear();
        crate::miniblink::reset_frame();
        let ok = crate::miniblink::create_view(self.webui_hwnd, 1, 1, 1.0);
        if !self.webui_test_dir.is_empty() {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(Path::new(&self.webui_test_dir).join("steps.txt")) {
                let _ = writeln!(f, "{:.2} ensure_view requested ok={}", self.webui_test_started.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0), ok);
            }
        }
        if !ok {
            self.webui_fail = "miniblink 创建失败".to_string();
            return;
        }
        self.webui_view = 1;
        self.webui_tex = None;
        self.webui_zoom = 0.0;
    }

    /// 收取 mb-host 工作线程报告的错误（缺 mb.dll / 创建失败 / 线程异常），不阻塞。
    pub fn webui_poll_fail(&mut self) {
        if let Some(e) = crate::miniblink::take_fail() {
            self.webui_fail = e;
            self.webui_status = self.webui_fail.clone();
            if self.webui_view != 0 {
                self.webui_view = 0;
                self.webui_tex = None;
                self.webui_focused = false;
                self.webui_buttons = 0;
                self.webui_hover = false;
            }
        }
    }

    pub fn webui_show_offline(&mut self) {
        // 离屏模式：离线时由 egui 绘制离线提示，内核视图保持隐藏状态即可。
        self.webui_load_url = "(offline)".to_string();
    }

    pub fn webui_hide_offline(&mut self) {
        // 离屏模式：在线时由 egui 绘制最新帧，无需显示原生窗口。
    }

    pub fn webui_load_home(&mut self, url: &str) {
        if self.webui_view == 0 {
            return;
        }
        if crate::miniblink::load_url(url) {
            self.webui_load_url = url.to_string();
        }
    }

    /// 同步地址、状态并按需加载。force=True 时即使地址未变也重新加载。
    /// 探测在后台线程进行，界面线程不做任何阻塞 HTTP 请求（避免界面卡死）。
    pub fn webui_sync(&mut self, visible: bool, force: bool) {
        if !self.webui_fail.is_empty() {
            self.webui_status = self.webui_fail.clone();
            return;
        }
        let up = self.webui_endpoint();
        let port = self.port;
        let lan = if self.settings.api_host.eq_ignore_ascii_case(DEFAULT_LISTEN_HOST) {
            lan_url(port)
        } else {
            String::new()
        };
        let addr_changed = up != self.webui_last_upstream;
        self.webui_last_upstream = up.clone();

        if !lan.is_empty() {
            self.webui_status = format!(
                "本机 {} · 局域网 {}",
                up.trim_end_matches('/').replace("http://", ""),
                lan.trim_end_matches('/').replace("http://", "")
            );
        } else {
            self.webui_status = format!(
                "引擎 {}（仅本机）",
                up.trim_end_matches('/').replace("http://", "")
            );
        }

        if !visible {
            return;
        }
        self.webui_force_load = self.webui_force_load || force || addr_changed;
        if self.webui_probe_rx.is_none() {
            let (tx, rx) = channel::<(String, bool)>();
            self.webui_probe_rx = Some(rx);
            let cfg = self.settings.http();
            let endpoint = up.clone();
            let pport = crate::smart::probe_port(port);
            if pport <= 0 {
                self.webui_service_up = Some(false);
                return;
            }
            let probe_url = format!("http://{}:{}/health", LOOPBACK_HOST, pport);
            std::thread::spawn(move || {
                let ok = http_get(&probe_url, &cfg, 2).map(|s| !s.is_empty()).unwrap_or(false);
                let _ = tx.send((endpoint, ok));
            });
        }
    }

    /// 收取后台 /health 探测结果并驱动内嵌浏览器加载/离线切换（非阻塞）。
    pub fn webui_poll_probe(&mut self) {
        let res = match &self.webui_probe_rx {
            Some(rx) => match rx.try_recv() {
                Ok(v) => Some(v),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some((String::new(), false)),
            },
            None => return,
        };
        let Some((endpoint, up_now)) = res else { return };
        // 智能启动启用时前端代理端口始终在监听（休眠/启动中也可通过任意请求唤醒引擎），
        // 因此内嵌浏览器不应显示离线，而是直接加载页面：页面发出的任意 GET 会经代理唤醒服务。
        let up_now = up_now || crate::smart::active();
        self.webui_probe_rx = None;
        if endpoint.is_empty() {
            self.webui_force_load = false;
            return;
        }
        let changed = self.webui_service_up.map(|v| v != up_now).unwrap_or(true);
        let addr_changed = endpoint != self.webui_last_upstream;
        self.webui_service_up = Some(up_now);
        let force = self.webui_force_load || changed || addr_changed;
        self.webui_force_load = false;
        if self.webui_view == 0 {
            return;
        }
        if up_now {
            if force {
                self.webui_hide_offline();
                let url = self.webui_load_endpoint();
                self.webui_load_home(&url);
            }
        } else if force {
            self.webui_show_offline();
        }
    }

    pub fn webui_reload_click(&mut self) {
        self.webui_ensure_view();
        if self.webui_view == 0 {
            if !self.webui_fail.is_empty() {
                self.webui_status = self.webui_fail.clone();
            }
            return;
        }
        self.webui_force_load = true;
        self.webui_sync(true, true);
    }

    /// 立即安全退出：先解除 WebUI 回调并停止子进程，再直接终止进程。
    /// 不用 std::process::exit：ExitProcess 会执行已加载 DLL（mb.dll/图形驱动）的
    /// DLL_PROCESS_DETACH，内核/驱动在卸载时可能等待渲染线程造成退出挂起。
    /// TerminateProcess 跳过 DLL 分离与 atexit，任何状态下都能立即结束。
    pub fn hard_exit(&mut self) -> ! {
        self.webui_destroy();
        self.stop_for_exit();
        crate::smart::shutdown();
        crate::tray::remove();
        unsafe {
            windows_sys::Win32::System::Threading::TerminateProcess(
                windows_sys::Win32::System::Threading::GetCurrentProcess(),
                0,
            );
        }
        std::process::exit(0);
    }

    pub fn webui_destroy(&mut self) {
        // 退出时不做阻塞式销毁：先脱钩回调（之后到达的帧全部忽略），
        // 再把真正的销毁交给 mb-host 工作线程（异步投递，界面线程立即返回）。
        crate::miniblink::detach();
        crate::miniblink::destroy_view();
        self.webui_view = 0;
        self.webui_tex = None;
        self.webui_focused = false;
        self.webui_buttons = 0;
        self.webui_hover = false;
        self.webui_wheel_acc = 0.0;
        self.webui_zoom = 0.0;
        crate::miniblink::reset_frame();
    }

    /// 把 miniblink 离屏帧缓冲（BGRA）转成 egui 纹理并上传。
    /// 只转换并上传脏矩形区域（set_partial），避免每帧整屏拷贝与上传。
    pub fn webui_pump_frame(&mut self, ctx: &egui::Context) {
        if self.webui_view == 0 {
            return;
        }
        let Some(up) = crate::miniblink::take_frame() else { return };
        let t0 = Instant::now();
        let (w, h) = (up.width, up.height);
        let (rx, ry, rw, rh) = (up.x, up.y, up.w, up.h);
        if w == 0 || h == 0 || rw == 0 || rh == 0 || up.bgra.len() < w * h * 4 {
            crate::miniblink::recycle_frame(up.bgra);
            return;
        }
        let stride = w * 4;
        let mut pixels: Vec<egui::Color32> = Vec::with_capacity(rw * rh);
        for row in ry..(ry + rh) {
            let start = row * stride + rx * 4;
            let src = &up.bgra[start..start + rw * 4];
            for px in src.chunks_exact(4) {
                pixels.push(egui::Color32::from_rgb(px[2], px[1], px[0]));
            }
        }
        let is_full = up.full && rx == 0 && ry == 0 && rw == w && rh == h;
        crate::miniblink::recycle_frame(up.bgra);
        let img = egui::ColorImage { size: [rw, rh], pixels };
        let need_new = match &self.webui_tex {
            Some(t) => t.size() != [w, h],
            None => true,
        };
        if need_new {
            if is_full {
                self.webui_tex = Some(ctx.load_texture("webui_frame", img, egui::TextureOptions::NEAREST));
            }
        } else if let Some(t) = &mut self.webui_tex {
            if is_full {
                t.set(img, egui::TextureOptions::NEAREST);
            } else {
                t.set_partial([rx, ry], img, egui::TextureOptions::NEAREST);
            }
        }
        self.webui_pump_count += 1;
        self.webui_pump_ms += t0.elapsed().as_secs_f64() * 1000.0;
    }

    /// 调整离屏视图尺寸（物理像素）与 DPI 缩放（异步投递到 mb-host 线程）。
    pub fn webui_apply_rect(&mut self, px: [i32; 4], ppp: f32) {
        if self.webui_view == 0 {
            return;
        }
        let z = ppp.clamp(0.5, 4.0);
        if crate::miniblink::resize(px[2].max(1), px[3].max(1), z) {
            self.webui_zoom = z;
        }
    }

    fn spawn_monitor(&mut self) {
        let (tx, rx) = channel::<MonitorData>();
        self.mon_rx = rx;
        let cfg = self.mon_cfg.clone();
        std::thread::spawn(move || {
            let mut sampler = SysSampler::default();
            loop {
                let mut d = MonitorData::default();
                d.cpu_pct = sampler.sample_cpu();
                d.cpu_count = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
                d.ram_total = total_ram_bytes();
                d.ram_used = used_ram_bytes();
                let (down, up) = sampler.sample_net();
                d.net_down = down;
                d.net_up = up;
                let (total, avail) = disk_space(&cfg.lock().unwrap_or_else(|e| e.into_inner()).base_url).clone();
                let _ = (total, avail);
                let disk_target = {
                    // 使用默认根目录所在磁盘
                    let home = home_dir();
                    format!("{}\\Basalt", home)
                };
                let (dt, df) = disk_space(&disk_target);
                d.disk_total = dt;
                d.disk_free = df;
                // GPU 指标：优先直接调用 NVML（零子进程，不再反复启动 nvidia-smi；
                // 内存紧张时启动 nvidia-smi 会失败并弹出“应用程序错误”对话框）
                let g = crate::gpu::sample();
                d.has_gpu = g.has_gpu;
                d.gpu_count = g.count;
                d.gpu_name = g.name;
                d.gpu_util = g.util;
                d.vram_used_mib = g.vram_used_mib;
                d.vram_total_mib = g.vram_total_mib;
                d.gpu_temp = g.temp;
                d.gpu_power = g.power;
                let (cu, ct) = crate::util::commit_bytes();
                d.commit_total = ct;
                d.commit_avail = ct.saturating_sub(cu);
                let (base, http) = {
                    let c = cfg.lock().unwrap_or_else(|e| e.into_inner());
                    let mut b = c.base_url.clone();
                    if crate::smart::active() {
                        let p = crate::smart::engine_port();
                        b = if p > 0 {
                            format!("http://{}:{}", LOOPBACK_HOST, p)
                        } else {
                            format!("http://{}:1", LOOPBACK_HOST)
                        };
                    }
                    (b, c.http.clone())
                };
                d.engine = fetch_metrics(&base, &http, 2);
                if tx.send(d).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    }

    // ---------------- 模型列表 ----------------

    pub fn refresh_models(&mut self) {
        let mut paths: Vec<(String, bool)> = Vec::new();
        {
            let mut add = |p: &str, reg: bool| {
                let n = norm_path(p);
                if n.is_empty() {
                    return;
                }
                if let Some(e) = paths.iter_mut().find(|(x, _)| same_path(x, &n)) {
                    if reg {
                        e.1 = true;
                    }
                } else {
                    paths.push((n, reg));
                }
            };
            for p in self.registry.registered.clone() {
                add(&p, true);
            }
            add(&self.settings.last_model.clone(), false);
            add(&self.model_path.clone(), false);
        }
        scan_basalt_dir(&self.settings.models_dir, &mut paths);
        if !self.settings.engine_dir.trim().is_empty() {
            let eng_models = Path::new(&self.settings.engine_dir)
                .join("models")
                .to_string_lossy()
                .to_string();
            scan_basalt_dir(&eng_models, &mut paths);
        }
        let mut entries = Vec::new();
        for (path, reg) in paths {
            if !reg && self.registry.hidden.iter().any(|h| same_path(h, &path)) {
                continue;
            }
            let p = Path::new(&path);
            let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            if !p.exists() {
                entries.push(ModelEntry {
                    name,
                    path,
                    size: 0,
                    is_moe: false,
                    params: String::new(),
                    version: None,
                    header_err: "文件不存在".into(),
                    registered: reg,
                    missing: true,
                    modified: String::new(),
                });
                continue;
            }
            let info = get_model_info(&path);
            let (version, err) = match read_model_header(p) {
                Ok(v) => (Some(v), String::new()),
                Err(e) => (None, e),
            };
            let modified = std::fs::metadata(p)
                .and_then(|m| m.modified())
                .map(fmt_local_time)
                .unwrap_or_default();
            entries.push(ModelEntry {
                name,
                path,
                size: info.size_bytes,
                is_moe: info.is_moe,
                params: info.params_label,
                version,
                header_err: err,
                registered: reg,
                missing: false,
                modified,
            });
        }
        entries.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.path.to_lowercase().cmp(&b.path.to_lowercase()))
        });
        self.models = entries;
    }

    pub fn set_model(&mut self, path: &str) {
        self.model_path = path.trim().to_string();
        if !self.model_path.is_empty() && Path::new(&self.model_path).is_file() {
            self.settings.last_model = self.model_path.clone();
            self.save_config();
        }
    }

    pub fn build_command_args(&self) -> String {
        self.launch.build_args(&self.model_path, &self.settings.venv_python())
    }

    pub fn command_preview(&self) -> String {
        let args = self.build_command_args();
        if args.is_empty() {
            "请先选择 .basalt 模型文件，或勾选 Mock 引擎进行无模型测试。".into()
        } else {
            format!("{} serve {}", quote(&self.settings.engine_exe()), args)
        }
    }

    // ---------------- 服务器控制 ----------------

    pub fn parse_endpoint(&mut self, args: &str) {
        self.host = LOOPBACK_HOST.into();
        self.port = self.settings.default_port;
        self.alias.clear();
        if let Ok(re) = regex::Regex::new(r#"--host\s+"?([^\s"]+)"#) {
            if let Some(c) = re.captures(args) {
                let h = c[1].to_string();
                if !h.is_empty() && h != DEFAULT_LISTEN_HOST && h != "::" {
                    self.host = h;
                }
            }
        }
        if let Ok(re) = regex::Regex::new(r#"--port\s+"?(\d+)"#) {
            if let Some(c) = re.captures(args) {
                if let Ok(p) = c[1].parse::<i32>() {
                    self.port = p;
                }
            }
        }
        if let Ok(re) = regex::Regex::new(r#"--alias\s+"?([^\s"]+)"#) {
            if let Some(c) = re.captures(args) {
                self.alias = c[1].to_string();
            }
        }
        self.update_monitor_cfg();
    }

    pub fn start_model_server(&mut self) -> bool {
        if !self.settings.engine_installed() {
            self.dialog("无法启动", "尚未安装 Basalt 引擎，请先到「一键安装」页下载并安装。");
            self.page = Page::Download;
            return false;
        }
        let args = self.build_command_args();
        if args.is_empty() && !self.launch.mock {
            self.dialog("无法启动", "请先在「模型列表」中选择 .basalt 模型文件。");
            self.page = Page::ModelList;
            self.refresh_models();
            return false;
        }
        if !self.model_path.trim().is_empty() && Path::new(self.model_path.trim()).is_file() {
            self.settings.last_model = self.model_path.trim().to_string();
            self.save_config();
        }
        self.start_server(&format!("serve {}", args));
        true
    }

    pub fn start_server(&mut self, args: &str) {
        if self.running {
            self.dialog("提示", "服务器已在运行。");
            return;
        }
        let exe = self.settings.engine_exe();
        if !Path::new(&exe).is_file() {
            self.dialog("无法启动", &format!("未找到 {}，请先安装引擎。", exe));
            return;
        }
        self.last_args = args.to_string();
        self.parse_endpoint(args);
        self.web_url = format!("http://{}:{}/", self.host, self.port);
        if !port_free(self.port) {
            // 端口占用查询走后台线程（netstat 最长 3 秒，绝不能在界面线程同步等待）
            if self.port_check_rx.is_some() {
                return;
            }
            let port = self.port;
            let (tx, rx) = channel::<(i32, i32)>();
            self.port_check_rx = Some(rx);
            self.srv_status = "正在检查端口占用…".into();
            self.srv_status_color = theme::WARN;
            std::thread::spawn(move || {
                let pid = find_pid_on_port(port);
                let _ = tx.send((port, pid));
            });
            return;
        }
        self.spawn_server_process(args);
    }

    pub fn spawn_server_process(&mut self, args: &str) {
        {
            let (cu, ct) = commit_bytes();
            let avail = ct.saturating_sub(cu);
            if ct > 0 && avail < 1024 * 1024 * 1024 {
                self.push_log(&format!(
                    "警告：系统可用虚拟内存仅剩 {}（上限 {}），启动引擎可能失败或闪退；建议增大分页文件（系统属性→高级→性能→虚拟内存）",
                    human_size(avail as i64),
                    human_size(ct as i64)
                ));
            }
        }
        if self.settings.smart_start {
            self.spawn_smart_server(args);
            return;
        }
        let exe = self.settings.engine_exe();
        let mut cmd = Command::new(&exe);
        // 按 VB 的方式直接传整串参数（含 "serve"）：用 raw_arg 保留引号
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd.raw_arg(args);
        }
        cmd.current_dir(&self.settings.engine_dir);
        let cuda = self.settings.cuda_bin_dir();
        let old_path = std::env::var("PATH").unwrap_or_default();
        let new_path = if cuda.is_empty() { old_path.clone() } else { format!("{};{}", cuda, old_path) };
        cmd.env("PATH", new_path);
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        match cmd.spawn() {
            Ok(mut child) => {
                let pid = child.id();
                // 绑定到启动器的 Job Object：启动器退出/崩溃时自动结束引擎及其子进程
                crate::util::job_assign(pid);
                let lines = self.log_lines.clone();
                let (tx, rx) = channel::<String>();
                self.log_rx = rx;
                let tx1 = tx.clone();
                if let Some(out) = child.stdout.take() {
                    std::thread::spawn(move || {
                        for line in BufReader::new(out).lines().map_while(|l| l.ok()) {
                            let _ = tx1.send(line);
                        }
                    });
                }
                let tx2 = tx.clone();
                if let Some(err) = child.stderr.take() {
                    std::thread::spawn(move || {
                        for line in BufReader::new(err).lines().map_while(|l| l.ok()) {
                            let _ = tx2.send(line);
                        }
                    });
                }
                let _ = lines;
                self.child = Some(child);
                self.pid = Some(pid);
                self.running = true;
                self.stopping = false;
                self.external_pid = 0;
                self.auto_opened = false;
                self.srv_status = "正在启动…".into();
                self.srv_status_color = theme::WARN;
                self.push_log(&format!("=== 启动 {} {}", exe, args));
            }
            Err(e) => {
                self.push_log(&format!("启动失败：{}", e));
                self.dialog("启动失败", &e.to_string());
            }
        }
    }

    pub fn push_log(&mut self, line: &str) {
        let display = format!("{}  {}", crate::selfcheck::now_time_hms(), line);
        log_line(line);
        let mut lines = self.log_lines.lock().unwrap_or_else(|e| e.into_inner());
        lines.push(display);
        if lines.len() > 3000 {
            let drain = lines.len() - 2000;
            lines.drain(0..drain);
        }
    }

    pub fn log_text(&self) -> String {
        let lines = self.log_lines.lock().unwrap_or_else(|e| e.into_inner());
        let filter = self.log_filter.trim().to_lowercase();
        let mut out = String::new();
        for l in lines.iter() {
            if filter.is_empty() || l.to_lowercase().contains(&filter) {
                out.push_str(l);
                out.push('\n');
            }
        }
        out
    }

    pub fn stop_server(&mut self) {
        self.push_log("=== 正在停止服务器…");
        if crate::smart::active() {
            crate::smart::stop();
            self.stopping = false;
            self.running = false;
            self.external_pid = 0;
            self.pid = None;
            self.srv_status = "服务器已停止".into();
            self.srv_status_color = theme::TEXT;
            return;
        }
        if let Some(child) = self.child.as_mut() {
            self.stopping = true;
            let pid = child.id();
            // 异步投递 taskkill：不等待其退出，避免界面卡顿/挂起
            kill_tree_async(pid);
            self.srv_status = "正在停止…".into();
            self.srv_status_color = theme::WARN;
            return;
        }
        // 外部服务器：界面线程不做 netstat / taskkill 同步等待
        self.stopping = false;
        let known = self.external_pid;
        self.external_pid = 0;
        self.running = false;
        if known > 0 {
            self.push_log(&format!("=== 停止外部服务器 PID {}", known));
            kill_tree_async(known);
            self.push_log("=== 服务器已停止");
            self.srv_status = "服务器已停止".into();
            self.srv_status_color = theme::TEXT;
            return;
        }
        let port = self.port;
        let log_lines = self.log_lines.clone();
        std::thread::spawn(move || {
            let pid = find_pid_on_port(port) as u32;
            let log = |msg: &str| {
                let mut lines = log_lines.lock().unwrap_or_else(|e| e.into_inner());
                lines.push(format!("{}  {}", crate::selfcheck::now_time_hms(), msg));
                if lines.len() > 3000 {
                    let drain = lines.len() - 2000;
                    lines.drain(0..drain);
                }
            };
            if pid == 0 {
                log("未找到正在运行的服务器。");
                return;
            }
            log(&format!("=== 停止外部服务器 PID {}", pid));
            kill_tree(pid);
            log("=== 服务器已停止");
        });
        self.srv_status = "正在停止…".into();
        self.srv_status_color = theme::WARN;
    }

    pub fn stop_for_exit(&mut self) {
        if let Some(child) = self.child.as_mut() {
            // 退出路径绝不阻塞：直接 TerminateProcess（不依赖 taskkill 能否启动），
            // 再异步投递 taskkill 清理可能存在的孙进程。
            let pid = child.id();
            let _ = child.kill();
            kill_tree_async(pid);
        }
        let sp = crate::smart::child_pid();
        if sp != 0 {
            terminate_pid(sp);
            kill_tree_async(sp);
        }
    }

    pub fn refresh_external_state(&mut self) {
        if self.running {
            return;
        }
        if self.probe_at.map(|t| t.elapsed().as_millis() < 2500).unwrap_or(false) {
            return;
        }
        self.probe_at = Some(Instant::now());
        let port = self.port;
        let host = self.host.clone();
        let http = self.http();
        let (tx, rx) = channel();
        self.probe_rx = Some(rx);
        std::thread::spawn(move || {
            let pid = find_pid_on_port(port);
            let mut is_basalt = false;
            if pid > 0 {
                let health = http_get(&format!("http://{}:{}/health", host, port), &http, 3).unwrap_or_default();
                is_basalt = health.to_lowercase().contains("basalt");
                if !is_basalt {
                    let (_, out) = run_capture("wmic.exe", &["process", "where", &format!("ProcessId={}", pid), "get", "CommandLine", "/value"], "", 8000);
                    let lower = out.to_lowercase();
                    is_basalt = lower.contains("serve.server") || lower.contains("basalt.exe") || lower.contains("basalt serve");
                }
            }
            let _ = tx.send((pid as u32, is_basalt));
        });
    }

    pub fn run_health_check(&mut self) {
        if self.health_at.map(|t| t.elapsed().as_millis() < 2500).unwrap_or(false) {
            return;
        }
        self.health_at = Some(Instant::now());
        let url = format!("{}/health", self.engine_base_url());
        let http = self.http();
        let (tx, rx) = channel();
        self.health_rx = Some(rx);
        std::thread::spawn(move || {
            let err = http_ping(&url, &http, 3);
            let _ = tx.send(if err.is_empty() { Ok(()) } else { Err(err) });
        });
    }

    pub fn run_api_test(&mut self) {
        if self.api_busy || self.api_prompt.trim().is_empty() {
            return;
        }
        self.api_busy = true;
        self.api_answer = "请求中…".into();
        let prompt = self.api_prompt.trim().to_string();
        let url = format!("{}/v1/chat/completions", self.base_url());
        let model = if self.alias.trim().is_empty() { "basalt".to_string() } else { self.alias.clone() };
        let key = self.launch.get("api-key").trim().to_string();
        let (tx, rx) = channel();
        self.api_rx = Some(rx);
        std::thread::spawn(move || {
            let body = json!({"model": model, "messages": [{"role": "user", "content": prompt}], "max_tokens": 256, "stream": false});
            let http = HttpConfig { github_proxy: String::new(), proxy_url: String::new(), use_system_proxy: false, timeout_sec: 180 };
            let result = http_post_json_bearer(&url, &body.to_string(), &http, 180, &key);
            let text = match result {
                Ok(t) => {
                    let v: serde_json::Value = serde_json::from_str(&t).unwrap_or(serde_json::Value::Null);
                    v.get("choices")
                        .and_then(|c| c.as_array())
                        .and_then(|a| a.first())
                        .and_then(|c| c.get("message"))
                        .and_then(|m| m.get("content"))
                        .and_then(|s| s.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or(t)
                }
                Err(e) => format!("请求失败：{}", e),
            };
            let _ = tx.send(text);
        });
    }

    // ---------------- 多显卡配置 ----------------

    pub fn gpu_cfg_enabled_count(&self) -> usize {
        self.gpu_cfg_states.iter().filter(|s| **s != 0).count()
    }
    pub fn gpu_cfg_has_main(&self) -> bool {
        self.gpu_cfg_states.iter().any(|s| *s == 1)
    }
    pub fn gpu_cfg_first_other_enabled(&self, pos: usize) -> Option<usize> {
        self.gpu_cfg_states.iter().enumerate().find(|(i, s)| *i != pos && **s != 0).map(|(i, _)| i)
    }
    pub fn gpu_cfg_set_main(&mut self, pos: usize) {
        for s in self.gpu_cfg_states.iter_mut() {
            if *s == 1 {
                *s = 2;
            }
        }
        if pos < self.gpu_cfg_states.len() {
            self.gpu_cfg_states[pos] = 1;
        }
    }
    pub fn gpu_cfg_update(&mut self) {
        let enabled = self.gpu_cfg_enabled_count();
        if enabled > 0 && !self.gpu_cfg_has_main() {
            if let Some(s) = self.gpu_cfg_states.first_mut() {
                *s = 1;
            }
        }
        self.gpu_cfg_status_err = false;
        if enabled >= 2 {
            if self.gpu_cfg_mode > 2 {
                self.gpu_cfg_mode = 0;
            }
            let modes = ["peer", "split", "tensor"];
            self.gpu_cfg_status = format!("已启用 {} 张显卡，模式 {}。", enabled, modes[self.gpu_cfg_mode]);
        } else {
            self.gpu_cfg_status = "仅启用一张显卡，多卡模式将留空。".into();
        }
    }
    pub fn gpu_cfg_build_gpu(&self) -> String {
        let mut main_pos: Option<usize> = None;
        for (i, s) in self.gpu_cfg_states.iter().enumerate() {
            if *s == 1 {
                main_pos = Some(i);
            }
        }
        if main_pos.is_none() {
            for (i, s) in self.gpu_cfg_states.iter().enumerate() {
                if *s != 0 {
                    main_pos = Some(i);
                    break;
                }
            }
        }
        let Some(main_pos) = main_pos else { return String::new() };
        if main_pos >= self.gpu_cards.len() {
            return String::new();
        }
        let others: Vec<usize> = self
            .gpu_cfg_states
            .iter()
            .enumerate()
            .filter(|(i, s)| *i != main_pos && **s != 0)
            .map(|(i, _)| i)
            .collect();
        if self.gpu_cards.len() > 1 && main_pos == 0 && others.len() == self.gpu_cards.len() - 1 {
            return "all".into();
        }
        let mut tokens = vec![self.gpu_cards[main_pos].index.to_string()];
        for p in others {
            if let Some(c) = self.gpu_cards.get(p) {
                tokens.push(c.index.to_string());
            }
        }
        tokens.join(",")
    }
    pub fn gpu_cfg_init(&mut self, current_gpu: &str, current_mode: &str) {
        let n = self.gpu_cards.len();
        self.gpu_cfg_states = vec![0; n];
        let mut parsed = false;
        let cg = current_gpu.trim();
        if !cg.is_empty() && !cg.eq_ignore_ascii_case("all") {
            let mut main_set = false;
            for raw in cg.split(',') {
                if let Ok(idx) = raw.trim().parse::<i32>() {
                    if let Some(pos) = self.gpu_cards.iter().position(|c| c.index == idx) {
                        if !main_set {
                            self.gpu_cfg_states[pos] = 1;
                            main_set = true;
                        } else {
                            self.gpu_cfg_states[pos] = 2;
                        }
                        parsed = true;
                    }
                }
            }
        }
        if !parsed {
            for i in 0..n {
                self.gpu_cfg_states[i] = if i == 0 { 1 } else { 2 };
            }
        } else if !self.gpu_cfg_has_main() && n > 0 {
            self.gpu_cfg_states[0] = 1;
        }
        let mode = current_mode.trim().to_lowercase();
        self.gpu_cfg_mode = match mode.as_str() {
            "split" => 1,
            "tensor" => 2,
            _ => 0,
        };
        self.gpu_cfg_update();
    }
    pub fn gpu_cfg_role_clicked(&mut self, pos: usize, role: u8) {
        if pos >= self.gpu_cfg_states.len() {
            return;
        }
        if self.gpu_cards.len() == 1 {
            self.gpu_cfg_states[0] = 1;
        } else if role == 0 {
            self.gpu_cfg_set_main(pos);
        } else if role == 1 {
            if self.gpu_cfg_states[pos] == 1 && self.gpu_cfg_enabled_count() <= 1 {
                self.gpu_cfg_status = "至少保留一张主卡。".into();
                self.gpu_cfg_status_err = true;
                return;
            }
            if self.gpu_cfg_states[pos] == 1 {
                let next = self.gpu_cfg_first_other_enabled(pos);
                self.gpu_cfg_states[pos] = 2;
                if let Some(np) = next {
                    self.gpu_cfg_states[np] = 1;
                }
            } else {
                self.gpu_cfg_states[pos] = 2;
            }
        } else {
            if self.gpu_cfg_states[pos] == 1 && self.gpu_cfg_enabled_count() <= 1 {
                self.gpu_cfg_status = "至少保留一张启用的显卡。".into();
                self.gpu_cfg_status_err = true;
                return;
            }
            let was_main = self.gpu_cfg_states[pos] == 1;
            self.gpu_cfg_states[pos] = 0;
            if was_main {
                let next = self.gpu_cfg_first_other_enabled(pos);
                if let Some(np) = next {
                    self.gpu_cfg_states[np] = 1;
                }
            }
        }
        self.gpu_cfg_update();
    }
    pub fn gpu_cfg_apply(&mut self, gpu: &str, mode: &str) {
        self.launch.set("gpu", gpu);
        self.launch.set("gpu-mode", mode);
        let lv = self.launch.clone();
        lv.save(&mut self.store);
        let _ = self.store.save();
        self.show_gpu_cfg = false;
        self.gpu_cfg_pending = None;
        self.gpu_cfg_verifying = false;
        self.gpu_cfg_status_err = false;
    }
    pub fn gpu_cfg_save(&mut self) {
        let gpu = self.gpu_cfg_build_gpu();
        if gpu.is_empty() {
            self.gpu_cfg_status = "请至少启用一张显卡。".into();
            self.gpu_cfg_status_err = true;
            return;
        }
        let enabled = self.gpu_cfg_enabled_count();
        let mode = if enabled >= 2 {
            let modes = ["peer", "split", "tensor"];
            modes[self.gpu_cfg_mode.min(2)].to_string()
        } else {
            String::new()
        };
        let model_path = self.model_path.trim().to_string();
        if Path::new(&model_path).is_file()
            && Path::new(&self.settings.engine_exe()).is_file()
            && Path::new(&self.settings.venv_python()).is_file()
        {
            self.gpu_cfg_verifying = true;
            self.gpu_cfg_status_err = false;
            self.gpu_cfg_status = "正在通过引擎验证 GPU 方案（约 5 秒）…".into();
            self.gpu_cfg_pending = Some((gpu.clone(), mode.clone()));
            self.gpu_cfg_started = Some(Instant::now());
            let settings = self.settings.clone();
            let (tx, rx) = channel();
            self.gpu_cfg_rx = Some(rx);
            std::thread::spawn(move || {
                let r = query_gpu_plan(&settings, &model_path, &gpu, &mode);
                let _ = tx.send(r);
            });
        } else {
            self.gpu_cfg_status = "未选择模型文件或引擎不完整，已跳过引擎验证。".into();
            self.gpu_cfg_status_err = false;
            self.gpu_cfg_apply(&gpu, &mode);
        }
    }

    // ---------------- 自检 ----------------

    pub fn start_selfcheck(&mut self) {
        if self.check_running {
            return;
        }
        self.check_running = true;
        let settings = self.settings.clone();
        let (tx, rx) = channel();
        self.check_rx = Some(rx);
        std::thread::spawn(move || {
            let r = run_check(&settings);
            let _ = tx.send(r);
        });
    }

    // ---------------- 对话 ----------------

    pub fn active_messages(&self) -> &Vec<ChatMessage> {
        &self.convs[self.active_conv].messages
    }

    pub fn new_conversation(&mut self) {
        let id = new_id();
        let (y, mo, d, h, mi, s) = local_now();
        let now = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+08:00", y, mo, d, h, mi, s);
        self.convs.insert(0, ChatConversation { id, title: "新对话".into(), created_at: now.clone(), updated_at: now, messages: Vec::new() });
        self.active_conv = 0;
        self.reset_turn_stats();
        self.persist_chat();
    }

    pub fn delete_conversation_by_id(&mut self, id: &str) {
        let Some(pos) = self.convs.iter().position(|c| c.id == id) else { return };
        let was_active = pos == self.active_conv;
        self.convs.remove(pos);
        if was_active {
            self.new_conversation();
            self.chat_status.clear();
        } else if self.active_conv > pos {
            self.active_conv -= 1;
        }
        self.persist_chat();
    }

    pub fn reset_turn_stats(&mut self) {
        self.chat_turns = 0;
        self.chat_first_sum = 0;
        self.chat_first_count = 0;
        self.chat_out_sum = 0;
        self.chat_sum_decode = 0.0;
        self.chat_decode_count = 0;
        self.chat_sum_prefill = 0.0;
        self.chat_prefill_count = 0;
        self.chat_turn_line = "最近一轮：发送消息后这里会显示首字延迟、解码与预填充速度、草稿接受率和 token 统计".into();
        self.chat_session_line = "会话：尚无记录".into();
    }

    pub fn persist_chat(&mut self) {
        let active_id = self.convs.get(self.active_conv).map(|c| c.id.clone()).unwrap_or_default();
        save_conversations(&mut self.store, &self.convs, &active_id);
        self.chat_ui.save(&mut self.store);
        let _ = self.store.save();
    }

    pub fn send_chat(&mut self) {
        if self.chat_sending {
            return;
        }
        let text = self.chat_input.trim().to_string();
        let images = std::mem::take(&mut self.chat_pending_images);
        if text.is_empty() && images.is_empty() {
            return;
        }
        let mut base_url = self.chat_ui.url.trim().to_string();
        while base_url.ends_with('/') {
            base_url.pop();
        }
        if base_url.is_empty() {
            self.dialog("提示", "未配置 API 地址，请先在设置中检查默认端口。");
            return;
        }
        let lower = base_url.to_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") {
            self.dialog("提示", "API 地址需要以 http:// 或 https:// 开头。");
            return;
        }
        if self.convs.is_empty() {
            self.new_conversation();
        }
        let (y, mo, d, h, mi, s) = local_now();
        let now = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+08:00", y, mo, d, h, mi, s);
        let first_in_conv = self.convs[self.active_conv].messages.is_empty();
        {
            let conv = &mut self.convs[self.active_conv];
            if first_in_conv || conv.title.trim().is_empty() || conv.title == "新对话" {
                conv.title = if text.is_empty() { "图片对话".into() } else { make_title(&text) };
            }
            conv.messages.push(ChatMessage { role: "user".into(), content: text.clone(), images, think_ms: -1, ..Default::default() });
            conv.updated_at = now;
        }
        self.chat_input.clear();
        self.chat_reply_len = 0;
        self.chat_sending = true;
        self.chat_ask = None;
        self.chat_ask_custom.clear();
        self.chat_status = "生成中…".into();
        let history: Vec<ChatMessage> = self.convs[self.active_conv].messages.clone();
        let ui_state = self.chat_ui.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.chat_cancel = cancel.clone();
        let (tx, rx) = channel();
        self.chat_rx = Some(rx);
        self.persist_chat();
        std::thread::spawn(move || {
            run_chat_worker(ui_state, history, tx, cancel);
        });
    }

    pub fn stop_chat(&mut self) {
        self.chat_cancel.store(true, Ordering::Relaxed);
        self.chat_status = "正在停止…".into();
    }

    /// 回答 AUK 提问：写入答案并唤醒引擎线程。
    pub fn answer_ask(&mut self, selected: Vec<String>, custom: String) {
        let Some(st) = self.chat_ask.take() else { return };
        let mut parts: Vec<String> = Vec::new();
        if !selected.is_empty() {
            parts.push(format!("选择：{}", selected.join("；")));
        }
        if !custom.trim().is_empty() {
            parts.push(format!("补充：{}", custom.trim()));
        }
        let notice = format!("【你的回答】{}", if parts.is_empty() { "（未作答）".to_string() } else { parts.join("  ·  ") });
        if let Some(conv) = self.convs.get_mut(self.active_conv) {
            conv.messages.push(ChatMessage { role: "notice".into(), content: notice, think_ms: -1, ..Default::default() });
        }
        st.answer(selected, custom);
    }

    // ---------------- 模型下载 ----------------

    pub fn start_model_search(&mut self) {
        if self.dl_searching {
            return;
        }
        self.dl_results.clear();
        self.dl_files.clear();
        self.dl_oids.clear();
        self.dl_repo.clear();
        self.dl_loaded_repo.clear();
        self.dl_selected = None;
        let mut q = self.dl_query.trim().to_string();
        if q.is_empty() {
            q = "basalt".into();
        }
        self.dl_source = format!("正在搜索 {} …", self.settings.hf_endpoint);
        self.dl_searching = true;
        let http = self.http();
        let hf = self.settings.hf_endpoint.clone();
        let (tx, rx) = channel();
        self.dl_search_rx = Some(rx);
        std::thread::spawn(move || {
            let url = format!(
                "{}/api/models?search={}&limit=100&sort=downloads&direction=-1",
                hf.trim_end_matches('/'),
                url_encode(&q)
            );
            let res = http_get_json(&url, &http, 40).map(|v| {
                let raw = v.as_array().cloned().unwrap_or_default();
                let total = raw.len();
                let list = raw
                    .iter()
                    .filter_map(|o| {
                        let id = o
                            .get("id")
                            .and_then(|x| x.as_str())
                            .or_else(|| o.get("modelId").and_then(|x| x.as_str()))
                            .unwrap_or("")
                            .to_string();
                        if id.is_empty() || !id.to_lowercase().ends_with("basalt") {
                            return None;
                        }
                        let dl = o.get("downloads").and_then(|x| x.as_i64()).unwrap_or(0);
                        let mut upd = o
                            .get("lastModified")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                        if upd.chars().count() >= 10 {
                            upd = upd.chars().take(10).collect();
                        }
                        Some((id, dl, upd))
                    })
                    .collect::<Vec<_>>();
                (list, total)
            });
            let _ = tx.send(res);
        });
    }

    pub fn load_repo_tree(&mut self, repo: &str) {
        if self.dl_tree_loading || repo.trim().is_empty() {
            return;
        }
        let repo = repo.trim().to_string();
        self.dl_tree_loading = true;
        self.dl_repo = repo.clone();
        self.dl_loaded_repo.clear();
        self.dl_files.clear();
        self.dl_oids.clear();
        self.dl_selected = None;
        self.dl_detail_msg.clear();
        self.dl_status = format!("正在读取 {} 的文件列表…", repo);
        let http = self.http();
        let hf = self.settings.hf_endpoint.clone();
        let (tx, rx) = channel();
        self.dl_tree_rx = Some(rx);
        std::thread::spawn(move || {
            let url = format!(
                "{}/api/models/{}/tree/main?recursive=true",
                hf.trim_end_matches('/'),
                escape_url_path(&repo)
            );
            let res = http_get_json(&url, &http, 40).map(|v| {
                let raw = v.as_array().cloned().unwrap_or_default();
                let mut list: Vec<(String, u64)> = Vec::new();
                let mut oids: Vec<String> = Vec::new();
                for o in raw.iter() {
                    let p = match o.get("path").and_then(|x| x.as_str()) {
                        Some(p) if p.to_lowercase().ends_with(".basalt") => p.to_string(),
                        _ => continue,
                    };
                    let mut size = o.get("size").and_then(|x| x.as_i64()).unwrap_or(0) as u64;
                    let mut oid = String::new();
                    if let Some(lfs) = o.get("lfs").and_then(|x| x.as_object()) {
                        oid = lfs.get("oid").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        let lfs_size = lfs.get("size").and_then(|x| x.as_i64()).unwrap_or(0) as u64;
                        if lfs_size > 0 {
                            size = lfs_size;
                        }
                    }
                    list.push((p, size));
                    oids.push(oid);
                }
                (list, oids)
            });
            let _ = tx.send(res);
        });
    }

    /// 对应 VB ModelsPage.PrepareShow + FirstLoad：进入页面时刷新源标签、进度标签，首次进入自动搜索。
    pub fn model_download_prepare(&mut self) {
        self.dl_source = format!("源：{}", self.settings.hf_endpoint);
        if !self.dl_downloading {
            self.dl_status = format!("模型目录：{}", self.download_dir());
        }
        if !self.dl_first_loaded {
            self.dl_first_loaded = true;
            self.start_model_search();
        }
    }

    /// 模型下载目录：引擎目录为空时用模型目录，否则用 引擎目录\models。
    pub fn download_dir(&self) -> String {
        if self.settings.engine_dir.trim().is_empty() {
            self.settings.models_dir.clone()
        } else {
            Path::new(&self.settings.engine_dir).join("models").to_string_lossy().to_string()
        }
    }

    pub fn download_dir_path(&self, file: &str) -> String {
        let dir = self.download_dir();
        let fname = Path::new(file)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| file.to_string());
        Path::new(&dir).join(fname).to_string_lossy().to_string()
    }

    /// 对应 VB ModelsPage.DownloadClick：先做后缀与同名文件检查，再启动下载。
    pub fn start_model_download(&mut self, repo: &str, file: &str, size: u64) {
        if self.dl_downloading {
            return;
        }
        if !file.to_lowercase().ends_with(".basalt") {
            self.dialog("下载", &format!("只能下载 .basalt 后缀的模型文件，已取消：\n{}", file));
            return;
        }
        let dest = self.download_dir_path(file);
        if !dest.to_lowercase().ends_with(".basalt") {
            self.dialog("下载", "保存文件名不是 .basalt 后缀，已取消下载。");
            return;
        }
        if let Ok(md) = std::fs::metadata(&dest) {
            if md.len() == size {
                self.confirm_title = "下载".into();
                self.confirm_text = "文件已存在且大小一致，是否仍重新下载？".into();
                self.confirm_action = format!("dl_again|{}|{}|{}", repo, file, size);
                return;
            }
        }
        self.begin_model_download(repo, file, size);
    }

    pub fn begin_model_download(&mut self, repo: &str, file: &str, size: u64) {
        if self.dl_downloading {
            return;
        }
        self.dl_downloading = true;
        self.dl_progress = (0, size, 0.0);
        self.dl_status = format!("准备下载 {}", file);
        let dest = self.download_dir_path(file);
        if let Some(parent) = Path::new(&dest).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let oid = match self.dl_selected {
            Some(i) => self.dl_oids.get(i).cloned().unwrap_or_default(),
            None => String::new(),
        };
        let url = format!(
            "{}/{}/resolve/main/{}",
            self.settings.hf_endpoint.trim_end_matches('/'),
            escape_url_path(repo),
            escape_url_path(file)
        );
        let http = self.http();
        let cancel = Arc::new(AtomicBool::new(false));
        self.dl_cancel = cancel.clone();
        let (tx, rx) = channel();
        self.dl_rx = Some(rx);
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let mut progress = move |got: u64, total: u64, bps: f64| {
                let _ = tx2.send(DlMsg::Progress(got, total, bps));
            };
            let dest_path = Path::new(&dest).to_path_buf();
            let res = (|| -> Result<String, String> {
                let out = download(&url, &dest_path, size, "*/*", &http, &mut progress, &cancel)?;
                if oid.len() == 64 {
                    let _ = tx.send(DlMsg::Status("校验 SHA-256…".into()));
                    let actual = sha256_file(&out.path)?;
                    if !actual.eq_ignore_ascii_case(&oid) {
                        return Err(format!("SHA-256 不匹配：{}，期望 {}", actual, oid));
                    }
                }
                Ok(out.path)
            })();
            let _ = tx.send(DlMsg::Done(res));
        });
    }

    // ---------------- 安装 ----------------

    pub fn refresh_versions(&mut self) {
        self.inst_versions = list_versions(&self.settings);
        if self.inst_selected_ver >= self.inst_versions.len() {
            self.inst_selected_ver = 0;
        }
    }

    pub fn check_update(&mut self) {
        let http = self.http();
        let settings = self.settings.clone();
        let (tx, rx) = channel();
        self.inst_meta_rx = Some(rx);
        std::thread::spawn(move || {
            let res = match latest_release(&http, true) {
                Ok(v) => {
                    let latest = v.get("tag_name").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let current = current_tag(&settings);
                    Ok((latest, current))
                }
                Err(e) => Err(e),
            };
            let _ = tx.send(res);
        });
    }

    pub fn start_install(&mut self) {
        if self.inst_running {
            return;
        }
        self.inst_running = true;
        self.inst_steps.clear();
        self.inst_log.clear();
        self.inst_progress = ("准备安装…".into(), 0);
        let cancel = Arc::new(AtomicBool::new(false));
        self.inst_cancel = cancel.clone();
        let settings = self.settings.clone();
        let (tx, rx) = channel();
        self.inst_rx = Some(rx);
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                install_flow(settings, tx2, cancel)
            }));
            let res = match outcome {
                Ok(r) => r,
                Err(e) => {
                    let msg = if let Some(s) = e.downcast_ref::<&str>() {
                        s.to_string()
                    } else if let Some(s) = e.downcast_ref::<String>() {
                        s.clone()
                    } else {
                        "未知错误".to_string()
                    };
                    let _ = tx.send(InstMsg::Log(format!("安装线程错误：{}", msg)));
                    Err(msg)
                }
            };
            if let Err(e) = &res {
                if e != "已取消" && e != "下载已取消" {
                    let _ = tx.send(InstMsg::Log(format!("安装失败：{}", e)));
                }
            }
            let _ = tx.send(InstMsg::Done(res));
        });
    }

    pub fn start_repair(&mut self) {
        if self.inst_running {
            self.dialog("一键修复", "正在安装或修复，请稍候。");
            return;
        }
        self.start_install();
    }

    // ---------------- 后台消息轮询 ----------------

    pub fn poll_backgrounds(&mut self) {
        // 智能启动事件
        self.poll_smart();
        // 监控
        while let Ok(d) = self.mon_rx.try_recv() {
            self.mon_samples += 1;
            if d.ram_total > 0 {
                self.mon_hist[1].push(d.ram_used as f64 * 100.0 / d.ram_total as f64);
            }
            self.mon_hist[0].push(d.cpu_pct);
            self.mon_hist[2].push(d.gpu_util);
            if d.vram_total_mib > 0 {
                self.mon_hist[3].push(d.vram_used_mib as f64 * 100.0 / d.vram_total_mib as f64);
            }
            if d.disk_total > 0 {
                self.mon_hist[4].push((d.disk_total - d.disk_free) as f64 * 100.0 / d.disk_total as f64);
            }
            self.mon_hist[5].push(d.net_down);
            self.mon_hist[6].push(d.engine.decode_tps);
            self.mon_hist[7].push(d.engine.prefill_tps);
            for h in self.mon_hist.iter_mut() {
                if h.len() > 60 {
                    let drain = h.len() - 60;
                    h.drain(0..drain);
                }
            }
            self.mon = d;
        }
        // 服务器日志
        while let Ok(line) = self.log_rx.try_recv() {
            let display = format!("{}  {}", crate::selfcheck::now_time_hms(), line);
            let mut lines = self.log_lines.lock().unwrap_or_else(|e| e.into_inner());
            lines.push(display);
            if lines.len() > 3000 {
                let drain = lines.len() - 2000;
                lines.drain(0..drain);
            }
        }
        // 子进程退出
        if let Some(child) = self.child.as_mut() {
            if let Ok(Some(status)) = child.try_wait() {
                let code = status.code().unwrap_or(-1);
                self.child = None;
                self.pid = None;
                self.running = false;
                self.push_log(&format!("=== 服务器已退出，代码 {}", code));
                if !self.stopping {
                    self.srv_status = format!("服务器已退出（代码 {}）", code);
                    self.srv_status_color = theme::ERR;
                } else {
                    self.srv_status = "服务器已停止".into();
                    self.srv_status_color = theme::TEXT;
                }
                self.stopping = false;
            }
        }
        // 外部探测
        if let Some(rx) = &self.probe_rx {
            if let Ok((pid, is_basalt)) = rx.try_recv() {
                self.probe_rx = None;
                if !self.running {
                    if pid > 0 && is_basalt {
                        if self.external_pid != pid {
                            self.external_pid = pid;
                            self.push_log(&format!("=== 检测到已在运行的 Basalt 服务器：端口 {}，PID {}", self.port, pid));
                        }
                        self.running = true;
                        if self.srv_status_color != theme::OK {
                            self.srv_status = format!("检测到已在运行的服务器（端口 {}）", self.port);
                            self.srv_status_color = theme::OK;
                        }
                    } else if self.external_pid > 0 {
                        self.external_pid = 0;
                        self.running = false;
                        self.srv_status = "服务器未运行".into();
                        self.srv_status_color = theme::TEXT;
                    } else if self.srv_status_color == theme::WARN
                        && self.port_check_rx.is_none()
                        && self.kill_wait_rx.is_none()
                    {
                        // 停止外部服务器后端口已释放：让“正在停止…”状态收敛
                        self.srv_status = "服务器未运行".into();
                        self.srv_status_color = theme::TEXT;
                    }
                }
            }
        }
        // 端口占用检查结果（启动前，后台 netstat 完成）
        if let Some(rx) = &self.port_check_rx {
            let got = match rx.try_recv() {
                Ok(v) => Some(v),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some((self.port, -1)),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some((port, pid)) = got {
                self.port_check_rx = None;
                if pid > 0 {
                    self.pending_kill_pid = Some((port, pid as u32));
                } else {
                    self.dialog("端口被占用", "未能识别占用端口的进程，请手动关闭后重试。");
                    self.srv_status = "服务器未运行".into();
                    self.srv_status_color = theme::MUTED;
                }
            }
        }
        // 结束占用进程后的端口释放检查（后台完成）
        if let Some(rx) = &self.kill_wait_rx {
            let got = match rx.try_recv() {
                Ok(v) => Some(v),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some((self.port, false)),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some((port, free)) = got {
                self.kill_wait_rx = None;
                let _ = port;
                if free {
                    let args = self.last_args.clone();
                    self.spawn_server_process(&args);
                } else {
                    self.dialog("端口被占用", "端口仍被占用，已取消启动。");
                    self.srv_status = "服务器未运行".into();
                    self.srv_status_color = theme::MUTED;
                }
            }
        }
        // 健康检查
        if let Some(rx) = &self.health_rx {
            let got = match rx.try_recv() {
                Ok(res) => Some(res),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("健康检查线程异常终止".to_string())),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(res) = got {
                self.health_rx = None;
                if res.is_ok() && self.running {
                    if self.srv_status_color != theme::OK {
                        self.srv_status = "服务器运行中".into();
                        self.srv_status_color = theme::OK;
                    }
                    if !self.auto_opened && self.settings.auto_open_web && self.ui_test_dir.is_empty() {
                        self.auto_opened = true;
                        let url = format!("{}/", self.base_url());
                        let mode = self.settings.web_open_mode.clone();
                        match open_web(&url, &mode) {
                            Ok(_) => self.push_log("=== 服务器已就绪，已自动打开 WebUI"),
                            Err(e) => self.push_log(&format!("自动打开 WebUI 失败：{}", e)),
                        }
                    }
                }
            }
        }
        // API 测试
        if let Some(rx) = &self.api_rx {
            let got = match rx.try_recv() {
                Ok(text) => Some(text),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some("请求线程异常终止".to_string()),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(text) = got {
                self.api_rx = None;
                self.api_busy = false;
                self.api_answer = text;
            }
        }
        // 自检
        if let Some(rx) = &self.check_rx {
            let got = match rx.try_recv() {
                Ok(rep) => Some(Ok(rep)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(())),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            match got {
                Some(Ok(rep)) => {
                    self.check_rx = None;
                    self.check_running = false;
                    self.report = Some(rep);
                }
                Some(Err(())) => {
                    self.check_rx = None;
                    self.check_running = false;
                    self.dialog("自检失败", "自检后台线程异常终止，请重试。");
                }
                None => {}
            }
        }
        // 对话事件
        self.poll_chat();
        // 模型搜索
        if let Some(rx) = &self.dl_search_rx {
            let got = match rx.try_recv() {
                Ok(res) => Some(res),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("搜索线程异常终止".to_string())),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(res) = got {
                self.dl_search_rx = None;
                self.dl_searching = false;
                match res {
                    Ok((list, raw)) => {
                        self.dl_raw_count = raw;
                        let shown = list.len();
                        self.dl_results = list;
                        self.dl_source = format!(
                            "源：{}　找到 {} 个仓库（原始结果 {}）",
                            self.settings.hf_endpoint, shown, raw
                        );
                        self.dl_status.clear();
                        if shown == 0 {
                            self.dl_detail_msg =
                                "没有找到 basalt 后缀的仓库。可直接在下方输入仓库 ID 加载文件。".into();
                        }
                    }
                    Err(e) => {
                        self.dl_source = format!("搜索失败：{}", e);
                        self.dialog("搜索失败", &e);
                    }
                }
            }
        }
        // 仓库文件
        if let Some(rx) = &self.dl_tree_rx {
            let got = match rx.try_recv() {
                Ok(res) => Some(res),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("读取线程异常终止".to_string())),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(res) = got {
                self.dl_tree_rx = None;
                self.dl_tree_loading = false;
                self.dl_loaded_repo = self.dl_repo.clone();
                match res {
                    Ok((list, oids)) => {
                        if !list.is_empty() {
                            self.dl_selected = Some(0);
                            self.dl_detail_msg = format!(
                                "共 {} 个 .basalt 文件（其它后缀已隐藏）。选一个后点「下载」，保存到 {}",
                                list.len(),
                                self.download_dir()
                            );
                        } else {
                            self.dl_detail_msg = "该仓库没有 .basalt 文件（main 分支）。".into();
                        }
                        self.dl_files = list;
                        self.dl_oids = oids;
                    }
                    Err(e) => self.dl_detail_msg = format!("读取文件失败：{}", e),
                }
            }
        }
        // 下载进度
        if let Some(rx) = &self.dl_rx {
            loop {
                match rx.try_recv() {
                    Ok(DlMsg::Progress(got, total, bps)) => {
                        self.dl_progress = (got, total, bps);
                        self.dl_status = format!(
                            "{} / {}　{}",
                            human_size(got as i64),
                            human_size(total as i64),
                            human_speed(bps)
                        );
                    }
                    Ok(DlMsg::Status(text)) => self.dl_status = text,
                    Ok(DlMsg::Done(res)) => {
                        self.dl_rx = None;
                        self.dl_downloading = false;
                        match res {
                            Ok(path) => {
                                let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                                self.dl_last = path.clone();
                                self.dl_progress = (bytes, bytes, 0.0);
                                self.dl_status = format!("已下载：{}（{}）", path, human_size(bytes as i64));
                                self.log(&format!("模型下载完成：{}", path));
                                self.dialog("下载完成", &format!("模型下载完成：{}", path));
                                self.refresh_models();
                            }
                            Err(e) => self.dl_status = format!("下载未完成：{}", e),
                        }
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.dl_rx = None;
                        self.dl_downloading = false;
                        self.dl_status = "下载线程异常终止，请重试".into();
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                }
            }
        }
        // 安装消息
        if let Some(rx) = &self.inst_rx {
            loop {
                match rx.try_recv() {
                    Ok(InstMsg::Step(name, state, detail)) => {
                        if let Some(s) = self.inst_steps.iter_mut().find(|s| s.0 == name) {
                            s.1 = state;
                            s.2 = detail;
                        } else {
                            self.inst_steps.push((name, state, detail));
                        }
                    }
                    Ok(InstMsg::Progress(text, pct)) => self.inst_progress = (text, pct),
                    Ok(InstMsg::Log(l)) => {
                        log_line(&format!("[安装] {}", l));
                        self.inst_log.push_back(format!("{}  {}", crate::selfcheck::now_time_hms(), l));
                        if self.inst_log.len() > 2000 {
                            let drain = self.inst_log.len() - 1500;
                            for _ in 0..drain {
                                self.inst_log.pop_front();
                            }
                        }
                    }
                    Ok(InstMsg::Done(res)) => {
                        self.inst_rx = None;
                        self.inst_running = false;
                        match res {
                            Ok(_) => {
                                self.inst_progress = ("安装完成。现在可以在「模型下载」页下载模型，或先用 Mock 测试验证服务器。".into(), 100);
                                self.settings = AppSettings::load(&self.store);
                                self.refresh_versions();
                                self.dialog(
                                    "安装完成",
                                    &format!(
                                        "Basalt 引擎安装完成。\n{}\n\n下一步：到「模型下载」页下载 .basalt 模型。",
                                        self.settings.engine_exe()
                                    ),
                                );
                            }
                            Err(e) => {
                                if e == "已取消" || e == "下载已取消" {
                                    self.inst_progress = ("已取消".into(), 0);
                                } else {
                                    self.inst_progress = (format!("安装失败：{}", e), 0);
                                }
                            }
                        }
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.inst_rx = None;
                        self.inst_running = false;
                        self.inst_progress = ("安装线程异常终止，请重试".into(), 0);
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Ok(_) => {}
                }
            }
        }
        // 多显卡配置验证
        if let Some(rx) = &self.gpu_cfg_rx {
            let got = match rx.try_recv() {
                Ok(plan) => Some(plan),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(GpuPlanResult { ok: false, error_text: "验证线程异常终止".into(), ..Default::default() }),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(plan) = got {
                self.gpu_cfg_rx = None;
                self.gpu_cfg_verifying = false;
                let pending = self.gpu_cfg_pending.take();
                let (gpu, mode) = pending.unwrap_or_default();
                if !plan.ok {
                    self.log(&format!("GPU 配置验证失败：{} / {}：{}", gpu, mode, plan.error_text));
                    self.gpu_cfg_status = format!("验证失败：{}", plan.error_text);
                    self.gpu_cfg_status_err = true;
                    self.dialog("多显卡配置", &format!("引擎拒绝了该配置：\n{}", plan.error_text));
                } else {
                    let secs = self.gpu_cfg_started.take().map(|t| t.elapsed().as_secs()).unwrap_or(0);
                    self.log(&format!("GPU 配置验证通过：{} / {}（{} 秒）", gpu, mode, secs));
                    if !plan.warning_text.trim().is_empty() {
                        self.dialog("多显卡配置", &format!("引擎提示：\n{}", plan.warning_text));
                    }
                    self.gpu_cfg_apply(&gpu, &mode);
                }
            }
        }
        if let Some(rx) = &self.inst_meta_rx {
            let got = match rx.try_recv() {
                Ok(meta) => Some(meta),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("检查更新线程异常终止".to_string())),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(meta) = got {
                self.inst_meta_rx = None;
                match meta {
                    Ok((latest, current)) => {
                        if !latest.is_empty() {
                            self.inst_latest = latest.clone();
                        }
                        let body = if latest.is_empty() {
                            "发布页没有返回版本号。".to_string()
                        } else if current.is_empty() {
                            format!(
                                "最新发布版本：{}\n当前引擎目录无法识别版本号，可在需要时用「一键安装 / 修复」重新安装 {}。",
                                latest, latest
                            )
                        } else if compare_versions(&latest, &current) == std::cmp::Ordering::Greater {
                            format!(
                                "发现新版本 {}（当前 {}）。\n点击「一键安装 / 修复」即可下载并安装新版本，旧版本会保留在引擎目录中可随时切回。",
                                latest, current
                            )
                        } else {
                            format!("当前已是最新版本 {}（最新发布 {}）。", current, latest)
                        };
                        self.dialog("检查更新", &body);
                    }
                    Err(e) => {
                        let msg = if e.trim().is_empty() { "网络不可用".to_string() } else { e };
                        self.dialog("检查更新", &format!("检查更新失败：{}", msg));
                    }
                }
            }
        }
    }

    fn poll_chat(&mut self) {
        let Some(rx) = &self.chat_rx else { return };
        let mut events = Vec::new();
        let mut disconnected = false;
        loop {
            match rx.try_recv() {
                Ok(ev) => events.push(ev),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
            }
        }
        let mut done_payload: Option<(RunStats, Vec<Value>)> = None;
        for ev in events {
            match ev {
                ChatEvent::Iter => {
                    let conv = &mut self.convs[self.active_conv];
                    conv.messages.push(ChatMessage {
                        role: "assistant".into(),
                        content: String::new(),
                        think_ms: -1,
                        mode: self.chat_ui.mode.label().into(),
                        streaming: true,
                        ..Default::default()
                    });
                }
                ChatEvent::Text(s) => {
                    self.chat_reply_len += s.chars().count();
                    if let Some(m) = self.convs[self.active_conv].messages.iter_mut().rev().find(|m| m.role == "assistant" && m.streaming) {
                        m.content.push_str(&s);
                    }
                }
                ChatEvent::Reasoning(s) => {
                    if let Some(m) = self.convs[self.active_conv].messages.iter_mut().rev().find(|m| m.role == "assistant" && m.streaming) {
                        m.reasoning.push_str(&s);
                    }
                }
                ChatEvent::ToolStart { id, name, arguments } => {
                    if let Some(m) = self.convs[self.active_conv].messages.iter_mut().rev().find(|m| m.role == "assistant" && m.streaming) {
                        m.tool_calls.push(ToolCall { id, name, arguments, running: true, ..Default::default() });
                    }
                }
                ChatEvent::ToolResult { id, name, ok, output, elapsed_ms } => {
                    let mut found = false;
                    for m in self.convs[self.active_conv].messages.iter_mut().rev() {
                        if m.role == "assistant" {
                            if let Some(tc) = m.tool_calls.iter_mut().rev().find(|t| t.id == id) {
                                tc.running = false;
                                tc.ok = ok;
                                tc.result = output.clone();
                                tc.elapsed_ms = elapsed_ms;
                                found = true;
                                break;
                            }
                        }
                    }
                    if !found {
                        if let Some(m) = self.convs[self.active_conv].messages.iter_mut().rev().find(|m| m.role == "assistant" && m.streaming) {
                            m.tool_calls.push(ToolCall { id, name, arguments: String::new(), running: false, ok, result: output, elapsed_ms, expanded: false });
                        }
                    }
                }
                ChatEvent::Ask(st) => {
                    self.chat_ask_custom.clear();
                    self.chat_ask = Some(st);
                }
                ChatEvent::Done(stats, msgs) => {
                    done_payload = Some((stats, msgs));
                }
            }
        }
        if let Some((stats, msgs)) = done_payload {
            self.chat_rx = None;
            self.chat_sending = false;
            self.chat_ask = None;
            self.replace_messages_from_api(&msgs);
            let reply_len = self.chat_reply_len;
            if !stats.error_text.is_empty() {
                let txt = format!("[错误] {}", stats.error_text);
                self.convs[self.active_conv].messages.push(ChatMessage { role: "notice".into(), content: txt, think_ms: -1, ..Default::default() });
                self.chat_status = "请求失败".into();
            } else if stats.cancelled {
                self.convs[self.active_conv].messages.push(ChatMessage { role: "notice".into(), content: "（已停止生成）".into(), think_ms: -1, ..Default::default() });
                self.chat_status = "已停止".into();
            } else if reply_len == 0 {
                self.convs[self.active_conv].messages.push(ChatMessage { role: "notice".into(), content: "（空回复）".into(), think_ms: -1, ..Default::default() });
                self.chat_status = "空回复".into();
            } else {
                self.chat_status = format!("完成：用时 {:.1} 秒，{} 字", stats.elapsed_ms as f64 / 1000.0, reply_len);
                self.apply_turn_stats(&stats, reply_len);
            }
            let (y, mo, d, h, mi, s) = local_now();
            let now = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+08:00", y, mo, d, h, mi, s);
            if let Some(c) = self.convs.get_mut(self.active_conv) {
                if !c.messages.is_empty() {
                    c.updated_at = now;
                }
            }
            self.persist_chat();
            if !self.test_out.is_empty() {
                let out = std::mem::take(&mut self.test_out);
                let (y, mo, d, h, mi, _s) = local_now();
                let mut sb = format!("# Basalt 对话 {:04}-{:02}-{:02} {:02}:{:02}\n\n", y, mo, d, h, mi);
                if !self.chat_ui.system_prompt.trim().is_empty() {
                    sb.push_str("## 系统提示词\n\n");
                    sb.push_str(self.chat_ui.system_prompt.trim());
                    sb.push_str("\n\n");
                }
                if let Some(c) = self.convs.get(self.active_conv) {
                    for m in &c.messages {
                        if m.is_notice() {
                            continue;
                        }
                        if m.role == "user" {
                            sb.push_str("## 你\n\n");
                        } else if m.role == "tool" {
                            sb.push_str(&format!(
                                "### 工具结果（{}）\n\n",
                                if m.tool_name.is_empty() { "tool" } else { &m.tool_name }
                            ));
                        } else {
                            sb.push_str("## Basalt\n\n");
                        }
                        sb.push_str(&m.content);
                        sb.push_str("\n\n");
                    }
                }
                sb.push_str(&format!("\n[status] {}\n[stats] {}\n", self.chat_status, self.chat_turn_line));
                let _ = std::fs::write(&out, sb);
                self.test_png = Path::new(&out).with_extension("png").to_string_lossy().to_string();
            }
        } else if disconnected && self.chat_rx.is_some() {
            // 后台对话线程异常退出（panic / 通道断开）：收尾状态，避免界面永远停在“生成中”
            self.chat_rx = None;
            self.chat_sending = false;
            self.chat_ask = None;
            if let Some(c) = self.convs.get_mut(self.active_conv) {
                for m in c.messages.iter_mut() {
                    if m.streaming {
                        m.streaming = false;
                    }
                }
                c.messages.push(ChatMessage {
                    role: "notice".into(),
                    content: "[错误] 后台对话线程异常终止，请重试".into(),
                    think_ms: -1,
                    ..Default::default()
                });
            }
            self.chat_status = "请求失败".into();
            self.persist_chat();
        }
    }

    /// 引擎结束后按最终 API 消息重建本地消息列表（保留图片、工具卡片耗时/状态/展开态、思考内容与模式徽章）。
    fn replace_messages_from_api(&mut self, api_msgs: &[Value]) {
        if api_msgs.is_empty() {
            return;
        }
        let old_msgs = self.convs[self.active_conv].messages.clone();
        let mut old_user_images: HashMap<usize, Vec<String>> = HashMap::new();
        let mut old_assistants: Vec<ChatMessage> = Vec::new();
        let mut old_tool_meta: HashMap<String, ToolCall> = HashMap::new();
        let mut old_notices: Vec<ChatMessage> = Vec::new();
        let mut old_user_idx = 0usize;
        for om in old_msgs.iter() {
            if om.role.eq_ignore_ascii_case("user") {
                if !om.images.is_empty() {
                    old_user_images.insert(old_user_idx, om.images.clone());
                }
                old_user_idx += 1;
            } else if om.role.eq_ignore_ascii_case("assistant") {
                old_assistants.push(om.clone());
                for tc in &om.tool_calls {
                    if !tc.id.is_empty() && !old_tool_meta.contains_key(&tc.id) {
                        old_tool_meta.insert(tc.id.clone(), tc.clone());
                    }
                }
            } else if om.role.eq_ignore_ascii_case("notice") {
                old_notices.push(om.clone());
            }
        }
        let mut new_list: Vec<ChatMessage> = Vec::new();
        let mut user_idx = 0usize;
        let mut asst_idx = 0usize;
        for d in api_msgs {
            let Some(obj) = d.as_object() else { continue };
            let role = obj.get("role").and_then(|v| v.as_str()).unwrap_or("");
            let mut m: Option<ChatMessage> = None;
            if role == "user" {
                let mut content = String::new();
                let mut imgs: Vec<String> = Vec::new();
                match obj.get("content") {
                    Some(Value::String(s)) => content = s.clone(),
                    Some(Value::Array(parts)) => {
                        for p in parts {
                            let Some(pd) = p.as_object() else { continue };
                            match pd.get("type").and_then(|v| v.as_str()).unwrap_or("") {
                                "text" => {
                                    if let Some(t) = pd.get("text").and_then(|v| v.as_str()) {
                                        content.push_str(t);
                                    }
                                }
                                "image_url" => {
                                    if let Some(u) = pd.get("image_url").and_then(|v| v.get("url")).and_then(|v| v.as_str()) {
                                        if !u.trim().is_empty() {
                                            imgs.push(u.to_string());
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
                if imgs.is_empty() {
                    if let Some(old) = old_user_images.get(&user_idx) {
                        imgs = old.clone();
                    }
                }
                user_idx += 1;
                m = Some(ChatMessage { role: "user".into(), content, images: imgs, think_ms: -1, ..Default::default() });
            } else if role == "assistant" {
                let mut am = ChatMessage {
                    role: "assistant".into(),
                    content: obj.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    reasoning: obj.get("reasoning").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    think_ms: if obj.contains_key("thinkMs") { obj.get("thinkMs").and_then(|v| v.as_i64()).unwrap_or(-1) } else { -1 },
                    mode: obj.get("mode").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    ..Default::default()
                };
                let old_a = old_assistants.get(asst_idx).cloned();
                asst_idx += 1;
                if let Some(oa) = old_a {
                    if am.reasoning.is_empty() {
                        am.reasoning = oa.reasoning;
                    }
                    if am.think_ms < 0 {
                        am.think_ms = oa.think_ms;
                    }
                    if am.mode.is_empty() {
                        am.mode = oa.mode;
                    }
                }
                if let Some(Value::Array(tcs)) = obj.get("tool_calls") {
                    if !tcs.is_empty() {
                        for tco in tcs {
                            let Some(od) = tco.as_object() else { continue };
                            let Some(fn_obj) = od.get("function").and_then(|v| v.as_object()) else { continue };
                            let mut tc = ToolCall {
                                id: od.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                name: fn_obj.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                arguments: fn_obj.get("arguments").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                result: od.get("result").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                running: false,
                                ..Default::default()
                            };
                            if !tc.id.is_empty() {
                                if let Some(om) = old_tool_meta.get(&tc.id) {
                                    if tc.result.is_empty() {
                                        tc.result = om.result.clone();
                                    }
                                    tc.ok = om.ok;
                                    tc.elapsed_ms = om.elapsed_ms;
                                    tc.expanded = om.expanded;
                                }
                            }
                            if od.contains_key("ok") {
                                tc.ok = value_to_bool(od.get("ok"), tc.ok);
                            }
                            if od.contains_key("elapsedMs") {
                                tc.elapsed_ms = od.get("elapsedMs").and_then(|v| v.as_i64()).unwrap_or(tc.elapsed_ms);
                            }
                            if od.contains_key("expanded") {
                                tc.expanded = value_to_bool(od.get("expanded"), tc.expanded);
                            }
                            am.tool_calls.push(tc);
                        }
                    }
                }
                m = Some(am);
            } else if role == "tool" {
                m = Some(ChatMessage {
                    role: "tool".into(),
                    content: obj.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    tool_call_id: obj.get("tool_call_id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    tool_name: obj.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    think_ms: -1,
                    ..Default::default()
                });
            }
            if let Some(mm) = m {
                new_list.push(mm);
            }
        }
        if new_list.is_empty() {
            return;
        }
        // 用 tool 消息补全 ToolCalls 中缺少的执行结果/状态
        let tool_snapshot: Vec<(String, String)> = new_list
            .iter()
            .filter(|m| m.is_tool() && !m.tool_call_id.is_empty())
            .map(|m| (m.tool_call_id.clone(), m.content.clone()))
            .collect();
        for (tcid, tcontent) in tool_snapshot {
            'outer: for am in new_list.iter_mut() {
                if am.tool_calls.is_empty() {
                    continue;
                }
                for tc in am.tool_calls.iter_mut() {
                    if tc.id == tcid {
                        tc.running = false;
                        if tc.result.is_empty() {
                            tc.result = tcontent.clone();
                            if !tc.ok {
                                tc.ok = tool_output_ok(&tcontent);
                            }
                        }
                        break 'outer;
                    }
                }
            }
        }
        for n in old_notices {
            new_list.push(n);
        }
        self.convs[self.active_conv].messages = new_list;
    }

    /// 汇总最近一轮统计行与会话累计行（含引擎指标补充）。
    fn apply_turn_stats(&mut self, stats: &RunStats, reply_len: usize) {
        let mut has_usage = stats.has_usage;
        let mut usage_prompt = stats.usage_prompt;
        let mut usage_completion = stats.usage_completion;
        let mut first_ms: i64 = -1;
        let mut has_decode = false;
        let mut engine_decode = 0.0f64;
        let mut has_prefill = false;
        let mut engine_prefill = 0.0f64;
        let mut has_ttft = false;
        let mut engine_ttft_ms: i64 = 0;
        let mut has_draft = false;
        let mut draft_offered: i32 = 0;
        let mut draft_accepted: i32 = 0;
        let mut has_hit = false;
        let mut hit_rate = 0.0f64;
        let mut context_max: i64 = 0;

        let base = normalize_base(&self.chat_ui.url);
        if !base.is_empty() {
            let http = HttpConfig { github_proxy: String::new(), proxy_url: String::new(), use_system_proxy: false, timeout_sec: 2 };
            let snap = fetch_metrics(&base, &http, 2);
            if snap.online {
                context_max = snap.max_context;
                if snap.has_last_request {
                    if snap.last_decode_tok_s > 0.0 {
                        engine_decode = snap.last_decode_tok_s;
                        has_decode = true;
                    }
                    if snap.last_prompt_tokens > 0 && snap.last_prompt_ms > 0.0 {
                        engine_prefill = snap.last_prompt_tokens as f64 / (snap.last_prompt_ms / 1000.0);
                        has_prefill = true;
                    }
                    if snap.last_ttft_s > 0.0 {
                        engine_ttft_ms = (snap.last_ttft_s * 1000.0).round() as i64;
                        has_ttft = true;
                    }
                    if snap.last_draft_offered > 0 {
                        draft_offered = snap.last_draft_offered;
                        draft_accepted = snap.last_draft_accepted;
                        has_draft = true;
                    }
                    if snap.last_hit_rate > 0.0 {
                        hit_rate = snap.last_hit_rate;
                        has_hit = true;
                    }
                    if !has_usage && (snap.last_prompt_tokens > 0 || snap.last_output_tokens > 0) {
                        usage_prompt = snap.last_prompt_tokens as i64;
                        usage_completion = snap.last_output_tokens as i64;
                        has_usage = true;
                    }
                }
            }
        }

        if has_ttft {
            first_ms = engine_ttft_ms;
        }
        if first_ms < 0 && stats.first_token_ms >= 0 {
            first_ms = stats.first_token_ms;
        }
        if first_ms < 0 && stats.elapsed_ms > 0 && reply_len > 0 {
            first_ms = stats.elapsed_ms as i64;
        }

        let mut parts: Vec<String> = Vec::new();
        if first_ms >= 0 {
            parts.push(format!("首字 {} ms", first_ms));
        }
        if has_decode {
            parts.push(format!("解码 {:.1} tok/s", engine_decode));
        }
        if has_prefill {
            parts.push(format!("预填充 {:.1} tok/s", engine_prefill));
        }
        if has_draft {
            let mut draft = format!("草稿 {}/{}", draft_accepted, draft_offered);
            if draft_offered > 0 {
                draft.push_str(&format!(" ({:.0}%)", 100.0 * draft_accepted as f64 / draft_offered as f64));
            }
            parts.push(draft);
        }
        if has_usage {
            parts.push(format!("输入 {} · 输出 {} token", usage_prompt, usage_completion));
        }
        if has_hit {
            parts.push(format!("前缀命中 {:.0}%", hit_rate * 100.0));
        }
        if stats.iterations > 1 {
            parts.push(format!("工具轮次 {}", stats.iterations));
        }
        if stats.elapsed_ms > 0 {
            parts.push(format!("总耗时 {:.2} s", stats.elapsed_ms as f64 / 1000.0));
        }
        if context_max > 0 && has_usage {
            parts.push(format!(
                "上下文 {} / {}",
                fmt_thousands(usage_prompt + usage_completion),
                fmt_thousands(context_max)
            ));
        }
        self.chat_turn_line = if parts.is_empty() {
            "最近一轮：无吞吐数据".to_string()
        } else {
            format!("最近一轮：{}", parts.join(" · "))
        };

        self.chat_turns += 1;
        if first_ms >= 0 {
            self.chat_first_sum += first_ms;
            self.chat_first_count += 1;
        }
        if has_decode && engine_decode > 0.0 {
            self.chat_sum_decode += engine_decode;
            self.chat_decode_count += 1;
        }
        if has_prefill && engine_prefill > 0.0 {
            self.chat_sum_prefill += engine_prefill;
            self.chat_prefill_count += 1;
        }
        if has_usage && usage_completion > 0 {
            self.chat_out_sum += usage_completion;
        }
        let mut sess: Vec<String> = vec![format!("{} 轮", self.chat_turns)];
        if self.chat_first_count > 0 {
            sess.push(format!("平均首字 {} ms", self.chat_first_sum / self.chat_first_count as i64));
        }
        if self.chat_decode_count > 0 {
            sess.push(format!("平均解码 {:.1} tok/s", self.chat_sum_decode / self.chat_decode_count as f64));
        }
        if self.chat_prefill_count > 0 {
            sess.push(format!("平均预填充 {:.1} tok/s", self.chat_sum_prefill / self.chat_prefill_count as f64));
        }
        if self.chat_out_sum > 0 {
            sess.push(format!("累计输出 {} token", fmt_thousands(self.chat_out_sum)));
        }
        self.chat_session_line = format!("会话：{}", sess.join(" · "));
    }
}

pub fn value_to_bool(v: Option<&Value>, fallback: bool) -> bool {
    match v {
        None | Some(Value::Null) => fallback,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => match s.trim().to_lowercase().as_str() {
            "true" | "1" | "yes" => true,
            "false" | "0" | "no" => false,
            _ => fallback,
        },
        Some(other) => other.as_f64().map(|f| f != 0.0).unwrap_or(fallback),
    }
}

pub fn tool_output_ok(content: &str) -> bool {
    if content.is_empty() {
        return false;
    }
    let t = content.trim_start();
    if t.starts_with("错误")
        || t.starts_with("读取失败")
        || t.starts_with("写入失败")
        || t.starts_with("参数不是合法")
        || t.starts_with("未知工具")
        || t.starts_with("无法启动")
    {
        return false;
    }
    if let Some(rest) = t.strip_prefix("[exit ") {
        if let Some(end) = rest.find(']') {
            return rest[..end].trim() == "0";
        }
    }
    true
}

pub fn fmt_thousands(n: i64) -> String {
    let neg = n < 0;
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if neg {
        format!("-{}", out)
    } else {
        out
    }
}

pub fn find_pid_on_port(port: i32) -> i32 {
    let (code, output) = run_capture("netstat.exe", &["-ano", "-p", "TCP"], "", 3000);
    if code != 0 && output.is_empty() {
        return 0;
    }
    let needle = format!(":{} ", port);
    for raw in output.lines() {
        let line = raw.trim();
        if !line.to_uppercase().starts_with("TCP") || !line.contains(&needle) || !line.to_uppercase().contains("LISTENING") {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if let Some(last) = parts.last() {
            if let Ok(pid) = last.parse::<i32>() {
                return pid;
            }
        }
    }
    0
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

// ---------------- 一键安装流程 ----------------

fn install_flow(settings: AppSettings, tx: Sender<InstMsg>, cancel: Arc<AtomicBool>) -> Result<(), String> {
    let step = |name: &str, state: &str, detail: &str| {
        let _ = tx.send(InstMsg::Step(name.to_string(), state.to_string(), detail.to_string()));
    };
    let log = |line: &str| {
        let _ = tx.send(InstMsg::Log(line.to_string()));
    };
    let prog = |text: &str, pct: i32| {
        let _ = tx.send(InstMsg::Progress(text.to_string(), pct));
    };
    let ensure = |p: &str| {
        let _ = std::fs::create_dir_all(p);
    };
    ensure(&settings.root_dir);
    ensure(&settings.engine_dir);
    let downloads = format!("{}\\downloads", settings.root_dir);
    ensure(&downloads);
    let http = settings.http();

    step("获取 Basalt 最新发布信息", "进行中", "");
    let release = latest_release(&http, false).map_err(|_| "无法读取 GitHub Release，请检查网络或在设置中配置代理".to_string())?;
    let tag = release.get("tag_name").and_then(|v| v.as_str()).unwrap_or(FALLBACK_BASALT_VERSION).to_string();
    let asset = find_asset(&release, "-windows-x64.zip").ok_or_else(|| format!("发布 {} 中找不到 windows-x64.zip", tag))?;
    let asset_name = asset.get("name").and_then(|v| v.as_str()).unwrap_or(&format!("basalt-{}-windows-x64.zip", tag)).to_string();
    let asset_size = asset.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
    let asset_url = asset.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let browser_url = asset.get("browser_download_url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    step("获取 Basalt 最新发布信息", "完成", &format!("{} / {}", tag, asset_name));

    let zip_path = format!("{}\\{}", downloads, asset_name);
    let exists_ok = std::fs::metadata(&zip_path).map(|m| asset_size > 0 && m.len() == asset_size).unwrap_or(false);
    if !exists_ok {
        step("下载 Basalt 引擎", "进行中", &asset_name);
        let proxy = if settings.github_proxy.trim().is_empty() { GITHUB_PROXY_FALLBACK.to_string() } else { settings.github_proxy.clone() };
        let url = if !browser_url.is_empty() { format!("{}/{}", proxy.trim_end_matches('/'), browser_url) } else { asset_url.clone() };
        let accept = if !browser_url.is_empty() { "*/*" } else { "application/octet-stream" };
        prog(&format!("下载 {}", asset_name), 0);
        let mut progress = |got: u64, total: u64, bps: f64| {
            let pct = if total > 0 { (got * 100 / total) as i32 } else { 0 };
            let text = format!(
                "{} / {}　{}",
                human_size(got as i64),
                human_size(total as i64),
                human_speed(bps)
            );
            let _ = tx.send(InstMsg::Progress(text, pct.min(100)));
        };
        download(&url, Path::new(&zip_path), asset_size, accept, &http, &mut progress, &cancel)?;
        let size = std::fs::metadata(&zip_path).map(|m| m.len()).unwrap_or(0);
        step("下载 Basalt 引擎", "完成", &human_size(size as i64));
    } else {
        step("下载 Basalt 引擎", "跳过", &format!("已存在 {}", human_size(asset_size as i64)));
    }
    let digest = asset.get("digest").and_then(|v| v.as_str()).unwrap_or("");
    if let Some(hash) = digest.strip_prefix("sha256:") {
        step("校验引擎 SHA-256", "进行中", "");
        let actual = sha256_file(&zip_path)?;
        if !actual.eq_ignore_ascii_case(hash) {
            return Err("引擎 SHA-256 不匹配，下载文件可能损坏或被篡改".into());
        }
        step("校验引擎 SHA-256", "完成", &format!("{}…", &actual[..16.min(actual.len())]));
    } else {
        step("校验引擎 SHA-256", "跳过", "发布未提供 digest");
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("下载已取消".into());
    }
    step("解压引擎", "进行中", "");
    let staging = format!("{}\\extract-{}", downloads, tag);
    let _ = std::fs::remove_dir_all(&staging);
    ensure(&staging);
    let tar = std::env::var("SystemRoot").map(|s| format!("{}\\System32\\tar.exe", s)).unwrap_or_else(|_| "tar.exe".into());
    let tar = if Path::new(&tar).is_file() { tar } else { "tar.exe".into() };
    let (code, out) = run_capture(&tar, &["-xf", &zip_path, "-C", &staging], "", 300_000);
    if code != 0 {
        return Err(format!("解压失败：{}", out));
    }
    let engine_root = find_engine_root(Path::new(&staging)).ok_or("压缩包中找不到 bin\\basalt.exe")?;
    let target_dir = target_dir_for_tag(&settings.root_dir, &tag);
    if !Path::new(&format!("{}\\bin\\basalt.exe", target_dir)).is_file() {
        copy_dir_all(&engine_root, Path::new(&target_dir)).map_err(|e| e.to_string())?;
    }
    let mut new_settings = settings.clone();
    new_settings.engine_dir = target_dir.clone();
    {
        let mut store = Store::load();
        new_settings.save(&mut store);
        let _ = store.save();
    }
    step("解压引擎", "完成", &target_dir);

    // uv
    let mut uv = find_uv();
    if uv.is_empty() {
        step("安装 uv", "进行中", "");
        uv = install_uv(&downloads, &http, &settings.root_dir, &tx, &cancel)?;
        step("安装 uv", "完成", &uv);
    } else {
        step("安装 uv", "跳过", &uv);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消".into());
    }
    step("创建 Python 3.12 环境并安装依赖", "进行中", "");
    let run_stream = |args: &[&str], timeout_ms: u64| -> (i32, bool) {
        let mut cmd = Command::new(&uv);
        cmd.args(args).current_dir(&new_settings.engine_dir).env("UV_PYTHON_PREFERENCE", "only-managed");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let Ok(mut child) = cmd.spawn() else { return (-1, false) };
        let out = child.stdout.take();
        let err = child.stderr.take();
        let tx1 = tx.clone();
        let t1 = std::thread::spawn(move || {
            if let Some(o) = out {
                for l in BufReader::new(o).lines().map_while(|x| x.ok()) {
                    let _ = tx1.send(InstMsg::Log(l));
                }
            }
        });
        let tx2 = tx.clone();
        let t2 = std::thread::spawn(move || {
            if let Some(e) = err {
                for l in BufReader::new(e).lines().map_while(|x| x.ok()) {
                    let _ = tx2.send(InstMsg::Log(l));
                }
            }
        });
        let start = Instant::now();
        let mut timed_out = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) => {
                    if cancel.load(Ordering::Relaxed) || start.elapsed().as_millis() as u64 > timeout_ms {
                        timed_out = true;
                        kill_tree(child.id());
                        let _ = child.wait();
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(_) => break None,
            }
        };
        let _ = t1.join();
        let _ = t2.join();
        (status.and_then(|s| s.code()).unwrap_or(-1), !timed_out)
    };
    let (mut code, ok) = run_stream(&["sync", "--python", "3.12"], 1_800_000);
    if !ok || !Path::new(&new_settings.venv_python()).is_file() {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        log(&format!("uv sync 未成功（代码 {}），尝试直接创建 .venv…", code));
        let _ = run_stream(&["venv", ".venv", "--python", "3.12"], 600_000);
        let py = new_settings.venv_python();
        let _ = run_stream(&["pip", "install", "--python", &py, "-r", "requirements.txt"], 1_800_000);
        code = 0;
        let _ = code;
    }
    if !Path::new(&new_settings.venv_python()).is_file() {
        return Err("未能创建 .venv，请查看日志".into());
    }
    step("创建 Python 3.12 环境并安装依赖", "完成", &new_settings.venv_python());

    if find_cublas_dir(&new_settings.root_dir).is_empty() {
        step("安装 CUDA 13 cuBLAS 运行库", "进行中", "");
        let py = new_settings.venv_python();
        let _ = run_stream(&["pip", "install", "--python", &py, "nvidia-cublas-cu13", "nvidia-cuda-runtime-cu13"], 1_800_000);
        let site = format!("{}\\.venv\\Lib\\site-packages", new_settings.engine_dir);
        let dest = format!("{}\\cuda\\bin\\x64", new_settings.root_dir);
        ensure(&dest);
        if Path::new(&site).is_dir() {
            let mut copy_err = String::new();
            if let Ok(rd) = std::fs::read_dir(&site) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        if let Err(er) = copy_cuda_dlls(&p, &dest) {
                            copy_err = er;
                            break;
                        }
                    }
                }
            }
            if copy_err.is_empty() {
                log(&format!("cuBLAS/CUDA 运行库已复制到 {}", dest));
            } else {
                log(&format!("复制 cuBLAS 失败：{}", copy_err));
            }
        }
        if find_cublas_dir(&new_settings.root_dir).is_empty() {
            step("安装 CUDA 13 cuBLAS 运行库", "警告", "未能自动安装，请手动安装 CUDA 13 运行库");
        } else {
            step("安装 CUDA 13 cuBLAS 运行库", "完成", &find_cublas_dir(&new_settings.root_dir));
        }
    } else {
        step("安装 CUDA 13 cuBLAS 运行库", "跳过", &find_cublas_dir(&new_settings.root_dir));
    }
    if !has_vc_runtime() {
        step("安装 VC++ 2015-2022 运行库", "进行中", "");
        let exe = format!("{}\\vc_redist.x64.exe", downloads);
        if !Path::new(&exe).is_file() {
            let mut noop = |_g: u64, _t: u64, _b: f64| {};
            if let Err(e) = download(
                "https://aka.ms/vs/17/release/vc_redist.x64.exe",
                Path::new(&exe),
                0,
                "*/*",
                &http,
                &mut noop,
                &cancel,
            ) {
                log(&format!("下载 VC++ 运行库失败：{}", e));
            }
        }
        if Path::new(&exe).is_file() {
            let (rc, out) = run_capture(&exe, &["/install", "/quiet", "/norestart"], "", 300_000);
            log(&format!("VC++ 安装程序退出代码 {} {}", rc, out.trim()));
            if rc == 0 || rc == 3010 || has_vc_runtime() {
                step("安装 VC++ 2015-2022 运行库", "完成", "已运行安装程序");
            } else {
                step("安装 VC++ 2015-2022 运行库", "警告", "自动安装未完成，请手动运行 vc_redist.x64.exe");
            }
        } else {
            step("安装 VC++ 2015-2022 运行库", "警告", "自动安装未完成，请手动运行 vc_redist.x64.exe");
        }
    } else {
        step("安装 VC++ 2015-2022 运行库", "跳过", "已安装");
    }
    if !Path::new(&new_settings.engine_exe()).is_file() {
        return Err(format!("安装完成后仍未找到 {}", new_settings.engine_exe()));
    }
    prog("安装完成。现在可以在「模型下载」页下载模型，或先用 Mock 测试验证服务器。", 100);
    log(&format!("=== 安装完成：{}", new_settings.engine_exe()));
    Ok(())
}

fn copy_cuda_dlls(dir: &Path, dest: &str) -> Result<(), String> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if let Some(name) = p.file_name().map(|s| s.to_string_lossy().to_lowercase()) {
                    let hit = (name.starts_with("cublas") && name.ends_with(".dll"))
                        || (name.starts_with("cudart64_") && name.ends_with(".dll"))
                        || (name.starts_with("nvrtc64_") && name.ends_with(".dll"))
                        || (name.starts_with("nvjitlink_") && name.ends_with(".dll"));
                    if hit {
                        let to = Path::new(dest).join(p.file_name().unwrap());
                        std::fs::copy(&p, to).map_err(|e| e.to_string())?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn install_uv(downloads: &str, http: &HttpConfig, root_dir: &str, tx: &Sender<InstMsg>, cancel: &Arc<AtomicBool>) -> Result<String, String> {
    let release = http_get_json(&format!("{}/repos/astral-sh/uv/releases/latest", GITHUB_API), http, 30).map_err(|e| format!("无法读取 uv 发布信息：{}", e))?;
    let asset = find_asset(&release, "uv-x86_64-pc-windows-msvc.zip").ok_or("找不到 uv Windows x64 压缩包")?;
    let name = asset.get("name").and_then(|v| v.as_str()).unwrap_or("uv.zip").to_string();
    let size = asset.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
    let zip = format!("{}\\{}", downloads, name);
    let ok = std::fs::metadata(&zip).map(|m| size > 0 && m.len() == size).unwrap_or(false);
    if !ok {
        let browser = asset.get("browser_download_url").and_then(|v| v.as_str()).unwrap_or("");
        let api = asset.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let proxy = if http.github_proxy.trim().is_empty() { GITHUB_PROXY_FALLBACK } else { http.github_proxy.trim() };
        let url = if !browser.is_empty() { format!("{}/{}", proxy.trim_end_matches('/'), browser) } else { api.to_string() };
        let tx2 = tx.clone();
        let mut progress = move |got: u64, total: u64, bps: f64| {
            let pct = if total > 0 { (got * 100 / total) as i32 } else { 0 };
            let _ = tx2.send(InstMsg::Progress(format!("下载 {}  {}", name, human_speed(bps)), pct.min(10)));
        };
        download(&url, Path::new(&zip), size, "application/octet-stream", http, &mut progress, cancel)?;
    }
    let tools = format!("{}\\tools\\uv", root_dir);
    let _ = std::fs::remove_dir_all(&tools);
    let _ = std::fs::create_dir_all(&tools);
    let tar = std::env::var("SystemRoot").map(|s| format!("{}\\System32\\tar.exe", s)).unwrap_or_else(|_| "tar.exe".into());
    let tar = if Path::new(&tar).is_file() { tar } else { "tar.exe".into() };
    let (_, _) = run_capture(&tar, &["-xf", &zip, "-C", &tools], "", 120_000);
    let mut stack = vec![std::path::PathBuf::from(&tools)];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case("uv.exe")).unwrap_or(false) {
                    return Ok(p.to_string_lossy().to_string());
                }
            }
        }
    }
    Err("解压后找不到 uv.exe".into())
}

fn sha256_file(path: &str) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{:02x}", b)).collect())
}

fn scan_basalt_dir(dir: &str, paths: &mut Vec<(String, bool)>) {
    if dir.trim().is_empty() || !Path::new(dir).is_dir() {
        return;
    }
    let mut stack = vec![Path::new(dir).to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .extension()
                .map(|x| x.to_string_lossy().eq_ignore_ascii_case("basalt"))
                .unwrap_or(false)
            {
                let n = norm_path(&p.to_string_lossy());
                if n.is_empty() {
                    continue;
                }
                if paths.iter().any(|(q, _)| same_path(q, &n)) {
                    continue;
                }
                paths.push((n, false));
            }
        }
    }
}

pub fn fmt_local_time(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + 8 * 3600;
    let (y, mo, d, h, mi, _s) = crate::selfcheck::civil_from_unix(secs);
    format!("{:04}-{:02}-{:02} {:02}:{:02}", y, mo, d, h, mi)
}

/// 线程安全的日志写入：与 VB App.Log 一致，写入程序目录 logs\launcher-yyyyMMdd.log。
pub fn log_line(msg: &str) {
    let (y, mo, d, h, mi, se) = local_now();
    let dir = config_dir().join("logs");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("launcher-{:04}{:02}{:02}.log", y, mo, d));
    let line = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}  {}\r\n", y, mo, d, h, mi, se, msg);
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

impl eframe::App for BasaltApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // 记录主窗口句柄，供 WebUI 内嵌的 miniblink 子窗口使用
        if self.webui_hwnd == 0 {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = frame.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    self.webui_hwnd = w.hwnd.get() as isize;
                    crate::miniblink::set_wake({
                        let c = ctx.clone();
                        move || c.request_repaint()
                    });
                    crate::smart::set_wake({
                        let c = ctx.clone();
                        move || c.request_repaint()
                    });
                    crate::tray::set_wake({
                        let c = ctx.clone();
                        move || c.request_repaint()
                    });
                }
            }
        }
        // 托盘：点击图标显示主窗口 / 菜单退出
        if crate::tray::take_show() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.tray_hidden = false;
            ctx.request_repaint();
        }
        if crate::tray::take_quit() {
            self.allow_close = true;
            self.hard_exit();
        }
        // uitest：接收上一帧请求的截图，保存后切换到下一个页面
        if !self.ui_test_dir.is_empty() {
            let shots: Vec<std::sync::Arc<egui::ColorImage>> = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Screenshot { image, .. } => Some(image.clone()),
                        _ => None,
                    })
                    .collect()
            });
            if let Some(img) = shots.last() {
                let [w, h] = img.size;
                if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, img.as_raw().to_vec()) {
                    let _ = buf.save(Path::new(&self.ui_test_dir).join(format!("page_{}.png", self.ui_test_page)));
                }
                if self.ui_test_page + 1 < 10 {
                    self.ui_test_page += 1;
                    self.page = page_at(self.ui_test_page);
                    self.ui_test_ticks = 0;
                    self.ui_test_shot = false;
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        // mdtest：接收截图保存 md.png 后关闭
        if !self.md_test_dir.is_empty() {
            let shots: Vec<std::sync::Arc<egui::ColorImage>> = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Screenshot { image, .. } => Some(image.clone()),
                        _ => None,
                    })
                    .collect()
            });
            if let Some(img) = shots.last() {
                let [w, h] = img.size;
                if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, img.as_raw().to_vec()) {
                    let _ = buf.save(Path::new(&self.md_test_dir).join("md.png"));
                }
                if self.md_test_hold > 0.0 {
                    if self.md_test_started.is_none() {
                        self.md_test_started = Some(Instant::now());
                    }
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        self.poll_backgrounds();
        if !self.webui_test_dir.is_empty() {
            if self.webui_test_started.is_none() {
                self.webui_test_started = Some(Instant::now());
                self.page = Page::WebUi;
            }
            ctx.request_repaint_after(Duration::from_millis(16));
            if let Some(t) = self.webui_test_started {
                // 脚本化“复制”测试：点击聚焦 → 拖选 → mbEditorCopy / Ctrl+C，定位挂起点
                let el = t.elapsed().as_secs_f64();
                let logp = Path::new(&self.webui_test_dir).join("steps.txt");
                let mut log = |msg: &str| {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&logp) {
                        let _ = writeln!(f, "{:.2} {}", el, msg);
                    }
                };
                let ready = self.webui_view != 0 && self.webui_tex.is_some();
                if self.webui_test_step == 0 && ready && el >= 1.0 {
                    self.webui_test_step = 1;
                    log("click begin");
                    crate::miniblink::set_focus(self.webui_view);
                    crate::miniblink::fire_mouse(self.webui_view, crate::miniblink::WM_MOUSEMOVE, 420, 300, 0);
                    crate::miniblink::fire_mouse(self.webui_view, crate::miniblink::WM_LBUTTONDOWN, 420, 300, crate::miniblink::MB_LBUTTON);
                    crate::miniblink::fire_mouse(self.webui_view, crate::miniblink::WM_LBUTTONUP, 420, 300, 0);
                    log("click done");
                } else if self.webui_test_step == 1 && ready && el >= 1.4 {
                    self.webui_test_step = 2;
                    log("drag begin");
                    crate::miniblink::fire_mouse(self.webui_view, crate::miniblink::WM_LBUTTONDOWN, 420, 300, crate::miniblink::MB_LBUTTON);
                    for i in 1..=14 {
                        let x = 420 + i * 20;
                        crate::miniblink::fire_mouse(self.webui_view, crate::miniblink::WM_MOUSEMOVE, x, 300, crate::miniblink::MB_LBUTTON);
                    }
                    crate::miniblink::fire_mouse(self.webui_view, crate::miniblink::WM_LBUTTONUP, 700, 300, 0);
                    log("drag done");
                } else if self.webui_test_step == 2 && ready && el >= 1.8 {
                    self.webui_test_step = 3;
                    log("editor_copy begin");
                    crate::miniblink::editor_copy(self.webui_view);
                    log("editor_copy done");
                } else if self.webui_test_step == 3 && ready && el >= 2.2 {
                    self.webui_test_step = 4;
                    log("ctrl+a begin");
                    let _ = crate::miniblink::fire_key_down(self.webui_view, 0x11, 0, false);
                    let _ = crate::miniblink::fire_key_down(self.webui_view, 0x41, 0, false);
                    let _ = crate::miniblink::fire_key_up(self.webui_view, 0x41, 0, false);
                    let _ = crate::miniblink::fire_key_up(self.webui_view, 0x11, 0, false);
                    log("ctrl+a done");
                } else if self.webui_test_step == 4 && ready && el >= 2.6 {
                    self.webui_test_step = 5;
                    log("fire ctrl+c begin");
                    let _ = crate::miniblink::fire_key_down(self.webui_view, 0x11, 0, false);
                    let _ = crate::miniblink::fire_key_down(self.webui_view, 0x43, 0, false);
                    let _ = crate::miniblink::fire_key_up(self.webui_view, 0x43, 0, false);
                    let _ = crate::miniblink::fire_key_up(self.webui_view, 0x11, 0, false);
                    log("fire ctrl+c done");
                } else if self.webui_test_step == 5 && ready && el >= 3.0 {
                    self.webui_test_step = 6;
                    log("idle tick");
                }
                if t.elapsed().as_secs_f64() >= self.webui_test_secs && self.test_png.is_empty() && !self.webui_test_done {
                    let dir = self.webui_test_dir.clone();
                    let info = format!(
                        "fail={}\nstatus={}\nonline={:?}\nview={}\ntex={}\nframe={:?}\nload_url={}\npump_count={}\npump_avg_ms={:.3}\n",
                        self.webui_fail,
                        self.webui_status,
                        self.webui_service_up,
                        self.webui_view,
                        self.webui_tex.is_some(),
                        crate::miniblink::frame_size(),
                        self.webui_load_url,
                        self.webui_pump_count,
                        if self.webui_pump_count > 0 { self.webui_pump_ms / self.webui_pump_count as f64 } else { 0.0 }
                    );
                    let _ = std::fs::write(Path::new(&dir).join("webui_test.txt"), info);
                    self.webui_test_done = true;
                    self.test_png = Path::new(&dir).join("webui.png").to_string_lossy().to_string();
                }
            }
        }
        if !self.smart_test_dir.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
            if let Some(t0) = self.smart_test_started {
                let el = t0.elapsed().as_secs_f64();
                let st = crate::smart::state();
                if st != self.smart_test_last_state {
                    self.smart_test_last_state = st;
                    let name = match st {
                        0 => "OFF",
                        1 => "STARTING",
                        2 => "RUNNING",
                        3 => "SLEEPING",
                        _ => "?",
                    };
                    self.smart_test_log.push(format!("{:.2} state={}", el, name));
                }
                let step_el = self.smart_test_step_t.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
                // 诊断：每帧把当前进度写入结果文件，便于超时/卡住时定位
                let _ = std::fs::write(
                    Path::new(&self.smart_test_dir).join("smart_test.txt"),
                    format!(
                        "step={}\nstate={}\nelapsed={:.2}\n--- timeline ---\n{}\n",
                        self.smart_test_step,
                        st,
                        el,
                        self.smart_test_log.join("\n")
                    ),
                );
                if el > 70.0 && self.smart_test_step != 8 && self.smart_test_step != 90 {
                    self.smart_test_log.push(format!("{:.2} FAIL: overall timeout at step {}", el, self.smart_test_step));
                    self.smart_test_step = 90;
                }
                let http = self.http();
                let port = self.smart_test_port;
                match self.smart_test_step {
                    0 => {
                        if st == crate::smart::STATE_RUNNING {
                            self.smart_test_log.push(format!("{:.2} running", el));
                            self.smart_test_step = 1;
                            self.smart_test_step_t = Some(Instant::now());
                        } else if el > 20.0 {
                            self.smart_test_log.push(format!("{:.2} FAIL: not running (state={})", el, st));
                            self.smart_test_step = 90;
                            self.smart_test_step_t = Some(Instant::now());
                        }
                    }
                    1 => {
                        if step_el >= 1.2 {
                            let internal = crate::smart::engine_port();
                            let r1 = http_get(&format!("http://{}:{}/health", LOOPBACK_HOST, internal), &http, 2);
                            let r2 = http_get(&format!("http://{}:{}/health", LOOPBACK_HOST, port), &http, 3);
                            self.smart_test_log.push(format!(
                                "{:.2} probe internal({})={:?} user({})={:?}",
                                el,
                                internal,
                                r1.is_ok(),
                                port,
                                r2.is_ok()
                            ));
                            self.smart_test_step = 2;
                            self.smart_test_step_t = Some(Instant::now());
                        }
                    }
                    2 => {
                        if st == crate::smart::STATE_SLEEPING {
                            self.smart_test_log.push(format!("{:.2} sleeping after {:.2}s idle", el, step_el));
                            self.smart_test_step = 3;
                            self.smart_test_step_t = Some(Instant::now());
                        } else if step_el > (self.smart_test_sleep_secs as f64) + 15.0 {
                            self.smart_test_log.push(format!("{:.2} FAIL: not sleeping (state={})", el, st));
                            self.smart_test_step = 90;
                            self.smart_test_step_t = Some(Instant::now());
                        }
                    }
                    3 => {
                        if step_el >= 0.8 {
                            let internal = crate::smart::engine_port();
                            let r1 = http_get(&format!("http://{}:{}/health", LOOPBACK_HOST, internal), &http, 1);
                            self.smart_test_log.push(format!(
                                "{:.2} sleeping probe internal({})={:?} (expect false)",
                                el,
                                internal,
                                r1.is_ok()
                            ));
                            self.smart_test_step = 4;
                            self.smart_test_step_t = Some(Instant::now());
                        }
                    }
                    4 => {
                        if step_el >= 0.2 {
                            let t1 = Instant::now();
                            let r = http_get(&format!("http://{}:{}/health", LOOPBACK_HOST, port), &http, 12);
                            let st2 = crate::smart::state();
                            self.smart_test_log.push(format!(
                                "{:.2} wake request -> ok={} elapsed={:.2}s state_after={}",
                                el,
                                r.is_ok(),
                                t1.elapsed().as_secs_f64(),
                                st2
                            ));
                            if let Ok(body) = &r {
                                self.smart_test_log.push(format!("wake body={}", body.trim()));
                            }
                            self.smart_test_step = 5;
                            self.smart_test_step_t = Some(Instant::now());
                        }
                    }
                    5 => {
                        if st == crate::smart::STATE_RUNNING && step_el >= 0.5 {
                            let r = http_get(&format!("http://{}:{}/", LOOPBACK_HOST, port), &http, 3);
                            self.smart_test_log.push(format!("{:.2} after wake user(/)={:?}", el, r.is_ok()));
                            self.smart_test_step = 6;
                            self.smart_test_step_t = Some(Instant::now());
                        } else if step_el > 20.0 {
                            self.smart_test_log.push(format!("{:.2} FAIL: not running after wake (state={})", el, st));
                            self.smart_test_step = 90;
                            self.smart_test_step_t = Some(Instant::now());
                        }
                    }
                    6 => {
                        if step_el >= 0.5 {
                            self.stop_server();
                            self.smart_test_step = 7;
                            self.smart_test_step_t = Some(Instant::now());
                        }
                    }
                    7 => {
                        if st == crate::smart::STATE_OFF && step_el >= 0.6 {
                            self.smart_test_log.push(format!("{:.2} stopped state=OFF", el));
                            self.smart_test_step = 8;
                        } else if step_el > 10.0 {
                            self.smart_test_log.push(format!("{:.2} FAIL: not stopped (state={})", el, st));
                            self.smart_test_step = 90;
                        }
                    }
                    8 | 90 => {
                        let dir = self.smart_test_dir.clone();
                        let mut sb = String::new();
                        sb.push_str(&format!("sleep_secs={}\nport={}\n", self.smart_test_sleep_secs, port));
                        sb.push_str(&format!("result={}\n", if self.smart_test_step == 8 { "PASS" } else { "FAIL" }));
                        sb.push_str("--- timeline ---\n");
                        for l in &self.smart_test_log {
                            sb.push_str(l);
                            sb.push('\n');
                        }
                        sb.push_str("--- log ---\n");
                        sb.push_str(&self.log_text());
                        let _ = std::fs::write(Path::new(&dir).join("smart_test.txt"), sb);
                        self.smart_test_dir.clear();
                        self.allow_close = true;
                        self.hard_exit();
                    }
                    _ => {}
                }
            }
        }
        if !self.runmock_dir.is_empty() && self.test_png.is_empty() {
            if let Some(t) = self.runmock_started {
                if t.elapsed().as_secs() >= 14 {
                    let dir = self.runmock_dir.clone();
                    self.runmock_started = None;
                    let port = self.runmock_port;
                    let mut sb = String::new();
                    sb.push_str(&format!("port={}\n", port));
                    sb.push_str(&format!("running={}\n", self.running));
                    let http = self.http();
                    match http_get(&format!("http://{}:{}/health", LOOPBACK_HOST, port), &http, 5) {
                        Ok(h) => sb.push_str(&format!("health={}\n", h)),
                        Err(e) => sb.push_str(&format!("health-error={}\n", e)),
                    }
                    sb.push_str("--- log ---\n");
                    sb.push_str(&self.log_text());
                    let _ = std::fs::write(Path::new(&dir).join("runmock.txt"), sb);
                    self.test_png = Path::new(&dir).join("runmock.png").to_string_lossy().to_string();
                } else {
                    ctx.request_repaint_after(Duration::from_millis(500));
                }
            }
        }
        if !self.test_png.is_empty() {
            if !self.shot_requested {
                self.shot_requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
                ctx.request_repaint();
            } else {
                let shots: Vec<std::sync::Arc<egui::ColorImage>> = ctx.input(|i| {
                    i.events
                        .iter()
                        .filter_map(|e| match e {
                            egui::Event::Screenshot { image, .. } => Some(image.clone()),
                            _ => None,
                        })
                        .collect()
                });
                if let Some(img) = shots.last() {
                    let [w, h] = img.size;
                    if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, img.as_raw().to_vec()) {
                        let target = std::mem::take(&mut self.test_png);
                        let _ = buf.save(&target);
                        if !self.webui_test_dir.is_empty() {
                            let cw = 520.min(buf.width().saturating_sub(260));
                            let ch = 300.min(buf.height().saturating_sub(130));
                            if cw > 0 && ch > 0 {
                                let crop = image::imageops::crop_imm(&buf, 260, 130, cw, ch).to_image();
                                let _ = crop.save(Path::new(&self.webui_test_dir).join("crop.png"));
                            }
                        }
                    } else {
                        self.test_png.clear();
                    }
                    self.shot_requested = false;
                    if !self.runmock_dir.is_empty() {
                        self.runmock_dir.clear();
                        self.allow_close = true;
                        self.hard_exit();
                    } else {
                        self.request_close = true;
                    }
                } else {
                    ctx.request_repaint();
                }
            }
        }
        if self.request_close {
            self.request_close = false;
            self.allow_close = true;
            self.hard_exit();
        }
        let entered_page = self.page != self.prev_page;
        self.prev_page = self.page;
        if entered_page && self.page == Page::ModelDownload {
            self.model_download_prepare();
        }
        if self.ui_test_dir.is_empty() && !self.allow_close && ctx.input(|i| i.viewport().close_requested()) {
            // 关闭窗口：不直接退出，先询问“最小化到托盘（不关服）”或“直接退出”
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_ask = true;
        }
        if matches!(self.page, Page::Check | Page::Launch | Page::Run | Page::Settings) {
            self.nav_settings_open = true;
        }
        if self.page == Page::Launch {
            self.nav_launch_open = true;
            if self.launch_group.is_empty() {
                self.launch_group = "常用".into();
            }
        }
        if self.running {
            if !crate::smart::sleeping() {
                self.run_health_check();
            }
        } else if matches!(self.page, Page::Home | Page::Run) {
            self.refresh_external_state();
        }
        self.webui_poll_fail();
        self.webui_poll_probe();
        if self.page == Page::WebUi && self.webui_view != 0 && self.webui_visible {
            crate::miniblink::set_active(self.webui_view);
            self.webui_pump_frame(ctx);
        } else {
            crate::miniblink::set_active(0);
        }
        // 侧栏
        egui::SidePanel::left("nav")
            .exact_width(250.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme::SIDEBAR).inner_margin(egui::Margin::same(0)))
            .show(ctx, |ui| self.ui_nav(ui));
        // 主区域
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BASE).inner_margin(egui::Margin::same(0)))
            .show(ctx, |ui| {
                let bg = ui.max_rect();
                theme::paint_backdrop(&ui.painter_at(bg), bg);
                self.ui_topbar(ui);
                egui::Frame::new()
                    .inner_margin(egui::Margin::same(0))
                    .show(ui, |ui| match self.page {
                        Page::Home => self.ui_home(ui),
                        Page::Chat => self.ui_chat(ui),
                        Page::WebUi => self.ui_webui(ui),
                        Page::Download => self.ui_download(ui),
                        Page::ModelList => self.ui_modellist(ui),
                        Page::ModelDownload => self.ui_modeldownload(ui),
                        Page::Launch => self.ui_launch(ui),
                        Page::Run => self.ui_run(ui),
                        Page::Settings => self.ui_settings(ui),
                        Page::Check => self.ui_check(ui),
                    });
            });
        // 离开 WebUI 页：释放键盘焦点与按键状态（离屏视图不随页面隐藏而销毁）。
        if self.page != Page::WebUi && self.webui_visible {
            self.webui_visible = false;
            if self.webui_focused {
                crate::miniblink::kill_focus(self.webui_view);
                self.webui_focused = false;
            }
            self.webui_buttons = 0;
            self.webui_hover = false;
            self.webui_wheel_acc = 0.0;
        }
        self.ui_dialogs(ctx);
        if !self.md_test_dir.is_empty() {
            self.ui_test_ticks += 1;
            ctx.request_repaint();
            if self.ui_test_ticks >= 40 && !self.ui_test_shot {
                self.ui_test_shot = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
            if self.md_test_hold > 0.0 {
                if let Some(t0) = self.md_test_started {
                    if t0.elapsed().as_secs_f64() >= self.md_test_hold {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
        } else if !self.ui_test_dir.is_empty() {
            self.ui_test_ticks += 1;
            ctx.request_repaint();
            if self.ui_test_ticks >= 50 && !self.ui_test_shot {
                self.ui_test_shot = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
        } else {
            // 低占用：有任务/动画时保持流畅刷新，空闲时降低刷新频率（约 1 秒一次）
            let busy = (self.running && !crate::smart::sleeping())
                || self.stopping
                || self.chat_sending
                || self.check_running
                || self.inst_running
                || self.dl_searching
                || self.dl_tree_loading
                || self.dl_downloading
                || self.probe_rx.is_some()
                || self.health_rx.is_some()
                || self.api_rx.is_some()
                || self.check_rx.is_some()
                || self.chat_rx.is_some()
                || self.dl_search_rx.is_some()
                || self.dl_tree_rx.is_some()
                || self.dl_rx.is_some()
                || self.inst_rx.is_some()
                || self.inst_meta_rx.is_some()
                || self.gpu_cfg_rx.is_some()
                || self.webui_probe_rx.is_some();
            let interval = if !self.webui_test_dir.is_empty() {
                16
            } else if self.chat_sending {
                120
            } else if busy {
                250
            } else {
                1000
            };
            ctx.request_repaint_after(Duration::from_millis(interval));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if !self.webui_test_dir.is_empty() {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(Path::new(&self.webui_test_dir).join("steps.txt")) {
                let _ = writeln!(f, "on_exit begin");
            }
        }
        self.webui_destroy();
        self.stop_for_exit();
        crate::tray::remove();
        // miniblink 在复制/剪贴板操作后卸载 DLL 可能阻塞在渲染线程，直接结束进程避免退出挂起。
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::System::Threading::TerminateProcess(
                windows_sys::Win32::System::Threading::GetCurrentProcess(),
                0,
            );
        }
    }
}


fn nav_row(ui: &mut egui::Ui, glyph: &str, label: &str, selected: bool, level: u8, arrow: Option<bool>) -> egui::Response {
    let h = match level {
        0 => 42.0,
        1 => 32.0,
        _ => 30.0,
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
    let row = egui::Rect::from_min_size(rect.min + egui::vec2(12.0, 0.0), egui::vec2((rect.width() - 24.0).max(10.0), h));
    let p = ui.painter_at(rect);
    let hover = resp.hovered();
    let row_r = row.shrink2(egui::vec2(0.0, 1.0));
    if selected {
        let sel_a = if level == 0 { 0.17 } else if level == 1 { 0.11 } else { 0.09 };
        p.rect_filled(row_r, 12.0, theme::blend(theme::INSET, theme::ACCENT, sel_a));
        p.rect_stroke(row_r, 12.0, egui::Stroke::new(1.0_f32, theme::ACCENT_LINE), egui::StrokeKind::Inside);
        if level == 0 {
            let bar = egui::Rect::from_min_size(
                egui::pos2(row_r.left() + 3.0, row_r.center().y - 8.0),
                egui::vec2(3.0, 16.0),
            );
            p.rect_filled(bar, 1.5, theme::ACCENT);
        }
    } else if hover {
        p.rect_filled(row_r, 12.0, theme::blend(theme::RAISED, theme::TEXT, 0.03));
    }
    let text_color = if level == 0 {
        if selected || hover { theme::TEXT } else { theme::MUTED }
    } else if selected {
        theme::lighten(theme::ACCENT, 0.12)
    } else if hover {
        theme::TEXT
    } else {
        theme::MUTED
    };
    if level == 0 {
        if !glyph.is_empty() {
            let tile = egui::Rect::from_min_size(
                egui::pos2(row.left() + 13.0, row.center().y - 13.0),
                egui::vec2(26.0, 26.0),
            );
            let (tile_fill, tile_line) = if selected {
                (theme::blend(theme::INSET, theme::ACCENT, 0.26), theme::ACCENT_LINE)
            } else if hover {
                (theme::blend(theme::RAISED, theme::TEXT, 0.06), theme::LINE)
            } else {
                (theme::blend(theme::INSET, theme::RAISED, 0.45), theme::LINE_SOFT)
            };
            p.rect_filled(tile, 8.0, tile_fill);
            p.rect_stroke(tile, 8.0, egui::Stroke::new(1.0_f32, tile_line), egui::StrokeKind::Inside);
            let ic = if selected {
                theme::lighten(theme::ACCENT, 0.12)
            } else if hover {
                theme::TEXT
            } else {
                theme::MUTED
            };
            p.text(tile.center(), egui::Align2::CENTER_CENTER, glyph, theme::icon_font(13.5), ic);
        }
        let font = if selected { theme::bold_font(13.5) } else { egui::FontId::proportional(13.5) };
        p.text(
            egui::pos2(row.left() + 49.0, row.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            font,
            text_color,
        );
        if let Some(exp) = arrow {
            let g = if exp { "\u{E70D}" } else { "\u{E76C}" };
            p.text(
                egui::pos2(row.right() - 18.0, row.center().y),
                egui::Align2::CENTER_CENTER,
                g,
                theme::icon_font(9.0),
                theme::FAINT,
            );
        }
    } else if level == 1 {
        if let Some(exp) = arrow {
            let g = if exp { "\u{E70D}" } else { "\u{E76C}" };
            p.text(
                egui::pos2(row.left() + 20.0, row.center().y),
                egui::Align2::CENTER_CENTER,
                g,
                theme::icon_font(8.0),
                theme::FAINT,
            );
        }
        let font = if selected { theme::bold_font(12.5) } else { egui::FontId::proportional(12.5) };
        p.text(
            egui::pos2(row.left() + 34.0, row.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            font,
            text_color,
        );
    } else {
        if selected {
            p.circle_filled(egui::pos2(row.left() + 46.0, row.center().y), 2.4, theme::ACCENT);
        }
        p.text(
            egui::pos2(row.left() + 56.0, row.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(12.2),
            text_color,
        );
    }
    resp
}

fn truncate_chars(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        s.to_string()
    } else {
        format!("{}…", chars[..max].iter().collect::<String>())
    }
}

fn page_at(i: usize) -> Page {
    match i {
        0 => Page::Home,
        1 => Page::Chat,
        2 => Page::WebUi,
        3 => Page::Download,
        4 => Page::ModelList,
        5 => Page::Launch,
        6 => Page::Run,
        7 => Page::Settings,
        8 => Page::Check,
        _ => Page::ModelDownload,
    }
}

impl BasaltApp {
    fn ui_topbar(&mut self, ui: &mut egui::Ui) {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 76.0), egui::Sense::hover());
        let p = ui.painter_at(rect);
        let (title, sub) = self.page_title();
        p.rect_filled(
            egui::Rect::from_min_size(rect.min + egui::vec2(18.0, 21.0), egui::vec2(4.0, 26.0)),
            2.0,
            theme::ACCENT,
        );
        p.text(
            rect.min + egui::vec2(32.0, 12.0),
            egui::Align2::LEFT_TOP,
            &title,
            theme::bold_font(21.0),
            theme::TEXT,
        );
        p.text(
            rect.min + egui::vec2(33.0, 46.0),
            egui::Align2::LEFT_TOP,
            &sub,
            egui::FontId::proportional(12.0),
            theme::FAINT,
        );
        p.line_segment(
            [egui::pos2(rect.left(), rect.bottom() - 0.5), egui::pos2(rect.right(), rect.bottom() - 0.5)],
            egui::Stroke::new(1.0_f32, theme::LINE_SOFT),
        );

        let (check_text, check_color) = match &self.report {
            Some(r) => (format!("自检：{}", r.status_text()), theme::status_color(r.overall())),
            None => (
                if self.check_running { "自检：检测中".to_string() } else { "自检：未运行".to_string() },
                theme::FAINT,
            ),
        };
        let (eng_text, eng_color) = if self.settings.engine_installed() {
            ("引擎：已安装".to_string(), theme::OK)
        } else {
            ("引擎：未安装".to_string(), theme::FAINT)
        };
        let chip_font = egui::FontId::proportional(12.0);
        let w_check = ui.painter().layout_no_wrap(check_text.clone(), chip_font.clone(), theme::MUTED).size().x + 44.0;
        let w_eng = ui.painter().layout_no_wrap(eng_text.clone(), chip_font.clone(), theme::MUTED).size().x + 44.0;
        let h = 30.0;
        let right = rect.right() - 26.0;
        let eng_rect = egui::Rect::from_min_size(egui::pos2(right - w_eng, rect.top() + 23.0), egui::vec2(w_eng, h));
        let chk_rect = egui::Rect::from_min_size(
            egui::pos2(eng_rect.left() - 10.0 - w_check, rect.top() + 23.0),
            egui::vec2(w_check, h),
        );
        let draw_chip = |r: egui::Rect, text: &str, color: Color32, id: &str| -> bool {
            let resp = ui.interact(r, ui.id().with(id), egui::Sense::click());
            let hover = resp.hovered();
            let fill = if hover { theme::blend(theme::RAISED, theme::TEXT, 0.04) } else { theme::INSET };
            let line = if hover { theme::LINE } else { theme::LINE_SOFT };
            let fore = if hover { theme::TEXT } else { theme::MUTED };
            let pp = ui.painter_at(rect);
            pp.rect_filled(r, 15.0, fill);
            pp.rect_stroke(r, 15.0, egui::Stroke::new(1.0_f32, line), egui::StrokeKind::Inside);
            pp.circle_filled(egui::pos2(r.left() + 17.0, r.center().y), 6.0, theme::with_alpha(color, 42));
            pp.circle_filled(egui::pos2(r.left() + 17.0, r.center().y), 3.2, color);
            pp.text(
                egui::pos2(r.left() + 28.0, r.center().y),
                egui::Align2::LEFT_CENTER,
                text,
                chip_font.clone(),
                fore,
            );
            resp.clicked()
        };
        if draw_chip(chk_rect, &check_text, check_color, "chip_check") {
            self.page = Page::Check;
            if self.report.is_none() && !self.check_running {
                self.start_selfcheck();
            }
        }
        if draw_chip(eng_rect, &eng_text, eng_color, "chip_engine") {
            self.page = Page::Download;
        }
    }

    fn page_title(&self) -> (String, String) {
        match self.page {
            Page::Home => ("概览".into(), "系统资源与本地服务状态".into()),
            Page::Chat => ("内置对话".into(), "与本地模型对话，支持计划与执行工具模式".into()),
            Page::WebUi => ("WebUI".into(), "引擎自带的网页聊天界面".into()),
            Page::Download => ("下载与安装".into(), "安装或修复 Basalt 引擎，管理版本与运行环境".into()),
            Page::ModelList => ("模型列表".into(), "管理本机 .basalt 模型并选择当前模型".into()),
            Page::ModelDownload => ("下载模型".into(), "从模型源搜索并下载 .basalt 模型".into()),
            Page::Launch => {
                let sub = if self.launch_group.is_empty() {
                    "调整引擎与服务器参数，实时预览启动命令".to_string()
                } else {
                    format!("启动参数 · {} 分组", self.launch_group)
                };
                ("启动参数".into(), sub)
            }
            Page::Run => ("运行日志".into(), "启动与监控服务器，查看日志并测试接口".into()),
            Page::Settings => ("设置".into(), "路径、端口、API、网络与开机自启".into()),
            Page::Check => ("运行环境检测".into(), "检查依赖、磁盘与网络连通性".into()),
        }
    }

    fn ui_nav(&mut self, ui: &mut egui::Ui) {
        let mut new_conv = false;
        let mut switch_to: Option<usize> = None;
        let mut delete_idx: Option<usize> = None;

        // 品牌区
        let (brect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 96.0), egui::Sense::hover());
        {
            let p = ui.painter_at(brect);
            p.rect_filled(brect, 0.0, theme::SIDEBAR);
            let logo = egui::Rect::from_min_size(brect.min + egui::vec2(18.0, 24.0), egui::vec2(40.0, 40.0));
            p.rect_filled(logo, 12.0, theme::blend(theme::RAISED, theme::ACCENT, 0.16));
            p.rect_stroke(
                logo,
                12.0,
                egui::Stroke::new(1.0_f32, theme::blend(theme::LINE, theme::ACCENT, 0.45)),
                egui::StrokeKind::Inside,
            );
            if let Some(tex) = &self.logo_tex {
                p.image(
                    tex.id(),
                    egui::Rect::from_min_size(logo.min + egui::vec2(3.0, 3.0), egui::vec2(34.0, 34.0)),
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                p.text(logo.center(), egui::Align2::CENTER_CENTER, "B", theme::bold_font(18.0), theme::lighten(theme::ACCENT, 0.12));
            }
            let name_font = theme::bold_font(16.0);
            p.text(
                brect.min + egui::vec2(68.0, 36.0),
                egui::Align2::LEFT_CENTER,
                APP_NAME,
                name_font.clone(),
                theme::TEXT,
            );
            let name_w = p.layout_no_wrap(APP_NAME.to_string(), name_font, theme::TEXT).size().x;
            let vtxt = format!("v{}", APP_VERSION);
            let vf = theme::text_font(10.0);
            let vw = p.layout_no_wrap(vtxt.clone(), vf.clone(), theme::MUTED).size().x + 12.0;
            let pill = egui::Rect::from_min_size(
                egui::pos2(brect.left() + 68.0 + name_w + 8.0, brect.top() + 27.0),
                egui::vec2(vw, 18.0),
            );
            p.rect_filled(pill, 9.0, theme::blend(theme::INSET, theme::ACCENT, 0.18));
            p.rect_stroke(pill, 9.0, egui::Stroke::new(1.0_f32, theme::ACCENT_LINE), egui::StrokeKind::Inside);
            p.text(pill.center(), egui::Align2::CENTER_CENTER, vtxt, vf, theme::lighten(theme::ACCENT, 0.16));
            p.text(
                brect.min + egui::vec2(68.0, 58.0),
                egui::Align2::LEFT_CENTER,
                "本地模型工作台",
                egui::FontId::proportional(11.0),
                theme::MUTED,
            );
            p.line_segment(
                [
                    egui::pos2(brect.left() + 16.0, brect.bottom() - 1.0),
                    egui::pos2(brect.right() - 16.0, brect.bottom() - 1.0),
                ],
                egui::Stroke::new(1.0_f32, theme::LINE_SOFT),
            );
        }
        ui.add_space(6.0);

        let header = |ui: &mut egui::Ui, text: &str| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::hover());
            let p = ui.painter_at(r);
            let f = egui::FontId::proportional(10.5);
            p.text(
                egui::pos2(r.left() + 22.0, r.center().y + 1.0),
                egui::Align2::LEFT_CENTER,
                text,
                f.clone(),
                theme::FAINT,
            );
            let tw = p.layout_no_wrap(text.to_string(), f, theme::FAINT).size().x;
            let x0 = r.left() + 22.0 + tw + 10.0;
            if r.right() - 22.0 > x0 {
                p.line_segment(
                    [egui::pos2(x0, r.center().y), egui::pos2(r.right() - 22.0, r.center().y)],
                    egui::Stroke::new(1.0_f32, theme::LINE_SOFT),
                );
            }
        };

        header(ui, "工作台");
        if nav_row(ui, "\u{E80F}", "概览", self.page == Page::Home, 0, None).clicked() {
            self.page = Page::Home;
        }
        if nav_row(ui, "\u{E8BD}", "内置对话", self.page == Page::Chat, 0, None).clicked() {
            self.page = Page::Chat;
        }
        if self.page == Page::Chat {
            let mut hist_idx: Vec<usize> = (0..self.convs.len())
                .filter(|&i| !self.convs[i].messages.is_empty())
                .collect();
            hist_idx.sort_by(|&a, &b| self.convs[b].updated_at.cmp(&self.convs[a].updated_at));
            let items: Vec<(usize, String)> = hist_idx
                .into_iter()
                .take(20)
                .map(|i| {
                    let c = &self.convs[i];
                    (i, if c.title.trim().is_empty() { "新对话".to_string() } else { c.title.clone() })
                })
                .collect();
            let rows = items.len().max(1);
            let panel_h = 10.0 + 36.0 + rows as f32 * 34.0 - 4.0 + 12.0;
            ui.add_space(4.0);
            let host_w = ui.available_width();
            let (host_rect, _) = ui.allocate_exact_size(egui::vec2(host_w, panel_h), egui::Sense::hover());
            let hx = host_rect.left() + 12.0;
            let hw = (host_w - 26.0).max(40.0);
            let box_rect = egui::Rect::from_min_size(
                egui::pos2(hx + 1.0, host_rect.top() + 1.0),
                egui::vec2(hw - 3.0, panel_h - 3.0),
            );
            let p = ui.painter_at(host_rect);
            p.rect(
                box_rect,
                12.0,
                theme::blend(theme::INSET, theme::BASE, 0.25),
                egui::Stroke::new(1.0_f32, theme::LINE_SOFT),
                egui::StrokeKind::Inside,
            );
            // ＋ 新对话 按钮
            let btn_rect = egui::Rect::from_min_size(
                egui::pos2(hx + 5.0, host_rect.top() + 10.0),
                egui::vec2(hw - 10.0, 28.0),
            );
            let btn_resp = ui.interact(btn_rect, ui.make_persistent_id("nav_new_chat"), egui::Sense::click());
            let hover_new = btn_resp.hovered();
            let bf = if hover_new { theme::ACCENT } else { theme::blend(theme::INSET, theme::ACCENT, 0.16) };
            p.rect(
                btn_rect,
                9.0,
                bf,
                egui::Stroke::new(1.0_f32, if hover_new { theme::ACCENT } else { theme::ACCENT_LINE }),
                egui::StrokeKind::Inside,
            );
            p.text(
                btn_rect.center(),
                egui::Align2::CENTER_CENTER,
                "＋  新对话",
                theme::bold_font(11.5),
                if hover_new { theme::BASE } else { theme::lighten(theme::ACCENT, 0.12) },
            );
            if btn_resp.clicked() {
                new_conv = true;
            }
            if items.is_empty() {
                let hr = egui::Rect::from_min_size(
                    egui::pos2(hx + 5.0, host_rect.top() + 46.0),
                    egui::vec2(hw - 10.0, 30.0),
                );
                p.text(
                    egui::pos2(hr.left() + 12.0, hr.center().y),
                    egui::Align2::LEFT_CENTER,
                    "暂无历史对话",
                    egui::FontId::proportional(11.3),
                    theme::FAINT,
                );
            } else {
                for (row, (idx, title)) in items.iter().enumerate() {
                    let r = egui::Rect::from_min_size(
                        egui::pos2(hx + 5.0, host_rect.top() + 46.0 + row as f32 * 34.0),
                        egui::vec2(hw - 10.0, 30.0),
                    );
                    let resp = ui.interact(r, ui.make_persistent_id(("nav_conv", *idx)), egui::Sense::click());
                    let active = *idx == self.active_conv;
                    let hover = resp.hovered();
                    if active || hover {
                        let rr = r.shrink2(egui::vec2(2.0, 2.0));
                        if active {
                            p.rect_filled(rr, 8.0, theme::blend(theme::INSET, theme::ACCENT, 0.15));
                            p.rect_stroke(
                                rr,
                                8.0,
                                egui::Stroke::new(1.0_f32, theme::ACCENT_LINE),
                                egui::StrokeKind::Inside,
                            );
                            p.rect_filled(
                                egui::Rect::from_min_size(
                                    egui::pos2(rr.left() + 1.0, rr.top() + 7.0),
                                    egui::vec2(2.5, (rr.height() - 14.0).max(2.0)),
                                ),
                                1.25,
                                theme::ACCENT,
                            );
                        } else {
                            p.rect_filled(rr, 8.0, theme::blend(theme::RAISED, theme::TEXT, 0.03));
                        }
                    }
                    let font = if active { theme::bold_font(12.0) } else { egui::FontId::proportional(12.0) };
                    let t = crate::ui::ellipsize_text(&p, title, &font, r.width() - 20.0);
                    p.text(
                        egui::pos2(r.left() + 12.0, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        t,
                        font,
                        if active || hover { theme::TEXT } else { theme::MUTED },
                    );
                    if resp.clicked() {
                        switch_to = Some(*idx);
                    }
                    resp.context_menu(|ui| {
                        if ui.button("删除对话").clicked() {
                            delete_idx = Some(*idx);
                            ui.close_menu();
                        }
                    });
                }
            }
        }
        if nav_row(ui, "\u{E774}", "WebUI", self.page == Page::WebUi, 0, None).clicked() {
            self.page = Page::WebUi;
        }
        header(ui, "资源");
        if nav_row(ui, "\u{E8F1}", "模型", matches!(self.page, Page::ModelList | Page::ModelDownload), 0, None).clicked() {
            self.page = Page::ModelList;
        }
        if nav_row(ui, "\u{E896}", "下载与安装", self.page == Page::Download, 0, None).clicked() {
            self.page = Page::Download;
        }

        // 底部固定的设置区
        let groups_list = groups();
        let fixed_bottom = 42.0 + 32.0 + 32.0 + 32.0 + 30.0 * 3.0 + 8.0;
        let groups_max_h = (ui.available_height() - fixed_bottom - 10.0).max(120.0);
        let groups_h = (30.0 * groups_list.len() as f32).min(groups_max_h);
        let bottom_h = 42.0
            + if self.nav_settings_open {
                32.0 + 32.0
                    + if self.nav_launch_open { groups_h } else { 0.0 }
                    + 32.0
                    + 30.0 * 3.0
                    + 8.0
            } else {
                0.0
            };
        let remaining = ui.available_height() - bottom_h - 10.0;
        if remaining > 0.0 {
            ui.add_space(remaining);
        }

        let settings_arrow = Some(self.nav_settings_open);
        if nav_row(ui, "\u{E713}", "设置", self.page == Page::Settings, 0, settings_arrow).clicked() {
            self.nav_settings_open = !self.nav_settings_open;
            if !self.nav_settings_open {
                self.nav_launch_open = false;
            }
            if self.page != Page::Settings {
                self.page = Page::Settings;
            }
        }
        if self.nav_settings_open {
            if nav_row(ui, "", "运行环境检测", self.page == Page::Check, 1, None).clicked() {
                self.page = Page::Check;
                if self.report.is_none() && !self.check_running {
                    self.start_selfcheck();
                }
            }
            let launch_arrow = Some(self.nav_launch_open);
            if nav_row(ui, "", "启动参数", self.page == Page::Launch, 1, launch_arrow).clicked() {
                self.nav_launch_open = !self.nav_launch_open;
                if self.page != Page::Launch {
                    self.page = Page::Launch;
                    if self.launch_group.is_empty() {
                        self.launch_group = "常用".into();
                    }
                }
            }
            if self.nav_launch_open {
                egui::ScrollArea::vertical()
                    .id_salt("nav_launch_groups")
                    .max_height(groups_max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                        for g in &groups_list {
                            let sel = self.page == Page::Launch && self.launch_group == *g;
                            if nav_row(ui, "", g, sel, 2, None).clicked() {
                                self.launch_group = g.to_string();
                                self.page = Page::Launch;
                            }
                        }
                    });
            }
            if nav_row(ui, "", "运行日志", self.page == Page::Run, 1, None).clicked() {
                self.page = Page::Run;
            }
            if nav_row(ui, "", "恢复默认路径", false, 1, None).clicked() {
                let home = home_dir();
                self.settings.root_dir = format!("{}\\Basalt", home);
                self.settings.engine_dir = format!("{}\\engine", self.settings.root_dir);
                self.settings.models_dir = format!("{}\\models", self.settings.root_dir);
                self.page = Page::Settings;
                self.dialog("恢复默认路径", "已恢复默认路径，请在设置页点击「保存设置」生效。");
            }
            if nav_row(ui, "", "打开配置/日志目录", false, 1, None).clicked() {
                let dir = config_dir().to_string_lossy().to_string();
                self.open_folder_checked(&dir);
            }
            if nav_row(ui, "", "打开安装目录", false, 1, None).clicked() {
                let dir = self.settings.root_dir.clone();
                self.open_folder_checked(&dir);
            }
        }
        // 右侧分隔线
        let full = ui.max_rect();
        ui.painter().line_segment(
            [
                egui::pos2(full.right() - 0.5, full.top()),
                egui::pos2(full.right() - 0.5, full.bottom()),
            ],
            egui::Stroke::new(1.0_f32, theme::LINE_SOFT),
        );

        if new_conv {
            if self.chat_sending {
                self.page = Page::Chat;
                self.dialog("新对话", "正在生成回复，请先停止或等待完成后再新建对话。");
            } else {
                let has_active = self.convs.get(self.active_conv).is_some();
                let has_msgs = self
                    .convs
                    .get(self.active_conv)
                    .map(|c| !c.messages.is_empty())
                    .unwrap_or(false);
                if !has_active || has_msgs {
                    self.new_conversation();
                }
                self.persist_chat();
                self.page = Page::Chat;
            }
        }
        if let Some(i) = switch_to {
            self.page = Page::Chat;
            if self.chat_sending {
                self.dialog("内置对话", "正在生成回复，请先停止或等待完成后再切换对话。");
            } else if i != self.active_conv && i < self.convs.len() {
                self.active_conv = i;
                self.reset_turn_stats();
                self.chat_status.clear();
                self.persist_chat();
            }
        }
        if let Some(i) = delete_idx {
            if i < self.convs.len() {
                let id = self.convs[i].id.clone();
                let title = if self.convs[i].title.trim().is_empty() {
                    "新对话".to_string()
                } else {
                    self.convs[i].title.clone()
                };
                if self.chat_sending && i == self.active_conv {
                    self.dialog("删除对话", "正在生成回复，请先停止或等待完成后再删除。");
                } else {
                    self.confirm_title = "删除对话".into();
                    self.confirm_text = format!("确定删除历史对话「{}」？", title);
                    self.confirm_action = format!("delete_conv|{}", id);
                }
            }
        }
    }

    fn ui_dialogs(&mut self, ctx: &egui::Context) {
        // 关闭窗口询问：最小化到托盘 / 直接退出
        if self.close_ask {
            let mut tray_btn = false;
            let mut quit_btn = false;
            let mut cancel_btn = false;
            let server_note = if self.running {
                "当前服务器正在运行：最小化到托盘不会关闭服务器。"
            } else {
                "最小化到托盘后程序继续在后台运行，可随时从托盘图标恢复窗口。"
            };
            egui::Window::new("关闭窗口")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_max_width(430.0);
                    ui.label("请选择关闭方式：");
                    ui.add_space(6.0);
                    ui.label(RichText::new(server_note).size(12.5).color(theme::MUTED));
                    ui.label(RichText::new("直接退出：停止服务器并退出启动器。").size(12.5).color(theme::MUTED));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if theme::primary_button(ui, "最小化到托盘").clicked() {
                            tray_btn = true;
                        }
                        if theme::button(ui, "直接退出", theme::Btn::Danger, true, 96.0, 30.0).clicked() {
                            quit_btn = true;
                        }
                        if theme::button(ui, "取消", theme::Btn::Normal, true, 72.0, 30.0).clicked() {
                            cancel_btn = true;
                        }
                    });
                });
            if tray_btn {
                self.close_ask = false;
                self.tray_hidden = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                crate::tray::toast("Basalt 启动器", "已最小化到托盘，服务继续在后台运行");
            } else if quit_btn {
                self.close_ask = false;
                self.allow_close = true;
                self.hard_exit();
            } else if cancel_btn {
                self.close_ask = false;
            }
        }
        // 端口占用确认
        if let Some((port, pid)) = self.pending_kill_pid {
            let mut close = false;
            let mut yes = false;
            egui::Window::new("端口被占用").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(format!("端口 {} 已被占用（PID {}）。是否结束占用该端口的进程？", port, pid));
                ui.horizontal(|ui| {
                    if theme::red_button(ui, "是", true).clicked() {
                        yes = true;
                    }
                    if theme::button(ui, "否", theme::Btn::Normal, true, 72.0, 30.0).clicked() {
                        close = true;
                    }
                });
            });
            if yes {
                self.pending_kill_pid = None;
                // 结束进程与等待端口释放全部放后台线程，界面线程不 sleep、不阻塞
                if self.kill_wait_rx.is_none() {
                    let (tx, rx) = channel::<(i32, bool)>();
                    self.kill_wait_rx = Some(rx);
                    self.srv_status = "正在结束占用进程…".into();
                    self.srv_status_color = theme::WARN;
                    std::thread::spawn(move || {
                        kill_tree(pid);
                        let deadline = Instant::now() + Duration::from_millis(1500);
                        let mut free = false;
                        while Instant::now() < deadline {
                            std::thread::sleep(Duration::from_millis(80));
                            if port_free(port) {
                                free = true;
                                break;
                            }
                        }
                        let _ = tx.send((port, free));
                    });
                }
            } else if close {
                self.pending_kill_pid = None;
            }
        }
        // 确认框（一键安装 / 一键修复 / 删除旧版本 / 删除对话 / 重新下载 / 退出）
        if !self.confirm_action.is_empty() {
            let mut yes = false;
            let mut no = false;
            let title = self.confirm_title.clone();
            let text = self.confirm_text.clone();
            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_max_width(460.0);
                    ui.add(egui::Label::new(text).wrap());
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if theme::primary_button(ui, "是").clicked() {
                            yes = true;
                        }
                        if theme::button(ui, "否", theme::Btn::Normal, true, 72.0, 30.0).clicked() {
                            no = true;
                        }
                    });
                });
            if yes {
                let action = self.confirm_action.clone();
                self.confirm_action.clear();
                if action == "install" {
                    self.start_install();
                } else if action == "repair" {
                    self.start_repair();
                } else if action == "exit" {
                    self.allow_close = true;
                    self.hard_exit();
                } else if let Some(rest) = action.strip_prefix("delete_version|") {
                    let dir = rest.to_string();
                    let msg = delete_version(&self.settings.root_dir, &self.settings.engine_dir, &dir);
                    self.refresh_versions();
                    if msg.is_empty() {
                        self.log(&format!("删除引擎版本：{}", dir));
                    } else {
                        self.dialog("删除版本", &msg);
                    }
                } else if let Some(rest) = action.strip_prefix("remove_model|") {
                    let p = rest.to_string();
                    let was_registered = self.registry.registered.iter().any(|x| same_path(x, &p));
                    if was_registered {
                        remove_path(&mut self.registry.registered, &p);
                    }
                    add_unique(&mut self.registry.hidden, &p);
                    self.registry.save(&mut self.store);
                    let _ = self.store.save();
                    self.refresh_models();
                    self.ml_status = format!("已从列表移除（文件保留）：{}", p);
                } else if let Some(rest) = action.strip_prefix("delete_conv|") {
                    self.delete_conversation_by_id(rest);
                } else if let Some(rest) = action.strip_prefix("dl_again|") {
                    let mut parts = rest.splitn(4, '|');
                    let repo = parts.next().unwrap_or("").to_string();
                    let file = parts.next().unwrap_or("").to_string();
                    let size = parts.next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
                    let _ = parts.next();
                    let dest = self.download_dir_path(&file);
                    let _ = std::fs::remove_file(&dest);
                    self.begin_model_download(&repo, &file, size);
                }
            } else if no {
                self.confirm_action.clear();
            }
        }
        // 通用消息框（按队列顺序依次弹出）
        if let Some((title, text)) = self.dialog_queue.front().cloned() {
            let mut close = false;
            egui::Window::new(title).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(text);
                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    if theme::primary_button(ui, "确定").clicked() {
                        close = true;
                    }
                });
            });
            if close {
                self.dialog_queue.pop_front();
            }
        }
        // 关于
        if self.about_open {
            let mut open = true;
            let mut close = false;
            let mut open_link = false;
            egui::Window::new("关于")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_width(360.0);
                    ui.label(RichText::new(APP_NAME).size(20.0).strong().color(theme::TEXT));
                    ui.label(RichText::new(format!("版本 {}", APP_VERSION)).size(12.0).color(theme::MUTED));
                    ui.add_space(4.0);
                    let link = ui.add(
                        egui::Label::new(
                            RichText::new(format!("作者 GitHub：{}", AUTHOR_GITHUB))
                                .size(12.5)
                                .color(theme::ACCENT),
                        )
                        .sense(egui::Sense::click()),
                    );
                    if link.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if link.clicked() {
                        open_link = true;
                    }
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("本项目许可：MIT License（见安装目录 LICENSE）")
                            .size(11.0)
                            .color(theme::FAINT),
                    );
                    ui.label(
                        RichText::new("第三方组件：miniblink (Apache-2.0) · Chromium (BSD-3-Clause)")
                            .size(11.0)
                            .color(theme::FAINT),
                    );
                    ui.label(
                        RichText::new("许可全文见安装目录 THIRD_PARTY_NOTICES.md 与 LICENSES 目录")
                            .size(11.0)
                            .color(theme::FAINT),
                    );
                    ui.add_space(14.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::button(ui, "关闭", theme::Btn::Normal, true, 0.0, 28.0).clicked() {
                            close = true;
                        }
                    });
                });
            if open_link {
                let url = format!("https://{}", AUTHOR_GITHUB);
                if let Err(e) = open_web(&url, "") {
                    self.dialog("关于", &format!("打开失败：{}", e));
                }
            }
            if close || !open {
                self.about_open = false;
            }
        }
    }
}
