//! 移植自原版 ModelPlanner.vb：解析 .basalt 包头 + 元数据，并按显存 / 内存 / 硬盘做分层规划。

use serde_json::Value;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

pub const GIB: f64 = 1073741824.0;

const FIXED_PART_NAMES: &[&str] = &[
    "dense",
    "dense_i8",
    "head_i8",
    "hc_fp8",
    "dflash2",
    "mtp/dense",
    "mtp/experts",
];
const TINY_PART_NAMES: &[&str] = &[
    "dense.index",
    "mtp/dense.index",
    "mtp/draft_vocab",
    "experts.layout",
    "tokenizer/merges.txt",
    "tokenizer/token_type.json",
    "tokenizer/tokenizer.json",
    "tokenizer/vocab.json",
];

#[derive(Clone, Debug, Default)]
pub struct PackSection {
    pub name: String,
    pub offset: i64,
    pub size: i64,
}

#[derive(Clone, Debug, Default)]
pub struct PackInfo {
    pub ok: bool,
    pub error_text: String,
    pub path: String,
    pub name: String,
    pub version: i32,
    pub total_bytes: i64,
    pub sections: Vec<PackSection>,

    pub fixed_bytes: i64,
    pub tiny_bytes: i64,
    pub experts_bytes: i64,
    pub file_bytes: i64,
    pub vision_bytes: i64,

    pub arch: String,
    pub layers: i32,
    pub attention_layers: i32,
    pub expert_count: i32,
    pub expert_used: i32,
    pub embedding: i32,
    pub expert_ff: i32,
    pub kv_heads: i32,
    pub value_len: i32,
    pub context_length: i32,
    pub expert_format: String,
    pub meta_name: String,
}

struct CacheEntry {
    stamp_ticks: u128,
    stamp_size: u64,
    data: PackInfo,
}

static CACHE: Mutex<Vec<(String, CacheEntry)>> = Mutex::new(Vec::new());

pub fn load_pack(model_path: &str) -> PackInfo {
    let mut info = PackInfo { path: model_path.to_string(), ..Default::default() };
    if model_path.trim().is_empty() {
        info.error_text = "未选择模型".into();
        return info;
    }
    let p = Path::new(model_path);
    let meta = match std::fs::metadata(p) {
        Ok(m) => m,
        Err(e) => {
            info.error_text = format!("读不到文件：{}", e);
            return info;
        }
    };
    if !p.exists() {
        info.error_text = "模型文件不存在".into();
        return info;
    }
    let ticks = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let len = meta.len();
    if let Ok(guard) = CACHE.lock() {
        for (k, ent) in guard.iter() {
            if k.eq_ignore_ascii_case(model_path) && ent.stamp_ticks == ticks && ent.stamp_size == len {
                return ent.data.clone();
            }
        }
    }
    let parsed = read_pack(model_path, len);
    if parsed.ok {
        if let Ok(mut guard) = CACHE.lock() {
            guard.retain(|(k, _)| !k.eq_ignore_ascii_case(model_path));
            guard.push((
                model_path.to_string(),
                CacheEntry { stamp_ticks: ticks, stamp_size: len, data: parsed.clone() },
            ));
        }
    }
    parsed
}

fn read_pack(model_path: &str, file_len: u64) -> PackInfo {
    let mut info = PackInfo { path: model_path.to_string(), ..Default::default() };
    let file_name = Path::new(model_path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    info.name = file_name;
    let stem = Path::new(model_path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    if !stem.is_empty() {
        info.name = stem;
    }
    let mut head = [0u8; 65536];
    let got = match File::open(model_path).and_then(|mut f| f.read(&mut head)) {
        Ok(n) => n,
        Err(e) => {
            info.ok = false;
            info.error_text = e.to_string();
            return info;
        }
    };
    if got < 64 {
        info.error_text = "文件太短，不是有效的 .basalt 文件".into();
        return info;
    }
    if &head[0..8] != b"BASALTMF" {
        info.error_text = "不是 .basalt 文件（缺少 BASALTMF 头）".into();
        return info;
    }
    info.version = u32::from_le_bytes([head[8], head[9], head[10], head[11]]) as i32;
    let count = u32::from_le_bytes([head[12], head[13], head[14], head[15]]) as i32;
    let mut total = i64::from_le_bytes([
        head[16], head[17], head[18], head[19], head[20], head[21], head[22], head[23],
    ]);
    if total <= 0 {
        total = file_len as i64;
    }
    info.total_bytes = total;
    let max_entries = count.min(511).max(0);
    let mut meta_sec: Option<PackSection> = None;
    for i in 0..max_entries {
        let base_off = 64 + (i as usize) * 128;
        if base_off + 128 > got {
            break;
        }
        let mut name_len = 64usize;
        for k in 0..64 {
            if head[base_off + k] == 0 {
                name_len = k;
                break;
            }
        }
        let nm = String::from_utf8_lossy(&head[base_off..base_off + name_len]).to_string();
        if nm.is_empty() {
            continue;
        }
        let off_at = base_off + 64;
        let sz_at = base_off + 72;
        let off = i64::from_le_bytes([
            head[off_at],
            head[off_at + 1],
            head[off_at + 2],
            head[off_at + 3],
            head[off_at + 4],
            head[off_at + 5],
            head[off_at + 6],
            head[off_at + 7],
        ]);
        let sz = i64::from_le_bytes([
            head[sz_at],
            head[sz_at + 1],
            head[sz_at + 2],
            head[sz_at + 3],
            head[sz_at + 4],
            head[sz_at + 5],
            head[sz_at + 6],
            head[sz_at + 7],
        ]);
        let sec = PackSection { name: nm.clone(), offset: off, size: sz };
        if nm == "meta" {
            meta_sec = Some(sec.clone());
        }
        info.sections.push(sec);
    }
    for sec in &info.sections {
        if FIXED_PART_NAMES.contains(&sec.name.as_str()) {
            info.fixed_bytes += sec.size;
        }
        if TINY_PART_NAMES.contains(&sec.name.as_str()) {
            info.tiny_bytes += sec.size;
        }
        if sec.name == "experts" {
            info.experts_bytes = sec.size;
        }
        if sec.name == "gguf" {
            info.file_bytes = sec.size;
        }
        if sec.name.starts_with("vision/") {
            info.vision_bytes += sec.size;
        }
    }
    if let Some(sec) = &meta_sec {
        read_meta(model_path, sec, &mut info);
    }
    if info.attention_layers <= 0 {
        info.attention_layers = info.layers;
    }
    info.ok = true;
    info
}

fn read_meta(model_path: &str, sec: &PackSection, info: &mut PackInfo) {
    if sec.size <= 0 || sec.size > 64 * 1024 * 1024 {
        return;
    }
    let mut buf = vec![0u8; sec.size as usize];
    let read_ok = (|| -> bool {
        let Ok(mut f) = File::open(model_path) else { return false };
        if f.seek(SeekFrom::Start(sec.offset as u64)).is_err() {
            return false;
        }
        let mut read = 0usize;
        while read < buf.len() {
            match f.read(&mut buf[read..]) {
                Ok(0) => break,
                Ok(n) => read += n,
                Err(_) => return false,
            }
        }
        read >= buf.len()
    })();
    if !read_ok {
        return;
    }
    let text = String::from_utf8_lossy(&buf).trim_start_matches('\u{feff}').to_string();
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return };
    let Some(meta) = v.as_object() else { return };
    info.meta_name = meta.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let ck = meta.get("checkpoint").and_then(|x| x.as_object());
    if let Some(ck) = ck {
        if let Some(exp) = ck.get("experts").and_then(|x| x.as_object()) {
            info.expert_format = exp.get("format").and_then(|x| x.as_str()).unwrap_or("").to_string();
        }
    }
    let Some(kv) = meta.get("gguf_kv").and_then(|x| x.as_object()) else { return };
    let arch = kv.get("general.architecture").and_then(|x| x.as_str()).unwrap_or("").to_string();
    info.arch = arch.clone();
    info.layers = kv_num(kv, &arch, "block_count", 0.0) as i32;
    info.expert_count = kv_num(kv, &arch, "expert_count", 0.0) as i32;
    info.expert_used = kv_num(kv, &arch, "expert_used_count", 0.0) as i32;
    info.embedding = kv_num(kv, &arch, "embedding_length", 0.0) as i32;
    info.expert_ff = kv_num(kv, &arch, "expert_feed_forward_length", 0.0) as i32;
    info.kv_heads = kv_num(kv, &arch, "attention.head_count_kv", 0.0) as i32;
    info.value_len = kv_num(kv, &arch, "attention.value_length", 0.0) as i32;
    if info.value_len <= 0 {
        info.value_len = kv_num(kv, &arch, "attention.key_length", 0.0) as i32;
    }
    info.context_length = kv_num(kv, &arch, "context_length", 0.0) as i32;
    if let Some(rec_key) = find_kv_key(kv, &arch, "attention.recurrent_layers") {
        if let Some(arr) = kv.get(&rec_key).and_then(|x| x.as_array()) {
            if !arr.is_empty() {
                let mut attn = 0;
                for v in arr {
                    match v {
                        Value::Bool(b) => {
                            if !*b {
                                attn += 1;
                            }
                        }
                        _ => attn += 1,
                    }
                }
                if attn > 0 {
                    info.attention_layers = attn;
                }
            }
        }
    }
}

fn find_kv_key(kv: &serde_json::Map<String, Value>, arch: &str, suffix: &str) -> Option<String> {
    if kv.contains_key(suffix) {
        return Some(suffix.to_string());
    }
    if !arch.is_empty() {
        let with_arch = format!("{}.{}", arch, suffix);
        if kv.contains_key(&with_arch) {
            return Some(with_arch);
        }
    }
    let gen = format!("general.{}", suffix);
    if kv.contains_key(&gen) {
        return Some(gen);
    }
    let dot_suffix = format!(".{}", suffix);
    for k in kv.keys() {
        if k.to_lowercase().ends_with(&dot_suffix.to_lowercase()) {
            return Some(k.clone());
        }
    }
    None
}

fn kv_num(kv: &serde_json::Map<String, Value>, arch: &str, suffix: &str, fallback: f64) -> f64 {
    let Some(k) = find_kv_key(kv, arch, suffix) else { return fallback };
    let Some(v) = kv.get(&k) else { return fallback };
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(fallback),
        Value::String(s) => s.trim().parse::<f64>().unwrap_or(fallback),
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        _ => fallback,
    }
}

pub fn estimate_kv_gib(pack: &PackInfo, ctx: i64, kv_type: &str) -> f64 {
    let mut layers = pack.attention_layers;
    if layers <= 0 {
        layers = pack.layers;
    }
    let heads = pack.kv_heads;
    let vlen = pack.value_len;
    if layers <= 0 || heads <= 0 || vlen <= 0 {
        return 0.0;
    }
    let per_value = match kv_type.trim().to_lowercase().as_str() {
        "fp16" => 2.0,
        "int8" => 1.0625,
        "nvfp4" | "q4_0" => 0.5625,
        "k8v4" => 0.7969,
        "k8v5" => 0.707,
        "fp8" => 0.6,
        _ => 1.0625,
    };
    let tokens = ctx.max(1) as f64;
    tokens * layers as f64 * heads as f64 * vlen as f64 * 2.0 * per_value / GIB
}

#[derive(Clone, Debug, Default)]
pub struct TierPart {
    pub label: String,
    pub gib: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Tier {
    pub key: String,
    pub label: String,
    pub total_gib: f64,
    pub used_gib: f64,
    pub parts: Vec<TierPart>,
}

#[derive(Clone, Debug, Default)]
pub struct PlanResult {
    pub ok: bool,
    pub error_text: String,
    pub level: String,
    pub title: String,
    pub message: String,
    pub tips: Vec<String>,

    pub fixed_gib: f64,
    pub experts_gib: f64,
    pub per_expert_gib: f64,
    pub kv_gib: f64,
    pub kv_ram_gib: f64,
    pub ple_gib: f64,
    pub experts_gpu: i32,
    pub experts_ram: i32,
    pub experts_file: i32,
    pub expert_count: i32,
    pub vram_total_gib: f64,
    pub vram_other_gib: f64,
    pub vram_budget_gib: f64,
    pub ram_total_gib: f64,
    pub ram_avail_gib: f64,
    pub ram_budget_gib: f64,
    pub ctx: i64,
    pub kv_type: String,
    pub expert_cache_note: String,
    pub tiers: Vec<Tier>,
}

impl PlanResult {
    pub fn has_file_spill(&self) -> bool {
        self.experts_file > 0
    }
}

/// 与 LayeredPlanner.Plan 一致的参数顺序。
#[allow(clippy::too_many_arguments)]
pub fn plan(
    pack: &PackInfo,
    ctx: i64,
    kv_type: &str,
    vram_total_mib: i64,
    vram_used_mib: i64,
    ram_total_bytes: i64,
    ram_avail_bytes: i64,
    vram_reserve_mib: i32,
    ram_reserve_mib: i32,
    expert_cache_raw: &str,
    kv_resident: i32,
) -> PlanResult {
    let mut res = PlanResult { level: "info".into(), ..Default::default() };
    if !pack.ok {
        res.error_text = if pack.error_text.is_empty() { "未选择模型".into() } else { pack.error_text.clone() };
        return res;
    }
    if vram_total_mib <= 0 {
        res.error_text = "未检测到 NVIDIA 显卡显存信息".into();
        return res;
    }
    res.ok = true;
    let n_experts = if pack.experts_bytes <= 0 { 0 } else { pack.expert_count.max(0) };
    let per_expert = if n_experts > 0 {
        pack.experts_bytes as f64 / GIB / n_experts as f64
    } else {
        0.0
    };
    let fixed_gib = pack.fixed_bytes as f64 / GIB + pack.tiny_bytes as f64 / GIB;
    let kv_total = estimate_kv_gib(pack, ctx, kv_type);
    let resident_cells: i64 = if kv_resident > 0 {
        (kv_resident as i64).min(ctx.max(0))
    } else {
        0
    };
    let kv_vram = if resident_cells > 0 {
        estimate_kv_gib(pack, resident_cells, kv_type)
    } else {
        kv_total
    };
    let kv_ram = (kv_total - kv_vram).max(0.0);

    let vram_total = vram_total_mib as f64 / 1024.0;
    let vram_other = vram_used_mib.max(700) as f64 / 1024.0;
    let graph_gib = 1536.0 / 1024.0;
    let vram_budget = (vram_total - vram_other - vram_reserve_mib as f64 / 1024.0 - graph_gib).max(0.0);
    let ram_total = ram_total_bytes as f64 / GIB;
    let ram_avail = ram_avail_bytes.max(0) as f64 / GIB;
    let ram_budget = (ram_avail - ram_reserve_mib as f64 / 1024.0 - 1.0 - kv_ram).max(0.0);

    let room_for_experts = vram_budget - fixed_gib - kv_vram;
    let mut experts_gpu: i32 = 0;
    if n_experts > 0 && per_expert > 0.0 && room_for_experts > 0.0 {
        experts_gpu = n_experts.min((room_for_experts / per_expert).floor() as i32);
    }
    let cache_text = expert_cache_raw.trim().to_lowercase();
    if !cache_text.is_empty() && cache_text != "auto" && cache_text != "none" {
        if let Ok(parsed) = cache_text.parse::<i32>() {
            let requested = parsed.max(0);
            experts_gpu = experts_gpu.min(requested);
            if requested > experts_gpu {
                res.expert_cache_note = format!(
                    "指定的 VRAM 专家缓存 {} 个超过显存能放下的 {} 个，按 {} 个估算",
                    requested, experts_gpu, experts_gpu
                );
            }
        }
    }
    let remaining = n_experts - experts_gpu;
    let mut experts_ram: i32 = 0;
    if remaining > 0 {
        if per_expert > 0.0 {
            experts_ram = remaining.min((ram_budget / per_expert).floor() as i32);
        } else {
            experts_ram = remaining;
        }
        if experts_ram < 0 {
            experts_ram = 0;
        }
    }
    let experts_file = (n_experts - experts_gpu - experts_ram).max(0);

    let gpu_used = fixed_gib + experts_gpu as f64 * per_expert + kv_vram;
    let ram_used = experts_ram as f64 * per_expert + ram_reserve_mib as f64 / 1024.0;
    let file_used = experts_file as f64 * per_expert;
    let ple_gib = pack.file_bytes as f64 / GIB;

    res.fixed_gib = fixed_gib;
    res.experts_gib = pack.experts_bytes as f64 / GIB;
    res.per_expert_gib = per_expert;
    res.kv_gib = kv_vram;
    res.kv_ram_gib = kv_ram;
    res.ple_gib = ple_gib;
    res.experts_gpu = experts_gpu;
    res.experts_ram = experts_ram;
    res.experts_file = experts_file;
    res.expert_count = n_experts;
    res.vram_total_gib = vram_total;
    res.vram_other_gib = vram_other;
    res.vram_budget_gib = vram_budget;
    res.ram_total_gib = ram_total;
    res.ram_avail_gib = ram_avail;
    res.ram_budget_gib = ram_budget;
    res.ctx = ctx;
    res.kv_type = if kv_type.trim().is_empty() { "int8".into() } else { kv_type.trim().to_lowercase() };

    let needed_fixed = fixed_gib + kv_vram;
    if experts_gpu == 0 && needed_fixed > vram_budget {
        res.level = "fail".into();
        res.title = "显存连固定权重都放不下".into();
        res.message = format!(
            "需要 {:.1} GiB（权重 {:.1} + KV {:.1}），可用只有 {:.1} GiB",
            needed_fixed, fixed_gib, kv_vram, vram_budget
        );
        res.tips.push("降低上下文长度，或把 KV 精度换成 int8 / nvfp4".into());
        res.tips.push("关闭占用显存的程序（浏览器、其它推理服务）后重试".into());
    } else if n_experts == 0 {
        if needed_fixed > vram_budget {
            res.level = "fail".into();
            res.title = "显存放不下模型权重与 KV".into();
            res.message = format!(
                "需要 {:.1} GiB，可用只有 {:.1} GiB（Dense 模型必须完整驻留单卡显存）",
                needed_fixed, vram_budget
            );
            res.tips.push("降低上下文长度，或换用更小的模型".into());
        } else {
            res.level = "ok".into();
            res.title = "Dense 模型可完整驻留显存".into();
            res.message = format!(
                "固定权重 {:.1} GiB + KV {:.1} GiB = {:.1} GiB，显存预算 {:.1} GiB",
                fixed_gib, kv_vram, needed_fixed, vram_budget
            );
        }
    } else if experts_file > 0 {
        res.level = "warn".into();
        res.title = format!("{} 个专家留在文件里按需读取", experts_file);
        res.message = format!(
            "已经把能用的内存都给了模型（显存放 {} 个、内存放 {} 个），还剩 {} 个（约 {:.1} GiB）放不下，只能读盘，速度会下降",
            experts_gpu, experts_ram, experts_file, file_used
        );
        res.tips.push(format!(
            "关闭其它占内存/显存的程序，或把「系统内存保留」调小（当前 {} MiB）",
            ram_reserve_mib
        ));
        res.tips.push(format!(
            "把上下文调小（现在 {}）也能腾出显存，多放几个专家",
            thousands(ctx)
        ));
    } else {
        res.level = "ok".into();
        res.title = "全部专家都能放进显存 + 内存".into();
        res.message = format!("显存 {} 个、内存 {} 个，运行时不读专家文件", experts_gpu, experts_ram);
    }
    if !res.expert_cache_note.trim().is_empty() {
        res.tips.push(res.expert_cache_note.clone());
    }
    if res.tips.len() > 3 {
        res.tips.truncate(3);
    }

    // 显卡层
    let mut t_gpu = Tier { key: "gpu".into(), label: "显卡".into(), total_gib: vram_total, ..Default::default() };
    t_gpu.used_gib = gpu_used + vram_other + graph_gib;
    t_gpu.parts.push(TierPart { label: "固定权重（注意力 / 头 / drafter）".into(), gib: fixed_gib });
    if n_experts > 0 {
        t_gpu.parts.push(TierPart {
            label: format!("专家缓存 · {} 个", experts_gpu),
            gib: experts_gpu as f64 * per_expert,
        });
    }
    let kv_label = if resident_cells > 0 {
        format!(
            "KV（{} · 驻留 {} / {} ctx）",
            res.kv_type,
            thousands(resident_cells),
            thousands(ctx)
        )
    } else {
        format!("KV（{} · {} ctx）", res.kv_type, thousands(ctx))
    };
    t_gpu.parts.push(TierPart { label: kv_label, gib: kv_vram });
    t_gpu.parts.push(TierPart { label: "其它程序 / 计算图".into(), gib: vram_other + graph_gib });
    res.tiers.push(t_gpu);

    // 内存层
    let mut t_ram = Tier { key: "ram".into(), label: "内存".into(), total_gib: ram_total, ..Default::default() };
    t_ram.used_gib = ram_used + kv_ram + (ram_total - ram_avail).max(0.0);
    if n_experts > 0 {
        t_ram.parts.push(TierPart {
            label: format!("常驻专家 · {} 个", experts_ram),
            gib: experts_ram as f64 * per_expert,
        });
    }
    if kv_ram > 0.01 {
        t_ram.parts.push(TierPart { label: "KV 流式（内存）".into(), gib: kv_ram });
    }
    t_ram.parts.push(TierPart { label: "系统预留".into(), gib: ram_reserve_mib as f64 / 1024.0 });
    t_ram.parts.push(TierPart { label: "其余程序".into(), gib: (ram_total - ram_avail).max(0.0) });
    res.tiers.push(t_ram);

    // 硬盘层
    let mut t_disk = Tier {
        key: "disk".into(),
        label: "硬盘 · 按需读取".into(),
        total_gib: pack.total_bytes as f64 / GIB,
        ..Default::default()
    };
    t_disk.used_gib = file_used + ple_gib;
    let disk_label = if n_experts > 0 {
        format!("留在文件的专家 · {} 个", experts_file)
    } else {
        "专家池".into()
    };
    t_disk.parts.push(TierPart { label: disk_label, gib: file_used });
    t_disk.parts.push(TierPart { label: "n-gram 表（PLE，流式读）".into(), gib: ple_gib });
    res.tiers.push(t_disk);
    res
}

fn thousands(n: i64) -> String {
    let neg = n < 0;
    let digits = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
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
