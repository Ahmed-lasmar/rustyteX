// Zero-dependency `plugin.txt` manifest parser for asset packs (templates and dictionaries).
// Format mirrors `template.txt`: simple `key: value` lines, ignoring empty lines and `#` comments.

/// Whether a plugin identifier is safe as a folder name and config token.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// Which execution tier a plugin belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// Zero-code pack of templates and spell-check dictionaries.
    Assets,
}

impl Tier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Assets => t!("Asset pack"),
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "assets" | "asset" | "pack" => Some(Self::Assets),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub tier: Tier,
    pub summary: String,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut id = String::new();
        let mut name = String::new();
        let mut version = String::from("1.0.0");
        let mut tier = None;
        let mut summary = String::new();

        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let Some((key, value)) = trimmed.split_once(':') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim();
            match key.as_str() {
                "id" => id = value.to_owned(),
                "name" => name = value.to_owned(),
                "version" => {
                    if !value.is_empty() {
                        version = value.to_owned();
                    }
                }
                "tier" => {
                    tier = Some(Tier::parse(value).ok_or_else(|| t!("This plugin requires a newer version of rustyteX.").to_owned())?);
                }
                "summary" => summary = value.to_owned(),
                _ => {}
            }
        }

        if !valid_id(&id) {
            return Err(t!("The plugin id is missing or invalid.").to_owned());
        }
        if name.is_empty() {
            return Err(t!("The plugin manifest is missing a name.").to_owned());
        }
        let tier = tier.unwrap_or(Tier::Assets);
        Ok(Self { id, name, version, tier, summary })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_asset_pack_manifests() {
        let asset = Manifest::parse(
            "# comment\nid: academic-starter\nname: Academic Starter Pack\nversion: 1.0.0\ntier: assets\nkind: pack\nsummary: Helpful pack.\n",
        )
        .unwrap();
        assert_eq!(asset.id, "academic-starter");
        assert_eq!(asset.version, "1.0.0");
        assert_eq!(asset.tier, Tier::Assets);
        assert_eq!(asset.summary, "Helpful pack.");
    }

    #[test]
    fn rejects_invalid_or_unsupported_manifests() {
        assert!(!valid_id(""));
        assert!(!valid_id("../bad"));
        assert!(!valid_id("BadCase"));
        assert!(!valid_id("-leading"));
        assert!(valid_id("academic-starter_2"));
        assert!(Manifest::parse("id: ../evil\nname: Evil\n").is_err());
        assert!(Manifest::parse("id: no-name\n").is_err());
        assert!(Manifest::parse("id: word-export\nname: Word\ntier: tool\nrunner: pandoc-docx\n").is_err());
        assert!(Manifest::parse("id: bibtex-clean\nname: BibTeX\ntier: wasm\n").is_err());
    }
}
