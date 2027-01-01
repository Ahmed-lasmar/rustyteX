// Optional offline asset-pack plugins: templates and Hunspell spell-check dictionaries.
// Zero code execution and zero extra Cargo dependencies.

pub mod catalog;
pub mod download;
pub mod manifest;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use crate::project;
use crate::store::reason;
use crate::templates::{self, Template};
pub use manifest::Manifest;

/// Extra Hunspell dictionary provided by a template/dictionary plugin.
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
    pub templates: Vec<Template>,
    pub dictionaries: Vec<ExtraDictionary>,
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
            plugins.push(InstalledPlugin { manifest, templates, dictionaries });
        }
        plugins.sort_by_key(|a| a.manifest.name.to_lowercase());
        self.installed = plugins;
    }

    pub fn find(&self, id: &str) -> Option<&InstalledPlugin> {
        self.installed.iter().find(|p| p.manifest.id == id)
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
            match installed {
                Ok(manifest) => {
                    let _ = tx.send(InstallEvent::Done(manifest.id));
                }
                Err(msg) => {
                    let _ = tx.send(InstallEvent::Failed(msg));
                }
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_installed_asset_pack_templates_and_dictionaries() {
        let base = project::unique_dir(&std::env::temp_dir(), "rustytex-plugins-assets");
        let plugins_dir = base.join("plugins");
        fs::create_dir_all(&base).unwrap();
        let zip_path = base.join("academic-starter.zip");
        download::tests::write_zip(
            &zip_path,
            &[
                ("plugin.txt", b"id: academic-starter\nname: Academic Starter Pack\nversion: 1.0.0\ntier: assets\n"),
                ("templates/conference-abstract/template.txt", b"name: Conference abstract\norder: 200\n"),
                (
                    "templates/conference-abstract/main.tex",
                    b"\\documentclass{article}\n\\title{@TITLE@}\n\\begin{document}Hi\\end{document}\n",
                ),
                ("dict/es.txt", b"name: Espa\xc3\xb1ol\nbabel: spanish, castellano\n"),
                ("dict/es.aff", b"SET UTF-8\n"),
                ("dict/es.dic", b"2\nhola\nmundo\n"),
            ],
        );
        download::install_zip(&zip_path, &plugins_dir).unwrap();

        let mgr = Manager::with_folder(plugins_dir.clone());
        let disabled = HashSet::new();
        let tpls = mgr.enabled_templates(&disabled);
        assert_eq!(tpls.len(), 1);
        assert_eq!(tpls[0].name, "Conference abstract");
        let files = tpls[0].files("A & B").unwrap();
        let main = files.iter().find(|(n, _)| n == "main.tex").unwrap();
        assert!(std::str::from_utf8(&main.1).unwrap().contains("A \\& B"));

        let dicts = mgr.enabled_dictionaries(&disabled);
        assert_eq!(dicts.len(), 1);
        assert_eq!(dicts[0].code, "es");
        assert_eq!(dicts[0].name, "Español");
        assert!(detect_doc_dict("\\usepackage[spanish]{babel}", &dicts).is_some());
        assert!(detect_doc_dict("#set text(lang: \"es\")", &dicts).is_some());
        assert!(detect_doc_dict("\\usepackage[english]{babel}", &dicts).is_none());

        let mut off = HashSet::new();
        off.insert("academic-starter".to_owned());
        assert!(mgr.enabled_templates(&off).is_empty());
        assert!(mgr.enabled_dictionaries(&off).is_empty());

        let mut mgr = mgr;
        mgr.remove("academic-starter").unwrap();
        assert!(mgr.installed.is_empty());
        let _ = fs::remove_dir_all(&base);
    }

    /// Live end-to-end test downloading asset packs from RustyX1 GitHub Releases via catalog.txt.
    /// Run explicitly with:
    ///   RUSTYTEX_PLUGINS_URL="https://raw.githubusercontent.com/RustyX1/website/feat/plugins-catalog/plugins/catalog.txt" \
    ///     cargo test --release --locked fetches_and_installs_asset_packs_from_catalog -- --ignored --nocapture
    #[test]
    #[ignore]
    fn fetches_and_installs_asset_packs_from_catalog() {
        let base = project::unique_dir(&std::env::temp_dir(), "rustytex-assets-e2e");
        let plugins_dir = base.join("plugins");

        let catalog_text = download::fetch_text(&catalog::catalog_url(), 15).expect("catalog fetch failed");
        let entries = catalog::parse_remote_catalog(&catalog_text);
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids.len(), 2, "expected only the 2 asset packs, got {ids:?}");
        for expected in ["academic-starter", "pfe-starter"] {
            assert!(ids.contains(&expected), "missing {expected} in {ids:?}");
        }

        let stop = AtomicBool::new(false);
        for entry in &entries {
            assert!(catalog::is_allowed_download_url(&entry.url));
            let zip_name = format!("{}.zip", entry.id);
            let (tmp, archive) = download::download_verified(&entry.url, &entry.sha256, &zip_name, &stop, |_, _| {})
                .unwrap_or_else(|e| panic!("download {} failed: {e}", entry.id));
            let manifest = download::install_zip(&archive, &plugins_dir).unwrap_or_else(|e| panic!("install {} failed: {e}", entry.id));
            let _ = fs::remove_dir_all(&tmp);
            assert_eq!(manifest.id, entry.id);
            println!("Installed {} v{} from {}", entry.id, entry.version, entry.url);
        }

        let mgr = Manager::with_folder(plugins_dir);
        let disabled = HashSet::new();
        assert_eq!(mgr.enabled_templates(&disabled).len(), 2);
        assert_eq!(mgr.enabled_dictionaries(&disabled).len(), 1);
        let _ = fs::remove_dir_all(&base);
    }
}
