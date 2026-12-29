// Built-in starter catalog covering all three plugin tiers so users can test and use plugins
// offline before a remote catalog is published.

use std::fs;
use std::path::Path;

use crate::plugins::manifest::{self, Kind, Manifest, Tier};
use crate::store::reason;

pub const PLUGINS_WEB_URL: &str = "https://rustytex.myapps.tn/plugins/";
pub const DEFAULT_CATALOG_URL: &str = "https://rustytex.myapps.tn/plugins/catalog.txt";

pub fn catalog_url() -> String {
    std::env::var("RUSTYTEX_PLUGINS_URL")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_CATALOG_URL.to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteCatalogEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub tier: Tier,
    pub summary: String,
    pub url: String,
    pub sha256: String,
}

/// Parses `catalog.txt` stanzas (`key: value` separated by blank lines or repeated `id:`).
/// Drops any entry with an invalid id, missing name, non-HTTPS URL, or malformed SHA-256 digest.
pub fn parse_remote_catalog(text: &str) -> Vec<RemoteCatalogEntry> {
    let mut entries = Vec::new();
    let mut cur = RemoteBuilder::default();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if let Some(entry) = cur.take() {
                entries.push(entry);
            }
            continue;
        }
        if trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once(':') else { continue };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if key == "id" && !cur.id.is_empty() {
            if let Some(entry) = cur.take() {
                entries.push(entry);
            }
        }
        match key.as_str() {
            "id" => cur.id = value.to_owned(),
            "name" => cur.name = value.to_owned(),
            "version" => cur.version = value.to_owned(),
            "tier" => cur.tier = Some(Tier::parse(value).unwrap_or(Tier::Assets)),
            "summary" => cur.summary = value.to_owned(),
            "url" => cur.url = value.to_owned(),
            "sha256" => cur.sha256 = value.to_ascii_lowercase(),
            _ => {}
        }
    }
    if let Some(entry) = cur.take() {
        entries.push(entry);
    }
    entries
}

#[derive(Default)]
struct RemoteBuilder {
    id: String,
    name: String,
    version: String,
    tier: Option<Tier>,
    summary: String,
    url: String,
    sha256: String,
}

pub struct CatalogEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub version: &'static str,
    pub tier: Tier,
    pub summary: &'static str,
}

pub const STARTER_CATALOG: [CatalogEntry; 3] = [
    CatalogEntry {
        id: "word-export",
        name: later!("Export as Word (.docx)"),
        version: crate::plugins::pandoc::PANDOC_VERSION,
        tier: Tier::Tool,
        summary: later!("Converts LaTeX and Typst projects to Microsoft Word (.docx) via Pandoc, including citations and PDF figures."),
    },
    CatalogEntry {
        id: "bibtex-clean",
        name: later!("Clean & Format BibTeX"),
        version: "1.0.0",
        tier: Tier::Wasm,
        summary: later!("Sorts and formats .bib files or checks undefined citations and duplicate keys across the project."),
    },
    CatalogEntry {
        id: "academic-starter",
        name: later!("Academic Starter Pack"),
        version: "1.0.0",
        tier: Tier::Assets,
        summary: later!("Adds a Conference Abstract template, Spanish spell-check dictionary, and academic snippets."),
    },
];

pub fn word_export_manifest() -> Manifest {
    Manifest {
        id: "word-export".to_owned(),
        name: "Export as Word (.docx)".to_owned(),
        version: crate::plugins::pandoc::PANDOC_VERSION.to_owned(),
        tier: Tier::Tool,
        kind: Kind::Exporter,
        summary: "Converts LaTeX and Typst projects to Microsoft Word (.docx) via Pandoc, including citations and PDF figures.".to_owned(),
        menu: "Export as Word (.docx)…".to_owned(),
        command: "Export as Word (.docx)".to_owned(),
        extension: "docx".to_owned(),
        filter_name: "Word document".to_owned(),
        program: "pandoc".to_owned(),
        args: String::new(),
        runner: "pandoc-docx".to_owned(),
        wasm: String::new(),
        input: crate::plugins::manifest::WasmInput::Document,
    }
}

pub fn bibtex_clean_manifest() -> Manifest {
    Manifest {
        id: "bibtex-clean".to_owned(),
        name: "Clean & Format BibTeX".to_owned(),
        version: "1.0.0".to_owned(),
        tier: Tier::Wasm,
        kind: Kind::Action,
        summary: "Sorts and formats .bib files or checks undefined citations and duplicate keys across the project.".to_owned(),
        menu: "Clean & Format BibTeX".to_owned(),
        command: "Clean & Format BibTeX".to_owned(),
        extension: String::new(),
        filter_name: String::new(),
        program: String::new(),
        args: String::new(),
        runner: String::new(),
        wasm: "plugin.wasm".to_owned(),
        input: crate::plugins::manifest::WasmInput::Document,
    }
}

const BIBTEX_WASM: &[u8] = include_bytes!("../../assets/plugins/bibtex-clean/plugin.wasm");

const STARTER_FILES: [(&str, &[u8]); 8] = [
    ("plugin.txt", include_bytes!("../../assets/plugins/academic-starter/plugin.txt")),
    (
        "templates/conference-abstract/template.txt",
        include_bytes!("../../assets/plugins/academic-starter/templates/conference-abstract/template.txt"),
    ),
    (
        "templates/conference-abstract/main.tex",
        include_bytes!("../../assets/plugins/academic-starter/templates/conference-abstract/main.tex"),
    ),
    (
        "templates/conference-abstract/preview.png",
        include_bytes!("../../assets/plugins/academic-starter/templates/conference-abstract/preview.png"),
    ),
    ("dict/es.txt", include_bytes!("../../assets/plugins/academic-starter/dict/es.txt")),
    ("dict/es.aff", include_bytes!("../../assets/plugins/academic-starter/dict/es.aff")),
    ("dict/es.dic", include_bytes!("../../assets/plugins/academic-starter/dict/es.dic")),
    ("snippets.txt", include_bytes!("../../assets/plugins/academic-starter/snippets.txt")),
];

pub fn write_word_export_manifest(plugins_dir: &Path) -> Result<Manifest, String> {
    let manifest = word_export_manifest();
    let dir = plugins_dir.join(&manifest.id);
    fs::create_dir_all(&dir).map_err(|e| t!("Could not create the plugin folder: {reason}.", reason = reason(&e)))?;
    fs::write(dir.join("plugin.txt"), manifest.to_text())
        .map_err(|e| t!("Could not write the plugin manifest: {reason}.", reason = reason(&e)))?;
    Ok(manifest)
}

pub fn install_bibtex_clean(plugins_dir: &Path) -> Result<Manifest, String> {
    let manifest = bibtex_clean_manifest();
    let dir = plugins_dir.join(&manifest.id);
    fs::create_dir_all(&dir).map_err(|e| t!("Could not create the plugin folder: {reason}.", reason = reason(&e)))?;
    fs::write(dir.join("plugin.txt"), manifest.to_text())
        .map_err(|e| t!("Could not write the plugin manifest: {reason}.", reason = reason(&e)))?;
    fs::write(dir.join("plugin.wasm"), BIBTEX_WASM).map_err(|e| t!("Could not write the plugin file: {reason}.", reason = reason(&e)))?;
    Ok(manifest)
}

pub fn install_academic_starter(plugins_dir: &Path) -> Result<Manifest, String> {
    let dir = plugins_dir.join("academic-starter");
    let failed = |e| t!("Could not write the plugin file: {reason}.", reason = reason(&e));
    for (rel, bytes) in STARTER_FILES {
        let dest = dir.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(failed)?;
        }
        fs::write(&dest, bytes).map_err(failed)?;
    }
    let text = fs::read_to_string(dir.join("plugin.txt")).map_err(failed)?;
    crate::plugins::manifest::Manifest::parse(&text)
}

impl RemoteBuilder {
    fn take(&mut self) -> Option<RemoteCatalogEntry> {
        let b = std::mem::take(self);
        let valid_sha = b.sha256.len() == 64 && b.sha256.bytes().all(|c| c.is_ascii_hexdigit());
        if !manifest::valid_id(&b.id) || b.name.is_empty() || !b.url.starts_with("https://") || !valid_sha {
            return None;
        }
        Some(RemoteCatalogEntry {
            id: b.id,
            name: b.name,
            version: if b.version.is_empty() { "1.0.0".to_owned() } else { b.version },
            tier: b.tier.unwrap_or(Tier::Assets),
            summary: b.summary,
            url: b.url,
            sha256: b.sha256,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_remote_catalog_and_rejects_unsafe_entries() {
        let good_sha = "a".repeat(64);
        let text = format!(
            "# comment\nid: pfe-starter\nname: University PFE\nversion: 1.2.0\ntier: assets\nsummary: Thesis pack.\nurl: https://rustytex.myapps.tn/plugins/packages/pfe-starter.zip\nsha256: {good_sha}\n\nid: http-bad\nname: Insecure\nurl: http://example.com/a.zip\nsha256: {good_sha}\n\nid: bad-sha\nname: Bad\nurl: https://example.com/a.zip\nsha256: 1234\n"
        );
        let parsed = parse_remote_catalog(&text);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "pfe-starter");
        assert_eq!(parsed[0].tier, Tier::Assets);
        assert_eq!(parsed[0].version, "1.2.0");
    }
}
