// MIT License — Clean & Format BibTeX starter plugin for rustyteX (Tier 3 WebAssembly).
//
// Build with:
//   rustc --target wasm32-unknown-unknown --edition 2021 -C opt-level=z -C lto=yes \
//         -C strip=symbols --crate-type=cdylib plugin_guest.rs -o plugin.wasm
//
// Host ABI (module "rustytex"):
//   host_input_len() -> i32
//   host_read_input(ptr: i32, cap: i32) -> i32
//   host_active_path_len() -> i32
//   host_read_active_path(ptr: i32, cap: i32) -> i32
//   host_file_count() -> i32
//   host_file_path(index: i32, ptr: i32, cap: i32) -> i32
//   host_read_file(index: i32, ptr: i32, cap: i32) -> i32
//   host_output(kind: i32, ptr: i32, len: i32) -> i32
//     kind: 1 = replace input, 2 = insert text, 3 = info toast, 4 = error toast,
//           5 = log text, 6 = save bytes

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::fmt::Write as _;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

struct BumpAlloc {
    pos: core::cell::UnsafeCell<usize>,
    end: core::cell::UnsafeCell<usize>,
}

unsafe impl Sync for BumpAlloc {}

unsafe impl GlobalAlloc for BumpAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let align = layout.align().max(1);
        let size = layout.size();
        let pos = (*self.pos.get() + (align - 1)) & !(align - 1);
        let next = match pos.checked_add(size) {
            Some(v) => v,
            None => return core::ptr::null_mut(),
        };
        let mut end = *self.end.get();
        if end == 0 {
            // Start allocating after initial static data at page 1 (64 KiB) or current memory size.
            let pages = core::arch::wasm32::memory_size(0);
            let cur = pages * 65536;
            let start = cur;
            let needed_pages = size.div_ceil(65536).max(1);
            if core::arch::wasm32::memory_grow(0, needed_pages) == usize::MAX {
                return core::ptr::null_mut();
            }
            let new_pos = (start + (align - 1)) & !(align - 1);
            let new_next = match new_pos.checked_add(size) {
                Some(v) => v,
                None => return core::ptr::null_mut(),
            };
            end = (pages + needed_pages) * 65536;
            *self.end.get() = end;
            *self.pos.get() = new_next;
            return new_pos as *mut u8;
        }
        if next > end {
            let extra = (next - end).div_ceil(65536).max(1);
            if core::arch::wasm32::memory_grow(0, extra) == usize::MAX {
                return core::ptr::null_mut();
            }
            end += extra * 65536;
            *self.end.get() = end;
        }
        *self.pos.get() = next;
        pos as *mut u8
    }

    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: Layout) {}
}

#[global_allocator]
static ALLOC: BumpAlloc = BumpAlloc {
    pos: core::cell::UnsafeCell::new(0),
    end: core::cell::UnsafeCell::new(0),
};

#[link(wasm_import_module = "rustytex")]
extern "C" {
    fn host_input_len() -> i32;
    fn host_read_input(ptr: i32, cap: i32) -> i32;
    fn host_active_path_len() -> i32;
    fn host_read_active_path(ptr: i32, cap: i32) -> i32;
    fn host_file_count() -> i32;
    fn host_file_path(index: i32, ptr: i32, cap: i32) -> i32;
    fn host_read_file(index: i32, ptr: i32, cap: i32) -> i32;
    fn host_output(kind: i32, ptr: i32, len: i32) -> i32;
}

const OUT_REPLACE: i32 = 1;
const OUT_TOAST_INFO: i32 = 3;
const OUT_TOAST_ERR: i32 = 4;
const OUT_LOG: i32 = 5;

fn read_input() -> String {
    let len = unsafe { host_input_len() };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u8; len as usize];
    let n = unsafe { host_read_input(buf.as_mut_ptr() as i32, len) };
    if n <= 0 {
        return String::new();
    }
    buf.truncate(n as usize);
    String::from_utf8_lossy(&buf).into_owned()
}

fn read_active_path() -> String {
    let len = unsafe { host_active_path_len() };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u8; len as usize];
    let n = unsafe { host_read_active_path(buf.as_mut_ptr() as i32, len) };
    if n <= 0 {
        return String::new();
    }
    buf.truncate(n as usize);
    String::from_utf8_lossy(&buf).into_owned()
}

fn read_file_path(index: i32) -> Option<String> {
    let len = unsafe { host_file_path(index, 0, 0) };
    if len <= 0 {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    let n = unsafe { host_file_path(index, buf.as_mut_ptr() as i32, len) };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn read_file(index: i32) -> Option<String> {
    let len = unsafe { host_read_file(index, 0, 0) };
    if len <= 0 {
        return Some(String::new());
    }
    let mut buf = vec![0u8; len as usize];
    let n = unsafe { host_read_file(index, buf.as_mut_ptr() as i32, len) };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn emit(kind: i32, s: &str) {
    unsafe {
        host_output(kind, s.as_ptr() as i32, s.len() as i32);
    }
}

fn ends_with_ci(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len() && s.as_bytes()[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

fn eq_ci(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn cmp_ci(a: &str, b: &str) -> core::cmp::Ordering {
    let mut ia = a.bytes().map(|c| c.to_ascii_lowercase());
    let mut ib = b.bytes().map(|c| c.to_ascii_lowercase());
    loop {
        match (ia.next(), ib.next()) {
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
            }
            (Some(_), None) => return core::cmp::Ordering::Greater,
            (None, Some(_)) => return core::cmp::Ordering::Less,
            (None, None) => return a.cmp(b),
        }
    }
}

fn is_meta_type(ty: &str) -> bool {
    eq_ci(ty, "string") || eq_ci(ty, "preamble") || eq_ci(ty, "comment")
}

struct BibEntry {
    ty: String,
    key: String,
    raw: String,
    fields: Vec<(String, String)>,
}

fn find_matching_delim(bytes: &[u8], start: usize, open: u8, close: u8) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = start;
    let mut in_quote = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if open == b'{' && b == b'"' {
            in_quote = !in_quote;
        } else if !in_quote {
            if b == open {
                depth += 1;
            } else if b == close {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}

fn parse_fields(body: &str) -> Vec<(String, String)> {
    let bytes = body.as_bytes();
    let mut fields = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b',' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name = body[name_start..i].trim();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if name.is_empty() || i >= bytes.len() || bytes[i] != b'=' {
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val_start = i;
        let mut depth_brace = 0usize;
        let mut in_quote = false;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == b'{' {
                depth_brace += 1;
            } else if b == b'}' && depth_brace > 0 {
                depth_brace -= 1;
            } else if b == b'"' && depth_brace == 0 {
                in_quote = !in_quote;
            } else if b == b',' && depth_brace == 0 && !in_quote {
                break;
            }
            i += 1;
        }
        let val_raw = body[val_start..i].trim();
        let val = normalize_value(val_raw);
        let mut lower_name = String::with_capacity(name.len());
        for c in name.bytes() {
            lower_name.push(c.to_ascii_lowercase() as char);
        }
        fields.push((lower_name, val));
        if i < bytes.len() && bytes[i] == b',' {
            i += 1;
        }
    }
    fields
}

fn normalize_value(val: &str) -> String {
    let val = val.trim();
    if val.is_empty() {
        return String::from("{}");
    }
    // Preserve concatenated values (#), numbers, or already braced values.
    if val.contains('#') && !val.starts_with('{') {
        return String::from(val);
    }
    if val.starts_with('{') && val.ends_with('}') && val.len() >= 2 {
        return collapse_ws(val);
    }
    if val.starts_with('"') && val.ends_with('"') && val.len() >= 2 {
        let inner = &val[1..val.len() - 1];
        if !inner.contains('"') {
            let mut out = String::with_capacity(inner.len() + 2);
            out.push('{');
            out.push_str(&collapse_ws(inner.trim()));
            out.push('}');
            return out;
        }
    }
    collapse_ws(val)
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

fn parse_bib(text: &str) -> (Vec<BibEntry>, Vec<BibEntry>) {
    let bytes = text.as_bytes();
    let mut meta = Vec::new();
    let mut entries = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let Some(rel) = bytes[i..].iter().position(|&b| b == b'@') else {
            break;
        };
        let at = i + rel;
        let ty_start = at + 1;
        let mut j = ty_start;
        while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_' || bytes[j] == b'-') {
            j += 1;
        }
        let ty_orig = &text[ty_start..j];
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if ty_orig.is_empty() || j >= bytes.len() || (bytes[j] != b'{' && bytes[j] != b'(') {
            i = at + 1;
            continue;
        }
        let open = bytes[j];
        let close = if open == b'{' { b'}' } else { b')' };
        let Some(end) = find_matching_delim(bytes, j, open, close) else {
            break;
        };
        let mut ty = String::with_capacity(ty_orig.len());
        for b in ty_orig.bytes() {
            ty.push(b.to_ascii_lowercase() as char);
        }
        if is_meta_type(&ty) {
            meta.push(BibEntry {
                ty,
                key: String::new(),
                raw: String::from(text[at..=end].trim()),
                fields: Vec::new(),
            });
            i = end + 1;
            continue;
        }
        let inner = &text[j + 1..end];
        let (key, body) = match inner.find(',') {
            Some(c) => (inner[..c].trim(), &inner[c + 1..]),
            None => (inner.trim(), ""),
        };
        if key.is_empty() {
            i = end + 1;
            continue;
        }
        entries.push(BibEntry {
            ty,
            key: String::from(key),
            raw: String::new(),
            fields: parse_fields(body),
        });
        i = end + 1;
    }
    (meta, entries)
}

fn contains_ci(list: &[String], target: &str) -> bool {
    list.iter().any(|k| eq_ci(k, target))
}

fn looks_like_bib(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(rel) = bytes[i..].iter().position(|&b| b == b'@') {
        let start = i + rel + 1;
        let mut j = start;
        while j < bytes.len() && bytes[j].is_ascii_alphabetic() {
            j += 1;
        }
        let ty = &text[start..j];
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if !ty.is_empty() && j < bytes.len() && (bytes[j] == b'{' || bytes[j] == b'(') {
            return true;
        }
        i = start;
    }
    false
}

fn find_duplicates(entries: &[BibEntry]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut dups: Vec<String> = Vec::new();
    for entry in entries {
        if contains_ci(&seen, &entry.key) {
            if !contains_ci(&dups, &entry.key) {
                dups.push(entry.key.clone());
            }
        } else {
            seen.push(entry.key.clone());
        }
    }
    dups
}

fn format_bib(text: &str) -> i32 {
    let (meta, mut entries) = parse_bib(text);
    if meta.is_empty() && entries.is_empty() {
        emit(OUT_TOAST_INFO, "No BibTeX entries found.");
        return 0;
    }
    let dups = find_duplicates(&entries);
    entries.sort_by(|a, b| cmp_ci(&a.key, &b.key));
    let mut out = String::new();
    for m in &meta {
        out.push_str(&m.raw);
        out.push_str("\n\n");
    }
    for (idx, entry) in entries.iter().enumerate() {
        out.push('@');
        out.push_str(&entry.ty);
        out.push('{');
        out.push_str(&entry.key);
        out.push(',');
        out.push('\n');
        for (k, v) in &entry.fields {
            out.push_str("  ");
            out.push_str(k);
            out.push_str(" = ");
            out.push_str(v);
            out.push_str(",\n");
        }
        out.push('}');
        if idx + 1 < entries.len() {
            out.push_str("\n\n");
        } else {
            out.push('\n');
        }
    }
    if out != text {
        emit(OUT_REPLACE, &out);
    }
    let mut msg = String::new();
    let _ = write!(msg, "Formatted {} BibTeX entries", entries.len());
    if !dups.is_empty() {
        let _ = write!(msg, " ({} duplicate: {})", dups.len(), dups.join(", "));
        let mut log = String::from("Duplicate BibTeX keys:\n");
        for d in &dups {
            log.push_str("  - ");
            log.push_str(d);
            log.push('\n');
        }
        emit(OUT_LOG, &log);
        emit(OUT_TOAST_ERR, &msg);
    } else {
        emit(OUT_TOAST_INFO, &msg);
    }
    0
}

fn collect_tex_cites(text: &str, out: &mut Vec<String>) {
    for line in text.lines() {
        let code = match line.find('%') {
            Some(pos) => &line[..pos],
            None => line,
        };
        let bytes = code.as_bytes();
        let mut i = 0;
        while let Some(rel) = bytes[i..].iter().position(|&b| b == b'\\') {
            let start = i + rel + 1;
            let mut j = start;
            while j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                j += 1;
            }
            let cmd = &code[start..j];
            let is_cite = matches!(
                cmd,
                "cite" | "citep" | "citet" | "autocite" | "textcite" | "parencite" | "nocite" | "Cite"
            );
            if is_cite {
                let mut k = j;
                while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                while k < bytes.len() && bytes[k] == b'[' {
                    if let Some(end) = code[k..].find(']') {
                        k += end + 1;
                        while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                            k += 1;
                        }
                    } else {
                        break;
                    }
                }
                if k < bytes.len() && bytes[k] == b'{' {
                    if let Some(end) = code[k + 1..].find('}') {
                        for key in code[k + 1..k + 1 + end].split(',') {
                            let key = key.trim();
                            if !key.is_empty() && key != "*" && !out.iter().any(|x| x == key) {
                                out.push(String::from(key));
                            }
                        }
                        i = k + 1 + end + 1;
                        continue;
                    }
                }
            }
            i = j.max(start);
        }
    }
}

fn collect_typ_cites(text: &str, out: &mut Vec<String>) {
    for line in text.lines() {
        let code = match line.find("//") {
            Some(pos) => &line[..pos],
            None => line,
        };
        let bytes = code.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'@' {
                let prev_ok = i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'.' && bytes[i - 1] != b'_');
                if prev_ok {
                    let start = i + 1;
                    let mut j = start;
                    while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || b"-_:.".contains(&bytes[j])) {
                        j += 1;
                    }
                    let key = code[start..j].trim_end_matches('.');
                    if !key.is_empty() && !out.iter().any(|x| x == key) {
                        out.push(String::from(key));
                    }
                    i = j;
                    continue;
                }
            } else if code[i..].starts_with("#cite(<") {
                let start = i + 7;
                if let Some(end) = code[start..].find('>') {
                    let key = code[start..start + end].trim();
                    if !key.is_empty() && !out.iter().any(|x| x == key) {
                        out.push(String::from(key));
                    }
                    i = start + end + 1;
                    continue;
                }
            }
            i += 1;
        }
    }
}

fn check_project_citations() -> i32 {
    let count = unsafe { host_file_count() };
    let mut defined: Vec<String> = Vec::new();
    let mut dups: Vec<String> = Vec::new();
    let mut cited: Vec<String> = Vec::new();
    let mut bib_files = 0usize;

    for idx in 0..count {
        let Some(path) = read_file_path(idx) else { continue };
        let Some(content) = read_file(idx) else { continue };
        if ends_with_ci(&path, ".bib") {
            bib_files += 1;
            let (_, entries) = parse_bib(&content);
            for entry in entries {
                if contains_ci(&defined, &entry.key) {
                    if !contains_ci(&dups, &entry.key) {
                        dups.push(entry.key);
                    }
                } else {
                    defined.push(entry.key);
                }
            }
        } else if ends_with_ci(&path, ".tex") {
            collect_tex_cites(&content, &mut cited);
        } else if ends_with_ci(&path, ".typ") {
            collect_typ_cites(&content, &mut cited);
        }
    }

    let mut missing: Vec<String> = Vec::new();
    for key in &cited {
        if !contains_ci(&defined, key) {
            missing.push(key.clone());
        }
    }

    let mut log = String::new();
    let _ = writeln!(log, "BibTeX check: {} entries in {} .bib file(s), {} citation(s).", defined.len(), bib_files, cited.len());
    if !dups.is_empty() {
        log.push_str("Duplicate keys:\n");
        for d in &dups {
            let _ = writeln!(log, "  - {d}");
        }
    }
    if !missing.is_empty() {
        log.push_str("Undefined citations:\n");
        for m in &missing {
            let _ = writeln!(log, "  - {m}");
        }
    }
    if dups.is_empty() && missing.is_empty() {
        log.push_str("All citations are valid.\n");
    }
    emit(OUT_LOG, &log);

    let mut msg = String::new();
    if !dups.is_empty() || !missing.is_empty() {
        let _ = write!(
            msg,
            "BibTeX check: {} entries, {} duplicate(s), {} undefined citation(s)",
            defined.len(),
            dups.len(),
            missing.len()
        );
        emit(OUT_TOAST_ERR, &msg);
    } else {
        let _ = write!(msg, "BibTeX check: {} entries, all {} citation(s) valid", defined.len(), cited.len());
        emit(OUT_TOAST_INFO, &msg);
    }
    0
}

#[no_mangle]
pub extern "C" fn run() -> i32 {
    let active = read_active_path();
    let input = read_input();
    if ends_with_ci(&active, ".bib") || (!input.trim().is_empty() && looks_like_bib(&input)) {
        format_bib(&input)
    } else {
        check_project_citations()
    }
}
