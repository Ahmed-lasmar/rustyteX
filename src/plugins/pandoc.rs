// Smart Pandoc discovery, version checking, and academic Word (.docx) export for LaTeX and Typst.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::compile::quiet_command;
use crate::project::{self, is_tex, is_typst, unique_dir};
use crate::store::reason;

pub const PANDOC_VERSION: &str = "3.15";
/// Pandoc 3.2+ supports both modern LaTeX and Typst input cleanly.
pub const MIN_SYSTEM_PANDOC: (u32, u32, u32) = (3, 2, 0);
const EXPORT_TIMEOUT: Duration = Duration::from_secs(180);
const PDF_FIGURE_WIDTH_PX: u32 = 1800;

/// Official standalone Pandoc 3.15 archive for the current OS and CPU architecture.
pub fn platform_asset() -> Option<(&'static str, &'static str, &'static str)> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    return Some((
        "pandoc-3.15-linux-amd64.tar.gz",
        "https://github.com/jgm/pandoc/releases/download/3.15/pandoc-3.15-linux-amd64.tar.gz",
        "b1b952cf00581713d9141f571b1855bc40fc766061ea97e51bba6f48efa0ddac",
    ));
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    return Some((
        "pandoc-3.15-linux-arm64.tar.gz",
        "https://github.com/jgm/pandoc/releases/download/3.15/pandoc-3.15-linux-arm64.tar.gz",
        "715e5137b7594c243c4f5462ebae6d62d9d3f5bfa826f4ae833ade5e40a07052",
    ));
    #[cfg(all(windows, target_arch = "x86_64"))]
    return Some((
        "pandoc-3.15-windows-x86_64.zip",
        "https://github.com/jgm/pandoc/releases/download/3.15/pandoc-3.15-windows-x86_64.zip",
        "e2a4ef90759932b574f4e4afcf624b7f8b9b14cbba8744e86266a9096d351247",
    ));
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    return Some((
        "pandoc-3.15-arm64-macOS.zip",
        "https://github.com/jgm/pandoc/releases/download/3.15/pandoc-3.15-arm64-macOS.zip",
        "71b87dae3a842e217588afcc2a263562eed7e97c262b15793721d7a687f17903",
    ));
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    return Some((
        "pandoc-3.15-x86_64-macOS.zip",
        "https://github.com/jgm/pandoc/releases/download/3.15/pandoc-3.15-x86_64-macOS.zip",
        "90e0c66d00fb4dd2333c11d26498f57093548a68e58a1d0f5ffe874dd8624ca8",
    ));
    #[allow(unreachable_code)]
    None
}

pub fn binary_name() -> &'static str {
    if cfg!(windows) {
        "pandoc.exe"
    } else {
        "pandoc"
    }
}

/// Parses `"pandoc 3.15"` or `"pandoc.exe 3.2.1"` into `(major, minor, patch)`.
pub fn parse_pandoc_version(output: &str) -> Option<(u32, u32, u32)> {
    let first = output.lines().next()?.trim();
    let token = first.split_whitespace().nth(1)?;
    let mut parts = token.split('.').map(|p| p.parse::<u32>().ok());
    let major = parts.next()??;
    let minor = parts.next().flatten().unwrap_or(0);
    let patch = parts.next().flatten().unwrap_or(0);
    Some((major, minor, patch))
}

pub fn format_version(v: (u32, u32, u32)) -> String {
    if v.2 == 0 {
        format!("{}.{}", v.0, v.1)
    } else {
        format!("{}.{}.{}", v.0, v.1, v.2)
    }
}

fn probe_version(exe: &Path) -> Option<(u32, u32, u32)> {
    let output = quiet_command(exe).arg("--version").stdin(Stdio::null()).output().ok()?;
    if !output.status.success() {
        return None;
    }
    parse_pandoc_version(&String::from_utf8_lossy(&output.stdout))
}

/// Looks for a usable Pandoc executable: first inside `plugin_dir/bin`, then system locations
/// requiring version `>= 3.2.0` so both LaTeX and Typst projects work seamlessly.
/// Returns `(path, version, is_managed)`.
pub fn find_pandoc(plugin_dir: Option<&Path>) -> Option<(PathBuf, (u32, u32, u32), bool)> {
    if let Some(dir) = plugin_dir {
        let managed = dir.join("bin").join(binary_name());
        if managed.is_file() {
            let version = probe_version(&managed)?;
            return Some((managed, version, true));
        }
    }
    for candidate in system_candidates() {
        if candidate.is_file() {
            if let Some(version) = probe_version(&candidate) {
                if version >= MIN_SYSTEM_PANDOC {
                    return Some((candidate, version, false));
                }
            }
        }
    }
    None
}

fn system_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let name = binary_name();
    if let Ok(path) = std::env::var("PANDOC") {
        let p = PathBuf::from(path);
        if p.is_file() {
            candidates.push(p);
        } else {
            candidates.push(p.join(name));
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).filter(|p| p.is_absolute()).map(|p| p.join(name)));
    }
    if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            candidates.push(local.join("Pandoc").join(name));
            candidates.push(local.join("Microsoft/WinGet/Links").join(name));
        }
        if let Some(prog) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
            candidates.push(prog.join("Pandoc").join(name));
        }
    } else if cfg!(target_os = "macos") {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
            candidates.push(PathBuf::from(dir).join(name));
        }
    } else {
        for dir in ["/usr/local/bin", "/usr/bin"] {
            candidates.push(PathBuf::from(dir).join(name));
        }
    }
    candidates
}

/// Converts a LaTeX or Typst project into a Word `.docx` document using Pandoc.
/// Copies source files into a temporary staging folder, rasterizes any referenced `.pdf` figures
/// via `hayro` so Word can display them, wires `--resource-path`, `--citeproc`, `--bibliography`,
/// `--csl`, and `reference.docx`, and writes the result atomically to `dest_docx`.
pub fn export_docx(
    pandoc: &Path,
    project_root: &Path,
    main_rel: &str,
    dest_docx: &Path,
    picture_folders: &[PathBuf],
) -> Result<String, (String, String)> {
    let from = if is_typst(main_rel) {
        "typst"
    } else if is_tex(main_rel) {
        "latex"
    } else {
        let msg = t!("Open a .tex or .typ project to export as Word.");
        return Err((msg.to_owned(), msg.to_owned()));
    };
    let staging = unique_dir(&std::env::temp_dir(), "rustytex-docx");
    let res = run_staged_export(pandoc, project_root, main_rel, from, dest_docx, picture_folders, &staging);
    let _ = fs::remove_dir_all(&staging);
    res
}

fn run_staged_export(
    pandoc: &Path,
    project_root: &Path,
    main_rel: &str,
    from: &str,
    dest_docx: &Path,
    picture_folders: &[PathBuf],
    staging: &Path,
) -> Result<String, (String, String)> {
    fs::create_dir_all(staging).map_err(|e| {
        let msg = t!("Could not prepare a folder for Word export: {reason}.", reason = reason(&e));
        (msg.clone(), msg)
    })?;
    let tree = project::list_tree(project_root);
    let mut bib_files = Vec::new();
    let mut csl_file = None;
    let mut source_files = Vec::new();
    for item in tree.iter().filter(|i| !i.is_dir) {
        let lower = item.rel.to_ascii_lowercase();
        if lower.ends_with(".bib") {
            bib_files.push(project_root.join(&item.rel));
        } else if lower.ends_with(".csl") && csl_file.is_none() {
            csl_file = Some(project_root.join(&item.rel));
        } else if is_source_to_stage(&lower) {
            source_files.push(item.rel.clone());
        }
    }
    if !source_files.iter().any(|f| f == main_rel) && project_root.join(main_rel).is_file() {
        source_files.push(main_rel.to_owned());
    }

    let doc_rel_dir = Path::new(main_rel).parent().unwrap_or_else(|| Path::new(""));
    let real_doc_folder = project_root.join(doc_rel_dir);
    let staging_doc_folder = staging.join(doc_rel_dir);

    let mut raster_cache: HashMap<PathBuf, PathBuf> = HashMap::new();
    let mut used_default_png = false;
    let mut log_notes = Vec::new();

    for rel in &source_files {
        let src_path = project_root.join(rel);
        let dst_path = staging.join(rel);
        if let Some(parent) = dst_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let Ok(bytes) = fs::read(&src_path) else { continue };
        if is_tex(rel) || is_typst(rel) {
            let (text, _) = crate::help::decode(&bytes);
            let file_dir = src_path.parent().unwrap_or(project_root);
            let rewritten = if is_tex(rel) {
                rewrite_tex_pdf_figures(
                    &text,
                    project_root,
                    &real_doc_folder,
                    file_dir,
                    picture_folders,
                    staging,
                    &mut raster_cache,
                    &mut used_default_png,
                    &mut log_notes,
                )
            } else {
                rewrite_typst_pdf_figures(
                    &text,
                    project_root,
                    &real_doc_folder,
                    file_dir,
                    picture_folders,
                    staging,
                    &mut raster_cache,
                    &mut log_notes,
                )
            };
            let _ = fs::write(&dst_path, rewritten.as_bytes());
        } else {
            let _ = fs::write(&dst_path, &bytes);
        }
    }

    let staged_main = staging.join(main_rel);
    if !staged_main.is_file() {
        let msg = t!("Could not find {name} to export.", name = main_rel);
        return Err((msg.clone(), msg));
    }

    let mut resources = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if p.exists() && !resources.contains(&p) {
            resources.push(p);
        }
    };
    push_unique(staging_doc_folder.clone());
    push_unique(staging.to_path_buf());
    push_unique(real_doc_folder.clone());
    for folder in picture_folders {
        push_unique(folder.clone());
    }
    push_unique(project_root.to_path_buf());
    let sep = if cfg!(windows) { ";" } else { ":" };
    let resource_path = resources.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join(sep);

    let out_docx = staging.join("__out.docx");
    let log_path = staging.join("__pandoc.log");
    let out_log = File::create(&log_path).map_err(|e| {
        let msg = t!("Could not run Pandoc: {reason}.", reason = reason(&e));
        (msg.clone(), msg)
    })?;
    let err_log = out_log.try_clone().map_err(|e| {
        let msg = t!("Could not run Pandoc: {reason}.", reason = reason(&e));
        (msg.clone(), msg)
    })?;

    let mut cmd = quiet_command(pandoc);
    cmd.arg(&staged_main)
        .arg("--from")
        .arg(from)
        .arg("--to")
        .arg("docx")
        .arg("--output")
        .arg(&out_docx)
        .arg(format!("--resource-path={resource_path}"));

    if used_default_png {
        cmd.arg("--default-image-extension=png");
    }
    if !bib_files.is_empty() {
        cmd.arg("--citeproc");
        for bib in &bib_files {
            cmd.arg("--bibliography").arg(bib);
        }
    }
    if let Some(csl) = &csl_file {
        cmd.arg("--csl").arg(csl);
    }
    let ref_doc = [real_doc_folder.join("reference.docx"), project_root.join("reference.docx")].into_iter().find(|p| p.is_file());
    if let Some(ref_doc) = ref_doc {
        cmd.arg("--reference-doc").arg(ref_doc);
    }
    cmd.current_dir(&staging_doc_folder).stdin(Stdio::null()).stdout(out_log).stderr(err_log);

    let mut child = cmd.spawn().map_err(|e| {
        let msg = t!("Could not start Pandoc: {reason}.", reason = reason(&e));
        (msg.clone(), msg)
    })?;
    let started = Instant::now();
    let (code, timed_out) = loop {
        match child.try_wait() {
            Ok(Some(status)) => break (status.code(), false),
            Ok(None) if started.elapsed() < EXPORT_TIMEOUT => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break (None, true);
            }
        }
    };
    let mut log = String::new();
    for note in log_notes {
        log.push_str(&note);
        log.push('\n');
    }
    log.push_str(&fs::read_to_string(&log_path).unwrap_or_default());
    if timed_out {
        let msg = t!("Exporting to Word took too long and was stopped.").to_owned();
        log.push_str("\nPandoc timed out.\n");
        return Err((msg, log));
    }
    if code != Some(0) {
        let msg = explain_pandoc_error(&log);
        return Err((msg, log));
    }
    let docx_bytes = fs::read(&out_docx).map_err(|_| {
        let msg = t!("Pandoc did not produce a Word file. Check the log for details.").to_owned();
        (msg, log.clone())
    })?;
    if docx_bytes.is_empty() {
        let msg = t!("Pandoc produced an empty Word file. Check the log for details.").to_owned();
        return Err((msg, log));
    }
    crate::store::write(dest_docx, &docx_bytes).map_err(|e| {
        let name = dest_docx.file_name().unwrap_or_default().to_string_lossy();
        let msg = t!("Could not save {name}: {reason}.", name = name, reason = reason(&e));
        (msg, log.clone())
    })?;
    Ok(log)
}

fn is_source_to_stage(lower: &str) -> bool {
    [".tex", ".typ", ".sty", ".cls", ".def", ".cfg", ".clo", ".ldf"].iter().any(|ext| lower.ends_with(ext))
}

fn explain_pandoc_error(log: &str) -> String {
    let detail = log.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("[INFO]")).unwrap_or("");
    if detail.is_empty() {
        t!("Could not export as Word. Check the log for details.").to_owned()
    } else {
        t!("Could not export as Word: {detail}", detail = detail)
    }
}

#[allow(clippy::too_many_arguments)]
fn rewrite_tex_pdf_figures(
    text: &str,
    project_root: &Path,
    doc_folder: &Path,
    file_dir: &Path,
    picture_folders: &[PathBuf],
    staging: &Path,
    cache: &mut HashMap<PathBuf, PathBuf>,
    used_default_png: &mut bool,
    notes: &mut Vec<String>,
) -> String {
    const CMD: &str = "\\includegraphics";
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let comment_at = find_tex_comment(line);
        let code_part = &line[..comment_at];
        let comment_part = &line[comment_at..];
        let mut rest = code_part;
        while let Some(pos) = rest.find(CMD) {
            out.push_str(&rest[..pos + CMD.len()]);
            rest = &rest[pos + CMD.len()..];
            let mut cursor = rest;
            if let Some(after_star) = cursor.strip_prefix('*') {
                out.push('*');
                cursor = after_star;
            }
            let ws_len = cursor.len() - cursor.trim_start().len();
            out.push_str(&cursor[..ws_len]);
            cursor = &cursor[ws_len..];
            if cursor.starts_with('[') {
                if let Some(end_opt) = cursor.find(']') {
                    out.push_str(&cursor[..=end_opt]);
                    cursor = &cursor[end_opt + 1..];
                    let ws_len = cursor.len() - cursor.trim_start().len();
                    out.push_str(&cursor[..ws_len]);
                    cursor = &cursor[ws_len..];
                }
            }
            if cursor.starts_with('{') {
                if let Some(end_brace) = cursor.find('}') {
                    let arg = cursor[1..end_brace].trim();
                    let replaced = maybe_rasterize_ref(
                        arg,
                        true,
                        project_root,
                        doc_folder,
                        file_dir,
                        picture_folders,
                        staging,
                        cache,
                        used_default_png,
                        notes,
                    );
                    out.push('{');
                    out.push_str(replaced.as_deref().unwrap_or(arg));
                    out.push('}');
                    rest = &cursor[end_brace + 1..];
                    continue;
                }
            }
            rest = cursor;
        }
        out.push_str(rest);
        out.push_str(comment_part);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn rewrite_typst_pdf_figures(
    text: &str,
    project_root: &Path,
    doc_folder: &Path,
    file_dir: &Path,
    picture_folders: &[PathBuf],
    staging: &Path,
    cache: &mut HashMap<PathBuf, PathBuf>,
    notes: &mut Vec<String>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut dummy_default = false;
    for line in text.split_inclusive('\n') {
        let comment_at = line.find("//").unwrap_or(line.len());
        let code_part = &line[..comment_at];
        let comment_part = &line[comment_at..];
        let mut rest = code_part;
        while let Some(pos) = rest.find("image(") {
            out.push_str(&rest[..pos + 6]);
            rest = &rest[pos + 6..];
            let ws_len = rest.len() - rest.trim_start().len();
            out.push_str(&rest[..ws_len]);
            rest = &rest[ws_len..];
            if let Some(inner) = rest.strip_prefix('"') {
                if let Some(end_q) = inner.find('"') {
                    let arg = &inner[..end_q];
                    let replaced = maybe_rasterize_ref(
                        arg,
                        false,
                        project_root,
                        doc_folder,
                        file_dir,
                        picture_folders,
                        staging,
                        cache,
                        &mut dummy_default,
                        notes,
                    );
                    out.push('"');
                    out.push_str(replaced.as_deref().unwrap_or(arg));
                    out.push('"');
                    rest = &inner[end_q + 1..];
                    continue;
                }
            }
        }
        out.push_str(rest);
        out.push_str(comment_part);
    }
    out
}

fn find_tex_comment(line: &str) -> usize {
    let bytes = line.as_bytes();
    let mut i = 0;
    while let Some(rel) = bytes[i..].iter().position(|&b| b == b'%') {
        let pos = i + rel;
        let mut slashes = 0;
        while pos > slashes && bytes[pos - 1 - slashes] == b'\\' {
            slashes += 1;
        }
        if slashes % 2 == 0 {
            return pos;
        }
        i = pos + 1;
    }
    line.len()
}

#[allow(clippy::too_many_arguments)]
fn maybe_rasterize_ref(
    arg: &str,
    allow_extensionless: bool,
    project_root: &Path,
    doc_folder: &Path,
    file_dir: &Path,
    picture_folders: &[PathBuf],
    staging: &Path,
    cache: &mut HashMap<PathBuf, PathBuf>,
    used_default_png: &mut bool,
    notes: &mut Vec<String>,
) -> Option<String> {
    if arg.is_empty() || arg.contains("://") {
        return None;
    }
    let clean = arg.replace('\\', "/");
    let has_ext = Path::new(&clean).extension().is_some();
    let is_pdf_ext = Path::new(&clean).extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if has_ext && !is_pdf_ext {
        return None;
    }
    let mut search_roots = vec![doc_folder.to_path_buf(), file_dir.to_path_buf()];
    for folder in picture_folders {
        if !search_roots.contains(folder) {
            search_roots.push(folder.clone());
        }
    }
    if !search_roots.contains(&project_root.to_path_buf()) {
        search_roots.push(project_root.to_path_buf());
    }
    let pdf_path = if is_pdf_ext {
        search_roots.iter().map(|r| r.join(&clean)).find(|p| p.is_file())?
    } else if allow_extensionless {
        // Prefer an existing raster/vector format Pandoc handles directly.
        let non_pdf = ["png", "jpg", "jpeg", "svg", "gif", "webp"];
        if search_roots.iter().any(|r| non_pdf.iter().any(|ext| r.join(format!("{clean}.{ext}")).is_file())) {
            return None;
        }
        search_roots.iter().map(|r| r.join(format!("{clean}.pdf"))).find(|p| p.is_file())?
    } else {
        return None;
    };

    if !has_ext {
        *used_default_png = true;
    }
    let png_path = if let Some(cached) = cache.get(&pdf_path) {
        cached.clone()
    } else {
        let rel = pdf_path.strip_prefix(project_root).ok().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(&clean));
        let dest_png = staging.join(rel).with_extension("png");
        if let Some(parent) = dest_png.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Err(err) = rasterize_pdf_to_png(&pdf_path, &dest_png) {
            notes.push(format!("Could not rasterize {}: {err}", pdf_path.display()));
            return None;
        }
        notes.push(format!("Rasterized {} -> {}", pdf_path.display(), dest_png.display()));
        cache.insert(pdf_path.clone(), dest_png.clone());
        dest_png
    };
    if is_pdf_ext {
        let rel_to_arg = Path::new(&clean).with_extension("png").to_string_lossy().replace('\\', "/");
        // Ensure Pandoc finds it relative to staging even when the PDF lived inside a graphicspath folder.
        let _ = &png_path;
        let mut seen = HashSet::new();
        if let Ok(rel_in_proj) = pdf_path.strip_prefix(project_root) {
            for r in &search_roots {
                if let Ok(base_rel) = r.strip_prefix(project_root) {
                    if seen.insert(base_rel.to_path_buf()) {
                        let mirror_png = staging.join(base_rel).join(&rel_to_arg);
                        if mirror_png != png_path && rel_in_proj.starts_with(base_rel) {
                            if let Some(parent) = mirror_png.parent() {
                                let _ = fs::create_dir_all(parent);
                            }
                            let _ = fs::copy(&png_path, &mirror_png);
                        }
                    }
                }
            }
        }
        Some(rel_to_arg)
    } else {
        None
    }
}

fn rasterize_pdf_to_png(pdf_path: &Path, dest_png: &Path) -> Result<(), String> {
    let bytes = fs::read(pdf_path).map_err(|e| reason(&e))?;
    let rendered = crate::pdf::render_page(Arc::new(bytes), 0, PDF_FIGURE_WIDTH_PX)?;
    let [w, h] = rendered.size;
    let mut png = Cursor::new(Vec::new());
    image::write_buffer_with_format(&mut png, &rendered.rgba, w as u32, h as u32, image::ExtendedColorType::Rgba8, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    fs::write(dest_png, png.get_ref()).map_err(|e| reason(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_checks_pandoc_versions() {
        assert_eq!(parse_pandoc_version("pandoc 3.15\nFeatures: +server"), Some((3, 15, 0)));
        assert_eq!(parse_pandoc_version("pandoc.exe 3.2.1\nCompiled with pandoc-types"), Some((3, 2, 1)));
        assert_eq!(parse_pandoc_version("pandoc 2.9.2.1\n"), Some((2, 9, 2)));
        assert!(parse_pandoc_version("pandoc 2.9.2.1").unwrap() < MIN_SYSTEM_PANDOC);
        assert!(parse_pandoc_version("pandoc 3.2").unwrap() >= MIN_SYSTEM_PANDOC);
        assert!(parse_pandoc_version("pandoc 3.15").unwrap() >= MIN_SYSTEM_PANDOC);
        assert_eq!(parse_pandoc_version("nonsense"), None);
    }

    #[cfg(unix)]
    fn write_mock_pandoc(dir: &Path, script_body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("mock-pandoc");
        fs::write(&path, format!("#!/bin/sh\n{script_body}\n")).unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn exports_latex_and_typst_with_rasterized_pdf_figures() {
        let base = unique_dir(&std::env::temp_dir(), "rustytex-pandoc-test");
        let proj = base.join("proj");
        fs::create_dir_all(proj.join("images")).unwrap();
        fs::create_dir_all(proj.join("chapters")).unwrap();
        let fig_pdf = crate::pdf::tests::sample(&["Plot"], "ABCDEF");
        fs::write(proj.join("images/plot.pdf"), &fig_pdf).unwrap();
        fs::write(proj.join("refs.bib"), "@article{a, title={A}}\n").unwrap();
        fs::write(proj.join("ieee.csl"), "<style/>\n").unwrap();
        fs::write(proj.join("reference.docx"), b"ref").unwrap();
        fs::write(
            proj.join("main.tex"),
            "\\documentclass{article}\n\\begin{document}\n\\input{chapters/one}\n\\includegraphics[width=0.5\\linewidth]{images/plot.pdf}\n\\includegraphics{images/plot}\n\\end{document}\n",
        )
        .unwrap();
        fs::write(proj.join("chapters/one.tex"), "Hello\n").unwrap();
        fs::write(proj.join("main.typ"), "#image(\"images/plot.pdf\")\nHello\n").unwrap();

        let args_log = base.join("args.txt");
        let seen_png = base.join("seen.png");
        let seen_tex = base.join("seen.tex");
        let mock = write_mock_pandoc(
            &base,
            &format!(
                "printf '%s\\n' \"$@\" > '{}'\nin=\"$1\"\ncp \"$in\" '{}'\ncp images/plot.png '{}' 2>/dev/null || true\nout=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--output\" ]; then shift; out=\"$1\"; fi\n  shift\ndone\nprintf 'PKdocx' > \"$out\"",
                args_log.display(),
                seen_tex.display(),
                seen_png.display(),
            ),
        );

        let tex_out = base.join("out-tex.docx");
        export_docx(&mock, &proj, "main.tex", &tex_out, &[proj.join("images")]).unwrap();
        assert_eq!(fs::read(&tex_out).unwrap(), b"PKdocx");
        let args = fs::read_to_string(&args_log).unwrap();
        assert!(args.contains("--from\nlatex\n"), "{args}");
        assert!(args.contains("--citeproc\n"), "{args}");
        assert!(args.contains("--bibliography\n"), "{args}");
        assert!(args.contains("--csl\n"), "{args}");
        assert!(args.contains("--reference-doc\n"), "{args}");
        assert!(args.contains("--default-image-extension=png\n"), "{args}");
        assert!(args.contains("--resource-path="), "{args}");
        let staged_tex = fs::read_to_string(&seen_tex).unwrap();
        assert!(staged_tex.contains("images/plot.png"), "{staged_tex}");
        assert!(!staged_tex.contains("images/plot.pdf"), "{staged_tex}");
        let png_bytes = fs::read(&seen_png).unwrap();
        assert!(png_bytes.starts_with(b"\x89PNG"), "expected rasterized PNG");
        // Original source file must remain untouched.
        assert!(fs::read_to_string(proj.join("main.tex")).unwrap().contains("images/plot.pdf"));

        let typ_out = base.join("out-typ.docx");
        export_docx(&mock, &proj, "main.typ", &typ_out, &[proj.join("images")]).unwrap();
        assert_eq!(fs::read(&typ_out).unwrap(), b"PKdocx");
        let typ_args = fs::read_to_string(&args_log).unwrap();
        assert!(typ_args.contains("--from\ntypst\n"), "{typ_args}");
        let staged_typ = fs::read_to_string(&seen_tex).unwrap();
        assert!(staged_typ.contains("\"images/plot.png\""), "{staged_typ}");

        let _ = fs::remove_dir_all(&base);
    }
}
