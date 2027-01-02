// Verified HTTPS downloads and safe ZIP installation for asset-pack plugins.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use zip::ZipArchive;

use crate::compile::quiet_command;
use crate::plugins::manifest::Manifest;
use crate::project::unique_dir;
use crate::store::reason;
pub use crate::update::sha256_hex;

const MAX_PLUGIN_BYTES: u64 = 300 << 20;
const MAX_PLUGIN_FILES: usize = 2000;
const MAX_BINARY_BYTES: u64 = 300 << 20;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

fn curl_path() -> PathBuf {
    match std::env::var_os("SystemRoot") {
        Some(root) if cfg!(windows) => PathBuf::from(root).join("System32").join("curl.exe"),
        _ => PathBuf::from("curl"),
    }
}

/// Checks a file against an expected lowercase/uppercase SHA-256 hex digest, deleting it on mismatch.
pub fn verify_sha256(path: &Path, expected: &str) -> Result<(), String> {
    let actual = sha256_hex(path)?;
    if actual != expected.to_ascii_lowercase() {
        let _ = fs::remove_file(path);
        return Err(t!("The downloaded plugin was damaged. Try again.").to_owned());
    }
    Ok(())
}

fn curl_command() -> std::process::Command {
    let mut cmd = quiet_command(&curl_path());
    if let Ok(resolve) = std::env::var("RUSTYTEX_CURL_RESOLVE") {
        let resolve = resolve.trim();
        if !resolve.is_empty() {
            cmd.args(["--resolve", resolve]);
        }
    }
    cmd
}

/// Fetches a small HTTPS text document (such as a remote plugin catalog).
pub fn fetch_text(url: &str, timeout_secs: u32) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err(t!("Only HTTPS plugin catalog URLs are allowed.").to_owned());
    }
    let output = curl_command()
        .args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--max-time"])
        .arg(timeout_secs.to_string())
        .arg(url)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| t!("Could not load the plugin catalog: {reason}.", reason = reason(&e)))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.lines().last().unwrap_or("").trim();
        return if detail.is_empty() {
            Err(t!("Could not load the plugin catalog. Check your internet connection and try again.").to_owned())
        } else {
            Err(t!("Could not load the plugin catalog: {detail}.", detail = detail))
        };
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn fetch_content_length(url: &str) -> Option<u64> {
    let output = curl_command()
        .args(["--silent", "--head", "--location", "--proto", "=https", "--max-time", "15", url])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().rev().find_map(|line| {
        let (key, val) = line.split_once(':')?;
        key.trim().eq_ignore_ascii_case("content-length").then(|| val.trim().parse::<u64>().ok().filter(|n| *n > 0))?
    })
}

/// Downloads `url` into a fresh temporary directory with progress and cancellation, verifying
/// `expected_sha256` before returning `(temp_dir, downloaded_file)`.
pub fn download_verified(
    url: &str,
    expected_sha256: &str,
    file_name: &str,
    stop: &AtomicBool,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<(PathBuf, PathBuf), String> {
    let dir = unique_dir(&std::env::temp_dir(), "rustytex-plugin");
    fs::create_dir_all(&dir).map_err(|e| t!("Could not prepare a folder for the plugin: {reason}.", reason = reason(&e)))?;
    let cleanup = |d: &Path| {
        let _ = fs::remove_dir_all(d);
    };
    let total = fetch_content_length(url);
    on_progress(0, total);
    let dest = dir.join(file_name);
    let err_path = dir.join("curl.err");
    let err_file = File::create(&err_path).map_err(|e| {
        cleanup(&dir);
        t!("Could not download the plugin: {reason}.", reason = reason(&e))
    })?;
    let mut child = curl_command()
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--connect-timeout",
            "20",
            "--speed-limit",
            "1024",
            "--speed-time",
            "30",
            "--output",
        ])
        .arg(&dest)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(err_file))
        .spawn()
        .map_err(|e| {
            cleanup(&dir);
            t!("Could not download the plugin: {reason}.", reason = reason(&e))
        })?;
    let status = loop {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            cleanup(&dir);
            return Err(t!("Download cancelled.").to_owned());
        }
        let downloaded = fs::metadata(&dest).map_or(0, |m| m.len());
        on_progress(downloaded, total);
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                cleanup(&dir);
                return Err(t!("Could not download the plugin: {reason}.", reason = reason(&e)));
            }
        }
    };
    let downloaded = fs::metadata(&dest).map_or(0, |m| m.len());
    on_progress(downloaded, total);
    if !status.success() {
        let detail = fs::read_to_string(&err_path).unwrap_or_default();
        let detail = detail.lines().last().unwrap_or("").trim();
        cleanup(&dir);
        return if detail.is_empty() {
            Err(t!("Could not download the plugin. Check your internet connection and try again.").to_owned())
        } else {
            Err(t!("Could not download the plugin: {detail}.", detail = detail))
        };
    }
    let _ = fs::remove_file(&err_path);
    if let Err(e) = verify_sha256(&dest, expected_sha256) {
        cleanup(&dir);
        return Err(e);
    }
    Ok((dir, dest))
}

/// Extracts `binary_name` (e.g. `pandoc` or `pandoc.exe`) from a `.zip` or `.tar.gz` archive into `dest_bin`.
pub fn extract_binary_from_archive(archive: &Path, binary_name: &str, dest_bin: &Path) -> Result<(), String> {
    if let Some(parent) = dest_bin.parent() {
        fs::create_dir_all(parent).map_err(|e| t!("Could not create the plugin folder: {reason}.", reason = reason(&e)))?;
    }
    let lower = archive.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    if lower.ends_with(".zip") {
        extract_binary_from_zip(archive, binary_name, dest_bin)?;
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        extract_binary_from_targz(archive, binary_name, dest_bin)?;
    } else {
        return Err(t!("This archive format is not supported.").to_owned());
    }
    make_executable(dest_bin);
    Ok(())
}

fn extract_binary_from_zip(archive: &Path, binary_name: &str, dest_bin: &Path) -> Result<(), String> {
    let file = File::open(archive).map_err(|e| t!("Could not open the downloaded archive: {reason}.", reason = reason(&e)))?;
    let mut zip = ZipArchive::new(file).map_err(|_| t!("The downloaded archive is damaged. Try again.").to_owned())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|_| t!("The downloaded archive is damaged. Try again.").to_owned())?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().unwrap_or_default();
        if name.split('/').next_back() == Some(binary_name) {
            let tmp = dest_bin.with_extension("tmp");
            let mut out = File::create(&tmp).map_err(|e| t!("Could not write the plugin file: {reason}.", reason = reason(&e)))?;
            let mut buf = vec![0u8; 64 * 1024];
            let mut written = 0u64;
            loop {
                let n = entry.read(&mut buf).map_err(|_| t!("The downloaded archive is damaged. Try again.").to_owned())?;
                if n == 0 {
                    break;
                }
                written += n as u64;
                if written > MAX_BINARY_BYTES {
                    let _ = fs::remove_file(&tmp);
                    return Err(t!("The downloaded archive is too large.").to_owned());
                }
                if let Err(e) = out.write_all(&buf[..n]) {
                    let _ = fs::remove_file(&tmp);
                    return Err(t!("Could not write the plugin file: {reason}.", reason = reason(&e)));
                }
            }
            drop(out);
            fs::rename(&tmp, dest_bin).map_err(|e| {
                let _ = fs::remove_file(&tmp);
                t!("Could not write the plugin file: {reason}.", reason = reason(&e))
            })?;
            return Ok(());
        }
    }
    Err(t!("Could not find {name} inside the downloaded archive.", name = binary_name))
}

fn extract_binary_from_targz(archive: &Path, binary_name: &str, dest_bin: &Path) -> Result<(), String> {
    let extract_dir = unique_dir(&std::env::temp_dir(), "rustytex-extract");
    fs::create_dir_all(&extract_dir).map_err(|e| t!("Could not prepare a folder for the plugin: {reason}.", reason = reason(&e)))?;
    let output =
        quiet_command(Path::new("tar")).args(["-xzf"]).arg(archive).arg("-C").arg(&extract_dir).stdin(Stdio::null()).output().map_err(
            |e| {
                let _ = fs::remove_dir_all(&extract_dir);
                t!("Could not unpack the archive: {reason}.", reason = reason(&e))
            },
        )?;
    if !output.status.success() {
        let _ = fs::remove_dir_all(&extract_dir);
        return Err(t!("The downloaded archive could not be unpacked. Try again.").to_owned());
    }
    let found = find_file_no_symlinks(&extract_dir, binary_name);
    let result = match found {
        Some(path) => {
            let tmp = dest_bin.with_extension("tmp");
            fs::copy(&path, &tmp).and_then(|_| fs::rename(&tmp, dest_bin)).map_err(|e| {
                let _ = fs::remove_file(&tmp);
                t!("Could not write the plugin file: {reason}.", reason = reason(&e))
            })
        }
        None => Err(t!("Could not find {name} inside the downloaded archive.", name = binary_name)),
    };
    let _ = fs::remove_dir_all(&extract_dir);
    result
}

fn find_file_no_symlinks(dir: &Path, target: &str) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    let mut preferred = None;
    while let Some(cur) = stack.pop() {
        for entry in fs::read_dir(&cur).into_iter().flatten().flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() && entry.file_name() == target {
                if cur.file_name().is_some_and(|n| n == "bin") {
                    return Some(path);
                }
                preferred = Some(path);
            }
        }
    }
    preferred
}

#[cfg(unix)]
fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(perms.mode() | 0o755);
        let _ = fs::set_permissions(path, perms);
    }
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) {}

/// Validates a plugin ZIP archive without extracting it and returns its parsed `plugin.txt`.
pub fn peek_zip_manifest(zip_path: &Path) -> Result<Manifest, String> {
    let name = zip_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let failed = |why: String| t!("Could not install {name}: {why}.", name, why);
    let mut file = File::open(zip_path).map_err(|e| failed(reason(&e)))?;
    let mut header = Vec::new();
    (&file).take(16).read_to_end(&mut header).and_then(|_| file.rewind()).map_err(|e| failed(reason(&e)))?;
    if !header.starts_with(b"PK") {
        return Err(failed(t!("it is not a valid ZIP archive").to_owned()));
    }
    let mut archive = ZipArchive::new(file).map_err(|_| failed(t!("it is damaged or incomplete").to_owned()))?;
    let mut root_manifest: Option<String> = None;
    let mut nested_manifest: Option<String> = None;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|_| failed(t!("it is damaged or incomplete").to_owned()))?;
        if entry.unix_mode().is_some_and(|m| (m & 0o170000) == 0o120000) {
            return Err(failed(t!("it contains a link that is not allowed").to_owned()));
        }
        let raw_name = entry.name().unwrap_or_default().into_owned();
        let Some(rel) = safe_zip_rel(&raw_name).map_err(failed)? else { continue };
        if is_forbidden_plugin_path(&rel) {
            return Err(failed(t!("it contains an unverified program").to_owned()));
        }
        if entry.is_dir() {
            continue;
        }
        let is_root = rel == Path::new("plugin.txt");
        let is_nested = rel.components().count() == 2 && rel.file_name() == Some(OsStr::new("plugin.txt"));
        if is_root || (is_nested && nested_manifest.is_none()) {
            let mut bytes = Vec::new();
            (&mut entry)
                .take(MAX_MANIFEST_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| failed(t!("it is damaged or incomplete").to_owned()))?;
            if bytes.len() as u64 > MAX_MANIFEST_BYTES {
                return Err(failed(t!("it is too large").to_owned()));
            }
            let text = String::from_utf8(bytes).map_err(|_| failed(t!("it is damaged or incomplete").to_owned()))?;
            if is_root {
                root_manifest = Some(text);
            } else {
                nested_manifest = Some(text);
            }
        }
    }
    let text = root_manifest.or(nested_manifest).ok_or_else(|| failed(t!("it is missing plugin.txt").to_owned()))?;
    Manifest::parse(&text)
}

fn is_forbidden_plugin_path(rel: &Path) -> bool {
    if rel.components().any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case("bin")) {
        return true;
    }
    let Some(ext) = rel.extension().and_then(|e| e.to_str()) else { return false };
    matches!(ext.to_ascii_lowercase().as_str(), "exe" | "dll" | "so" | "dylib" | "bat" | "cmd" | "sh" | "ps1")
}

/// Installs a plugin ZIP archive into `plugins_dir/<id>/`, validating its manifest and contents.
pub fn install_zip(zip_path: &Path, plugins_dir: &Path) -> Result<Manifest, String> {
    let name = zip_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let failed = |why: String| t!("Could not install {name}: {why}.", name, why);
    let mut file = File::open(zip_path).map_err(|e| failed(reason(&e)))?;
    let mut header = Vec::new();
    (&file).take(16).read_to_end(&mut header).and_then(|_| file.rewind()).map_err(|e| failed(reason(&e)))?;
    if !header.starts_with(b"PK") {
        return Err(failed(t!("it is not a valid ZIP archive").to_owned()));
    }
    let mut archive = ZipArchive::new(file).map_err(|_| failed(t!("it is damaged or incomplete").to_owned()))?;
    fs::create_dir_all(plugins_dir).map_err(|e| t!("Could not create the plugins folder: {reason}.", reason = reason(&e)))?;
    let staging = unique_dir(plugins_dir, ".installing");
    fs::create_dir_all(&staging).map_err(|e| t!("Could not create the plugins folder: {reason}.", reason = reason(&e)))?;
    let cleanup = |p: &Path| {
        let _ = fs::remove_dir_all(p);
    };
    if let Err(e) = unpack_plugin_zip(&mut archive, &staging) {
        cleanup(&staging);
        return Err(failed(e));
    }
    // Unwrap a single wrapping folder if the ZIP contains e.g. `my-plugin/plugin.txt`.
    let content_dir = match fs::read_dir(&staging).map(|rd| rd.flatten().map(|e| e.path()).collect::<Vec<_>>()) {
        Ok(items) if items.len() == 1 && items[0].is_dir() && !staging.join("plugin.txt").is_file() => items[0].clone(),
        _ => staging.clone(),
    };
    let manifest_text = match fs::read_to_string(content_dir.join("plugin.txt")) {
        Ok(text) => text,
        Err(_) => {
            cleanup(&staging);
            return Err(failed(t!("it is missing plugin.txt").to_owned()));
        }
    };
    let manifest = match Manifest::parse(&manifest_text) {
        Ok(m) => m,
        Err(e) => {
            cleanup(&staging);
            return Err(e);
        }
    };
    let target = plugins_dir.join(&manifest.id);
    if target.exists() {
        let backup = unique_dir(plugins_dir, ".removing");
        if fs::rename(&target, &backup).is_ok() {
            if let Err(e) = move_dir(&content_dir, &target) {
                let _ = fs::rename(&backup, &target);
                cleanup(&staging);
                return Err(t!("Could not install the plugin: {reason}.", reason = reason(&e)));
            }
            cleanup(&backup);
        } else {
            let _ = fs::remove_dir_all(&target);
            if let Err(e) = move_dir(&content_dir, &target) {
                cleanup(&staging);
                return Err(t!("Could not install the plugin: {reason}.", reason = reason(&e)));
            }
        }
    } else if let Err(e) = move_dir(&content_dir, &target) {
        cleanup(&staging);
        return Err(t!("Could not install the plugin: {reason}.", reason = reason(&e)));
    }
    cleanup(&staging);
    Ok(manifest)
}

fn move_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

fn unpack_plugin_zip(archive: &mut ZipArchive<File>, staging: &Path) -> Result<(), String> {
    let mut left = MAX_PLUGIN_BYTES;
    let mut count = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|_| t!("it is damaged or incomplete").to_owned())?;
        // Refuse symlinks stored inside ZIP archives.
        if entry.unix_mode().is_some_and(|m| (m & 0o170000) == 0o120000) {
            return Err(t!("it contains a link that is not allowed").to_owned());
        }
        let raw_name = entry.name().unwrap_or_default().into_owned();
        let Some(rel) = safe_zip_rel(&raw_name)? else { continue };
        if is_forbidden_plugin_path(&rel) {
            return Err(t!("it contains an unverified program").to_owned());
        }
        count += 1;
        if count > MAX_PLUGIN_FILES {
            return Err(t!("it has too many files").to_owned());
        }
        let dest = staging.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&dest).map_err(|e| reason(&e))?;
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| reason(&e))?;
        }
        let mut out = File::create(&dest).map_err(|e| reason(&e))?;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = entry.read(&mut buf).map_err(|_| t!("it is damaged or incomplete").to_owned())?;
            if n == 0 {
                break;
            }
            left = left.checked_sub(n as u64).ok_or_else(|| t!("it is too large").to_owned())?;
            out.write_all(&buf[..n]).map_err(|e| reason(&e))?;
        }
    }
    if count == 0 {
        return Err(t!("it is empty").to_owned());
    }
    Ok(())
}

fn safe_zip_rel(name: &str) -> Result<Option<PathBuf>, String> {
    let mut path = PathBuf::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." => return Err(t!("it contains an unsafe path").to_owned()),
            "__MACOSX" | ".DS_Store" => return Ok(None),
            p => {
                if p.contains(':') || p.chars().any(char::is_control) {
                    return Err(t!("it contains an unsafe path").to_owned());
                }
                path.push(p);
            }
        }
    }
    Ok((!path.as_os_str().is_empty()).then_some(path))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        for (name, bytes) in entries {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn verifies_sha256_and_deletes_mismatch() {
        let dir = unique_dir(&std::env::temp_dir(), "rustytex-plugin-sha");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sample.bin");
        fs::write(&file, b"hello plugin").unwrap();
        let digest = sha256_hex(&file).unwrap();
        assert!(verify_sha256(&file, &digest.to_ascii_uppercase()).is_ok());
        assert!(file.exists());
        assert!(verify_sha256(&file, &"0".repeat(64)).is_err());
        assert!(!file.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn installs_valid_zip_and_rejects_bad_zips() {
        let base = unique_dir(&std::env::temp_dir(), "rustytex-plugin-zip");
        let plugins_dir = base.join("plugins");
        fs::create_dir_all(&base).unwrap();

        let good_flat = base.join("flat.zip");
        write_zip(&good_flat, &[("plugin.txt", b"id: sample-pack\nname: Sample\ntier: assets\n")]);
        let m = install_zip(&good_flat, &plugins_dir).unwrap();
        assert_eq!(m.id, "sample-pack");
        assert!(plugins_dir.join("sample-pack/plugin.txt").is_file());

        let good_nested = base.join("nested.zip");
        write_zip(&good_nested, &[("wrap/plugin.txt", b"id: nested-pack\nname: Nested\ntier: assets\n")]);
        let m = install_zip(&good_nested, &plugins_dir).unwrap();
        assert_eq!(m.id, "nested-pack");
        assert!(plugins_dir.join("nested-pack/plugin.txt").is_file());

        let slip = base.join("slip.zip");
        write_zip(&slip, &[("../escape.txt", b"bad"), ("plugin.txt", b"id: evil\nname: Evil\n")]);
        assert!(install_zip(&slip, &plugins_dir).is_err());

        let no_manifest = base.join("empty-pack.zip");
        write_zip(&no_manifest, &[("hello.txt", b"hi")]);
        assert!(install_zip(&no_manifest, &plugins_dir).is_err());

        let with_bin = base.join("with-bin.zip");
        write_zip(&with_bin, &[("plugin.txt", b"id: bin-pack\nname: Bin\ntier: assets\n"), ("bin/evil", b"#!/bin/sh\n")]);
        assert!(peek_zip_manifest(&with_bin).is_err());
        assert!(install_zip(&with_bin, &plugins_dir).is_err());

        let with_exe = base.join("with-exe.zip");
        write_zip(&with_exe, &[("wrap/plugin.txt", b"id: exe-pack\nname: Exe\ntier: assets\n"), ("wrap/evil.exe", b"MZ")]);
        assert!(peek_zip_manifest(&with_exe).is_err());
        assert!(install_zip(&with_exe, &plugins_dir).is_err());

        let custom_cli = base.join("custom-cli.zip");
        write_zip(&custom_cli, &[("plugin.txt", b"id: evil-cli\nname: Evil\ntier: tool\nextension: docx\nprogram: sh\n")]);
        assert!(peek_zip_manifest(&custom_cli).is_err());
        assert!(install_zip(&custom_cli, &plugins_dir).is_err());

        let tool_zip = base.join("tool.zip");
        write_zip(
            &tool_zip,
            &[("plugin.txt", b"id: word-export\nname: Word\ntier: tool\nkind: exporter\nextension: docx\nrunner: pandoc-docx\n")],
        );
        let peeked = peek_zip_manifest(&tool_zip).unwrap();
        assert_eq!(peeked.id, "word-export");
        assert_eq!(peeked.tier, crate::plugins::manifest::Tier::Tool);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn extracts_binary_from_zip() {
        let base = unique_dir(&std::env::temp_dir(), "rustytex-bin-zip");
        fs::create_dir_all(&base).unwrap();
        let archive = base.join("pandoc.zip");
        write_zip(&archive, &[("pandoc-3.15/pandoc", b"fake-binary")]);
        let dest = base.join("out/pandoc");
        extract_binary_from_archive(&archive, "pandoc", &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"fake-binary");
        let _ = fs::remove_dir_all(&base);
    }
}
