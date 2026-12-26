//! 内置对话的完整 Markdown 渲染（玄武岩深色 + 余烬橙主题）。
//!
//! 支持：
//! - 块级：ATX / Setext 标题（# ~ ######）、段落、围栏代码块（``` / ~~~，语言标签 + 复制按钮 +
//!   常见语言语法高亮）、缩进代码块、引用块（可嵌套）、无序 / 有序 / 任务列表（可嵌套、多行项）、
//!   GFM 表格（列对齐）、分隔线；
//! - 行内：粗体、斜体、粗斜体、删除线、行内代码、链接与图片（点击用系统默认程序打开）、
//!   自动链接（<url> 与裸 URL）、反斜杠转义、HTML 实体、`<br>` 换行。

use crate::theme;
use eframe::egui::{self, Align2, Color32, FontId, RichText, Stroke};

const BASE_SIZE: f32 = 14.5;

// ======================= 行内解析 =======================

#[derive(Clone, Copy, Default)]
struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
}

#[derive(Clone)]
struct Seg {
    text: String,
    style: Style,
    link: Option<String>,
}

fn is_alnum(c: char) -> bool {
    c.is_alphanumeric()
}

fn starts_with(chars: &[char], at: usize, pat: &str) -> bool {
    let mut i = at;
    for pc in pat.chars() {
        if i >= chars.len() || chars[i] != pc {
            return false;
        }
        i += 1;
    }
    true
}

fn find_pat(chars: &[char], from: usize, pat: &[char]) -> Option<usize> {
    if pat.is_empty() {
        return None;
    }
    let mut i = from;
    while i + pat.len() <= chars.len() {
        if chars[i] == '\\' {
            i += 2;
            continue;
        }
        if chars[i..i + pat.len()] == *pat {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn parse_inline(text: &str) -> Vec<Seg> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Seg> = Vec::new();
    parse_inline_into(&chars, &mut out, Style::default(), None, 0);
    merge_segs(out)
}

/// 合并相邻且样式相同的文本段，减少控件数量。
fn merge_segs(segs: Vec<Seg>) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    for s in segs {
        if s.text.is_empty() {
            continue;
        }
        if let Some(last) = out.last_mut() {
            if !last.style.code
                && !s.style.code
                && last.link == s.link
                && last.style.bold == s.style.bold
                && last.style.italic == s.style.italic
                && last.style.strike == s.style.strike
            {
                last.text.push_str(&s.text);
                continue;
            }
        }
        out.push(s);
    }
    out
}

fn parse_inline_into(chars: &[char], out: &mut Vec<Seg>, style: Style, link: Option<&str>, depth: usize) {
    let n = chars.len();
    let mut i = 0usize;
    let mut buf = String::new();
    macro_rules! flush {
        () => {
            if !buf.is_empty() {
                out.push(Seg {
                    text: std::mem::take(&mut buf),
                    style,
                    link: link.map(|s| s.to_string()),
                });
            }
        };
    }
    while i < n {
        let c = chars[i];
        // 反斜杠转义
        if c == '\\' && i + 1 < n && chars[i + 1].is_ascii_punctuation() {
            buf.push(chars[i + 1]);
            i += 2;
            continue;
        }
        // 行内代码
        if c == '`' {
            let mut k = 1usize;
            while i + k < n && chars[i + k] == '`' {
                k += 1;
            }
            let pat: Vec<char> = vec!['`'; k];
            if let Some(pos) = find_pat(chars, i + k, &pat) {
                let mut content: String = chars[i + k..pos].iter().collect();
                // CommonMark：首尾各一个空格且非全空白时去掉
                if content.len() >= 2 && content.starts_with(' ') && content.ends_with(' ') && !content.trim().is_empty() {
                    content = content[1..content.len() - 1].to_string();
                }
                flush!();
                let mut st = style;
                st.code = true;
                out.push(Seg {
                    text: content,
                    style: st,
                    link: link.map(|s| s.to_string()),
                });
                i = pos + k;
                continue;
            }
        }
        // 图片 ![alt](url)
        if c == '!' && i + 1 < n && chars[i + 1] == '[' {
            if let Some((alt, url, next)) = parse_link_like(chars, i + 1) {
                flush!();
                let label = if alt.trim().is_empty() { url.clone() } else { alt.trim().to_string() };
                out.push(Seg {
                    text: format!("[图片] {}", label),
                    style: Style {
                        bold: style.bold,
                        italic: false,
                        strike: false,
                        code: false,
                    },
                    link: Some(url),
                });
                i = next;
                continue;
            }
        }
        // 链接 [text](url)
        if c == '[' {
            if let Some((label, url, next)) = parse_link_like(chars, i) {
                flush!();
                let inner: Vec<char> = label.chars().collect();
                parse_inline_into(&inner, out, style, Some(&url), depth + 1);
                i = next;
                continue;
            }
        }
        // 自动链接 <http://...> / HTML 标签
        if c == '<' {
            if let Some(rel) = chars[i + 1..].iter().position(|&x| x == '>') {
                let end = i + 1 + rel;
                let inside: String = chars[i + 1..end].iter().collect();
                let low = inside.to_lowercase();
                if low.starts_with("http://") || low.starts_with("https://") || low.starts_with("mailto:") {
                    flush!();
                    out.push(Seg {
                        text: inside.clone(),
                        style,
                        link: Some(inside),
                    });
                    i = end + 1;
                    continue;
                }
                let trimmed = inside.trim().trim_start_matches('/');
                let tag = trimmed.split_whitespace().next().unwrap_or("").to_lowercase();
                if tag == "br" {
                    flush!();
                    out.push(Seg {
                        text: "\n".into(),
                        style,
                        link: link.map(|s| s.to_string()),
                    });
                    i = end + 1;
                    continue;
                }
                let first_ok = inside
                    .chars()
                    .next()
                    .map(|x| x.is_ascii_alphabetic() || x == '/')
                    .unwrap_or(false);
                let tag_ok = !tag.is_empty() && tag.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '!' || ch == '/');
                if first_ok && tag_ok {
                    // 丢弃 HTML 标签
                    i = end + 1;
                    continue;
                }
            }
        }
        // HTML 实体
        if c == '&' {
            if let Some(rel) = chars[i + 1..].iter().take(10).position(|&x| x == ';') {
                let ent: String = chars[i + 1..i + 1 + rel].iter().collect();
                let mut consumed = 0usize;
                let rep = match ent.as_str() {
                    "amp" => Some("&".to_string()),
                    "lt" => Some("<".to_string()),
                    "gt" => Some(">".to_string()),
                    "quot" => Some("\"".to_string()),
                    "apos" => Some("'".to_string()),
                    "nbsp" => Some(" ".to_string()),
                    _ => None,
                };
                if let Some(r) = rep {
                    buf.push_str(&r);
                    consumed = i + 1 + rel + 1;
                } else if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                    if let Ok(v) = u32::from_str_radix(hex, 16) {
                        if let Some(ch) = char::from_u32(v) {
                            buf.push(ch);
                            consumed = i + 1 + rel + 1;
                        }
                    }
                } else if let Some(dec) = ent.strip_prefix('#') {
                    if let Ok(v) = dec.parse::<u32>() {
                        if let Some(ch) = char::from_u32(v) {
                            buf.push(ch);
                            consumed = i + 1 + rel + 1;
                        }
                    }
                }
                if consumed > 0 {
                    i = consumed;
                    continue;
                }
            }
        }
        // 强调 / 删除线
        if depth < 8 && (c == '*' || c == '_' || c == '~') {
            let mut k = 0usize;
            while i + k < n && chars[i + k] == c {
                k += 1;
            }
            if c == '~' && k < 2 {
                buf.push(c);
                i += 1;
                continue;
            }
            let maxlen = if c == '~' { 2 } else { 3 };
            let mut matched = false;
            let mut try_len = k.min(maxlen);
            while try_len >= 1 {
                let opener: Vec<char> = chars[i..i + try_len].to_vec();
                let open_ok = i + try_len < n && !chars[i + try_len].is_whitespace();
                if open_ok {
                    let mut search = i + try_len;
                    let mut close: Option<usize> = None;
                    while let Some(pos) = find_pat(chars, search, &opener) {
                        let close_ok = pos > i + try_len && !chars[pos - 1].is_whitespace();
                        if close_ok {
                            // 单字符定界符不要把双字符的一部分当成闭合
                            if try_len == 1 && pos + 1 < n && chars[pos + 1] == c {
                                search = pos + 1;
                                continue;
                            }
                            if try_len == 1 && pos - 1 > i + try_len && chars[pos - 1] == c {
                                search = pos + 1;
                                continue;
                            }
                            close = Some(pos);
                            break;
                        }
                        search = pos + 1;
                    }
                    if let Some(pos) = close {
                        let ok = if c == '_' {
                            let before_ok = i == 0 || !is_alnum(chars[i - 1]);
                            let after_ok = pos + try_len >= n || !is_alnum(chars[pos + try_len]);
                            before_ok && after_ok
                        } else {
                            true
                        };
                        if ok {
                            flush!();
                            let inner: Vec<char> = chars[i + try_len..pos].to_vec();
                            let mut st = style;
                            match c {
                                '~' => st.strike = true,
                                _ => {
                                    if try_len == 1 {
                                        st.italic = true;
                                    } else if try_len == 2 {
                                        st.bold = true;
                                    } else {
                                        st.bold = true;
                                        st.italic = true;
                                    }
                                }
                            }
                            parse_inline_into(&inner, out, st, link, depth + 1);
                            i = pos + try_len;
                            matched = true;
                            break;
                        }
                    }
                }
                try_len -= 1;
            }
            if matched {
                continue;
            }
            buf.push(c);
            i += 1;
            continue;
        }
        // 裸 URL
        if c == 'h' || c == 'H' {
            let low: String = chars[i..n.min(i + 8)].iter().collect::<String>().to_lowercase();
            if (low.starts_with("http://") || low.starts_with("https://")) && (i == 0 || !is_alnum(chars[i - 1])) {
                let mut j = i;
                while j < n
                    && !chars[j].is_whitespace()
                    && !matches!(chars[j], '<' | '>' | '"' | ')' | ']' | '，' | '。' | '、' | '；' | '：' | '（' | '）' | '【' | '】')
                {
                    j += 1;
                }
                let mut url: String = chars[i..j].iter().collect();
                while let Some(last) = url.chars().last() {
                    if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '\'' | '"') {
                        url.pop();
                    } else {
                        break;
                    }
                }
                if url.len() > 8 {
                    let count = url.chars().count();
                    flush!();
                    out.push(Seg {
                        text: url.clone(),
                        style,
                        link: Some(url),
                    });
                    i += count;
                    continue;
                }
            }
        }
        buf.push(c);
        i += 1;
    }
    flush!();
}

/// 解析 `[label](dest)`；`start` 指向 `[`。返回 (label, url, 结束位置)。
fn parse_link_like(chars: &[char], start: usize) -> Option<(String, String, usize)> {
    let n = chars.len();
    if start >= n || chars[start] != '[' {
        return None;
    }
    let mut depth = 0usize;
    let mut i = start;
    let mut label_end = None;
    while i < n {
        match chars[i] {
            '\\' => {
                i += 2;
                continue;
            }
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    label_end = Some(i);
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let label_end = label_end?;
    if label_end + 1 >= n || chars[label_end + 1] != '(' {
        return None;
    }
    let mut j = label_end + 2;
    let mut pdepth = 0usize;
    let mut url_end = None;
    while j < n {
        match chars[j] {
            '\\' => {
                j += 2;
                continue;
            }
            '(' => pdepth += 1,
            ')' => {
                if pdepth == 0 {
                    url_end = Some(j);
                    break;
                }
                pdepth -= 1;
            }
            _ => {}
        }
        j += 1;
    }
    let url_end = url_end?;
    let label: String = chars[start + 1..label_end].iter().collect();
    let mut dest: String = chars[label_end + 2..url_end].iter().collect();
    dest = dest.trim().to_string();
    if dest.starts_with('<') {
        if let Some(e) = dest.find('>') {
            dest = dest[1..e].to_string();
        }
    } else if let Some(sp) = dest.find(char::is_whitespace) {
        dest = dest[..sp].to_string();
    }
    let mut url = String::new();
    let mut it = dest.chars();
    while let Some(ch) = it.next() {
        if ch == '\\' {
            if let Some(nx) = it.next() {
                url.push(nx);
            }
        } else {
            url.push(ch);
        }
    }
    if url.is_empty() {
        return None;
    }
    Some((label, url, url_end + 1))
}

// ======================= 行内渲染 =======================

fn seg_format(seg: &Seg, size: f32, color: Color32, base_bold: bool) -> (egui::TextFormat, String) {
    let mut f = egui::TextFormat::default();
    let text;
    if seg.style.code {
        f.font_id = FontId::monospace((size - 1.0).max(11.0));
        f.color = theme::WARN;
        f.background = theme::INSET;
        text = format!(" {} ", seg.text);
    } else if seg.style.bold || base_bold {
        f.font_id = theme::bold_font(size);
        f.color = color;
        text = seg.text.clone();
    } else {
        f.font_id = FontId::proportional(size);
        f.color = color;
        text = seg.text.clone();
    }
    if seg.style.italic {
        f.italics = true;
    }
    if seg.style.strike {
        f.strikethrough = Stroke::new(1.0_f32, theme::MUTED);
    }
    if seg.link.is_some() {
        f.color = theme::INFO;
        f.underline = Stroke::new(1.0_f32, theme::INFO);
    }
    (f, text)
}

fn render_seg(ui: &mut egui::Ui, seg: &Seg, size: f32, color: Color32, base_bold: bool) {
    if seg.text.is_empty() {
        return;
    }
    let (f, text) = seg_format(seg, size, color, base_bold);
    let mut job = egui::text::LayoutJob::default();
    job.append(&text, 0.0, f);
    if let Some(url) = &seg.link {
        let resp = ui
            .add(egui::Label::new(job).sense(egui::Sense::click()))
            .on_hover_text(url.clone());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            crate::util::open_url_external(url);
        }
    } else {
        ui.add(egui::Label::new(job).selectable(true));
    }
}

/// 行内混排：多个样式段在 `horizontal_wrapped` 中像连续文本一样自然折行，链接可点击。
fn render_inline(ui: &mut egui::Ui, text: &str, size: f32, color: Color32, base_bold: bool) {
    let segs = parse_inline(text);
    if segs.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 4.0);
        for seg in &segs {
            render_seg(ui, seg, size, color, base_bold);
        }
    });
}

/// 把行内文本拼成单个 LayoutJob（表格单元格等需要整体对齐的场合）。
fn inline_job(text: &str, size: f32, color: Color32, base_bold: bool) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    for seg in parse_inline(text) {
        let (f, txt) = seg_format(&seg, size, color, base_bold);
        job.append(&txt, 0.0, f);
    }
    job
}

// ======================= 块级解析 =======================

struct ListItem {
    marker: Marker,
    text: String,
    extra: Vec<String>,
    children: Vec<ListItem>,
}

#[derive(Clone, Copy)]
enum Marker {
    Bullet,
    Ordered(u64),
    Task(bool),
}

#[derive(Clone, Copy, PartialEq)]
enum CellAlign {
    Left,
    Center,
    Right,
}

fn lead_spaces(s: &str) -> usize {
    let mut n = 0usize;
    for c in s.chars() {
        match c {
            ' ' => n += 1,
            '\t' => n += 4,
            _ => break,
        }
    }
    n
}

fn parse_heading(t: &str) -> Option<(usize, &str)> {
    let hashes = t.chars().take_while(|&c| c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &t[hashes..];
    if rest.is_empty() {
        return Some((hashes, ""));
    }
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    Some((hashes, rest.trim()))
}

fn parse_fence(t: &str) -> Option<(char, usize, String)> {
    let c = t.chars().next()?;
    if c != '`' && c != '~' {
        return None;
    }
    let len = t.chars().take_while(|&x| x == c).count();
    if len < 3 {
        return None;
    }
    let info = t[len..].trim().to_string();
    if c == '`' && info.contains('`') {
        return None;
    }
    Some((c, len, info))
}

fn is_closing_fence(t: &str, ch: char, min_len: usize) -> bool {
    let len = t.chars().take_while(|&x| x == ch).count();
    len >= min_len && t[len..].trim().is_empty()
}

fn is_hr(t: &str) -> bool {
    let mut count = 0usize;
    let mut kind: Option<char> = None;
    for c in t.chars() {
        if c == ' ' || c == '\t' {
            continue;
        }
        match kind {
            None => {
                if c == '-' || c == '*' || c == '_' {
                    kind = Some(c);
                    count = 1;
                } else {
                    return false;
                }
            }
            Some(k) => {
                if c == k {
                    count += 1;
                } else {
                    return false;
                }
            }
        }
    }
    count >= 3
}

fn parse_marker(t: &str) -> Option<(Marker, &str)> {
    let (is_bullet, rest) = if let Some(r) = t.strip_prefix("- ") {
        (true, r)
    } else if let Some(r) = t.strip_prefix("* ") {
        (true, r)
    } else if let Some(r) = t.strip_prefix("+ ") {
        (true, r)
    } else if t == "-" || t == "*" || t == "+" {
        (true, "")
    } else {
        (false, "")
    };
    if is_bullet {
        let r = rest.trim_start();
        // 任务列表：[ ] / [x] / [X]
        let task = if let Some(rr) = r.strip_prefix("[ ]") {
            Some((false, rr))
        } else if let Some(rr) = r.strip_prefix("[x]").or_else(|| r.strip_prefix("[X]")) {
            Some((true, rr))
        } else {
            None
        };
        if let Some((checked, after)) = task {
            if after.is_empty() || after.starts_with(' ') || after.starts_with('\t') {
                return Some((Marker::Task(checked), after.trim_start()));
            }
        }
        return Some((Marker::Bullet, r));
    }
    // 有序列表：数字 + '.' 或 ')' + 空白
    let bytes = t.as_bytes();
    let mut k = 0usize;
    while k < bytes.len() && bytes[k].is_ascii_digit() {
        k += 1;
    }
    if k > 0 && k < bytes.len() && (bytes[k] == b'.' || bytes[k] == b')') {
        let after = &t[k + 1..];
        if after.is_empty() || after.starts_with(' ') || after.starts_with('\t') {
            let num: u64 = t[..k].parse().unwrap_or(1);
            return Some((Marker::Ordered(num), after.trim_start()));
        }
    }
    None
}

fn parse_list(lines: &[String], i: &mut usize, indent: usize, items: &mut Vec<ListItem>) {
    let n = lines.len();
    let mut last_blank = false;
    while *i < n {
        let raw = &lines[*i];
        let t = raw.trim_start();
        if t.is_empty() {
            let mut j = *i;
            while j < n && lines[j].trim().is_empty() {
                j += 1;
            }
            if j >= n {
                break;
            }
            let nind = lead_spaces(&lines[j]);
            if nind > indent {
                *i = j;
                last_blank = true;
                if parse_marker(lines[j].trim_start()).is_none() {
                    if let Some(last) = items.last_mut() {
                        last.extra.push(String::new());
                    } else {
                        break;
                    }
                }
                continue;
            }
            break;
        }
        let ind = lead_spaces(raw);
        if ind < indent {
            break;
        }
        if let Some((mk, rest)) = parse_marker(t) {
            if ind > indent {
                if let Some(last) = items.last_mut() {
                    parse_list(lines, i, ind, &mut last.children);
                    last_blank = false;
                    continue;
                }
                break;
            }
            items.push(ListItem {
                marker: mk,
                text: rest.trim_end().to_string(),
                extra: Vec::new(),
                children: Vec::new(),
            });
            *i += 1;
            last_blank = false;
            continue;
        }
        // 非标记行：缩进属于上一项的续行
        if ind > indent {
            if let Some(last) = items.last_mut() {
                last.extra.push(t.trim_end().to_string());
                *i += 1;
                last_blank = false;
                continue;
            }
        }
        if !last_blank {
            if let Some(last) = items.last_mut() {
                last.extra.push(t.trim_end().to_string());
                *i += 1;
                continue;
            }
        }
        break;
    }
}

fn split_table_row(line: &str) -> Vec<String> {
    let mut t = line.trim();
    if let Some(r) = t.strip_prefix('|') {
        t = r;
    }
    if t.ends_with('|') && !t.ends_with("\\|") {
        t = &t[..t.len() - 1];
    }
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = t.chars().peekable();
    let mut in_code = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    if n == '|' {
                        cur.push('|');
                    } else {
                        cur.push('\\');
                        cur.push(n);
                    }
                } else {
                    cur.push('\\');
                }
            }
            '`' => {
                in_code = !in_code;
                cur.push(c);
            }
            '|' if !in_code => {
                cells.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

fn is_table_sep(line: &str) -> bool {
    let t = line.trim();
    if !t.contains('|') || !t.contains('-') {
        return false;
    }
    let cells = split_table_row(t);
    if cells.is_empty() {
        return false;
    }
    cells.iter().all(|c| {
        let c = c.trim();
        let c = c.trim_start_matches(':').trim_end_matches(':');
        !c.is_empty() && c.chars().all(|ch| ch == '-')
    })
}

fn table_aligns(sep: &str, cols: usize) -> Vec<CellAlign> {
    let mut out = Vec::new();
    for c in split_table_row(sep) {
        let c = c.trim();
        let left = c.starts_with(':');
        let right = c.ends_with(':');
        out.push(if left && right {
            CellAlign::Center
        } else if right {
            CellAlign::Right
        } else {
            CellAlign::Left
        });
    }
    while out.len() < cols {
        out.push(CellAlign::Left);
    }
    out.truncate(cols);
    out
}

// ======================= 块级渲染 =======================

/// 渲染 Markdown 文本（内置对话消息内容）。
pub fn render(ui: &mut egui::Ui, text: &str) {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<String> = normalized.split('\n').map(|s| s.to_string()).collect();
    let mut seq = 0usize;
    render_blocks(ui, &lines, &mut seq, 0);
}

fn render_blocks(ui: &mut egui::Ui, lines: &[String], seq: &mut usize, depth: usize) {
    if depth > 16 {
        return;
    }
    let n = lines.len();
    let mut i = 0usize;
    // 后面是否还有非空块（用于省略最后一块的尾随间距，列表项内更紧凑）
    let has_more = |from: usize| -> bool { lines[from.min(n)..].iter().any(|l| !l.trim().is_empty()) };
    while i < n {
        let t = lines[i].trim_start();
        if t.is_empty() {
            i += 1;
            continue;
        }
        // 1) 围栏代码块
        if let Some((ch, flen, info)) = parse_fence(t) {
            let mut code: Vec<String> = Vec::new();
            i += 1;
            while i < n {
                let lt = lines[i].trim_start();
                if is_closing_fence(lt, ch, flen) {
                    i += 1;
                    break;
                }
                code.push(lines[i].clone());
                i += 1;
            }
            render_code_block(ui, &code.join("\n"), &info);
            if has_more(i) {
                ui.add_space(6.0);
            }
            continue;
        }
        // 2) ATX 标题
        if let Some((level, rest)) = parse_heading(t) {
            render_heading(ui, level, rest);
            i += 1;
            continue;
        }
        // 3) 分隔线
        if is_hr(t) {
            render_hr(ui);
            i += 1;
            continue;
        }
        // 4) 引用块
        if t.starts_with('>') {
            let mut inner: Vec<String> = Vec::new();
            while i < n {
                let lt = lines[i].trim_start();
                if let Some(r) = lt.strip_prefix('>') {
                    let s = r.strip_prefix(' ').unwrap_or(r);
                    inner.push(s.to_string());
                    i += 1;
                } else if lt.is_empty() {
                    break;
                } else {
                    // 惰性续行
                    inner.push(lt.to_string());
                    i += 1;
                }
            }
            render_blockquote(ui, &inner, seq, depth + 1);
            if has_more(i) {
                ui.add_space(6.0);
            }
            continue;
        }
        // 5) 表格
        if t.contains('|') && i + 1 < n && is_table_sep(&lines[i + 1]) {
            let header = split_table_row(t);
            let cols = header.len();
            let aligns = table_aligns(&lines[i + 1], cols);
            i += 2;
            let mut rows: Vec<Vec<String>> = Vec::new();
            while i < n {
                let lt = lines[i].trim();
                if lt.is_empty() || !lt.contains('|') {
                    break;
                }
                if parse_fence(lt).is_some() || parse_heading(lt).is_some() {
                    break;
                }
                let mut row = split_table_row(lt);
                row.resize(cols, String::new());
                rows.push(row);
                i += 1;
            }
            render_table(ui, &header, &aligns, &rows, seq);
            continue;
        }
        // 6) 列表
        if parse_marker(t).is_some() {
            let mut items: Vec<ListItem> = Vec::new();
            let base_indent = lead_spaces(&lines[i]);
            parse_list(lines, &mut i, base_indent, &mut items);
            render_list(ui, &items, seq, depth + 1);
            if has_more(i) {
                ui.add_space(4.0);
            }
            continue;
        }
        // 7) Setext 标题（下一行是 === 或 ---）
        if i + 1 < n {
            let nxt = lines[i + 1].trim();
            if nxt.len() >= 2 && (nxt.chars().all(|c| c == '=') || nxt.chars().all(|c| c == '-')) {
                let level = if nxt.starts_with('=') { 1 } else { 2 };
                render_heading(ui, level, t.trim());
                i += 2;
                continue;
            }
        }
        // 8) 缩进代码块
        if lines[i].starts_with("    ") || lines[i].starts_with('\t') {
            let mut code: Vec<String> = Vec::new();
            while i < n {
                let l = &lines[i];
                if l.trim().is_empty() {
                    code.push(String::new());
                    i += 1;
                    continue;
                }
                if let Some(r) = l.strip_prefix("    ") {
                    code.push(r.to_string());
                    i += 1;
                } else if let Some(r) = l.strip_prefix('\t') {
                    code.push(r.to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            while code.last().map(|s| s.trim().is_empty()).unwrap_or(false) {
                code.pop();
            }
            render_code_block(ui, &code.join("\n"), "");
            if has_more(i) {
                ui.add_space(6.0);
            }
            continue;
        }
        // 9) 段落
        let mut para: Vec<String> = vec![lines[i].trim().to_string()];
        i += 1;
        while i < n {
            let lt = lines[i].trim_start();
            if lt.is_empty() {
                break;
            }
            if parse_fence(lt).is_some()
                || parse_heading(lt).is_some()
                || is_hr(lt)
                || lt.starts_with('>')
                || parse_marker(lt).is_some()
            {
                break;
            }
            if lt.contains('|') && i + 1 < n && is_table_sep(&lines[i + 1]) {
                break;
            }
            if i + 1 < n {
                let nxt = lines[i + 1].trim();
                if nxt.len() >= 2 && (nxt.chars().all(|c| c == '=') || nxt.chars().all(|c| c == '-')) {
                    break;
                }
            }
            para.push(lines[i].trim().to_string());
            i += 1;
        }
        render_inline(ui, &para.join("\n"), BASE_SIZE, theme::TEXT, false);
        if has_more(i) {
            ui.add_space(6.0);
        }
    }
}

fn render_heading(ui: &mut egui::Ui, level: usize, text: &str) {
    let (size, color) = match level {
        1 => (21.0, theme::TEXT),
        2 => (18.5, theme::TEXT),
        3 => (16.8, theme::TEXT),
        4 => (15.6, theme::TEXT),
        5 => (14.8, theme::MUTED),
        _ => (14.2, theme::MUTED),
    };
    // 去掉可选的闭合 # 序列（"## 标题 ##"）
    let mut t = text.trim();
    let without = t.trim_end_matches('#');
    if without.len() < t.len() {
        if without.is_empty() {
            t = "";
        } else if without.ends_with(' ') || without.ends_with('\t') {
            t = without.trim_end();
        }
    }
    ui.add_space(if level <= 2 { 6.0 } else { 4.0 });
    render_inline(ui, t, size, color, true);
    if level <= 2 {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 3.0), egui::Sense::hover());
        let p = ui.painter_at(rect);
        p.hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, theme::LINE_SOFT));
        if level == 1 {
            let x0 = rect.left();
            let x1 = (x0 + 42.0).min(rect.right());
            p.hline(egui::Rangef::new(x0, x1), rect.center().y, Stroke::new(1.4_f32, theme::ACCENT));
        }
    }
    ui.add_space(3.0);
}

fn render_hr(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 2.0), egui::Sense::hover());
    ui.painter_at(rect).hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, theme::LINE));
    ui.add_space(4.0);
}

fn render_blockquote(ui: &mut egui::Ui, inner: &[String], seq: &mut usize, depth: usize) {
    let resp = egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 12,
            right: 0,
            top: 2,
            bottom: 2,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            render_blocks(ui, inner, seq, depth);
        });
    let r = resp.response.rect;
    let bar = egui::Rect::from_min_max(
        egui::pos2(r.left() + 1.0, r.top() + 1.0),
        egui::pos2(r.left() + 4.0, r.bottom() - 1.0),
    );
    ui.painter().rect_filled(bar, 1.5, theme::blend(theme::LINE, theme::ACCENT, 0.4));
}

fn render_list(ui: &mut egui::Ui, items: &[ListItem], seq: &mut usize, depth: usize) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        render_list_inner(ui, items, seq, depth);
    });
}

fn render_list_inner(ui: &mut egui::Ui, items: &[ListItem], seq: &mut usize, depth: usize) {
    for it in items {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (mrect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
            let p = ui.painter_at(mrect);
            match it.marker {
                Marker::Bullet => {
                    p.circle_filled(egui::pos2(mrect.left() + 7.0, mrect.top() + 10.0), 2.4, theme::ACCENT);
                }
                Marker::Ordered(num) => {
                    p.text(
                        egui::pos2(mrect.right() - 1.0, mrect.top() + 10.0),
                        Align2::RIGHT_CENTER,
                        format!("{}.", num),
                        FontId::proportional(13.0),
                        theme::MUTED,
                    );
                }
                Marker::Task(checked) => {
                    let b = egui::Rect::from_min_size(
                        egui::pos2(mrect.left() + 1.0, mrect.top() + 3.5),
                        egui::vec2(13.0, 13.0),
                    );
                    if checked {
                        p.rect_filled(b, 3.0, theme::blend(theme::INSET, theme::OK, 0.28));
                        p.rect(b, 3.0, Color32::TRANSPARENT, Stroke::new(1.0_f32, theme::OK), egui::StrokeKind::Inside);
                        let pts = vec![
                            egui::pos2(b.left() + 3.0, b.top() + 6.8),
                            egui::pos2(b.left() + 5.6, b.top() + 9.4),
                            egui::pos2(b.left() + 10.0, b.top() + 3.8),
                        ];
                        p.add(egui::Shape::line(pts, Stroke::new(1.6_f32, theme::OK)));
                    } else {
                        p.rect(b, 3.0, theme::INSET, Stroke::new(1.0_f32, theme::LINE), egui::StrokeKind::Inside);
                    }
                }
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                let mut content: Vec<String> = Vec::new();
                content.push(it.text.clone());
                content.extend(it.extra.iter().cloned());
                render_blocks(ui, &content, seq, depth);
                if !it.children.is_empty() {
                    render_list(ui, &it.children, seq, depth + 1);
                }
            });
        });
    }
}

fn table_cell(ui: &mut egui::Ui, text: &str, w: f32, align: CellAlign, header: bool) {
    let layout = match align {
        CellAlign::Left => egui::Layout::top_down(egui::Align::LEFT),
        CellAlign::Center => egui::Layout::top_down(egui::Align::Center),
        CellAlign::Right => egui::Layout::top_down(egui::Align::Max),
    };
    ui.with_layout(layout, |ui| {
        ui.set_width(w);
        let job = inline_job(text, 13.2, theme::TEXT, header);
        ui.add(egui::Label::new(job).wrap().selectable(true));
    });
}

fn render_table(ui: &mut egui::Ui, header: &[String], aligns: &[CellAlign], rows: &[Vec<String>], seq: &mut usize) {
    let cols = header.len().max(1);
    let avail = ui.available_width();
    let pad = 16.0;
    let gap = 12.0;
    let col_w = ((avail - pad - gap * (cols as f32 - 1.0)) / cols as f32).max(52.0);
    let id = *seq;
    *seq += 1;
    ui.add_space(2.0);
    egui::Frame::new()
        .fill(theme::INSET)
        .stroke(Stroke::new(1.0_f32, theme::LINE))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin {
            left: 8,
            right: 8,
            top: 6,
            bottom: 6,
        })
        .show(ui, |ui| {
            ui.set_width((avail - 16.0).max(60.0));
            egui::Grid::new(("md_table", id))
                .num_columns(cols)
                .spacing([gap, 5.0])
                .striped(true)
                .show(ui, |ui| {
                    for ci in 0..cols {
                        let cell = header.get(ci).map(|s| s.as_str()).unwrap_or("");
                        let al = aligns.get(ci).copied().unwrap_or(CellAlign::Left);
                        table_cell(ui, cell, col_w, al, true);
                    }
                    ui.end_row();
                    for row in rows {
                        for ci in 0..cols {
                            let cell = row.get(ci).map(|s| s.as_str()).unwrap_or("");
                            let al = aligns.get(ci).copied().unwrap_or(CellAlign::Left);
                            table_cell(ui, cell, col_w, al, false);
                        }
                        ui.end_row();
                    }
                });
        });
    ui.add_space(6.0);
}

// ======================= 代码块与语法高亮 =======================

fn render_code_block(ui: &mut egui::Ui, code: &str, lang_tag: &str) {
    let avail = ui.available_width();
    let lang = lang_from_tag(lang_tag);
    let tag = lang_tag.trim();
    let label = if tag.is_empty() { "text".to_string() } else { tag.to_string() };
    let body = code.trim_end_matches('\n').to_string();
    let body_for_copy = body.clone();
    egui::Frame::new()
        .fill(theme::INSET)
        .stroke(Stroke::new(1.0_f32, theme::LINE))
        .corner_radius(egui::CornerRadius::same(7))
        .inner_margin(egui::Margin::same(0))
        .show(ui, |ui| {
            ui.set_width(avail);
            // 顶栏：语言标签 + 复制按钮
            let mut copy_clicked = false;
            egui::Frame::new()
                .fill(theme::blend(theme::INSET, theme::RAISED, 0.55))
                .corner_radius(egui::CornerRadius {
                    nw: 7,
                    ne: 7,
                    sw: 0,
                    se: 0,
                })
                .inner_margin(egui::Margin {
                    left: 10,
                    right: 8,
                    top: 4,
                    bottom: 4,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new(&label).font(FontId::monospace(11.0)).color(theme::FAINT));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let resp = ui
                                .add(egui::Label::new(RichText::new("复制").size(11.0).color(theme::MUTED)).sense(egui::Sense::click()))
                                .on_hover_text("复制代码");
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if resp.clicked() {
                                copy_clicked = true;
                            }
                        });
                    });
                });
            if copy_clicked {
                ui.ctx().copy_text(body_for_copy.clone());
            }
            // 代码主体
            egui::Frame::new()
                .fill(theme::BASE)
                .corner_radius(egui::CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 7,
                    se: 7,
                })
                .inner_margin(egui::Margin {
                    left: 10,
                    right: 10,
                    top: 8,
                    bottom: 8,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let job = highlight_code(&body, lang, 12.5);
                    ui.add(egui::Label::new(job).wrap().selectable(true));
                });
        });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    Rust,
    Python,
    Js,
    Json,
    Bash,
    CLike,
    Sql,
    Html,
    Css,
    Toml,
    Ps,
    Bat,
    Plain,
}

fn lang_from_tag(tag: &str) -> Lang {
    let t0 = tag.trim().to_lowercase();
    let t = t0.split(|c: char| c == ',' || c == ' ' || c == '{').next().unwrap_or("");
    match t {
        "rs" | "rust" => Lang::Rust,
        "py" | "python" | "python3" => Lang::Python,
        "js" | "javascript" | "jsx" | "ts" | "typescript" | "tsx" | "mjs" | "cjs" => Lang::Js,
        "json" | "jsonc" | "json5" => Lang::Json,
        "sh" | "bash" | "zsh" | "shell" | "console" | "shellscript" => Lang::Bash,
        "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "cxx" | "java" | "cs" | "csharp" | "go" | "golang" | "kotlin" | "kt" | "swift"
        | "dart" | "php" | "scala" | "objc" => Lang::CLike,
        "sql" | "mysql" | "sqlite" | "postgres" | "postgresql" => Lang::Sql,
        "html" | "htm" | "xml" | "svg" | "vue" => Lang::Html,
        "css" | "scss" | "less" => Lang::Css,
        "toml" | "ini" | "cfg" | "conf" | "properties" | "env" => Lang::Toml,
        "yaml" | "yml" => Lang::Toml,
        "ps1" | "powershell" | "pwsh" => Lang::Ps,
        "bat" | "cmd" | "batch" => Lang::Bat,
        _ => Lang::Plain,
    }
}

struct LangSpec {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    strings: &'static [char],
    triple: &'static [&'static str],
    keywords: &'static [&'static str],
    types: &'static [&'static str],
    key_value: bool,
    case_insensitive: bool,
}

const RUST_KW: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl",
    "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait",
    "true", "type", "unsafe", "use", "where", "while", "union", "macro_rules",
];
const RUST_TY: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32", "f64", "bool", "char", "str",
    "String", "Vec", "Option", "Result", "Box", "Arc", "Rc", "HashMap", "HashSet", "BTreeMap", "Some", "None", "Ok", "Err",
];
const PY_KW: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else",
    "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise",
    "return", "try", "while", "with", "yield", "self", "print", "len", "range", "int", "str", "float", "list", "dict", "set", "tuple",
    "bool", "open", "enumerate", "zip", "map", "filter", "isinstance", "super", "Exception", "ValueError", "TypeError", "KeyError",
];
const JS_KW: &[&str] = &[
    "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "export", "extends",
    "finally", "for", "function", "if", "import", "in", "instanceof", "let", "new", "of", "return", "super", "switch", "this", "throw",
    "try", "typeof", "var", "void", "while", "with", "yield", "async", "await", "static", "get", "set", "from", "as", "true", "false",
    "null", "undefined", "NaN", "Infinity",
];
const JS_TY: &[&str] = &[
    "Array", "Object", "String", "Number", "Boolean", "Promise", "Map", "Set", "Date", "RegExp", "Error", "JSON", "Math", "console",
    "window", "document", "React", "Symbol", "BigInt", "WeakMap", "WeakSet", "Proxy", "Reflect", "globalThis",
];
const C_KW: &[&str] = &[
    "auto", "break", "case", "char", "const", "continue", "default", "do", "double", "else", "enum", "extern", "float", "for", "goto",
    "if", "inline", "int", "long", "register", "return", "short", "signed", "sizeof", "static", "struct", "switch", "typedef", "union",
    "unsigned", "void", "volatile", "while", "class", "public", "private", "protected", "virtual", "override", "final", "abstract",
    "interface", "extends", "implements", "import", "package", "new", "this", "super", "try", "catch", "finally", "throw", "throws",
    "namespace", "using", "template", "typename", "constexpr", "nullptr", "true", "false", "func", "var", "type", "map", "range", "go",
    "defer", "chan", "select", "nil", "string", "bool", "byte", "rune", "error", "fn", "mut", "pub", "use", "impl", "trait", "match",
    "let", "loop", "unsafe", "crate", "mod", "as", "in", "ref", "move", "where", "dyn", "async", "await", "self", "Self", "typeof", "is",
    "null", "undefined", "delegate", "event", "out", "ref", "params", "base", "lock", "foreach", "readonly", "sealed", "partial", "value",
    "this", "int", "bool", "float", "double", "char", "string", "object", "decimal", "var", "override", "internal", "protected",
];
const SQL_KW: &[&str] = &[
    "select", "from", "where", "insert", "into", "values", "update", "set", "delete", "create", "table", "drop", "alter", "add", "column",
    "index", "view", "join", "left", "right", "inner", "outer", "full", "on", "as", "and", "or", "not", "null", "is", "in", "like",
    "between", "order", "by", "group", "having", "limit", "offset", "union", "all", "distinct", "case", "when", "then", "else", "end",
    "primary", "key", "foreign", "references", "default", "unique", "check", "constraint", "exists", "count", "sum", "avg", "min", "max",
    "begin", "commit", "rollback", "transaction", "with", "if", "replace", "asc", "desc", "int", "integer", "varchar", "text", "date",
    "datetime", "timestamp", "boolean", "float", "double", "decimal", "bigint", "true", "false",
];
const BASH_KW: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac", "in", "function", "return", "exit",
    "export", "local", "readonly", "declare", "unset", "set", "source", "alias", "echo", "cd", "pwd", "ls", "cp", "mv", "rm", "mkdir",
    "rmdir", "touch", "cat", "grep", "sed", "awk", "find", "xargs", "chmod", "chown", "curl", "wget", "git", "cargo", "python", "python3",
    "pip", "uv", "npm", "node", "sudo", "apt", "yum", "brew", "tar", "zip", "unzip", "sleep", "kill", "ps", "taskkill", "powershell",
    "cmd", "start", "true", "false",
];
const PS_KW: &[&str] = &[
    "function", "param", "if", "else", "elseif", "foreach", "for", "while", "switch", "case", "default", "break", "continue", "return",
    "try", "catch", "finally", "throw", "begin", "process", "end", "filter", "in", "class", "enum", "using", "namespace", "true", "false",
    "null", "write-host", "write-output", "get-childitem", "set-location", "get-process", "start-process", "stop-process", "new-item",
    "remove-item", "test-path", "join-path", "select-object", "where-object", "foreach-object", "invoke-webrequest", "get-content",
    "set-content", "get-date", "out-string", "write-error",
];
const BAT_KW: &[&str] = &[
    "echo", "set", "if", "else", "goto", "call", "exit", "for", "in", "do", "rem", "title", "cls", "pause", "cd", "dir", "copy", "move",
    "del", "md", "rd", "start", "setlocal", "endlocal", "shift", "errorlevel", "not", "exist", "defined", "off", "on",
];

fn lang_spec(lang: Lang) -> LangSpec {
    match lang {
        Lang::Rust => LangSpec {
            line_comments: &["//"],
            block_comment: Some(("/*", "*/")),
            strings: &['"', '\''],
            triple: &[],
            keywords: RUST_KW,
            types: RUST_TY,
            key_value: false,
            case_insensitive: false,
        },
        Lang::Python => LangSpec {
            line_comments: &["#"],
            block_comment: None,
            strings: &['"', '\''],
            triple: &["\"\"\"", "'''"],
            keywords: PY_KW,
            types: &[],
            key_value: false,
            case_insensitive: false,
        },
        Lang::Js => LangSpec {
            line_comments: &["//"],
            block_comment: Some(("/*", "*/")),
            strings: &['"', '\'', '`'],
            triple: &[],
            keywords: JS_KW,
            types: JS_TY,
            key_value: false,
            case_insensitive: false,
        },
        Lang::Json => LangSpec {
            line_comments: &["//"],
            block_comment: Some(("/*", "*/")),
            strings: &['"'],
            triple: &[],
            keywords: &["true", "false", "null"],
            types: &[],
            key_value: true,
            case_insensitive: false,
        },
        Lang::Bash => LangSpec {
            line_comments: &["#"],
            block_comment: None,
            strings: &['"', '\''],
            triple: &[],
            keywords: BASH_KW,
            types: &[],
            key_value: false,
            case_insensitive: false,
        },
        Lang::CLike => LangSpec {
            line_comments: &["//"],
            block_comment: Some(("/*", "*/")),
            strings: &['"', '\''],
            triple: &[],
            keywords: C_KW,
            types: &[],
            key_value: false,
            case_insensitive: false,
        },
        Lang::Sql => LangSpec {
            line_comments: &["--"],
            block_comment: Some(("/*", "*/")),
            strings: &['\'', '"'],
            triple: &[],
            keywords: SQL_KW,
            types: &[],
            key_value: false,
            case_insensitive: true,
        },
        Lang::Html => LangSpec {
            line_comments: &[],
            block_comment: Some(("<!--", "-->")),
            strings: &['"', '\''],
            triple: &[],
            keywords: &[],
            types: &[],
            key_value: false,
            case_insensitive: false,
        },
        Lang::Css => LangSpec {
            line_comments: &[],
            block_comment: Some(("/*", "*/")),
            strings: &['"', '\''],
            triple: &[],
            keywords: &["important", "media", "import", "keyframes", "supports", "font-face", "root"],
            types: &[],
            key_value: true,
            case_insensitive: false,
        },
        Lang::Toml => LangSpec {
            line_comments: &["#"],
            block_comment: None,
            strings: &['"', '\''],
            triple: &[],
            keywords: &["true", "false", "null", "yes", "no", "on", "off"],
            types: &[],
            key_value: true,
            case_insensitive: false,
        },
        Lang::Ps => LangSpec {
            line_comments: &["#"],
            block_comment: Some(("<#", "#>")),
            strings: &['"', '\''],
            triple: &[],
            keywords: PS_KW,
            types: &[],
            key_value: false,
            case_insensitive: true,
        },
        Lang::Bat => LangSpec {
            line_comments: &["::"],
            block_comment: None,
            strings: &['"'],
            triple: &[],
            keywords: BAT_KW,
            types: &[],
            key_value: false,
            case_insensitive: true,
        },
        Lang::Plain => LangSpec {
            line_comments: &[],
            block_comment: None,
            strings: &[],
            triple: &[],
            keywords: &[],
            types: &[],
            key_value: false,
            case_insensitive: false,
        },
    }
}

fn push_tok(job: &mut egui::text::LayoutJob, text: &str, color: Color32, size: f32, italic: bool) {
    if text.is_empty() {
        return;
    }
    let mut f = egui::TextFormat::default();
    f.font_id = FontId::monospace(size);
    f.color = color;
    f.italics = italic;
    if let Some(last) = job.sections.last_mut() {
        if last.format.color == f.color && last.format.italics == f.italics && last.format.font_id == f.font_id {
            let end = job.text.len() + text.len();
            job.text.push_str(text);
            last.byte_range.end = end;
            return;
        }
    }
    job.append(text, 0.0, f);
}

fn highlight_code(code: &str, lang: Lang, size: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    if matches!(lang, Lang::Plain) {
        push_tok(&mut job, code, theme::TEXT, size, false);
        return job;
    }
    let spec = lang_spec(lang);
    let chars: Vec<char> = code.chars().collect();
    let n = chars.len();
    let mut i = 0usize;
    let mut plain = String::new();
    macro_rules! flush {
        () => {
            if !plain.is_empty() {
                push_tok(&mut job, &plain, theme::TEXT, size, false);
                plain.clear();
            }
        };
    }
    while i < n {
        let c = chars[i];
        // 块注释
        if let Some((open, close)) = spec.block_comment {
            if starts_with(&chars, i, open) {
                flush!();
                let after = i + open.chars().count();
                let end = match find_str(&chars, after, close) {
                    Some(p) => (p + close.chars().count()).min(n),
                    None => n,
                };
                let txt: String = chars[i..end].iter().collect();
                push_tok(&mut job, &txt, theme::FAINT, size, true);
                i = end;
                continue;
            }
        }
        // 行注释
        let mut lc: Option<&'static str> = None;
        for l in spec.line_comments {
            if starts_with(&chars, i, l) {
                let need_boundary = *l == "--" || *l == "::" || *l == "rem ";
                let boundary_ok = !need_boundary || i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_' || chars[i - 1] == ':');
                if boundary_ok {
                    lc = Some(l);
                    break;
                }
            }
        }
        if let Some(_l) = lc {
            flush!();
            let mut j = i;
            while j < n && chars[j] != '\n' {
                j += 1;
            }
            let txt: String = chars[i..j].iter().collect();
            push_tok(&mut job, &txt, theme::FAINT, size, true);
            i = j;
            continue;
        }
        // 三引号字符串
        let mut triple_hit = false;
        for t in spec.triple {
            if starts_with(&chars, i, t) {
                flush!();
                let tlen = t.chars().count();
                let mut j = i + tlen;
                let mut end = n;
                while j + tlen <= n {
                    if chars[j] == '\\' {
                        j += 2;
                        continue;
                    }
                    if chars[j..j + tlen] == *t.chars().collect::<Vec<char>>().as_slice() {
                        end = j + tlen;
                        break;
                    }
                    j += 1;
                }
                let txt: String = chars[i..end].iter().collect();
                push_tok(&mut job, &txt, theme::OK, size, false);
                i = end;
                triple_hit = true;
                break;
            }
        }
        if triple_hit {
            continue;
        }
        // 字符串
        if spec.strings.contains(&c) {
            flush!();
            let mut j = i + 1;
            while j < n {
                if chars[j] == '\\' {
                    j += 2;
                    continue;
                }
                if chars[j] == c {
                    j += 1;
                    break;
                }
                if chars[j] == '\n' && c != '`' {
                    break;
                }
                j += 1;
            }
            let end = j.min(n);
            let txt: String = chars[i..end].iter().collect();
            let mut color = theme::OK;
            if lang == Lang::Json {
                // JSON 键名（后面紧跟 ':'）
                let mut k = end;
                while k < n && (chars[k] == ' ' || chars[k] == '\t') {
                    k += 1;
                }
                if k < n && chars[k] == ':' {
                    color = theme::INFO;
                }
            }
            push_tok(&mut job, &txt, color, size, false);
            i = end;
            continue;
        }
        // 数字
        if c.is_ascii_digit() {
            flush!();
            let mut j = i;
            while j < n && (chars[j].is_ascii_alphanumeric() || matches!(chars[j], '.' | '_')) {
                j += 1;
            }
            let txt: String = chars[i..j].iter().collect();
            push_tok(&mut job, &txt, theme::WARN, size, false);
            i = j;
            continue;
        }
        // 标识符 / 变量
        if c.is_alphabetic() || c == '_' || c == '$' || c == '@' {
            flush!();
            let mut j = i;
            if c == '$' || c == '@' {
                j += 1;
            }
            while j < n && (chars[j].is_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            let word: String = chars[i..j].iter().collect();
            let w = word.trim_start_matches(['$', '@']);
            let wl = w.to_lowercase();
            let kw_match = |list: &[&str]| -> bool {
                if spec.case_insensitive {
                    list.iter().any(|k| *k == wl)
                } else {
                    list.iter().any(|k| *k == w)
                }
            };
            let mut color = theme::TEXT;
            if kw_match(spec.keywords) {
                color = theme::ACCENT;
            } else if kw_match(spec.types) {
                color = theme::INFO;
            } else if c == '$' || c == '@' {
                color = theme::ACCENT_HOVER;
            } else if lang == Lang::Rust {
                let mut cs = w.chars();
                if let Some(first) = cs.next() {
                    if first.is_uppercase() && w.chars().any(|x| x.is_lowercase()) {
                        color = theme::INFO;
                    }
                }
            }
            if color == theme::TEXT {
                // 函数调用：后面紧跟 '('
                let mut k = j;
                while k < n && (chars[k] == ' ' || chars[k] == '\t') {
                    k += 1;
                }
                if k < n && chars[k] == '(' && !w.is_empty() {
                    color = theme::INFO;
                } else if spec.key_value {
                    let mut k2 = j;
                    while k2 < n && (chars[k2] == ' ' || chars[k2] == '\t') {
                        k2 += 1;
                    }
                    if k2 < n && (chars[k2] == '=' || chars[k2] == ':') {
                        color = theme::INFO;
                    }
                }
            }
            push_tok(&mut job, &word, color, size, false);
            i = j;
            continue;
        }
        // 标点
        if c != '\n' && c.is_ascii_punctuation() && c != '_' {
            flush!();
            let mut s = String::new();
            s.push(c);
            push_tok(&mut job, &s, theme::MUTED, size, false);
            i += 1;
            continue;
        }
        plain.push(c);
        i += 1;
    }
    flush!();
    job
}

fn find_str(chars: &[char], from: usize, pat: &str) -> Option<usize> {
    let patc: Vec<char> = pat.chars().collect();
    if patc.is_empty() || from >= chars.len() {
        return None;
    }
    let mut i = from;
    while i + patc.len() <= chars.len() {
        if chars[i..i + patc.len()] == patc[..] {
            return Some(i);
        }
        i += 1;
    }
    None
}
