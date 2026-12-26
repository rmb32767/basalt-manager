//! 内置对话：会话模型、配置持久化、流式请求与工具代理循环。
//! 行为对齐 VB 版 AgentEngine.vb：chat/plan/execute 三模式、Read/Write/Bash/AUK 工具、
//! SSE 工具调用累加、历史清理、max_tokens 下限、计划模式只读 Bash 校验、AUK 交互提问。

use crate::config::*;
use crate::params::*;
use crate::util::*;
use serde_json::{json, Map, Value};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const MAX_HISTORY: usize = 120;

#[derive(Clone, Debug, Default)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
    pub running: bool,
    pub ok: bool,
    pub result: String,
    pub elapsed_ms: i64,
    pub expanded: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    pub reasoning: String,
    pub think_ms: i64,
    pub tool_call_id: String,
    pub tool_name: String,
    pub mode: String,
    pub images: Vec<String>,
    pub tool_calls: Vec<ToolCall>,
    pub streaming: bool,
}

impl ChatMessage {
    pub fn is_tool(&self) -> bool {
        self.role.eq_ignore_ascii_case("tool")
    }
    pub fn is_notice(&self) -> bool {
        self.role.eq_ignore_ascii_case("notice")
    }
}

#[derive(Clone, Debug, Default)]
pub struct ChatConversation {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub messages: Vec<ChatMessage>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChatMode {
    Chat,
    Plan,
    Execute,
}

impl ChatMode {
    pub fn from_str(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "plan" | "计划" => ChatMode::Plan,
            "execute" | "exec" | "执行" => ChatMode::Execute,
            _ => ChatMode::Chat,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            ChatMode::Plan => "计划",
            ChatMode::Execute => "执行",
            ChatMode::Chat => "聊天",
        }
    }
    pub fn key(&self) -> &'static str {
        match self {
            ChatMode::Plan => "plan",
            ChatMode::Execute => "execute",
            ChatMode::Chat => "chat",
        }
    }
    pub fn desc(&self) -> &'static str {
        match self {
            ChatMode::Plan => "只读分析并制定执行计划，不修改文件",
            ChatMode::Execute => "完全访问电脑：可读写文件并执行命令",
            ChatMode::Chat => "仅聊天，不调用任何工具",
        }
    }
}

pub fn new_id() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("{:x}{:x}", nanos, std::process::id())
}

pub fn make_title(text: &str) -> String {
    if text.trim().is_empty() {
        return "新对话".into();
    }
    let t0 = text.replace("\r\n", " ").replace(['\r', '\n'], " ").trim().to_string();
    let mut t = t0;
    while t.contains("  ") {
        t = t.replace("  ", " ");
    }
    let chars: Vec<char> = t.chars().collect();
    if chars.is_empty() {
        return "新对话".into();
    }
    if chars.len() > 16 {
        format!("{}…", chars[..16].iter().collect::<String>())
    } else {
        t
    }
}

// ---------------- AUK 提问 ----------------

#[derive(Clone, Debug, Default)]
pub struct AskOption {
    pub label: String,
    pub description: String,
}

/// AUK 提问状态：引擎线程等待，UI 线程填写后 answer()。
pub struct AskState {
    pub id: String,
    pub question: String,
    pub options: Vec<AskOption>,
    pub multi: bool,
    pub allow_custom: bool,
    pub selected: Mutex<Vec<String>>,
    pub custom: Mutex<String>,
    done: Mutex<bool>,
    cv: Condvar,
}

impl AskState {
    pub fn selected(&self) -> Vec<String> {
        self.selected.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn custom(&self) -> String {
        self.custom.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    /// 多选模式切换某一项（单选模式由调用方直接 answer）。
    pub fn toggle(&self, label: &str) {
        let mut g = self.selected.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = g.iter().position(|x| x == label) {
            g.remove(pos);
        } else {
            g.push(label.to_string());
        }
    }
    pub fn answer(&self, selected: Vec<String>, custom: String) {
        *self.selected.lock().unwrap_or_else(|e| e.into_inner()) = selected;
        *self.custom.lock().unwrap_or_else(|e| e.into_inner()) = custom;
        *self.done.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.cv.notify_all();
    }
    fn wait(&self, cancel: &AtomicBool) -> Option<(Vec<String>, String)> {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            {
                let g = self.done.lock().unwrap_or_else(|e| e.into_inner());
                if !*g {
                    let _ = self.cv.wait_timeout(g, Duration::from_millis(80));
                }
            }
            if *self.done.lock().unwrap_or_else(|e| e.into_inner()) {
                let sel = self.selected.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let cus = self.custom.lock().unwrap_or_else(|e| e.into_inner()).clone();
                return Some((sel, cus));
            }
        }
    }
}

// ---------------- 运行统计与事件 ----------------

#[derive(Clone, Debug, Default)]
pub struct RunStats {
    pub cancelled: bool,
    pub error_text: String,
    pub elapsed_ms: u64,
    pub first_token_ms: i64,
    pub usage_prompt: i64,
    pub usage_completion: i64,
    pub has_usage: bool,
    pub iterations: i32,
}

pub enum ChatEvent {
    /// 新一轮助手回复开始（代理循环里每轮一条助手消息）。
    Iter,
    Text(String),
    Reasoning(String),
    ToolStart { id: String, name: String, arguments: String },
    ToolResult { id: String, name: String, ok: bool, output: String, elapsed_ms: i64 },
    Ask(Arc<AskState>),
    /// 结束：统计 + 最终 API 消息（不含首条 system，带本地元数据）
    Done(RunStats, Vec<Value>),
}

#[derive(Clone, Debug)]
pub struct ChatUiState {
    pub url: String,
    pub model: String,
    pub system_prompt: String,
    pub temperature: f64,
    pub top_p: f64,
    pub max_tokens: i64,
    pub stream: bool,
    pub mode: ChatMode,
    pub shell: String,
    pub api_key: String,
}

impl ChatUiState {
    pub fn load(settings: &AppSettings, store: &Store) -> Self {
        let mut s = ChatUiState {
            url: format!("http://{}:{}", LOOPBACK_HOST, settings.default_port),
            model: if is_blank(&settings.api_model) { "basalt".into() } else { settings.api_model.clone() },
            system_prompt: "你是一个乐于助人的 AI 助手。".into(),
            temperature: 0.7,
            top_p: 0.95,
            max_tokens: 2048,
            stream: true,
            mode: ChatMode::Chat,
            shell: "cmd".into(),
            api_key: settings.api_key.clone(),
        };
        if let Some(sec) = store.get_section("chat") {
            let u = cfg_str(Some(sec), "Url", "");
            if !is_blank(&u) {
                s.url = u;
            }
            let m = cfg_str(Some(sec), "Model", "");
            if !is_blank(&m) {
                s.model = m;
            }
            if sec.contains_key("System") {
                s.system_prompt = cfg_str(Some(sec), "System", &s.system_prompt);
            }
            s.temperature = cfg_f64(Some(sec), "Temperature", 0.7).clamp(0.0, 2.0);
            s.top_p = cfg_f64(Some(sec), "TopP", 0.95).clamp(0.01, 1.0);
            s.max_tokens = cfg_int(Some(sec), "MaxTokens", 2048).clamp(0, 131072);
            if sec.contains_key("Stream") {
                s.stream = cfg_bool(Some(sec), "Stream", true);
            }
            s.mode = ChatMode::from_str(&cfg_str(Some(sec), "AgentMode", "chat"));
            s.shell = shell_from_str(&cfg_str(Some(sec), "AgentShell", "cmd"));
        }
        s
    }

    pub fn save(&self, store: &mut Store) {
        let sec = store.section("chat");
        sec.insert("Url".into(), json!(self.url.trim()));
        sec.insert("Model".into(), json!(self.model.trim()));
        sec.insert("System".into(), json!(self.system_prompt));
        sec.insert("Temperature".into(), json!(self.temperature));
        sec.insert("TopP".into(), json!(self.top_p));
        sec.insert("MaxTokens".into(), json!(self.max_tokens));
        sec.insert("Stream".into(), json!(self.stream));
        sec.insert("AgentMode".into(), json!(self.mode.key()));
        sec.insert("AgentShell".into(), json!(if self.shell == "powershell" { "powershell" } else { "cmd" }));
    }
}

fn shell_from_str(s: &str) -> String {
    match s.trim().to_lowercase().as_str() {
        "powershell" | "pwsh" | "ps" => "powershell".into(),
        _ => "cmd".into(),
    }
}

fn shell_label(s: &str) -> &'static str {
    if s == "powershell" { "PowerShell" } else { "cmd" }
}

// ---------------- 会话持久化 ----------------

pub fn load_conversations(store: &Store) -> (Vec<ChatConversation>, String) {
    let mut out = Vec::new();
    let mut active = String::new();
    let Some(sec) = store.get_section("chat") else { return (out, active) };
    active = cfg_str(Some(sec), "ActiveId", "");
    if let Some(Value::Array(arr)) = sec.get("Conversations") {
        for item in arr {
            let Some(d) = item.as_object() else { continue };
            let mut c = ChatConversation {
                id: cfg_str(Some(d), "id", ""),
                title: cfg_str(Some(d), "title", "新对话"),
                created_at: cfg_str(Some(d), "createdAt", ""),
                updated_at: cfg_str(Some(d), "updatedAt", ""),
                messages: Vec::new(),
            };
            if c.id.is_empty() {
                c.id = new_id();
            }
            if let Some(Value::Array(msgs)) = d.get("messages") {
                for m in msgs {
                    let Some(md) = m.as_object() else { continue };
                    let role = cfg_str(Some(md), "role", "");
                    if role.is_empty() {
                        continue;
                    }
                    let mut cm = ChatMessage {
                        role,
                        content: cfg_str(Some(md), "content", ""),
                        reasoning: cfg_str(Some(md), "reasoning", ""),
                        think_ms: if md.contains_key("thinkMs") { cfg_int(Some(md), "thinkMs", -1) } else { -1 },
                        tool_call_id: cfg_str(Some(md), "tool_call_id", ""),
                        tool_name: cfg_str(Some(md), "name", ""),
                        mode: cfg_str(Some(md), "mode", ""),
                        images: Vec::new(),
                        tool_calls: Vec::new(),
                        streaming: false,
                    };
                    if let Some(Value::Array(imgs)) = md.get("images") {
                        for io in imgs {
                            if let Some(s) = io.as_str() {
                                cm.images.push(s.to_string());
                            }
                        }
                    }
                    if let Some(Value::Array(tcs)) = md.get("tool_calls") {
                        for tc in tcs {
                            let Some(td) = tc.as_object() else { continue };
                            let Some(fnm) = td.get("function").and_then(|v| v.as_object()) else { continue };
                            cm.tool_calls.push(ToolCall {
                                id: cfg_str(Some(td), "id", ""),
                                name: cfg_str(Some(fnm), "name", ""),
                                arguments: cfg_str(Some(fnm), "arguments", ""),
                                running: false,
                                result: cfg_str(Some(td), "result", ""),
                                ok: cfg_bool(Some(td), "ok", false),
                                elapsed_ms: cfg_int(Some(td), "elapsedMs", 0),
                                expanded: cfg_bool(Some(td), "expanded", false),
                            });
                        }
                    }
                    c.messages.push(cm);
                }
            }
            if !c.messages.is_empty() {
                if c.title.trim().is_empty() {
                    c.title = make_title(&c.messages[0].content);
                }
                out.push(c);
            }
        }
    }
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    (out, active)
}

pub fn save_conversations(store: &mut Store, convs: &[ChatConversation], active_id: &str) {
    let mut arr = Vec::new();
    for c in convs {
        if c.messages.is_empty() {
            continue;
        }
        let msgs: Vec<Value> = c.messages.iter().map(message_to_json).collect();
        arr.push(json!({
            "id": c.id,
            "title": c.title,
            "createdAt": c.created_at,
            "updatedAt": c.updated_at,
            "messages": msgs,
        }));
    }
    let sec = store.section("chat");
    sec.insert("Conversations".into(), Value::Array(arr));
    sec.insert("ActiveId".into(), json!(active_id));
}

fn message_to_json(m: &ChatMessage) -> Value {
    let mut d = Map::new();
    d.insert("role".into(), json!(m.role));
    d.insert("content".into(), json!(m.content));
    if !m.reasoning.trim().is_empty() {
        d.insert("reasoning".into(), json!(m.reasoning));
    }
    if m.think_ms >= 0 {
        d.insert("thinkMs".into(), json!(m.think_ms));
    }
    if !m.tool_call_id.trim().is_empty() {
        d.insert("tool_call_id".into(), json!(m.tool_call_id));
    }
    if !m.tool_name.trim().is_empty() {
        d.insert("name".into(), json!(m.tool_name));
    }
    if !m.mode.trim().is_empty() {
        d.insert("mode".into(), json!(m.mode));
    }
    if !m.images.is_empty() {
        d.insert("images".into(), json!(m.images));
    }
    if !m.tool_calls.is_empty() {
        let tcs: Vec<Value> = m
            .tool_calls
            .iter()
            .map(|tc| {
                let mut o = Map::new();
                o.insert("id".into(), json!(tc.id));
                o.insert("type".into(), json!("function"));
                o.insert("function".into(), json!({"name": tc.name, "arguments": tc.arguments}));
                if !tc.result.is_empty() {
                    o.insert("result".into(), json!(tc.result));
                }
                if tc.ok {
                    o.insert("ok".into(), json!(true));
                }
                if tc.elapsed_ms > 0 {
                    o.insert("elapsedMs".into(), json!(tc.elapsed_ms));
                }
                if tc.expanded {
                    o.insert("expanded".into(), json!(true));
                }
                Value::Object(o)
            })
            .collect();
        d.insert("tool_calls".into(), Value::Array(tcs));
    }
    Value::Object(d)
}

// ---------------- 请求体 / 系统提示词 / 工具定义 ----------------

fn completion_url(raw: &str) -> String {
    let mut u = raw.trim().to_string();
    while u.ends_with('/') {
        u.pop();
    }
    if u.to_lowercase().ends_with("/v1") {
        format!("{}/chat/completions", u)
    } else {
        format!("{}/v1/chat/completions", u)
    }
}

pub fn compose_system(mode: ChatMode, base: &str, shell: &str) -> String {
    let mut sb = String::new();
    if !is_blank(base) {
        sb.push_str(base.trim());
        sb.push_str("\r\n\r\n");
    }
    match mode {
        ChatMode::Chat => {
            sb.push_str("【模式：聊天】当前为纯聊天模式：不要调用工具，也不要假装执行了任何文件或命令操作，直接用文字回答用户。");
        }
        ChatMode::Plan => {
            sb.push_str("【模式：计划】你是只读的规划助手，只能读取和分析，禁止修改任何文件或系统状态（Write 不可用，Bash 仅允许只读查询命令）。请先使用只读工具调研，有歧义或需要决策时用 AUK 向用户提问；最后输出清晰的中文执行计划：目标、步骤、涉及的文件/命令、风险与验证方式。不要声称已执行修改。");
            sb.push_str("\r\n");
            sb.push_str(&format!("Bash 默认 shell：{}。", shell_label(shell)));
        }
        ChatMode::Execute => {
            sb.push_str("【模式：执行】你可以完全访问用户电脑：使用 Read 读取文件、Write 写入文件、Bash 执行命令、AUK 向用户提问。请先了解现状再动手；涉及删除、覆盖、安装软件、修改系统设置、联网上传等不可逆或有风险的操作，先用 AUK 征得用户确认；完成后简要汇报做了什么与验证结果。");
            sb.push_str("\r\n\r\n");
            sb.push_str("【Write 长度纪律】单次 Write 的 content 不得超过约 120 行或 4KB。需要写长文件时必须分段：第一次调用 Write（不带 append）创建文件并写入开头部分，之后每次调用 Write 且把 append 设为 true 继续追加下一段，直到写完；最后可用 Read 抽查关键位置确认完整。严禁在一次 Write 中输出整个长文件——那样内容会被截断导致文件损坏。");
            sb.push_str("\r\n");
            sb.push_str("【Write 局部修改】修改已有文件优先用按行编辑而不是整文件重写：insert_after/insert_before 在指定行之后/之前插入 content（行号与 Read 显示一致，insert_after=0 表示文件开头），delete_start/delete_end 删除一段连续行。一次调用只做一种操作。");
            sb.push_str("\r\n");
            sb.push_str(&format!("Bash 默认 shell：{}。", shell_label(shell)));
        }
    }
    sb
}

pub fn tool_definitions(mode: ChatMode) -> Option<Value> {
    if mode == ChatMode::Chat {
        return None;
    }
    let prop = |ty: &str, desc: &str| json!({"type": ty, "description": desc});
    let mut tools = Vec::new();
    let read_params = json!({
        "type": "object",
        "properties": {
            "path": prop("string", "文件或目录路径（绝对路径，或相对于启动器工作目录）"),
            "start_line": prop("integer", "起始行号（从 1 开始，可选）"),
            "end_line": prop("integer", "结束行号（可选，默认最多 400 行）")
        },
        "required": ["path"]
    });
    tools.push(json!({"type":"function","function":{"name":"Read","description":"读取本地文本文件（带行号）或列出目录内容。适合查看代码、配置、日志等。","parameters":read_params}}));
    if mode == ChatMode::Execute {
        let write_params = json!({
            "type": "object",
            "properties": {
                "path": prop("string", "目标文件路径"),
                "content": prop("string", "要写入的文本内容。覆盖、追加、插入行时必填；仅删除行时可省略。"),
                "append": prop("boolean", "true 时追加到文件末尾而不是覆盖。写长文件时第一次不带此参数，之后每次都设为 true。"),
                "insert_after": prop("integer", "在已有文件的第 N 行之后插入 content（行号从 1 开始，与 Read 显示的行号一致；0 表示插入到文件开头）。不能与 append/insert_before/delete_* 同时使用。"),
                "insert_before": prop("integer", "在已有文件的第 N 行之前插入 content（行号从 1 开始）。不能与 append/insert_after/delete_* 同时使用。"),
                "delete_start": prop("integer", "要删除的起始行号（从 1 开始）。与 delete_end 配合可删除一段连续行。"),
                "delete_end": prop("integer", "要删除的结束行号（含该行，省略时只删 delete_start 这一行）。")
            },
            "required": ["path"]
        });
        tools.push(json!({"type":"function","function":{"name":"Write","description":"把文本内容写入本地文件（UTF-8，自动创建父目录）。默认覆盖整个文件；写长文件必须分段：先写开头，之后每次带 append:true 继续追加，不要试图一次写完。修改已有文件也支持按行编辑：insert_after/insert_before 在指定行之后/之前插入 content，delete_start/delete_end 删除指定行范围（行号从 1 开始，与 Read 显示一致）。一次调用只能执行一种操作。","parameters":write_params}}));
    }
    let bash_params = json!({
        "type": "object",
        "properties": {
            "command": prop("string", "要执行的命令文本"),
            "shell": prop("string", "可选：cmd 或 powershell；省略则使用当前选择"),
            "cwd": prop("string", "可选：工作目录")
        },
        "required": ["command"]
    });
    tools.push(json!({"type":"function","function":{"name":"Bash","description":"在用户电脑上执行 shell 命令并返回退出码与输出。默认使用界面选择的 shell（cmd 或 PowerShell），也可用 shell 参数临时指定。","parameters":bash_params}}));
    let auk_params = json!({
        "type": "object",
        "properties": {
            "question": prop("string", "要问用户的问题"),
            "options": {
                "type": "array",
                "description": "选项列表（建议 2-5 个）",
                "items": {"anyOf": [
                    {"type": "string"},
                    {"type": "object", "properties": {"label": prop("string", "选项文本"), "description": prop("string", "选项说明（可选）")}, "required": ["label"]}
                ]}
            },
            "multi_select": prop("boolean", "是否允许多选，默认 false"),
            "allow_custom": prop("boolean", "是否允许用户输入自定义答案，默认 true")
        },
        "required": ["question", "options"]
    });
    tools.push(json!({"type":"function","function":{"name":"AUK","description":"向用户提出一个选择题（可附带选项说明）。当需要用户做决定、补充需求或确认危险操作时使用；会等待用户回答后返回结果。","parameters":auk_params}}));
    Some(Value::Array(tools))
}

// ---------------- 消息构建与历史清理 ----------------

/// 把 ChatMessage 列表转成 OpenAI API 消息（含多模态 content 数组）。
pub fn build_api_messages(history: &[ChatMessage]) -> Vec<Value> {
    let mut out = Vec::new();
    for m in history {
        if m.is_notice() {
            continue;
        }
        if m.role.eq_ignore_ascii_case("user") {
            let mut d = Map::new();
            d.insert("role".into(), json!("user"));
            if !m.images.is_empty() {
                let mut parts = vec![json!({"type": "text", "text": m.content})];
                for img in &m.images {
                    parts.push(json!({"type": "image_url", "image_url": {"url": img}}));
                }
                d.insert("content".into(), Value::Array(parts));
            } else {
                d.insert("content".into(), json!(m.content));
            }
            out.push(Value::Object(d));
        } else if m.role.eq_ignore_ascii_case("assistant") {
            let mut d = Map::new();
            d.insert("role".into(), json!("assistant"));
            d.insert("content".into(), json!(m.content));
            if !m.tool_calls.is_empty() {
                let tcs: Vec<Value> = m
                    .tool_calls
                    .iter()
                    .map(|tc| json!({"id": tc.id, "type": "function", "function": {"name": tc.name, "arguments": tc.arguments}}))
                    .collect();
                d.insert("tool_calls".into(), Value::Array(tcs));
            }
            out.push(Value::Object(d));
        } else if m.is_tool() {
            let mut d = Map::new();
            d.insert("role".into(), json!("tool"));
            d.insert("tool_call_id".into(), json!(m.tool_call_id));
            if !m.tool_name.trim().is_empty() {
                d.insert("name".into(), json!(m.tool_name));
            }
            d.insert("content".into(), json!(m.content));
            out.push(Value::Object(d));
        }
    }
    out
}

fn is_empty_content(m: &Value) -> bool {
    match m.get("content") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.trim().is_empty(),
        Some(Value::Array(arr)) => {
            let mut text = String::new();
            for p in arr {
                if let Some(t) = p.get("text").and_then(|v| v.as_str()) {
                    text.push_str(t);
                }
            }
            text.trim().is_empty()
        }
        _ => false,
    }
}

fn sanitize_history(msgs: Vec<Value>) -> Vec<Value> {
    let n = msgs.len();
    let mut start = n.saturating_sub(MAX_HISTORY);
    while start < n && msgs[start].get("role").and_then(|v| v.as_str()) == Some("tool") {
        start += 1;
    }
    let mut kept: Vec<Value> = Vec::new();
    for m in msgs.into_iter().skip(start) {
        let role = m.get("role").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let has_tc = m.get("tool_calls").and_then(|v| v.as_array()).map(|a| !a.is_empty()).unwrap_or(false);
        if role == "assistant" && !has_tc && is_empty_content(&m) {
            continue;
        }
        kept.push(m);
    }
    let strip = if let Some(last) = kept.last() {
        last.get("role").and_then(|v| v.as_str()) == Some("assistant")
            && last.get("tool_calls").and_then(|v| v.as_array()).map(|a| !a.is_empty()).unwrap_or(false)
    } else {
        false
    };
    if strip {
        let last = kept.last_mut().unwrap();
        let empty = is_empty_content(last);
        if let Some(o) = last.as_object_mut() {
            o.remove("tool_calls");
        }
        if empty {
            kept.pop();
        }
    }
    kept
}

/// 发给服务端的消息副本：只保留 OpenAI 兼容字段，剥离本地附加元数据。
fn for_body_messages(msgs: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for m in msgs {
        let Some(d) = m.as_object() else { continue };
        let role = d.get("role").and_then(|v| v.as_str()).unwrap_or("");
        let mut o = Map::new();
        o.insert("role".into(), json!(role));
        if let Some(c) = d.get("content") {
            o.insert("content".into(), c.clone());
        }
        if role == "tool" {
            if let Some(v) = d.get("tool_call_id") {
                o.insert("tool_call_id".into(), v.clone());
            }
            if let Some(v) = d.get("name") {
                o.insert("name".into(), v.clone());
            }
        }
        if let Some(Value::Array(tcs)) = d.get("tool_calls") {
            if !tcs.is_empty() {
                let mut arr = Vec::new();
                for tco in tcs {
                    let Some(src) = tco.as_object() else { continue };
                    let Some(fn_src) = src.get("function").and_then(|v| v.as_object()) else { continue };
                    arr.push(json!({
                        "id": src.get("id").and_then(|v| v.as_str()).unwrap_or(""),
                        "type": "function",
                        "function": {
                            "name": fn_src.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                            "arguments": fn_src.get("arguments").and_then(|v| v.as_str()).unwrap_or("")
                        }
                    }));
                }
                o.insert("tool_calls".into(), Value::Array(arr));
            }
        }
        out.push(Value::Object(o));
    }
    out
}

// ---------------- 工具执行 ----------------

fn arg_str(args: &Map<String, Value>, key: &str) -> String {
    match args.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

fn try_to_int(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn try_to_bool(v: Option<&Value>, def: bool) -> bool {
    match v {
        None | Some(Value::Null) => def,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => match s.trim().to_lowercase().as_str() {
            "true" | "1" | "yes" => true,
            "false" | "0" | "no" => false,
            _ => def,
        },
        Some(_) => def,
    }
}

fn resolve_path(cwd: &str, p: &str) -> String {
    let mut raw = p.trim().to_string();
    if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        raw = raw[1..raw.len() - 1].to_string();
    }
    if Path::new(&raw).is_absolute() {
        return raw;
    }
    if !is_blank(cwd) {
        return Path::new(cwd).join(&raw).to_string_lossy().to_string();
    }
    raw
}

fn truncate_chars(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    let head = max / 2;
    let tail = max / 4;
    let omitted = chars.len() - head - tail;
    format!(
        "{}\r\n…（内容过长，已省略 {} 字）…\r\n{}",
        chars[..head].iter().collect::<String>(),
        omitted,
        chars[chars.len() - tail..].iter().collect::<String>()
    )
}

fn tail_truncate(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    format!(
        "…（前部输出过长，已省略 {} 字）\r\n{}",
        chars.len() - max,
        chars[chars.len() - max..].iter().collect::<String>()
    )
}

fn human_size(n: u64) -> String {
    if n < 1024 {
        format!("{} B", n)
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else if n < 1024 * 1024 * 1024 {
        format!("{:.1} MB", n as f64 / 1048576.0)
    } else {
        format!("{:.2} GB", n as f64 / 1073741824.0)
    }
}

/// 把文本拆成逻辑行：\r\n 与 \r 归一为 \n；文件以换行结尾时不计入多余空行。
fn split_lines(text: &str) -> (Vec<String>, bool) {
    let t = text.replace("\r\n", "\n").replace('\r', "\n");
    let trailing = t.ends_with('\n');
    let t = if trailing { &t[..t.len() - 1] } else { &t[..] };
    if t.is_empty() && !trailing {
        return (Vec::new(), trailing);
    }
    (t.split('\n').map(|s| s.trim_end_matches('\r').to_string()).collect(), trailing)
}

fn read_opt_int(args: &Map<String, Value>, key: &str) -> Result<Option<i64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match try_to_int(Some(v)) {
            Some(n) => Ok(Some(n)),
            None => Err(format!("错误：{} 必须是整数", key)),
        },
    }
}

fn execute_tool(
    mode: ChatMode,
    default_shell: &str,
    cwd: &str,
    name: &str,
    args_raw: &str,
    tx: &Sender<ChatEvent>,
    cancel: &Arc<AtomicBool>,
) -> (String, bool, i64) {
    let started = Instant::now();
    let raw_trim = args_raw.trim();
    let args: Map<String, Value> = if raw_trim.is_empty() {
        Map::new()
    } else {
        match serde_json::from_str::<Value>(raw_trim) {
            Ok(Value::Object(m)) => m,
            _ => {
                return (format!("参数不是合法 JSON：{}", truncate_chars(raw_trim, 200)), false, 0);
            }
        }
    };
    let nm = name.trim().to_lowercase();
    let (output, ok, mut elapsed_ms) = match nm.as_str() {
        "read" => {
            let (o, k) = tool_read(&args, cwd);
            (o, k, 0)
        }
        "write" => {
            let (o, k) = tool_write(&args, mode, cwd);
            (o, k, 0)
        }
        "bash" | "shell" => {
            let (o, k, ms) = tool_bash(&args, mode, default_shell, cwd, cancel);
            (o, k, ms)
        }
        "auk" | "askuser" => {
            let (o, k, ms) = tool_auk(&args, tx, cancel);
            (o, k, ms)
        }
        _ => (format!("未知工具：{}（可用工具：Read / Write / Bash / AUK）", name), false, 0),
    };
    if elapsed_ms == 0 {
        elapsed_ms = started.elapsed().as_millis() as i64;
    }
    (output, ok, elapsed_ms)
}

fn tool_read(args: &Map<String, Value>, cwd: &str) -> (String, bool) {
    let raw_path = arg_str(args, "path");
    if raw_path.trim().is_empty() {
        return ("错误：缺少 path 参数".into(), false);
    }
    let path = resolve_path(cwd, &raw_path);
    let p = Path::new(&path);
    let meta = match fs::metadata(p) {
        Ok(m) => m,
        Err(_) => {
            return (format!("读取失败：{}（不存在）", path), false);
        }
    };
    if meta.is_dir() {
        let mut items: Vec<String> = Vec::new();
        match fs::read_dir(p) {
            Ok(rd) => {
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                    if is_dir {
                        items.push(format!("[DIR]  {}/", name));
                    } else {
                        let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                        items.push(format!("[FILE] {:<50} {:>10}", name, human_size(size)));
                    }
                }
            }
            Err(e) => return (format!("读取失败：{}（{}）", path, e), false),
        }
        items.sort();
        let mut lines: Vec<String> = vec![format!("目录：{}（{} 项）", path, items.len())];
        let show = items.len().min(300);
        for it in items.iter().take(show) {
            lines.push(format!("  {}", it));
        }
        if items.len() > 300 {
            lines.push(format!("  ... 其余 {} 项省略", items.len() - 300));
        }
        return (lines.join("\n"), true);
    }
    let bytes = match fs::read(p) {
        Ok(b) => b,
        Err(e) => return (format!("读取失败：{}（{}）", path, e), false),
    };
    let text = String::from_utf8_lossy(&bytes).to_string();
    let nul_count = text.chars().take(1024).filter(|c| *c == '\0').count();
    if nul_count > 8 {
        return (
            format!(
                "{} 不是 UTF-8 文本文件（{} 字节，二进制或图片文件；如需分析图片请让用户在对话中附带图片）",
                path,
                bytes.len()
            ),
            false,
        );
    }
    let mut start_line: i64 = 1;
    if let Some(n) = try_to_int(args.get("start_line")) {
        if n > 1 {
            start_line = n;
        }
    }
    let mut end_line: i64 = start_line + 399;
    if let Some(n) = try_to_int(args.get("end_line")) {
        if n >= start_line {
            end_line = n;
        }
    }
    if end_line - start_line > 2000 {
        end_line = start_line + 2000;
    }
    let (all_lines, _) = split_lines(&text);
    let total = all_lines.len() as i64;
    let mut out = String::new();
    let mut row = start_line;
    while row <= end_line && row <= total {
        out.push_str(&format!("{:>5}| {}\n", row, all_lines[(row - 1) as usize]));
        row += 1;
    }
    if total == 0 {
        out.push_str("（空文件）\n");
    } else if row <= total {
        out.push_str(&format!(
            "…（文件共 {} 行，仅显示 {}..{} 行，可用 start_line/end_line 继续读取）\n",
            total, start_line, end_line
        ));
    }
    if total > 0 && start_line > total {
        out.push_str(&format!("（文件共 {} 行，起始行超出范围）\n", total));
    }
    (truncate_chars(&out, 28000), true)
}

fn tool_write(args: &Map<String, Value>, mode: ChatMode, cwd: &str) -> (String, bool) {
    if mode != ChatMode::Execute {
        return ("错误：当前模式不允许写入文件（只有「执行」模式可以写入）。".into(), false);
    }
    let raw_path = arg_str(args, "path");
    if raw_path.trim().is_empty() {
        return ("错误：缺少 path 参数".into(), false);
    }
    let content = arg_str(args, "content");
    let has_content = matches!(args.get("content"), Some(v) if !v.is_null());
    let append = try_to_bool(args.get("append"), false);
    let full_p = resolve_path(cwd, &raw_path);

    let after_line = match read_opt_int(args, "insert_after") {
        Ok(v) => v,
        Err(e) => return (e, false),
    };
    let before_line = match read_opt_int(args, "insert_before") {
        Ok(v) => v,
        Err(e) => return (e, false),
    };
    let del_start = match read_opt_int(args, "delete_start") {
        Ok(v) => v,
        Err(e) => return (e, false),
    };
    let del_end = match read_opt_int(args, "delete_end") {
        Ok(v) => v,
        Err(e) => return (e, false),
    };

    if del_end.is_some() && del_start.is_none() {
        return ("错误：delete_end 需要与 delete_start 一起使用".into(), false);
    }
    let mut op_count = 0;
    if after_line.is_some() {
        op_count += 1;
    }
    if before_line.is_some() {
        op_count += 1;
    }
    if del_start.is_some() {
        op_count += 1;
    }
    if op_count > 1 {
        return (
            "错误：一次 Write 只能执行一种操作（insert_after / insert_before / delete_start..delete_end 只能选一个）".into(),
            false,
        );
    }
    let line_op = op_count > 0;
    if line_op && append {
        return ("错误：append 不能与插入行或删除行同时使用".into(), false);
    }
    if del_start.is_some() && has_content && !content.is_empty() {
        return ("错误：删除行操作不接受 content；如需替换请先删除再插入，或直接覆盖写入".into(), false);
    }

    if !line_op {
        if !has_content {
            return ("错误：缺少 content 参数（只有删除行时可以不填）".into(), false);
        }
        let p = Path::new(&full_p);
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                if let Err(e) = fs::create_dir_all(parent) {
                    return (format!("写入失败 {}：{}", full_p, e), false);
                }
            }
        }
        let res = if append {
            use std::io::Write;
            fs::OpenOptions::new().create(true).append(true).open(p).and_then(|mut f| f.write_all(content.as_bytes()))
        } else {
            fs::write(p, content.as_bytes())
        };
        return match res {
            Ok(_) => (
                format!("{} {}（{} 字节）", if append { "已追加" } else { "已写入" }, full_p, content.len()),
                true,
            ),
            Err(e) => (format!("写入失败 {}：{}", full_p, e), false),
        };
    }

    // ---- 按行编辑：插入行 / 删除行 ----
    let p = Path::new(&full_p);
    if !p.is_file() {
        return (format!("错误：文件不存在，无法按行编辑：{}（新建文件请直接写入 content）", full_p), false);
    }
    let bytes = match fs::read(p) {
        Ok(b) => b,
        Err(e) => return (format!("编辑失败 {}：{}", full_p, e), false),
    };
    let has_bom = bytes.len() >= 3 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF;
    let off = if has_bom { 3 } else { 0 };
    let text = String::from_utf8_lossy(&bytes[off..]).to_string();
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let (mut lines, trailing_nl) = split_lines(&text);
    let total = lines.len() as i64;

    let write_back = |lines: &[String], trailing_nl: bool| -> Result<(), String> {
        let mut out_text = lines.join(nl);
        if trailing_nl && !lines.is_empty() {
            out_text.push_str(nl);
        }
        let mut data: Vec<u8> = Vec::with_capacity(out_text.len() + 3);
        if has_bom {
            data.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        }
        data.extend_from_slice(out_text.as_bytes());
        fs::write(p, data).map_err(|e| e.to_string())
    };

    if after_line.is_some() || before_line.is_some() {
        if !has_content {
            return ("错误：插入行需要提供 content 参数".into(), false);
        }
        let mut c = content.clone();
        if c.ends_with("\r\n") {
            c.truncate(c.len() - 2);
        } else if c.ends_with('\n') || c.ends_with('\r') {
            c.truncate(c.len() - 1);
        }
        let ins: Vec<String> = c.replace("\r\n", "\n").replace('\r', "\n").split('\n').map(|s| s.to_string()).collect();
        let at: usize;
        let where_s;
        if let Some(after) = after_line {
            if after < 0 || after > total {
                return (
                    format!(
                        "错误：insert_after 超出范围（有效值 0..{}，文件现有 {} 行；0 表示文件开头）",
                        total, total
                    ),
                    false,
                );
            }
            at = after as usize;
            where_s = if after == 0 { "文件开头".to_string() } else { format!("第 {} 行后", after) };
        } else {
            let before = before_line.unwrap_or(0);
            if before < 1 || before > total {
                return (
                    format!(
                        "错误：insert_before 超出范围（有效值 1..{}，文件现有 {} 行；在末尾插入请用 insert_after={}）",
                        total, total, total
                    ),
                    false,
                );
            }
            at = (before - 1) as usize;
            where_s = format!("第 {} 行前", before);
        }
        let ins_count = ins.len();
        for (k, line) in ins.into_iter().enumerate() {
            lines.insert(at + k, line);
        }
        if let Err(e) = write_back(&lines, trailing_nl) {
            return (format!("编辑失败 {}：{}", full_p, e), false);
        }
        return (
            format!("已在 {} {}插入 {} 行（文件现有 {} 行）", full_p, where_s, ins_count, lines.len()),
            true,
        );
    }

    let ds = del_start.unwrap_or(0);
    let de = del_end.unwrap_or(ds);
    if total == 0 {
        return (format!("错误：文件为空，没有可删除的行：{}", full_p), false);
    }
    if ds < 1 || de < ds || de > total {
        return (
            format!(
                "错误：删除范围无效（delete_start={}，delete_end={}，文件现有 {} 行）",
                ds, de, total
            ),
            false,
        );
    }
    let removed = (de - ds + 1) as usize;
    lines.drain((ds - 1) as usize..(ds - 1) as usize + removed);
    if let Err(e) = write_back(&lines, trailing_nl) {
        return (format!("编辑失败 {}：{}", full_p, e), false);
    }
    let range = if removed == 1 { format!("{}", ds) } else { format!("{}..{}", ds, de) };
    (
        format!("已删除 {} 第 {} 行（共 {} 行，文件现有 {} 行）", full_p, range, removed, lines.len()),
        true,
    )
}

// ---------------- 计划模式 Bash 只读校验 ----------------

fn plan_bash_allowed(cmd: &str) -> Result<(), String> {
    if cmd.trim().is_empty() {
        return Err("命令为空".into());
    }
    let segs = bash_parse_segments(cmd)?;
    if segs.is_empty() {
        return Err("命令为空".into());
    }
    for seg in &segs {
        plan_bash_segment_allowed(seg)?;
    }
    Ok(())
}

/// 按 & | ; 与换行拆段（引号内不拆），同时拦截写重定向与命令替换。
fn bash_parse_segments(cmd: &str) -> Result<Vec<Vec<String>>, String> {
    let text = cmd.replace("2>&1", "    ").replace("2>nul", "    ");
    let chars: Vec<char> = text.chars().collect();
    let mut segs: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut sb = String::new();
    let mut in_quote = false;
    let mut qc = ' ';
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if in_quote {
            if ch == qc {
                in_quote = false;
            } else {
                sb.push(ch);
            }
        } else if ch == '>' {
            return Err("计划模式禁止输出重定向".into());
        } else if ch == '`' {
            return Err("计划模式禁止使用命令替换".into());
        } else if ch == '$' && i + 1 < chars.len() && chars[i + 1] == '(' {
            return Err("计划模式禁止使用命令替换".into());
        } else if ch == '"' || ch == '\'' {
            in_quote = true;
            qc = ch;
        } else if ch == ' ' || ch == '\t' {
            if !sb.is_empty() {
                cur.push(std::mem::take(&mut sb));
            }
        } else if ch == '&' || ch == '|' || ch == ';' || ch == '\n' || ch == '\r' {
            if !sb.is_empty() {
                cur.push(std::mem::take(&mut sb));
            }
            if !cur.is_empty() {
                segs.push(std::mem::take(&mut cur));
            }
        } else {
            sb.push(ch);
        }
        i += 1;
    }
    if in_quote {
        return Err("命令引号未闭合".into());
    }
    if !sb.is_empty() {
        cur.push(sb);
    }
    if !cur.is_empty() {
        segs.push(cur);
    }
    Ok(segs)
}

fn bash_tool_name(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    let mut t = match t.rfind(|c| c == '\\' || c == '/') {
        Some(pos) => &t[pos + 1..],
        None => t,
    }
    .to_lowercase();
    for ext in [".exe", ".com", ".bat", ".cmd"] {
        if t.ends_with(ext) {
            t.truncate(t.len() - ext.len());
            break;
        }
    }
    t
}

fn plan_version_only(args: &[String], tool: &str) -> Result<(), String> {
    if args.is_empty() {
        return Err(format!("计划模式下 {} 仅允许查看版本/帮助", tool));
    }
    for a in args {
        if matches!(
            a.as_str(),
            "-v" | "--version" | "-version" | "-h" | "--help" | "/?" | "-?" | "--info" | "--list-sdks" | "--list-runtimes"
        ) {
            continue;
        }
        return Err(format!("计划模式下 {} 仅允许查看版本/帮助，已拒绝参数：{}", tool, a));
    }
    Ok(())
}

fn plan_curl_allowed(args: &[String]) -> Result<(), String> {
    for a in args {
        let bad = a == "-o"
            || a.starts_with("--output")
            || a == "--remote-name"
            || a == "--remote-name-all"
            || a == "-t"
            || a.starts_with("--upload-file")
            || a == "-d"
            || a.starts_with("--data")
            || a.starts_with("--json")
            || a == "-f"
            || a.starts_with("--form")
            || a == "-x"
            || a.starts_with("--request")
            || a == "-c"
            || a.starts_with("--cookie-jar")
            || a.starts_with("--dump-header")
            || a == "-k"
            || a.starts_with("--config");
        if bad {
            return Err(format!("计划模式禁止 curl 写文件或发送请求体：{}", a));
        }
    }
    Ok(())
}

fn plan_flags_only(args: &[String], allowed_flags: &str, label: &str) -> Result<(), String> {
    let flags: Vec<&str> = allowed_flags.split_whitespace().collect();
    for a in args {
        if !a.starts_with('-') {
            return Err(format!("计划模式下 {} 不允许位置参数：{}", label, a));
        }
        let ok_flag = flags.iter().any(|f| a == f || (f.ends_with('=') && a.starts_with(*f)));
        if !ok_flag {
            return Err(format!("计划模式下 {} 不允许参数：{}", label, a));
        }
    }
    Ok(())
}

fn plan_git_allowed(args: &[String]) -> Result<(), String> {
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--no-pager" || a == "--no-optional-locks" || a == "-p" {
            i += 1;
            continue;
        } else if a.starts_with('-') {
            return Err(format!("计划模式下 git 仅允许只读子命令，已拒绝全局选项：{}", a));
        } else {
            break;
        }
    }
    if i >= args.len() {
        return Err("计划模式缺少 git 子命令".into());
    }
    let sub = args[i].as_str();
    let rest: Vec<String> = args[i + 1..].to_vec();
    for a in &rest {
        if a.starts_with("--output") {
            return Err("计划模式禁止 git 输出到文件".into());
        }
    }
    match sub {
        "status" | "log" | "diff" | "show" | "blame" | "grep" | "ls-files" | "ls-remote" | "rev-parse" | "describe"
        | "shortlog" | "whatchanged" | "help" | "version" | "show-ref" | "cat-file" | "count-objects" | "merge-base"
        | "name-rev" | "rev-list" | "for-each-ref" => Ok(()),
        "branch" => plan_flags_only(
            &rest,
            "-a -r -v -vv -l --list --all --remotes --verbose --show-current --no-color --color --column --no-column --sort= --format= --abbrev= --contains= --points-at= --merged --no-merged",
            "git branch",
        ),
        "tag" => plan_flags_only(
            &rest,
            "-l --list -n -v --verify --sort= --format= --column --no-column --color --no-color --contains= --points-at= --merged --no-merged",
            "git tag",
        ),
        "remote" => {
            if rest.is_empty() {
                return Ok(());
            }
            if matches!(rest[0].as_str(), "-v" | "--verbose" | "show" | "get-url") {
                return Ok(());
            }
            Err("计划模式下 git remote 仅允许 -v/show/get-url 查询".into())
        }
        "config" => {
            let mut has_read = false;
            for a in &rest {
                if matches!(a.as_str(), "--get" | "--get-all" | "--get-regexp" | "--list" | "-l") {
                    has_read = true;
                }
                if matches!(
                    a.as_str(),
                    "--unset" | "--unset-all" | "--add" | "--replace-all" | "--edit" | "-e" | "--rename-section" | "--remove-section"
                ) {
                    return Err(format!("计划模式禁止修改 git 配置：{}", a));
                }
            }
            if !has_read {
                return Err("计划模式下 git config 仅允许 --get/--get-all/--list 读取".into());
            }
            Ok(())
        }
        "stash" => {
            if rest.is_empty() || matches!(rest[0].as_str(), "list" | "show") {
                Ok(())
            } else {
                Err("计划模式下 git stash 仅允许 list/show".into())
            }
        }
        "reflog" => {
            if rest.is_empty() || rest[0] == "show" {
                Ok(())
            } else {
                Err("计划模式下 git reflog 仅允许 show".into())
            }
        }
        "submodule" => {
            if !rest.is_empty() && matches!(rest[0].as_str(), "status" | "summary") {
                Ok(())
            } else {
                Err("计划模式下 git submodule 仅允许 status/summary".into())
            }
        }
        "worktree" => {
            if rest.is_empty() || rest[0] == "list" {
                Ok(())
            } else {
                Err("计划模式下 git worktree 仅允许 list".into())
            }
        }
        _ => Err(format!("计划模式下 git 仅允许只读子命令，已拒绝：git {}", sub)),
    }
}

fn plan_bash_segment_allowed(toks: &[String]) -> Result<(), String> {
    if toks.is_empty() {
        return Ok(());
    }
    let first = bash_tool_name(&toks[0]);
    if first.is_empty() {
        return Err(format!("计划模式下无法识别的命令：{}", toks[0]));
    }
    let allowed = " dir ls type cat more head tail get-content get-childitem gci gc findstr select-string sls where which whoami hostname pwd echo ver set env printenv tree ping ipconfig nvidia-smi systeminfo tasklist ps get-process get-service find wc sort uniq stat file less du df netstat cd chdir test-path get-item gi get-location gl write-output git reg wmic python python3 py node cargo rustc java dotnet ffprobe curl ";
    if !allowed.contains(&format!(" {} ", first)) {
        return Err(format!("计划模式下 Bash 仅允许只读查询命令，已拒绝：{}", toks[0]));
    }
    let args: Vec<String> = toks[1..].iter().map(|s| s.to_lowercase()).collect();
    match first.as_str() {
        "git" => plan_git_allowed(&args)?,
        "reg" => {
            if args.is_empty() || args[0] != "query" {
                return Err("计划模式下 reg 仅允许 query 查询".into());
            }
        }
        "wmic" => {
            for a in &args {
                if matches!(a.as_str(), "call" | "create" | "delete" | "set") {
                    return Err(format!("计划模式下 wmic 仅允许查询，禁止「{}」", a));
                }
            }
        }
        "python" | "python3" | "py" | "node" | "cargo" | "rustc" | "java" | "dotnet" => {
            plan_version_only(&args, &first)?;
        }
        "curl" => plan_curl_allowed(&args)?,
        "ipconfig" => {
            for a in &args {
                if matches!(a.as_str(), "/release" | "/renew" | "/flushdns" | "/registerdns" | "/setclassid") {
                    return Err(format!("计划模式禁止修改网络配置：{}", a));
                }
            }
        }
        "nvidia-smi" => {
            for a in &args {
                if a.starts_with("-pm")
                    || a.starts_with("-lgc")
                    || a.starts_with("-lmc")
                    || a.starts_with("-rgc")
                    || a.starts_with("-rmc")
                    || a.starts_with("-pl")
                    || a.starts_with("--power-limit")
                    || a.starts_with("-ac")
                    || a.starts_with("-rac")
                    || a.starts_with("-caa")
                    || a.starts_with("--gpu-reset")
                    || a == "-r"
                {
                    return Err(format!("计划模式禁止修改显卡状态：{}", a));
                }
            }
        }
        "hostname" => {
            if !args.is_empty() {
                return Err("计划模式下 hostname 不允许带参数（会修改计算机名）".into());
            }
        }
        "sort" => {
            for a in &args {
                if a == "/o" || a.starts_with("/o:") {
                    return Err("计划模式禁止 sort 写输出文件".into());
                }
            }
        }
        "find" => {
            for a in &args {
                if matches!(
                    a.as_str(),
                    "-delete" | "-exec" | "-execdir" | "-ok" | "-okdir" | "-fprint" | "-fprint0" | "-fprintf" | "-fls"
                ) {
                    return Err(format!("计划模式禁止 find 使用破坏性/执行参数：{}", a));
                }
            }
        }
        _ => {}
    }
    for a in &args {
        if a.starts_with("--output")
            || matches!(
                a.as_str(),
                "out-file"
                    | "set-content"
                    | "add-content"
                    | "clear-content"
                    | "new-item"
                    | "remove-item"
                    | "invoke-expression"
                    | "downloadstring"
                    | "downloadfile"
                    | "--fix"
                    | "--write"
            )
        {
            return Err(format!("计划模式只读限制：参数包含写操作「{}」", a));
        }
    }
    Ok(())
}

fn kill_tree(pid: u32) {
    let _ = Command::new("taskkill.exe")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn tool_bash(
    args: &Map<String, Value>,
    mode: ChatMode,
    default_shell: &str,
    cwd: &str,
    cancel: &Arc<AtomicBool>,
) -> (String, bool, i64) {
    let started = Instant::now();
    let command = arg_str(args, "command");
    if command.trim().is_empty() {
        return ("错误：缺少 command 参数".into(), false, started.elapsed().as_millis() as i64);
    }
    if mode == ChatMode::Plan {
        if let Err(why) = plan_bash_allowed(&command) {
            return (format!("错误：{}", why), false, started.elapsed().as_millis() as i64);
        }
    }
    let sh_arg = arg_str(args, "shell");
    let shell = if !is_blank(&sh_arg) { shell_from_str(&sh_arg) } else { shell_from_str(default_shell) };
    let mut work_dir = cwd.to_string();
    let c_arg = arg_str(args, "cwd");
    if !is_blank(&c_arg) {
        let p = resolve_path(cwd, &c_arg);
        if Path::new(&p).is_dir() {
            work_dir = p;
        }
    }
    if work_dir.trim().is_empty() || !Path::new(&work_dir).is_dir() {
        work_dir = std::env::current_dir().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    }

    let mut cmd = if shell == "cmd" {
        let mut c = Command::new("cmd.exe");
        c.args(["/C", &format!("chcp 65001>nul & {}", command)]);
        c
    } else {
        let ps_cmd = format!(
            "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; $OutputEncoding=[System.Text.Encoding]::UTF8; {}",
            command.replace('"', "\\\"")
        );
        let mut c = Command::new("powershell.exe");
        c.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &ps_cmd]);
        c
    };
    cmd.current_dir(&work_dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (format!("无法启动 shell：{}", e), false, started.elapsed().as_millis() as i64),
    };
    let pid = child.id();
    let out_buf = Arc::new(Mutex::new(String::new()));
    let err_buf = Arc::new(Mutex::new(String::new()));
    let out_handle = {
        let buf = out_buf.clone();
        let so = child.stdout.take();
        std::thread::spawn(move || {
            if let Some(mut r) = so {
                let mut bytes = Vec::new();
                let _ = r.read_to_end(&mut bytes);
                *buf.lock().unwrap_or_else(|e| e.into_inner()) = String::from_utf8_lossy(&bytes).to_string();
            }
        })
    };
    let err_handle = {
        let buf = err_buf.clone();
        let se = child.stderr.take();
        std::thread::spawn(move || {
            if let Some(mut r) = se {
                let mut bytes = Vec::new();
                let _ = r.read_to_end(&mut bytes);
                *buf.lock().unwrap_or_else(|e| e.into_inner()) = String::from_utf8_lossy(&bytes).to_string();
            }
        })
    };
    let timeout_ms: u64 = 180_000;
    let mut killed = String::new();
    let mut status: Option<std::process::ExitStatus> = None;
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                status = Some(st);
                break;
            }
            Ok(None) => {}
            Err(_) => break,
        }
        if cancel.load(Ordering::Relaxed) {
            kill_tree(pid);
            killed = "cancelled".into();
            let _ = child.wait();
            break;
        }
        if started.elapsed().as_millis() as u64 > timeout_ms {
            kill_tree(pid);
            killed = "timeout".into();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let _ = out_handle.join();
    let _ = err_handle.join();
    let mut text = out_buf.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let err_text = err_buf.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if !err_text.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&err_text);
    }
    let mut exit_code = "unknown".to_string();
    let mut ok = false;
    if killed.is_empty() {
        if let Some(st) = status {
            exit_code = st.code().unwrap_or(-1).to_string();
            ok = st.code() == Some(0);
        }
    } else {
        exit_code = killed.clone();
    }
    let mut result = format!("[exit {}]\r\n{}", exit_code, text.trim_end());
    if killed == "cancelled" {
        result.push_str("（已取消）");
    }
    (tail_truncate(&result, 24000), ok, started.elapsed().as_millis() as i64)
}

fn tool_auk(args: &Map<String, Value>, tx: &Sender<ChatEvent>, cancel: &Arc<AtomicBool>) -> (String, bool, i64) {
    let started = Instant::now();
    let question = arg_str(args, "question");
    if question.trim().is_empty() {
        return ("错误：缺少 question 参数".into(), false, started.elapsed().as_millis() as i64);
    }
    let mut options: Vec<AskOption> = Vec::new();
    if let Some(arr) = args.get("options").and_then(|v| v.as_array()) {
        for o in arr {
            if let Some(s) = o.as_str() {
                options.push(AskOption { label: s.to_string(), description: String::new() });
            } else if let Some(m) = o.as_object() {
                let lbl = m.get("label").and_then(|v| v.as_str()).unwrap_or("");
                if !lbl.trim().is_empty() {
                    let desc = m.get("description").and_then(|v| v.as_str()).unwrap_or("");
                    options.push(AskOption { label: lbl.to_string(), description: desc.to_string() });
                }
            }
        }
    }
    let multi = try_to_bool(args.get("multi_select"), false);
    let allow_custom = try_to_bool(args.get("allow_custom"), true);
    let state = Arc::new(AskState {
        id: format!("ask_{}", new_id()),
        question,
        options,
        multi,
        allow_custom,
        selected: Mutex::new(Vec::new()),
        custom: Mutex::new(String::new()),
        done: Mutex::new(false),
        cv: Condvar::new(),
    });
    let _ = tx.send(ChatEvent::Ask(state.clone()));
    match state.wait(cancel) {
        None => ("用户取消了提问（生成被停止）".into(), false, started.elapsed().as_millis() as i64),
        Some((sel, custom)) => {
            let mut parts: Vec<String> = Vec::new();
            if !sel.is_empty() {
                parts.push(format!("选择：{}", sel.join("；")));
            }
            if !custom.trim().is_empty() {
                parts.push(format!("补充说明：{}", custom.trim()));
            }
            let body = if parts.is_empty() {
                "用户未选择选项，也未填写补充说明。".to_string()
            } else {
                parts.join("\n")
            };
            (format!("用户已回答：\r\n{}", body), true, started.elapsed().as_millis() as i64)
        }
    }
}

// ---------------- HTTP / SSE 请求 ----------------

struct Acc {
    content: String,
    reasoning: String,
    tool_calls: Vec<ToolCall>,
    usage_prompt: i64,
    usage_completion: i64,
    has_usage: bool,
    first_token_ms: i64,
    first_reasoning_ms: i64,
    first_content_ms: i64,
}

impl Acc {
    fn new() -> Self {
        Acc {
            content: String::new(),
            reasoning: String::new(),
            tool_calls: Vec::new(),
            usage_prompt: 0,
            usage_completion: 0,
            has_usage: false,
            first_token_ms: -1,
            first_reasoning_ms: -1,
            first_content_ms: -1,
        }
    }
}

fn mark_first(watch: &Instant, acc: &mut Acc) {
    if acc.first_token_ms < 0 {
        acc.first_token_ms = watch.elapsed().as_millis() as i64;
    }
}

fn shorten(text: &str, max_len: usize) -> String {
    let t = text.replace("\r\n", " ").replace('\n', " ");
    let chars: Vec<char> = t.chars().collect();
    if chars.len() > max_len {
        format!("{}…", chars[..max_len].iter().collect::<String>())
    } else {
        t
    }
}

fn describe_transport_error(t: &ureq::Transport) -> String {
    let msg = t.to_string();
    let low = msg.to_lowercase();
    if low.contains("timed out") || low.contains("timeout") {
        return "请求超时，请检查服务器状态。".into();
    }
    if matches!(t.kind(), ureq::ErrorKind::ConnectionFailed)
        || low.contains("connection failed")
        || low.contains("connection refused")
        || low.contains("failed to lookup")
        || low.contains("dns")
    {
        return "无法连接服务器，请先启动 Basalt 服务器。".into();
    }
    msg
}

fn parse_usage(payload: &Value, acc: &mut Acc) {
    let Some(usage) = payload.get("usage").and_then(|v| v.as_object()) else { return };
    if let Some(n) = try_to_int(usage.get("prompt_tokens")) {
        acc.usage_prompt = n;
        acc.has_usage = true;
    }
    if let Some(n) = try_to_int(usage.get("completion_tokens")) {
        acc.usage_completion = n;
        acc.has_usage = true;
    }
}

/// 处理一行 SSE data；返回 true 表示 [DONE]。
fn handle_sse_data(data: &str, watch: &Instant, tx: &Sender<ChatEvent>, acc: &mut Acc) -> bool {
    if data.is_empty() {
        return false;
    }
    if data == "[DONE]" {
        return true;
    }
    let Ok(payload) = serde_json::from_str::<Value>(data) else { return false };
    if !payload.is_object() {
        return false;
    }
    parse_usage(&payload, acc);
    let Some(choices) = payload.get("choices").and_then(|v| v.as_array()) else { return false };
    let Some(choice) = choices.first() else { return false };
    let Some(delta) = choice.get("delta").and_then(|v| v.as_object()) else { return false };
    if let Some(text) = delta.get("content").and_then(|v| v.as_str()) {
        if !text.is_empty() {
            mark_first(watch, acc);
            if acc.first_content_ms < 0 {
                acc.first_content_ms = watch.elapsed().as_millis() as i64;
            }
            acc.content.push_str(text);
            let _ = tx.send(ChatEvent::Text(text.to_string()));
        }
    }
    if let Some(r) = delta.get("reasoning_content").and_then(|v| v.as_str()) {
        if !r.is_empty() {
            mark_first(watch, acc);
            if acc.first_reasoning_ms < 0 {
                acc.first_reasoning_ms = watch.elapsed().as_millis() as i64;
            }
            acc.reasoning.push_str(r);
            let _ = tx.send(ChatEvent::Reasoning(r.to_string()));
        }
    }
    if let Some(tcs) = delta.get("tool_calls").and_then(|v| v.as_array()) {
        for tco in tcs {
            let Some(obj) = tco.as_object() else { continue };
            let idx = try_to_int(obj.get("index")).unwrap_or(0).max(0) as usize;
            while acc.tool_calls.len() <= idx {
                acc.tool_calls.push(ToolCall::default());
            }
            let slot = &mut acc.tool_calls[idx];
            if let Some(id) = obj.get("id").and_then(|v| v.as_str()) {
                if !id.is_empty() {
                    slot.id = id.to_string();
                }
            }
            if let Some(fn_obj) = obj.get("function").and_then(|v| v.as_object()) {
                if let Some(nm) = fn_obj.get("name").and_then(|v| v.as_str()) {
                    if !nm.is_empty() {
                        slot.name.push_str(nm);
                    }
                }
                if let Some(a) = fn_obj.get("arguments").and_then(|v| v.as_str()) {
                    slot.arguments.push_str(a);
                }
            }
            mark_first(watch, acc);
        }
    }
    false
}

fn finish_non_stream(payload: &Value, watch: &Instant, tx: &Sender<ChatEvent>, acc: &mut Acc) -> Result<(), String> {
    if let Some(err) = payload.get("error").and_then(|v| v.as_object()) {
        let msg = err.get("message").and_then(|v| v.as_str()).unwrap_or("");
        return Err(if !msg.is_empty() { msg.to_string() } else { "服务器返回错误".into() });
    }
    parse_usage(payload, acc);
    let choices = payload.get("choices").and_then(|v| v.as_array());
    let Some(choices) = choices else { return Err("响应中没有 choices".into()) };
    if choices.is_empty() {
        return Err("响应中没有 choices".into());
    }
    let Some(choice) = choices[0].as_object() else { return Err("响应格式不正确".into()) };
    let Some(msg_obj) = choice.get("message").and_then(|v| v.as_object()) else {
        if let Some(t) = choice.get("text").and_then(|v| v.as_str()) {
            mark_first(watch, acc);
            acc.content.push_str(t);
            let _ = tx.send(ChatEvent::Text(t.to_string()));
            return Ok(());
        }
        return Err("响应格式不正确".into());
    };
    if let Some(text) = msg_obj.get("content").and_then(|v| v.as_str()) {
        if !text.is_empty() {
            mark_first(watch, acc);
            if acc.first_content_ms < 0 {
                acc.first_content_ms = watch.elapsed().as_millis() as i64;
            }
            acc.content.push_str(text);
            let _ = tx.send(ChatEvent::Text(text.to_string()));
        }
    }
    if let Some(r) = msg_obj.get("reasoning_content").and_then(|v| v.as_str()) {
        if !r.is_empty() {
            mark_first(watch, acc);
            if acc.first_reasoning_ms < 0 {
                acc.first_reasoning_ms = watch.elapsed().as_millis() as i64;
            }
            acc.reasoning.push_str(r);
            let _ = tx.send(ChatEvent::Reasoning(r.to_string()));
        }
    }
    if let Some(tcs) = msg_obj.get("tool_calls").and_then(|v| v.as_array()) {
        for tco in tcs {
            let Some(obj) = tco.as_object() else { continue };
            let mut item = ToolCall::default();
            item.id = obj.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if let Some(f) = obj.get("function").and_then(|v| v.as_object()) {
                item.name = f.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                item.arguments = match f.get("arguments") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Null) | None => String::new(),
                    Some(other) => other.to_string(),
                };
            }
            acc.tool_calls.push(item);
        }
        if !acc.tool_calls.is_empty() {
            mark_first(watch, acc);
        }
    }
    Ok(())
}

fn do_request(
    ui: &ChatUiState,
    body_msgs: &Value,
    tools: Option<&Value>,
    tx: &Sender<ChatEvent>,
    cancel: &Arc<AtomicBool>,
    acc: &mut Acc,
    watch: &Instant,
) -> Result<(), String> {
    let url = completion_url(&ui.url);
    let mut body = Map::new();
    let model = if ui.model.trim().is_empty() { "basalt" } else { ui.model.trim() };
    body.insert("model".into(), json!(model));
    body.insert("messages".into(), body_msgs.clone());
    body.insert("stream".into(), json!(ui.stream));
    body.insert("temperature".into(), json!(ui.temperature));
    body.insert("top_p".into(), json!(ui.top_p));
    if ui.max_tokens > 0 {
        let mut mt = ui.max_tokens;
        if tools.is_some() && mt < 512 {
            mt = 512;
        }
        body.insert("max_tokens".into(), json!(mt));
    }
    if let Some(t) = tools {
        body.insert("tools".into(), t.clone());
        body.insert("tool_choice".into(), json!("auto"));
    }
    let body_str = Value::Object(body).to_string();
    let http = HttpConfig { github_proxy: String::new(), proxy_url: String::new(), use_system_proxy: false, timeout_sec: 1800 };
    let agent = make_agent(&http, 1800);
    let accept = if ui.stream { "text/event-stream" } else { "application/json" };
    let mut req = agent.post(&url).set("Content-Type", "application/json").set("Accept", accept);
    if !ui.api_key.trim().is_empty() {
        req = req.set("Authorization", &format!("Bearer {}", ui.api_key.trim()));
    }
    let resp = match req.send_string(&body_str) {
        Ok(r) => r,
        Err(ureq::Error::Status(_code, r)) => {
            let detail = r.into_string().unwrap_or_default();
            return Err(format!("HTTP 错误（{}）", shorten(detail.trim(), 400)));
        }
        Err(ureq::Error::Transport(t)) => return Err(describe_transport_error(&t)),
    };
    if ui.stream {
        let mut reader = BufReader::new(resp.into_reader());
        let mut buf: Vec<u8> = Vec::new();
        let mut saw_done = false;
        loop {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            buf.clear();
            let n = match reader.read_until(b'\n', &mut buf) {
                Ok(n) => n,
                Err(_) => break,
            };
            if n == 0 {
                break;
            }
            let line = String::from_utf8_lossy(&buf);
            let t = line.trim();
            if t.is_empty() {
                continue;
            }
            if let Some(rest) = t.strip_prefix("data:") {
                if handle_sse_data(rest.trim(), watch, tx, acc) {
                    saw_done = true;
                    break;
                }
            } else if t.starts_with('{') && acc.content.is_empty() && acc.tool_calls.is_empty() {
                if let Ok(payload) = serde_json::from_str::<Value>(t) {
                    if payload.is_object() {
                        finish_non_stream(&payload, watch, tx, acc)?;
                        saw_done = true;
                        break;
                    }
                }
            }
        }
        if !saw_done
            && !cancel.load(Ordering::Relaxed)
            && acc.content.trim().is_empty()
            && acc.reasoning.trim().is_empty()
            && acc.tool_calls.is_empty()
        {
            return Err("连接被服务器提前关闭，未收到任何内容。".into());
        }
        Ok(())
    } else {
        let raw = resp.into_string().map_err(|e| e.to_string())?;
        let payload: Value = match serde_json::from_str::<Value>(&raw) {
            Ok(v) if v.is_object() => v,
            _ => return Err(format!("服务器返回了无法解析的内容：{}", shorten(&raw, 200))),
        };
        finish_non_stream(&payload, watch, tx, acc)
    }
}

/// 完整的一轮发送（工作线程内执行）：普通对话或代理工具循环。
pub fn run_chat_worker(
    ui: ChatUiState,
    history: Vec<ChatMessage>,
    tx: Sender<ChatEvent>,
    cancel: Arc<AtomicBool>,
) {
    let started = Instant::now();
    let mut stats = RunStats::default();
    let cwd = std::env::current_dir().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    let mut messages = sanitize_history(build_api_messages(&history));
    let sys = compose_system(ui.mode, &ui.system_prompt, &ui.shell);
    if !sys.trim().is_empty() {
        messages.insert(0, json!({"role": "system", "content": sys}));
    }
    let tools = tool_definitions(ui.mode);
    let mut cancelled = false;
    let mut final_error = String::new();
    let mut iter_no = 0i32;
    loop {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        iter_no += 1;
        stats.iterations = iter_no;
        let _ = tx.send(ChatEvent::Iter);
        let watch = Instant::now();
        let mut acc = Acc::new();
        let body_msgs = Value::Array(for_body_messages(&messages));
        let outcome = do_request(&ui, &body_msgs, tools.as_ref(), &tx, &cancel, &mut acc, &watch);
        let outcome_err = match outcome {
            Ok(()) => {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    String::new()
                } else if acc.content.trim().is_empty() && acc.reasoning.trim().is_empty() && acc.tool_calls.is_empty() {
                    "连接被服务器提前关闭，未收到任何内容。".to_string()
                } else {
                    String::new()
                }
            }
            Err(e) => {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    String::new()
                } else {
                    e
                }
            }
        };
        if !outcome_err.is_empty() {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
            } else {
                final_error = outcome_err;
            }
            break;
        }

        if acc.has_usage {
            stats.usage_prompt = acc.usage_prompt;
            stats.usage_completion = acc.usage_completion;
            stats.has_usage = true;
        }
        if stats.first_token_ms < 0 && acc.first_token_ms >= 0 {
            stats.first_token_ms = acc.first_token_ms;
        }

        // 组装 assistant 消息
        let mut tcalls: Vec<Value> = Vec::new();
        let mut tool_calls = acc.tool_calls.clone();
        for (i, tc) in tool_calls.iter_mut().enumerate() {
            let nm = if tc.name.trim().is_empty() { "Read".to_string() } else { tc.name.trim().to_string() };
            let id = if tc.id.trim().is_empty() { format!("call_{}_{}", iter_no, i) } else { tc.id.trim().to_string() };
            tc.id = id.clone();
            tc.name = nm.clone();
            tcalls.push(json!({
                "id": id,
                "type": "function",
                "function": {"name": nm, "arguments": tc.arguments}
            }));
        }
        let has_content = !acc.content.trim().is_empty();
        let mut asst_idx: Option<usize> = None;
        if has_content || !tcalls.is_empty() {
            let mut assistant = Map::new();
            assistant.insert("role".into(), json!("assistant"));
            assistant.insert("content".into(), json!(acc.content));
            if !acc.reasoning.trim().is_empty() {
                assistant.insert("reasoning".into(), json!(acc.reasoning));
                let t_start = if acc.first_reasoning_ms >= 0 { acc.first_reasoning_ms } else { 0 };
                let t_end = if acc.first_content_ms >= 0 { acc.first_content_ms } else { watch.elapsed().as_millis() as i64 };
                let think_ms = (t_end - t_start).max(0);
                assistant.insert("thinkMs".into(), json!(think_ms));
            }
            assistant.insert("mode".into(), json!(ui.mode.label()));
            if !tcalls.is_empty() {
                assistant.insert("tool_calls".into(), Value::Array(tcalls));
            }
            asst_idx = Some(messages.len());
            messages.push(Value::Object(assistant));
        }

        if cancelled {
            break;
        }
        if tool_calls.is_empty() {
            break;
        }

        for tc in &tool_calls {
            let _ = tx.send(ChatEvent::ToolStart { id: tc.id.clone(), name: tc.name.clone(), arguments: tc.arguments.clone() });
            let (output, ok, elapsed) = execute_tool(ui.mode, &ui.shell, &cwd, &tc.name, &tc.arguments, &tx, &cancel);
            let _ = tx.send(ChatEvent::ToolResult {
                id: tc.id.clone(),
                name: tc.name.clone(),
                ok,
                output: output.clone(),
                elapsed_ms: elapsed,
            });
            if let Some(ai) = asst_idx {
                if let Some(arr) = messages[ai].get_mut("tool_calls").and_then(|v| v.as_array_mut()) {
                    for one in arr.iter_mut() {
                        if one.get("id").and_then(|x| x.as_str()) == Some(tc.id.as_str()) {
                            if let Some(o) = one.as_object_mut() {
                                o.insert("ok".into(), json!(ok));
                                o.insert("elapsedMs".into(), json!(elapsed));
                            }
                            break;
                        }
                    }
                }
            }
            messages.push(json!({
                "role": "tool",
                "tool_call_id": tc.id,
                "name": tc.name,
                "content": output
            }));
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
        }
        if cancelled {
            break;
        }
    }

    // 供 UI 持久化：内部消息去掉首条 system
    let mut out_msgs: Vec<Value> = Vec::new();
    for (idx, m) in messages.iter().enumerate() {
        let role = m.get("role").and_then(|x| x.as_str()).unwrap_or("");
        if role == "system" && idx == 0 {
            continue;
        }
        out_msgs.push(m.clone());
    }
    stats.cancelled = cancelled;
    stats.error_text = final_error;
    stats.elapsed_ms = started.elapsed().as_millis() as u64;
    let _ = tx.send(ChatEvent::Done(stats, out_msgs));
}
