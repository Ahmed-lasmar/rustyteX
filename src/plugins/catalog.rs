// Curated remote plugin catalog parser enforcing GitHub Releases downloads under RustyX1.

use std::fs;
use std::path::Path;

use crate::plugins::manifest::{self, Kind, Manifest, Tier};
use crate::store::reason;

pub const PLUGINS_WEB_URL: &str = "https://rustytex.myapps.tn/plugins/";
pub const DEFAULT_CATALOG_URL: &str = "https://rustytex.myapps.tn/plugins/catalog.txt";
pub const ORG_PREFIX: &str = "https://github.com/RustyX1/";

pub fn catalog_url() -> String {
    std::env::var("RUSTYTEX_PLUGINS_URL")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_CATALOG_URL.to_owned())
}

/// Only HTTPS downloads from GitHub Releases under the `RustyX1` organization are accepted.
pub fn is_allowed_download_url(url: &str) -> bool {
    url.starts_with(ORG_PREFIX) && url.contains("/releases/download/") && !url.contains("..") && !url.chars().any(char::is_whitespace)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteCatalogEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub tier: Tier,
    pub summary: String,
    pub repo: String,
    pub url: String,
    pub sha256: String,
}

/// Parses `catalog.txt` stanzas (`key: value` separated by blank lines or repeated `id:`).
/// Silently skips entries for unsupported plugin tiers and drops any entry with an invalid id,
/// missing name, disallowed download URL, or malformed SHA-256 digest.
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
            "tier" => cur.raw_tier = Some(value.to_owned()),
            "summary" => cur.summary = value.to_owned(),
            "repo" => cur.repo = value.to_owned(),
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
        runner: "pandoc-docx".to_owned(),
    }
}

pub fn write_word_export_manifest(plugins_dir: &Path) -> Result<Manifest, String> {
    let manifest = word_export_manifest();
    let dir = plugins_dir.join(&manifest.id);
    fs::create_dir_all(&dir).map_err(|e| t!("Could not create the plugin folder: {reason}.", reason = reason(&e)))?;
    fs::write(dir.join("plugin.txt"), manifest.to_text())
        .map_err(|e| t!("Could not write the plugin manifest: {reason}.", reason = reason(&e)))?;
    Ok(manifest)
}

#[derive(Default)]
struct RemoteBuilder {
    id: String,
    name: String,
    version: String,
    raw_tier: Option<String>,
    summary: String,
    repo: String,
    url: String,
    sha256: String,
}

impl RemoteBuilder {
    fn take(&mut self) -> Option<RemoteCatalogEntry> {
        let b = std::mem::take(self);
        let tier = match b.raw_tier.as_deref() {
            Some(raw) => Tier::parse(raw)?,
            None => Tier::Assets,
        };
        let valid_sha = b.sha256.len() == 64 && b.sha256.bytes().all(|c| c.is_ascii_hexdigit());
        if !manifest::valid_id(&b.id) || b.name.is_empty() || !is_allowed_download_url(&b.url) || !valid_sha {
            return None;
        }
        let repo = if b.repo.starts_with(ORG_PREFIX) { b.repo } else { String::new() };
        Some(RemoteCatalogEntry {
            id: b.id,
            name: b.name,
            version: if b.version.is_empty() { "1.0.0".to_owned() } else { b.version },
            tier,
            summary: b.summary,
            repo,
            url: b.url,
            sha256: b.sha256,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_assets_and_tool_and_rejects_disallowed_urls_and_wasm() {
        let sha = "a".repeat(64);
        let text = format!(
            "# catalog\n\
             id: academic-starter\nname: Academic Starter Pack\nversion: 1.0.0\ntier: assets\nsummary: Template and dict.\nrepo: https://github.com/RustyX1/academic-starter\nurl: https://github.com/RustyX1/academic-starter/releases/download/v1.0.0/academic-starter.zip\nsha256: {sha}\n\n\
             id: pfe-starter\nname: PFE Pack\nversion: 1.0.0\ntier: assets\nurl: https://github.com/RustyX1/pfe-starter/releases/download/v1.0.0/pfe-starter.zip\nsha256: {sha}\n\n\
             id: word-export\nname: Word\nversion: 3.15\ntier: tool\nrepo: https://github.com/RustyX1/word-export\nurl: https://github.com/RustyX1/word-export/releases/download/v3.15/word-export.zip\nsha256: {sha}\n\n\
             id: bibtex-clean\nname: BibTeX\ntier: wasm\nurl: https://github.com/RustyX1/bibtex-clean/releases/download/v1.0.0/bibtex-clean.zip\nsha256: {sha}\n\n\
             id: wrong-org\nname: Wrong\ntier: assets\nurl: https://github.com/someone/wrong/releases/download/v1.0.0/wrong.zip\nsha256: {sha}\n\n\
             id: not-release\nname: Raw\ntier: assets\nurl: https://github.com/RustyX1/pfe-starter/raw/main/pfe-starter.zip\nsha256: {sha}\n\n\
             id: http-bad\nname: HTTP\ntier: assets\nurl: http://github.com/RustyX1/a/releases/download/v1.0.0/a.zip\nsha256: {sha}\n\n\
             id: bad-sha\nname: Short\ntier: assets\nurl: https://github.com/RustyX1/a/releases/download/v1.0.0/a.zip\nsha256: 1234\n"
        );
        let parsed = parse_remote_catalog(&text);
        let ids: Vec<&str> = parsed.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["academic-starter", "pfe-starter", "word-export"]);
        assert_eq!(parsed[2].tier, Tier::Tool);
    }
}
