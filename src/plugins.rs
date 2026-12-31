// Three-tier offline plugin engine:
// 1. Asset packs (templates, Hunspell dictionaries, snippets) — zero code execution.
// 2. External CLI tool wrappers (such as Pandoc for Word .docx export) — background thread.
// 3. Sandboxed WebAssembly (.wasm) plugins via `wasmi` — fuel and memory capped, zero disk/network.

pub mod catalog;
pub mod download;
pub mod manifest;
pub mod pandoc;
pub mod wasm;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use crate::latex::Suggestion;
use crate::project;
use crate::store::reason;
use crate::templates::{self, Template};
pub use manifest::{Kind, Manifest, Tier, WasmInput};

/// Extra Hunspell dictionary provided by a Tier 1 asset pack.
#[derive(Clone, Debug)]
pub struct ExtraDictionary {
    pub code: String,
    pub name: String,
    pub aff_path: PathBuf,
    pub dic_path: PathBuf,
    /// Language tokens matched against `\usepackage[...]{babel}`, `\setmainlanguage{...}`, or Typst `lang: "..."`.
    pub babel_names: Vec<String>,
}

/// A valid plugin loaded from `plugins/<id>/`.
pub struct InstalledPlugin {
    pub manifest: Manifest,
    pub dir: PathBuf,
    pub templates: Vec<Template>,
    pub dictionaries: Vec<ExtraDictionary>,
    pub snippets: Vec<Suggestion>,
    /// Whether the managed Pandoc executable is installed and matches its pinned SHA-256 digest.
    pub pandoc_verified: bool,
}

pub enum InstallEvent {
    Progress { downloaded: u64, total: Option<u64> },
    Installing,
    Done(String),
    Failed(String),
}

pub struct InstallJob {
    pub plugin_id: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub installing: bool,
    pub rx: Receiver<InstallEvent>,
    pub stop: Arc<AtomicBool>,
}

/// Outcome of running a generic tool or `.wasm` action plugin.
#[derive(Default)]
pub struct RunOutcome {
    pub replace: Option<String>,
    pub insert: Option<String>,
    pub toast: Option<(String, bool)>,
    pub log: String,
    pub saved_bytes: Option<Vec<u8>>,
}

pub fn default_plugins_folder() -> Option<PathBuf> {
    Some(project::config_path()?.with_file_name("plugins"))
}

type CatalogResult = Result<Vec<catalog::RemoteCatalogEntry>, (String, bool)>;

pub struct Manager {
    folder: Option<PathBuf>,
    pub installed: Vec<InstalledPlugin>,
    pub remote_catalog: Vec<catalog::RemoteCatalogEntry>,
    pub fetching_catalog: bool,
    pub fetched_once: bool,
    catalog_rx: Option<Receiver<CatalogResult>>,
    pub installing: Option<InstallJob>,
    pub last_error: Option<String>,
}

impl Default for Manager {
    fn default() -> Self {
        let folder = if cfg!(test) { None } else { default_plugins_folder() };
        let mut manager = Self {
            folder,
            installed: Vec::new(),
            remote_catalog: Vec::new(),
            fetching_catalog: false,
            fetched_once: false,
            catalog_rx: None,
            installing: None,
            last_error: None,
        };
        manager.refresh();
        manager
    }
}

impl Manager {
    #[cfg(test)]
    pub fn with_folder(folder: PathBuf) -> Self {
        let mut manager = Self {
            folder: Some(folder),
            installed: Vec::new(),
            remote_catalog: Vec::new(),
            fetching_catalog: false,
            fetched_once: false,
            catalog_rx: None,
            installing: None,
            last_error: None,
        };
        manager.refresh();
        manager
    }

    pub fn prepare_folder(&self) -> Result<PathBuf, String> {
        let dir = self.folder.clone().ok_or_else(|| t!("There is no place for plugins.").to_owned())?;
        fs::create_dir_all(&dir).map_err(|e| t!("Could not create the plugins folder: {reason}.", reason = reason(&e)))?;
        Ok(dir)
    }

    pub fn refresh(&mut self) {
        self.installed.clear();
        let Some(root) = self.folder.as_deref() else { return };
        let Ok(entries) = fs::read_dir(root) else { return };
        let mut plugins = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() || entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let manifest_path = path.join("plugin.txt");
            let Ok(text) = fs::read_to_string(&manifest_path) else { continue };
            let Ok(manifest) = Manifest::parse(&text) else { continue };
            let tpl_dir = path.join("templates");
            let templates = if tpl_dir.is_dir() { templates::load_folder(&tpl_dir) } else { Vec::new() };
            let dict_dir = path.join("dict");
            let dictionaries = if dict_dir.is_dir() { load_dictionaries(&dict_dir) } else { Vec::new() };
            let snippets_path = path.join("snippets.txt");
            let snippets = fs::read_to_string(&snippets_path).map(|s| load_snippets(&s)).unwrap_or_default();
            let pandoc_verified = manifest.runner == "pandoc-docx" && pandoc::is_verified_pandoc_installed(&path);
            plugins.push(InstalledPlugin { manifest, dir: path, templates, dictionaries, snippets, pandoc_verified });
        }
        plugins.sort_by_key(|a| a.manifest.name.to_lowercase());
        self.installed = plugins;
    }

    pub fn find(&self, id: &str) -> Option<&InstalledPlugin> {
        self.installed.iter().find(|p| p.manifest.id == id)
    }

    pub fn enabled_exporters(&self, disabled: &HashSet<String>) -> Vec<&InstalledPlugin> {
        self.installed.iter().filter(|p| p.manifest.kind == Kind::Exporter && !disabled.contains(&p.manifest.id)).collect()
    }

    pub fn enabled_actions(&self, disabled: &HashSet<String>) -> Vec<&InstalledPlugin> {
        self.installed.iter().filter(|p| p.manifest.kind == Kind::Action && !disabled.contains(&p.manifest.id)).collect()
    }

    pub fn enabled_templates(&self, disabled: &HashSet<String>) -> Vec<Template> {
        self.installed.iter().filter(|p| !disabled.contains(&p.manifest.id)).flat_map(|p| p.templates.iter().cloned()).collect()
    }

    pub fn enabled_dictionaries(&self, disabled: &HashSet<String>) -> Vec<&ExtraDictionary> {
        self.installed.iter().filter(|p| !disabled.contains(&p.manifest.id)).flat_map(|p| p.dictionaries.iter()).collect()
    }

    pub fn find_dictionary(&self, code: &str, disabled: &HashSet<String>) -> Option<&ExtraDictionary> {
        self.enabled_dictionaries(disabled).into_iter().find(|d| d.code == code)
    }

    pub fn enabled_snippets(&self, disabled: &HashSet<String>) -> Vec<Suggestion> {
        self.installed.iter().filter(|p| !disabled.contains(&p.manifest.id)).flat_map(|p| p.snippets.iter().cloned()).collect()
    }

    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        if !manifest::valid_id(id) {
            return Err(t!("The plugin id is missing or invalid.").to_owned());
        }
        let dir = self.prepare_folder()?.join(id);
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| t!("Could not remove the plugin: {reason}.", reason = reason(&e)))?;
        }
        self.refresh();
        Ok(())
    }

    pub fn install_starter(&mut self, id: &str, on_update: impl Fn() + Send + 'static) -> Result<bool, String> {
        if self.installing.is_some() {
            return Ok(false);
        }
        let plugins_dir = self.prepare_folder()?;
        self.last_error = None;
        match id {
            "bibtex-clean" => {
                catalog::install_bibtex_clean(&plugins_dir)?;
                self.refresh();
                Ok(true)
            }
            "academic-starter" => {
                catalog::install_academic_starter(&plugins_dir)?;
                self.refresh();
                Ok(true)
            }
            "word-export" => {
                let plugin_dir = plugins_dir.join("word-export");
                if pandoc::is_verified_pandoc_installed(&plugin_dir) {
                    catalog::write_word_export_manifest(&plugins_dir)?;
                    self.refresh();
                    return Ok(true);
                }
                if pandoc::platform_asset().is_none() {
                    return Err(t!("No Pandoc download is available for this system.").to_owned());
                }
                let (tx, rx) = mpsc::channel();
                let stop = Arc::new(AtomicBool::new(false));
                let stop_bg = stop.clone();
                std::thread::spawn(move || {
                    let install_res = download_and_verify_pandoc(&plugin_dir, &stop_bg, &tx, &on_update)
                        .and_then(|()| catalog::write_word_export_manifest(&plugins_dir))
                        .map(|_| ());
                    match install_res {
                        Ok(()) => {
                            let _ = tx.send(InstallEvent::Done("word-export".to_owned()));
                        }
                        Err(msg) => {
                            let _ = fs::remove_dir_all(&plugin_dir);
                            let _ = tx.send(InstallEvent::Failed(msg));
                        }
                    }
                    on_update();
                });
                self.installing =
                    Some(InstallJob { plugin_id: "word-export".to_owned(), downloaded: 0, total: None, installing: false, rx, stop });
                Ok(false)
            }
            _ => Err(t!("Unknown plugin: {name}", name = id)),
        }
    }

    /// Installs a verified `Tier::Tool` plugin ZIP after the user explicitly agreed to download Pandoc.
    pub fn install_local_tool_zip(&mut self, zip_path: PathBuf, on_update: impl Fn() + Send + 'static) -> Result<bool, String> {
        if self.installing.is_some() {
            return Ok(false);
        }
        let manifest = download::peek_zip_manifest(&zip_path)?;
        let plugins_dir = self.prepare_folder()?;
        let plugin_dir = plugins_dir.join(&manifest.id);
        self.last_error = None;
        if pandoc::is_verified_pandoc_installed(&plugin_dir) {
            let keep_dir = project::unique_dir(&plugins_dir, ".pandoc-keep");
            fs::create_dir_all(&keep_dir).map_err(|e| t!("Could not prepare a folder for the plugin: {reason}.", reason = reason(&e)))?;
            let saved_bin = keep_dir.join(pandoc::binary_name());
            let cur_bin = pandoc::managed_binary_path(&plugin_dir);
            let moved = fs::rename(&cur_bin, &saved_bin).is_ok();
            let res = download::install_zip(&zip_path, &plugins_dir);
            if moved {
                let restored = pandoc::managed_binary_path(&plugin_dir);
                if let Some(parent) = restored.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = fs::rename(&saved_bin, &restored);
            }
            let _ = fs::remove_dir_all(&keep_dir);
            res?;
            pandoc::verify_managed_pandoc(&plugin_dir)?;
            self.refresh();
            return Ok(true);
        }
        if pandoc::platform_asset().is_none() {
            return Err(t!("No Pandoc download is available for this system.").to_owned());
        }
        let plugin_id = manifest.id;
        let plugin_id_bg = plugin_id.clone();
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        std::thread::spawn(move || {
            let _ = tx.send(InstallEvent::Installing);
            on_update();
            let installed = match download::install_zip(&zip_path, &plugins_dir) {
                Ok(m) => m,
                Err(msg) => {
                    let _ = tx.send(InstallEvent::Failed(msg));
                    on_update();
                    return;
                }
            };
            let target_dir = plugins_dir.join(&installed.id);
            if let Err(msg) = download_and_verify_pandoc(&target_dir, &stop_bg, &tx, &on_update) {
                let _ = fs::remove_dir_all(&target_dir);
                let _ = tx.send(InstallEvent::Failed(msg));
                on_update();
                return;
            }
            let _ = tx.send(InstallEvent::Done(plugin_id_bg));
            on_update();
        });
        self.installing = Some(InstallJob { plugin_id, downloaded: 0, total: None, installing: false, rx, stop });
        Ok(false)
    }

    pub fn refresh_catalog(&mut self, manual: bool, on_update: impl Fn() + Send + 'static) {
        if self.fetching_catalog {
            return;
        }
        self.fetching_catalog = true;
        self.fetched_once = true;
        if manual {
            self.last_error = None;
        }
        let url = catalog::catalog_url();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let res = download::fetch_text(&url, 10).map(|text| catalog::parse_remote_catalog(&text)).map_err(|msg| (msg, manual));
            let _ = tx.send(res);
            on_update();
        });
        self.catalog_rx = Some(rx);
    }

    pub fn poll_catalog(&mut self) -> Option<Result<usize, (String, bool)>> {
        let result = self.catalog_rx.as_ref()?.try_recv().ok()?;
        self.catalog_rx = None;
        self.fetching_catalog = false;
        match result {
            Ok(entries) => {
                let count = entries.len();
                self.remote_catalog = entries;
                self.last_error = None;
                Some(Ok(count))
            }
            Err((msg, manual)) => {
                if manual {
                    self.last_error = Some(msg.clone());
                }
                Some(Err((msg, manual)))
            }
        }
    }

    pub fn install_remote(&mut self, entry: catalog::RemoteCatalogEntry, on_update: impl Fn() + Send + 'static) -> Result<(), String> {
        if self.installing.is_some() {
            return Ok(());
        }
        let plugins_dir = self.prepare_folder()?;
        self.last_error = None;
        let plugin_id = entry.id.clone();
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        std::thread::spawn(move || {
            let zip_name = format!("{}.zip", entry.id);
            let dl = download::download_verified(&entry.url, &entry.sha256, &zip_name, &stop_bg, |downloaded, total| {
                let _ = tx.send(InstallEvent::Progress { downloaded, total });
                on_update();
            });
            let (tmp_dir, archive) = match dl {
                Ok(paths) => paths,
                Err(msg) => {
                    let _ = tx.send(InstallEvent::Failed(msg));
                    on_update();
                    return;
                }
            };
            let _ = tx.send(InstallEvent::Installing);
            on_update();
            let installed = download::install_zip(&archive, &plugins_dir);
            let _ = fs::remove_dir_all(&tmp_dir);
            let manifest = match installed {
                Ok(m) => m,
                Err(msg) => {
                    let _ = tx.send(InstallEvent::Failed(msg));
                    on_update();
                    return;
                }
            };
            if manifest.runner == "pandoc-docx" {
                let plugin_dir = plugins_dir.join(&manifest.id);
                if !pandoc::is_verified_pandoc_installed(&plugin_dir) {
                    if let Err(msg) = download_and_verify_pandoc(&plugin_dir, &stop_bg, &tx, &on_update) {
                        let _ = fs::remove_dir_all(&plugin_dir);
                        let _ = tx.send(InstallEvent::Failed(msg));
                        on_update();
                        return;
                    }
                }
            }
            let _ = tx.send(InstallEvent::Done(manifest.id));
            on_update();
        });
        self.installing = Some(InstallJob { plugin_id, downloaded: 0, total: None, installing: false, rx, stop });
        Ok(())
    }

    pub fn cancel_install(&mut self) {
        if let Some(job) = &self.installing {
            job.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Advances an active plugin download job. Returns `Some(Ok(id))` when completed or
    /// `Some(Err(message))` when failed/cancelled.
    pub fn poll(&mut self) -> Option<Result<String, String>> {
        let mut finished = None;
        if let Some(job) = &mut self.installing {
            while let Ok(event) = job.rx.try_recv() {
                match event {
                    InstallEvent::Progress { downloaded, total } => {
                        job.downloaded = downloaded;
                        job.total = total;
                    }
                    InstallEvent::Installing => {
                        job.installing = true;
                    }
                    InstallEvent::Done(id) => {
                        finished = Some(Ok(id));
                    }
                    InstallEvent::Failed(msg) => {
                        finished = Some(Err(msg));
                    }
                }
            }
        }
        if let Some(result) = &finished {
            self.installing = None;
            match result {
                Ok(_) => {
                    self.last_error = None;
                    self.refresh();
                }
                Err(msg) => {
                    if msg != t!("Download cancelled.") {
                        self.last_error = Some(msg.clone());
                    }
                }
            }
        }
        finished
    }
}

fn load_dictionaries(dict_dir: &Path) -> Vec<ExtraDictionary> {
    let mut out = Vec::new();
    let mut entries: Vec<_> = fs::read_dir(dict_dir).into_iter().flatten().flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()).is_none_or(|e| !e.eq_ignore_ascii_case("aff")) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        let dic_path = path.with_extension("dic");
        if !dic_path.is_file() {
            continue;
        }
        let code = stem.to_ascii_lowercase();
        let mut name = code.to_uppercase();
        let mut babel_names = vec![code.clone()];
        let meta_path = path.with_extension("txt");
        if let Ok(meta) = fs::read_to_string(meta_path) {
            for line in meta.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    match k.trim().to_ascii_lowercase().as_str() {
                        "name" if !v.trim().is_empty() => name = v.trim().to_owned(),
                        "babel" => {
                            babel_names = v.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect();
                        }
                        _ => {}
                    }
                }
            }
        }
        out.push(ExtraDictionary { code, name, aff_path: path, dic_path, babel_names });
    }
    out
}

pub fn load_snippets(text: &str) -> Vec<Suggestion> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(3, '|');
        let (Some(label), Some(detail), Some(body)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let label = label.trim();
        if label.is_empty() {
            continue;
        }
        let insert = body.replace("\\n", "\n").replace("@CURSOR@", "\u{0}");
        out.push(Suggestion { label: label.to_owned(), detail: detail.trim().to_owned(), insert });
    }
    out
}

/// Checks whether a document explicitly requests one of the enabled plugin dictionary languages
/// via `babel`, `polyglossia`, or Typst `lang: "..."`.
pub fn detect_doc_dict<'a>(source: &str, dicts: &[&'a ExtraDictionary]) -> Option<&'a ExtraDictionary> {
    for dict in dicts {
        for token in &dict.babel_names {
            if contains_language_option(source, token) {
                return Some(*dict);
            }
        }
        let typst_needle = format!("lang: \"{}\"", dict.code);
        if source.contains(&typst_needle) || source.contains(&format!("lang:\"{}\"", dict.code)) {
            return Some(*dict);
        }
    }
    None
}

fn contains_language_option(source: &str, lang_name: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    let loads = |l: &str| ["babel", "documentclass", "setdefaultlanguage", "setmainlanguage"].iter().any(|n| l.contains(n));
    lower.match_indices(lang_name).any(|(at, _)| {
        let start = lower[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = lower[at..].find('\n').map_or(lower.len(), |i| at + i);
        let line = lower[start..end].split('%').next().unwrap_or("");
        loads(line) && line.contains(lang_name)
    })
}

fn download_and_verify_pandoc(
    plugin_dir: &Path,
    stop: &AtomicBool,
    tx: &mpsc::Sender<InstallEvent>,
    on_update: &(impl Fn() + Send + 'static),
) -> Result<(), String> {
    let asset = pandoc::platform_asset().ok_or_else(|| t!("No Pandoc download is available for this system.").to_owned())?;
    let (tmp_dir, archive) =
        download::download_verified(asset.url, asset.archive_sha256, asset.archive_name, stop, |downloaded, total| {
            let _ = tx.send(InstallEvent::Progress { downloaded, total });
            on_update();
        })?;
    let _ = tx.send(InstallEvent::Installing);
    on_update();
    let dest_bin = pandoc::managed_binary_path(plugin_dir);
    let ext = download::extract_binary_from_archive(&archive, pandoc::binary_name(), &dest_bin);
    let _ = fs::remove_dir_all(&tmp_dir);
    ext?;
    download::verify_sha256(&dest_bin, asset.binary_sha256)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_academic_starter_and_loads_templates_dict_and_snippets() {
        let dir = project::unique_dir(&std::env::temp_dir(), "rustytex-plugins-t1");
        let mut mgr = Manager::with_folder(dir.clone());
        assert!(mgr.install_starter("academic-starter", || {}).unwrap());
        let disabled = HashSet::new();

        let tpls = mgr.enabled_templates(&disabled);
        assert_eq!(tpls.len(), 1);
        assert_eq!(tpls[0].name, "Conference abstract");
        let files = tpls[0].files("A & B").unwrap();
        let main = files.iter().find(|(n, _)| n == "main.tex").unwrap();
        assert!(std::str::from_utf8(&main.1).unwrap().contains("A \\& B"));
        assert!(tpls[0].preview().is_some());

        let dicts = mgr.enabled_dictionaries(&disabled);
        assert_eq!(dicts.len(), 1);
        assert_eq!(dicts[0].code, "es");
        assert_eq!(dicts[0].name, "Español");
        assert!(detect_doc_dict("\\usepackage[spanish]{babel}", &dicts).is_some());
        assert!(detect_doc_dict("#set text(lang: \"es\")", &dicts).is_some());
        assert!(detect_doc_dict("\\usepackage[english]{babel}", &dicts).is_none());

        let snippets = mgr.enabled_snippets(&disabled);
        assert!(snippets.len() >= 6);
        assert!(snippets.iter().any(|s| s.label == "\\thm" && s.insert.contains('\u{0}')));

        let mut off = HashSet::new();
        off.insert("academic-starter".to_owned());
        assert!(mgr.enabled_templates(&off).is_empty());
        assert!(mgr.enabled_dictionaries(&off).is_empty());
        assert!(mgr.enabled_snippets(&off).is_empty());

        mgr.remove("academic-starter").unwrap();
        assert!(mgr.installed.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn installs_bibtex_clean_starter() {
        let dir = project::unique_dir(&std::env::temp_dir(), "rustytex-plugins-t3");
        let mut mgr = Manager::with_folder(dir.clone());
        assert!(mgr.install_starter("bibtex-clean", || {}).unwrap());
        let actions = mgr.enabled_actions(&HashSet::new());
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].manifest.id, "bibtex-clean");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Live end-to-end test against https://rustytex.myapps.tn/plugins/ and real standalone Pandoc 3.15.
    /// Run explicitly with:
    ///   RUSTYTEX_CURL_RESOLVE="rustytex.myapps.tn:443:10.200.0.50" \
    ///     cargo test --release --locked fetches_and_installs_from_live_website_and_exports_real_docx -- --ignored --nocapture
    #[test]
    #[ignore]
    fn fetches_and_installs_from_live_website_and_exports_real_docx() {
        let base = project::unique_dir(&std::env::temp_dir(), "rustytex-live-e2e");
        let plugins_dir = base.join("plugins");
        let proj = base.join("project");
        fs::create_dir_all(proj.join("images")).unwrap();

        let catalog_text = download::fetch_text(&catalog::catalog_url(), 15).expect("live catalog fetch failed");
        let entries = catalog::parse_remote_catalog(&catalog_text);
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        for expected in ["word-export", "bibtex-clean", "academic-starter", "pfe-starter"] {
            assert!(ids.contains(&expected), "missing {expected} in {ids:?}");
        }

        let stop = AtomicBool::new(false);
        for entry in &entries {
            let zip_name = format!("{}.zip", entry.id);
            let (tmp, archive) = download::download_verified(&entry.url, &entry.sha256, &zip_name, &stop, |_, _| {})
                .unwrap_or_else(|e| panic!("download {} failed: {e}", entry.id));
            let manifest = download::install_zip(&archive, &plugins_dir).unwrap_or_else(|e| panic!("install {} failed: {e}", entry.id));
            let _ = fs::remove_dir_all(&tmp);
            assert_eq!(manifest.id, entry.id);
            println!("Installed {} v{} from {}", entry.id, entry.version, entry.url);
        }

        // Download, extract, and SHA-256 verify real standalone Pandoc 3.15 archive AND executable.
        let word_dir = plugins_dir.join("word-export");
        let asset = pandoc::platform_asset().expect("platform pandoc asset");
        let (tmp, archive) = download::download_verified(asset.url, asset.archive_sha256, asset.archive_name, &stop, |_, _| {})
            .expect("pandoc 3.15 download failed");
        let dest_bin = pandoc::managed_binary_path(&word_dir);
        download::extract_binary_from_archive(&archive, pandoc::binary_name(), &dest_bin).expect("pandoc extract failed");
        let _ = fs::remove_dir_all(&tmp);
        download::verify_sha256(&dest_bin, asset.binary_sha256).expect("pandoc binary sha256 mismatch");
        assert!(pandoc::verify_managed_pandoc(&word_dir).is_ok());
        println!("Verified Pandoc {} binary at {}", pandoc::PANDOC_VERSION, dest_bin.display());

        let mut mgr = Manager::with_folder(plugins_dir.clone());
        mgr.refresh();
        let disabled = HashSet::new();
        assert_eq!(mgr.enabled_templates(&disabled).len(), 2, "expected academic-starter + pfe-starter templates");
        assert_eq!(mgr.enabled_dictionaries(&disabled).len(), 1);
        assert!(mgr.enabled_snippets(&disabled).len() >= 8);

        // Verify downloaded BibTeX WASM plugin works end-to-end.
        let wasm_bytes = fs::read(plugins_dir.join("bibtex-clean/plugin.wasm")).unwrap();
        let bib_out = wasm::run_wasm(&wasm_bytes, "refs.bib", "@ARTICLE{z, title={Z}}\n@book{a, title={A}}\n", vec![]).unwrap();
        let formatted = bib_out.replace.unwrap();
        assert!(formatted.find("@book{a,").unwrap() < formatted.find("@article{z,").unwrap());

        // Create real LaTeX and Typst projects with a bibliography and a real PDF figure.
        let fig_pdf = crate::pdf::tests::sample(&["PlotData"], "ABCDEF");
        fs::write(proj.join("images/plot.pdf"), &fig_pdf).unwrap();
        fs::write(
            proj.join("refs.bib"),
            "@article{smith2024,\n  author = {Smith, Jane},\n  title = {Fast LaTeX Exports},\n  year = {2024},\n}\n",
        )
        .unwrap();
        fs::write(
            proj.join("main.tex"),
            "\\documentclass{article}\n\\usepackage{graphicx}\n\\begin{document}\n\\section{Results}\nHello Live Word Export \\cite{smith2024}.\n\\begin{figure}\n\\includegraphics[width=0.5\\linewidth]{images/plot.pdf}\n\\end{figure}\n\\end{document}\n",
        )
        .unwrap();
        fs::write(
            proj.join("main.typ"),
            "= Typst Results\nHello Typst Export @smith2024.\n#image(\"images/plot.pdf\")\n#bibliography(\"refs.bib\")\n",
        )
        .unwrap();

        for (main_rel, out_name, needle) in
            [("main.tex", "latex.docx", "Hello Live Word Export"), ("main.typ", "typst.docx", "Hello Typst Export")]
        {
            let out_docx = base.join(out_name);
            let log = pandoc::export_verified_docx(&word_dir, &proj, main_rel, &out_docx, &[proj.join("images")])
                .unwrap_or_else(|(msg, log)| panic!("{main_rel} export failed: {msg}\n{log}"));
            println!("Exported {out_name} ({} bytes). Log: {}", fs::metadata(&out_docx).unwrap().len(), log.trim());
            let file = fs::File::open(&out_docx).unwrap();
            let mut zip = zip::ZipArchive::new(file).unwrap();
            let mut xml = String::new();
            let mut has_png = false;
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i).unwrap();
                let name = entry.name().unwrap_or_default().into_owned();
                if name == "word/document.xml" {
                    use std::io::Read;
                    entry.read_to_string(&mut xml).unwrap();
                } else if name.starts_with("word/media/") && name.ends_with(".png") {
                    has_png = true;
                }
            }
            assert!(xml.contains(needle), "{out_name} missing '{needle}'");
            assert!(xml.contains("Smith"), "{out_name} missing citeproc bibliography");
            assert!(has_png, "{out_name} missing rasterized PNG figure in word/media/");
        }

        let _ = fs::remove_dir_all(&base);
    }
}
