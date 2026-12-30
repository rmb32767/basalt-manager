//! 全部 Basalt serve / engine 参数定义（与 VB 版 LaunchParams.vb 一一对应）。

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Text,
    Path,
    Int,
    Num,
    Switch,
    Combo,
    Multi,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Server,
    Engine,
    Entry,
    Cli,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub key: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub kind: Kind,
    pub default_value: &'static str,
    pub hint: &'static str,
    pub scope: Scope,
    pub options: &'static [&'static str],
}

impl Param {
    pub fn command_only(&self) -> bool {
        self.scope == Scope::Cli
    }
}

pub const DEFAULT_LISTEN_HOST: &str = "0.0.0.0";
pub const LOOPBACK_HOST: &str = "127.0.0.1";
pub const DEFAULT_PORT: i32 = 39281;
pub const APP_NAME: &str = "BasaltManager";
pub const APP_VERSION: &str = "1.1.2";
pub const AUTHOR: &str = "rmb32767";
pub const AUTHOR_GITHUB: &str = "github.com/rmb32767";
pub const BASALT_REPO: &str = "jesdga95/basalt";
pub const HF_MIRROR: &str = "https://hf-mirror.com";
pub const HF_OFFICIAL: &str = "https://huggingface.co";
pub const FALLBACK_BASALT_VERSION: &str = "v0.7.3";
pub const GITHUB_API: &str = "https://api.github.com";
pub const GITHUB_PROXY_FALLBACK: &str = "https://gh-proxy.com";
pub const SELF_CHECK_REPO: &str = "jesdga/Gemma-4-Basalt";
pub const SELF_CHECK_MODEL_FILE: &str = "Gemma-4-12B-it-F8.basalt";

macro_rules! p {
    ($k:expr, $l:expr, $g:expr, $kind:ident, $d:expr, $h:expr, $s:ident) => {
        Param { key: $k, label: $l, group: $g, kind: Kind::$kind, default_value: $d, hint: $h, scope: Scope::$s, options: &[] }
    };
    ($k:expr, $l:expr, $g:expr, $kind:ident, $d:expr, $h:expr, $s:ident, [$($o:expr),+]) => {
        Param { key: $k, label: $l, group: $g, kind: Kind::$kind, default_value: $d, hint: $h, scope: Scope::$s, options: &[$($o),+] }
    };
}

pub fn build() -> Vec<Param> {
    vec![
        // 常用
        p!("host", "监听地址", "常用", Text, DEFAULT_LISTEN_HOST, "固定为 0.0.0.0 或 127.0.0.1，由设置页的 API 地址管理；0.0.0.0 会暴露到局域网，请同时设置 api-key", Server),
        p!("port", "端口", "常用", Int, "39281", "API 与网页共用此端口", Server),
        p!("gpu", "GPU", "常用", Text, "", "如 0、0,1 或 all；启动时按显卡数量自动填写，也可点「多卡配置…」", Entry),
        p!("gpu-mode", "多卡模式", "常用", Combo, "", "peer / split / tensor；两张以上显卡时必填（peer 最多 6 卡，split 最多 8 卡）", Entry, ["", "peer", "split", "tensor"]),
        p!("max-context", "上下文长度", "常用", Combo, "524288", "默认 512k（524288）；可下拉选择或直接输入，支持 512k、1M 写法", Engine, ["8192", "32768", "65536", "131072", "262144", "524288", "1048576"]),
        p!("kv", "KV 精度", "常用", Combo, "", "引擎支持的取值：fp16 / int8 / nvfp4 / q4_0 / k8v4 / k8v5 / fp8", Engine, ["", "fp16", "int8", "nvfp4", "q4_0", "k8v4", "k8v5", "fp8"]),
        p!("max-running", "并发槽位", "常用", Int, "", "1..64，默认 1；槽位越多越占显存", Entry),
        p!("spec", "推测解码窗口", "常用", Int, "", "默认按模型（Muse Glimmer 默认 16）；0 或 1 关闭", Engine),
        p!("vision", "视觉输入", "常用", Combo, "", "off / dynamic / cpu / 显卡编号", Entry, ["", "off", "dynamic", "cpu", "0", "1"]),
        p!("mock-engine", "Mock 引擎（测试）", "常用", Switch, "false", "不加载模型，用于验证服务器/客户端", Server),
        p!("open", "就绪后打开网页", "常用", Switch, "false", "启动完成后自动打开浏览器", Server),
        // 自定义参数（紧跟在常用之后，便于发现）
        p!("custom-args", "自定义参数", "自定义参数", Text, "", "原样追加到启动命令末尾，支持多行；不校验参数合法性", Cli),
        // 服务器
        p!("alias", "模型别名", "服务器", Text, "", "API 中显示的模型名", Entry),
        p!("api-key", "API 密钥", "服务器", Text, "", "仅命令行；设置后 /v1/* 需要鉴权", Cli),
        p!("api-key-file", "API 密钥文件", "服务器", Path, "", "从文件首行读取密钥；不能与 api-key 同用", Cli),
        p!("web-host", "网页监听地址", "服务器", Text, "", "需要同时设置 web-port", Server),
        p!("web-port", "网页端口", "服务器", Int, "", "让网页/状态页使用独立端口", Server),
        p!("allowed-host", "允许的 Host", "服务器", Multi, "", "可重复；* 关闭 Host 检查", Server),
        p!("cors-origin", "CORS 来源", "服务器", Multi, "", "可重复，允许网页跨域调用 /v1/*", Server),
        p!("fit-max-tokens", "钳制 max_tokens", "服务器", Switch, "false", "按剩余上下文截断而不是返回 400", Entry),
        p!("lazy", "延迟加载", "服务器", Switch, "false", "启动时不加载，首个请求再加载", Entry),
        p!("idle-unload", "空闲卸载（秒）", "服务器", Int, "", "空闲这么久后卸载模型释放显存", Entry),
        p!("max-loaded-models", "同时加载模型数", "服务器", Int, "", "默认 1", Server),
        p!("max-queue", "最大排队数", "服务器", Int, "", "超过返回 429", Server),
        p!("queue-timeout", "排队超时（秒）", "服务器", Int, "", "超过返回 503", Server),
        p!("min-free-vram-mib", "加载所需空闲显存", "服务器", Int, "", "不足则 503", Entry),
        p!("grammar", "引擎内语法约束", "服务器", Switch, "true", "默认开启；关闭将使用 --no-grammar", Entry),
        p!("script-filter", "脚本过滤", "服务器", Combo, "", "off / auto / ban-cjk / ban-latin（0.10.0+ 支持 ban-latin）", Engine, ["", "off", "auto", "ban-cjk", "ban-latin"]),
        p!("max-payload-mib", "最大请求体 MiB", "服务器", Int, "", "默认 256", Server),
        p!("health-loading", "加载中 /health", "服务器", Combo, "", "200 或 503", Server, ["", "200", "503"]),
        p!("debug", "调试日志", "服务器", Switch, "false", "每个请求一行并输出原始模型文本", Server),
        p!("log-colors", "日志 ANSI 颜色", "服务器", Combo, "", "auto / on / off，默认 auto；auto 在终端着色，除非 TERM=dumb 或设置了 NO_COLOR（0.12.0+）", Server, ["", "auto", "on", "off"]),
        p!("request-lines", "请求摘要行", "服务器", Switch, "false", "在标准输出打印每请求摘要", Server),
        p!("gbnf-grammar", "允许请求自带 GBNF", "服务器", Combo, "", "on / off", Server, ["", "on", "off"]),
        p!("more-samplers", "更多采样器", "服务器", Combo, "", "on / off，允许 tfs/typical/top-a 等", Server, ["", "on", "off"]),
        p!("session-headers", "会话 ID 头", "服务器", Text, "", "逗号分隔的额外 HTTP 头", Server),
        p!("force-call-on-reopen", "重开思考块强制工具调用", "服务器", Switch, "false", "", Server),
        p!("pool-spread", "多卡池负载优先路由", "服务器", Switch, "false", "GPU 池模式下无会话 ID 的请求先按负载、再按共享提示前缀路由；带会话 ID 的请求保持亲和性（0.9.0+）", Server),
        p!("totals-file", "统计文件", "服务器", Text, "", "none/off 关闭；默认配置文件旁", Server),
        p!("totals-reset", "重置统计", "服务器", Switch, "false", "旧统计移动到 .prev.json", Server),
        p!("cost-in", "输入价格/M token", "服务器", Num, "", "美元", Server),
        p!("cost-out", "输出价格/M token", "服务器", Num, "", "美元", Server),
        p!("cost-cache-write", "缓存写入价格", "服务器", Num, "", "默认同 cost-in", Server),
        p!("cost-cache-hit", "缓存命中价格", "服务器", Num, "", "默认同 cost-in", Server),
        p!("script", "Mock 回复", "服务器", Multi, "", "可重复；最后一条循环", Server),
        p!("tokenizer", "Mock 分词器目录", "服务器", Path, "", "", Server),
        // GPU
        p!("gpu-share", "多卡份额", "GPU", Text, "", "如 3,1；顺序对应 gpu", Entry),
        p!("peer-reserve-mib", "副卡保留显存 MiB", "GPU", Int, "", "默认 600", Engine),
        p!("vram-reserve-mib", "主卡保留显存 MiB", "GPU", Int, "", "按模型自动；0 表示不保留", Engine),
        p!("diag-tensor-link", "Tensor 链路诊断", "GPU", Combo, "", "仅 gpu-mode tensor：p2p 直接写对方显存（无 peer 访问会失败）/ host 走锁页主机内存（0.12.0+）", Engine, ["", "host", "p2p"]),
        // 上下文 / KV
        p!("kv-resident", "常驻 KV 单元", "上下文 / KV", Int, "", "仅部分模型；0 关闭", Engine),
        p!("kv-disk", "KV 磁盘目录", "上下文 / KV", Path, "", "Qwen3.8-Flash-Next / Qwen4-35B-A3B：把流式 KV 块放到该目录，仅保留显存常驻槽、缩放与暂存环（0.12.0+）；需显式 --kv-resident ≥ 20480 且单对话", Engine),
        p!("rope-scaling", "RoPE 扩展", "上下文 / KV", Combo, "", "none / linear / yarn", Engine, ["", "none", "linear", "yarn"]),
        p!("rope-scale", "RoPE 倍数", "上下文 / KV", Num, "", "linear/yarn 的因子", Engine),
        p!("rope-freq-base", "RoPE freq base", "上下文 / KV", Num, "", "0 使用模型自带值", Engine),
        p!("rope-freq-scale", "RoPE freq scale", "上下文 / KV", Num, "", "0 使用模型自带值", Engine),
        p!("yarn-orig-ctx", "YaRN 原始上下文", "上下文 / KV", Int, "", "0 使用模型值", Engine),
        p!("yarn-ext-factor", "YaRN ext factor", "上下文 / KV", Num, "", "默认 auto", Engine),
        p!("yarn-attn-factor", "YaRN attn factor", "上下文 / KV", Num, "", "默认 1", Engine),
        p!("yarn-beta-fast", "YaRN beta fast", "上下文 / KV", Num, "", "默认 32", Engine),
        p!("yarn-beta-slow", "YaRN beta slow", "上下文 / KV", Num, "", "默认 1", Engine),
        // 显存 / 专家缓存
        p!("resident-experts", "专家常驻内存", "显存 / 专家缓存", Switch, "false", "Flash-Next 专用", Engine),
        p!("resident-budget-gib", "内存专家预算 GiB", "显存 / 专家缓存", Num, "", "auto 或 GiB", Engine),
        p!("mmap-experts", "专家文件映射", "显存 / 专家缓存", Switch, "false", "Flash-Next 专用", Engine),
        p!("shared-expert-arena", "共享专家 arena 文件", "显存 / 专家缓存", Path, "", "Flash-Next 专用", Engine),
        p!("expert-profile", "专家画像文件", "显存 / 专家缓存", Path, "", "决定哪些专家初始驻留显存", Engine),
        p!("expert-profile-save", "保存专家画像", "显存 / 专家缓存", Path, "", "需要自适应 tier", Engine),
        p!("expert-profile-save-every", "画像保存间隔（分）", "显存 / 专家缓存", Int, "", "默认 10；0 只在退出时保存", Engine),
        p!("resident-cpu-experts", "RAM 专家用普通内存", "显存 / 专家缓存", Switch, "false", "配合 mmap-experts", Engine),
        p!("vram-elastic", "弹性显存", "显存 / 专家缓存", Switch, "false", "Flash-Next 专用", Engine),
        p!("vram-segment-mib", "弹性显存段 MiB", "显存 / 专家缓存", Int, "", "默认 512，最小 64", Engine),
        p!("ple-io", "PLE 读取方式", "显存 / 专家缓存", Combo, "", "direct / ram", Engine, ["", "direct", "ram"]),
        p!("ple-row-cache", "PLE 行缓存", "显存 / 专家缓存", Int, "", "默认 1048576；0 关闭", Engine),
        p!("ple-inflight", "PLE 并发读取", "显存 / 专家缓存", Int, "", "默认 256", Engine),
        p!("expert-cache", "VRAM 专家缓存", "显存 / 专家缓存", Text, "", "auto 或专家块数量", Engine),
        p!("ram-reserve-mib", "系统内存保留 MiB", "显存 / 专家缓存", Int, "", "默认 2048；0 关闭守护", Engine),
        p!("adapt-every", "自适应间隔", "显存 / 专家缓存", Int, "", "默认 1；0 关闭", Engine),
        p!("adapt-swaps", "每轮换入专家数", "显存 / 专家缓存", Int, "", "默认 96；0 关闭", Engine),
        p!("peer-adapt-swaps", "副卡换入专家数", "显存 / 专家缓存", Int, "", "默认同 adapt-swaps", Engine),
        p!("adapt-decay", "路由计数衰减", "显存 / 专家缓存", Num, "", "默认 0.85", Engine),
        p!("peer-exclusive", "副卡独占专家", "显存 / 专家缓存", Switch, "false", "Qwen4-35B-A3B 配合 resident-experts：专家只放副卡，不再同时放内存（更省内存）；留空为自动", Engine),
        p!("pool-workers", "CPU 专家池线程数", "显存 / 专家缓存", Int, "", "默认自动（按物理核心数，混合架构按 P/E 核计算）；0 为自动", Engine),
        p!("pool-affinity", "CPU 池核心策略", "显存 / 专家缓存", Combo, "", "auto / p-cores / all；决定线程池按哪些核心计数（线程本身不绑核）", Engine, ["", "auto", "p-cores", "all"]),
        // 提示处理
        p!("prefill", "预填充块大小", "提示处理", Text, "", "auto、auto:N 或 token 数", Engine),
        p!("prefill-cpu-share", "CPU 预填充份额", "提示处理", Num, "", "0..1，默认 0.6", Engine),
        p!("short-read", "短读窗口", "提示处理", Int, "", "默认 64；0 关闭", Engine),
        p!("no-prompt-skip", "禁用 Prompt Skip", "提示处理", Switch, "false", "仅 DeepSeek；更慢但数学相同", Engine),
        p!("no-prompt-split", "副卡不读长提示", "提示处理", Switch, "false", "Qwen4-35B-A3B 多卡 peer 模式：长提示全部由主卡读取，副卡仍计算其专家行（0.9.0+）", Engine),
        p!("terse", "Qwen Sharp 简明块", "提示处理", Switch, "false", "为未设置 chat_template_kwargs.terse 的请求追加 Qwen Sharp terse 块；请求自身值优先（仅 Qwen4，0.12.0+）", Entry),
        // 草稿 / 推测
        p!("drafter", "草稿器", "草稿 / 推测", Combo, "", "dmtp / dflash2 / mtp", Engine, ["", "dmtp", "dflash2", "mtp"]),
        p!("dmtp-weights", "DMTP 草稿权重", "草稿 / 推测", Combo, "", "nvfp4（默认）/ bf16；仅 Qwen4-35B-A3B", Engine, ["", "nvfp4", "bf16"]),
        p!("draft-log", "草稿日志文件", "草稿 / 推测", Path, "", "每个解码窗口输出一行（宽度、接受数、耗时），用于草稿策略分析（0.10.0+）", Engine),
        p!("draft-vocab", "草稿词表", "草稿 / 推测", Text, "", "文件或 none", Engine),
        p!("draft-experts", "草稿专家数", "草稿 / 推测", Int, "", "DeepSeek / ERNIE 专用", Engine),
        p!("suffix-draft", "后缀草稿 token", "草稿 / 推测", Int, "", "默认 3；0 只用草稿器", Engine),
        p!("mtp-max-t", "MTP 窗口上限", "草稿 / 推测", Int, "", "0 表示同 spec", Engine),
        p!("mtp-window", "MTP 注意力窗口", "草稿 / 推测", Int, "", "默认 32768；0 全部", Engine),
        p!("relaxed-drafting", "宽松草稿", "草稿 / 推测", Text, "", "true 或 0..1；会改变输出", Engine),
        p!("route-tail-skip", "跳过尾部路由专家", "草稿 / 推测", Text, "", "true 或 1..k-1；会改变输出", Engine),
        p!("route-prior", "路由先验偏置", "草稿 / 推测", Text, "", "true 或 0..16；会改变输出", Engine),
        // 槽位 / 缓存
        p!("kv-pool", "KV 池", "槽位 / 缓存", Text, "", "true / full / token 数", Entry),
        p!("stall-seconds", "请求停滞超时（秒）", "槽位 / 缓存", Int, "", "默认 60；0 永不结束", Engine),
        p!("prompt-cache", "对话检查点数", "槽位 / 缓存", Int, "", "默认 6；0 从头读", Engine),
        p!("checkpoint-pool-mib", "检查点内存池 MiB", "槽位 / 缓存", Int, "", "默认 4096", Engine),
        p!("prompt-cache-every", "额外检查点间隔", "槽位 / 缓存", Int, "", "默认 16384；0 关闭", Engine),
        p!("prompt-cache-root", "系统提示检查点", "槽位 / 缓存", Int, "", "默认 2048；0 从不", Engine),
        p!("turn-token", "对话轮起始 token", "槽位 / 缓存", Int, "", "默认使用模型自带值", Engine),
        p!("tail-role-token", "尾部角色 token", "槽位 / 缓存", Int, "", "-1 关闭", Engine),
        p!("conversation-cache-mib", "对话缓存 MiB", "槽位 / 缓存", Int, "", "0 关闭", Engine),
        p!("conversation-cache-prefault-mib", "对话缓存预取 MiB", "槽位 / 缓存", Int, "", "0 关闭", Engine),
        p!("conversation-cache-slots", "对话缓存槽数", "槽位 / 缓存", Int, "", "默认 4", Engine),
        p!("conversation-cache-min-free-mib", "缓存保留内存 MiB", "槽位 / 缓存", Int, "", "默认 2560", Engine),
        p!("conversation-cache-min-tokens", "缓存最小 token", "槽位 / 缓存", Int, "", "0 表示不限制", Engine),
        p!("conversation-cache-eviction", "缓存淘汰策略", "槽位 / 缓存", Combo, "", "lru / value", Engine, ["", "lru", "value"]),
        p!("conversation-cache-disk-mib", "磁盘对话缓存 MiB", "槽位 / 缓存", Int, "", "0 关闭", Engine),
        p!("conversation-cache-disk-queue-mib", "磁盘队列内存 MiB", "槽位 / 缓存", Int, "", "默认 4096", Engine),
        p!("conversation-cache-disk-min-tokens", "磁盘缓存最小 token", "槽位 / 缓存", Int, "", "按模型下限", Engine),
        p!("conversation-cache-dir", "磁盘缓存目录", "槽位 / 缓存", Path, "", "默认模型缓存目录", Engine),
        p!("conversation-idle-seconds", "空闲对话移出显存（秒）", "槽位 / 缓存", Int, "", "对话超过该秒数无新轮次后移出显存（有分层则转内存/磁盘，否则丢弃）；0 永不（默认）（0.9.0+）", Engine),
        p!("conversation-cache-page-lock", "对话缓存锁页", "槽位 / 缓存", Combo, "", "锁页常驻内存的对话缓存层；off 时仍工作但可被系统换出（默认 on，0.12.0+）", Engine, ["", "on", "off"]),
        p!("conversation-cache-park-mode", "对话缓存落盘方式", "槽位 / 缓存", Combo, "", "auto / stream / image，默认 auto；auto 在内存层放不下或无法接纳时从会话流式写入，核显优先流式（0.12.0+）", Engine, ["", "auto", "stream", "image"]),
        p!("late-edit-checkpoint", "尾部编辑检查点", "槽位 / 缓存", Switch, "false", "为长文本尾部编辑多保存一个较早边界；需单槽位、有备用检查点且无对话 RAM/磁盘分层（0.12.0+）", Engine),
        // 视觉 / 适配器
        p!("vision-exe", "视觉编码器路径", "视觉 / 适配器", Path, "", "默认引擎旁的 basalt-vision", Entry),
        p!("vision-cache-mib", "视觉缓存 MiB", "视觉 / 适配器", Int, "1024", "每个编码器的图像/视频嵌入缓存，默认 1024；0 用后即弃；media-cache 开启时校验字节也占内存（0.12.0+）", Entry),
        p!("media-cache", "媒体缓存", "视觉 / 适配器", Switch, "false", "vision=dynamic 时缓存图像嵌入", Entry),
        p!("image-url-host", "允许的图像 URL 主机", "视觉 / 适配器", Multi, "", "可重复", Server),
        p!("image-dir", "允许的图像目录", "视觉 / 适配器", Multi, "", "可重复", Server),
        p!("image-remote-only", "本机也按远程处理", "视觉 / 适配器", Switch, "false", "", Server),
        p!("video-max-tokens", "视频最大 token", "视觉 / 适配器", Int, "", "64..262144", Entry),
        p!("adapter", "适配器（LoRA / 控制向量）", "视觉 / 适配器", Text, "", "文件路径，或 JSON {file, scale, layers:[A,B], mode:add|project, decode-only}；多个用自定义参数多次 --adapter；Flash-Next / Qwen4-35B-A3B / Muse Glimmer 1.5 / Mistral 5 Nano / DeepSeek 4.1（0.12.0+，替代旧控制向量参数）", Entry),
        // 采样
        p!("temperature", "temperature", "采样", Num, "", "模型默认", Entry),
        p!("top-p", "top-p", "采样", Num, "", "模型默认", Entry),
        p!("top-k", "top-k", "采样", Int, "", "模型默认", Entry),
        p!("min-p", "min-p", "采样", Num, "", "模型默认", Entry),
        p!("presence-penalty", "presence-penalty", "采样", Num, "", "", Entry),
        p!("frequency-penalty", "frequency-penalty", "采样", Num, "", "", Entry),
        p!("repetition-penalty", "repetition-penalty", "采样", Num, "", "", Entry),
        p!("penalty-last-n", "penalty-last-n", "采样", Int, "", "", Entry),
        p!("seed", "seed", "采样", Int, "", "整数；留空随机", Entry),
        p!("tfs", "tfs", "采样", Num, "", "需要 more-samplers on", Server),
        p!("typical", "typical", "采样", Num, "", "需要 more-samplers on", Server),
        p!("top-a", "top-a", "采样", Num, "", "需要 more-samplers on", Server),
        p!("xtc-threshold", "xtc-threshold", "采样", Num, "", "", Server),
        p!("xtc-probability", "xtc-probability", "采样", Num, "", "", Server),
        p!("dynatemp-min", "dynatemp-min", "采样", Num, "", "", Server),
        p!("dynatemp-max", "dynatemp-max", "采样", Num, "", "", Server),
        p!("dynatemp-exponent", "dynatemp-exponent", "采样", Num, "", "", Server),
        p!("smoothing-factor", "smoothing-factor", "采样", Num, "", "", Server),
        p!("smoothing-curve", "smoothing-curve", "采样", Num, "", "", Server),
        p!("thinking-temperature", "thinking-temperature", "采样", Num, "", "思考块温度", Server),
        p!("reasoning-effort", "推理强度", "采样", Combo, "", "none/low/medium/high/xhigh/max", Entry, ["", "none", "low", "medium", "high", "xhigh", "max"]),
        p!("reasoning-budget-tokens", "推理预算 token", "采样", Int, "", "默认 0", Entry),
        p!("reasoning-wrap-up", "思考收尾方式", "采样", Combo, "", "model 用模型收尾句（默认）/ bare 只写结束标记（0.10.0+）", Entry, ["", "model", "bare"]),
        p!("thinking-loop-tokens", "思考循环上限", "采样", Int, "", "默认 256；0 关闭", Entry),
        p!("thinking-max-codeblocks", "思考代码块上限", "采样", Int, "", "默认 0 关闭", Entry),
        p!("answer-room", "答案预留 token", "采样", Text, "", "auto 或整数；0 不预留", Entry),
    ]
}

pub fn groups() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for p in build() {
        if !out.contains(&p.group) {
            out.push(p.group);
        }
    }
    out
}

pub fn quote(value: &str) -> String {
    // 双引号按 Windows 命令行规则转义，便于传 JSON 等含引号的参数值
    format!("\"{}\"", value.replace('"', "\\\""))
}

/// 解析 524288、"512k"、"1M" 为十进制整数字符串；非法返回空串。
pub fn normalize_count(s: &str) -> String {
    let t: String = s.trim().chars().filter(|c| *c != ',' && *c != ' ').collect();
    if t.is_empty() {
        return String::new();
    }
    let mut mult: i64 = 1;
    let mut body = t.as_str();
    let last = body.chars().last().unwrap();
    if last == 'k' || last == 'K' {
        mult = 1024;
        body = &body[..body.len() - 1];
    } else if last == 'm' || last == 'M' {
        mult = 1024 * 1024;
        body = &body[..body.len() - 1];
    }
    if let Ok(n) = body.parse::<i64>() {
        return (n * mult).to_string();
    }
    if mult != 1 {
        if let Ok(d) = body.parse::<f64>() {
            return ((d * mult as f64).round() as i64).to_string();
        }
    }
    String::new()
}
