// Zero-dependency `plugin.txt` manifest parser and writer. Format mirrors `template.txt`:
// simple `key: value` lines, ignoring empty lines and `#` comments.

use std::fmt::Write as _;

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
    /// Zero-code pack of templates, spell-check dictionaries, and snippets.
    Assets,
    /// External CLI program running on a background thread.
    Tool,
    /// Sandboxed WebAssembly module executed with `wasmi`.
    Wasm,
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Assets => "assets",
            Self::Tool => "tool",
            Self::Wasm => "wasm",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Assets => t!("Asset pack"),
            Self::Tool => t!("External tool"),
            Self::Wasm => t!("WebAssembly"),
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "assets" | "asset" | "pack" => Some(Self::Assets),
            "tool" | "cli" => Some(Self::Tool),
            "wasm" | "webassembly" => Some(Self::Wasm),
            _ => None,
        }
    }
}

/// Where a plugin surfaces in rustyteX.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Asset pack (templates, dictionaries, snippets).
    Pack,
    /// Runs from the Plugins menu and Command Palette.
    Action,
    /// Appears under File right below Export PDF….
    Exporter,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pack => "pack",
            Self::Action => "action",
            Self::Exporter => "exporter",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pack" | "assets" => Some(Self::Pack),
            "action" | "tool" => Some(Self::Action),
            "exporter" | "export" => Some(Self::Exporter),
            _ => None,
        }
    }
}

/// Which buffer text a Tier 3 `.wasm` plugin receives as its primary input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WasmInput {
    Document,
    Selection,
}

impl WasmInput {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Document => "document",
            Self::Selection => "selection",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "document" | "file" | "buffer" => Some(Self::Document),
            "selection" | "selected" => Some(Self::Selection),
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
    pub kind: Kind,
    pub summary: String,
    pub menu: String,
    pub command: String,
    pub extension: String,
    pub filter_name: String,
    pub program: String,
    pub args: String,
    pub runner: String,
    pub wasm: String,
    pub input: WasmInput,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut id = String::new();
        let mut name = String::new();
        let mut version = String::from("1.0.0");
        let mut tier = None;
        let mut kind = None;
        let mut summary = String::new();
        let mut menu = String::new();
        let mut command = String::new();
        let mut extension = String::new();
        let mut filter_name = String::new();
        let mut program = String::new();
        let mut args = String::new();
        let mut runner = String::new();
        let mut wasm = String::new();
        let mut input = WasmInput::Document;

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
                    tier = Some(Tier::parse(value).ok_or_else(|| t!("Unknown plugin tier: {tier}.", tier = value))?);
                }
                "kind" => {
                    kind = Some(Kind::parse(value).ok_or_else(|| t!("Unknown plugin kind: {kind}.", kind = value))?);
                }
                "summary" => summary = value.to_owned(),
                "menu" => menu = value.to_owned(),
                "command" => command = value.to_owned(),
                "extension" => extension = value.trim_start_matches('.').to_ascii_lowercase(),
                "filter" => filter_name = value.to_owned(),
                "program" => program = value.to_owned(),
                "args" => args = value.to_owned(),
                "runner" => runner = value.to_owned(),
                "wasm" => wasm = value.to_owned(),
                "input" => {
                    input = WasmInput::parse(value).ok_or_else(|| t!("Unknown plugin input mode: {mode}.", mode = value))?;
                }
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
        let kind = kind.unwrap_or(match tier {
            Tier::Assets => Kind::Pack,
            Tier::Tool | Tier::Wasm => Kind::Action,
        });
        if menu.is_empty() {
            menu.clone_from(&name);
        }
        if command.is_empty() {
            command = menu.trim_end_matches('…').to_owned();
        }
        if kind == Kind::Exporter {
            let safe_ext = !extension.is_empty() && extension.len() <= 16 && extension.bytes().all(|b| b.is_ascii_alphanumeric());
            if !safe_ext {
                return Err(t!("Exporter plugins must specify a simple file extension.").to_owned());
            }
            if filter_name.is_empty() {
                filter_name = format!("{} document", extension.to_ascii_uppercase());
            }
        }
        if tier == Tier::Tool && runner.is_empty() && program.is_empty() {
            return Err(t!("Tool plugins must specify a program or runner.").to_owned());
        }
        if tier == Tier::Wasm {
            if wasm.is_empty() {
                wasm = String::from("plugin.wasm");
            }
            if wasm.contains('/') || wasm.contains('\\') || wasm.contains("..") {
                return Err(t!("The plugin WebAssembly filename is invalid.").to_owned());
            }
        }
        Ok(Self { id, name, version, tier, kind, summary, menu, command, extension, filter_name, program, args, runner, wasm, input })
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "id: {}", self.id);
        let _ = writeln!(out, "name: {}", self.name);
        let _ = writeln!(out, "version: {}", self.version);
        let _ = writeln!(out, "tier: {}", self.tier.as_str());
        let _ = writeln!(out, "kind: {}", self.kind.as_str());
        if !self.summary.is_empty() {
            let _ = writeln!(out, "summary: {}", self.summary);
        }
        if !self.menu.is_empty() {
            let _ = writeln!(out, "menu: {}", self.menu);
        }
        if !self.command.is_empty() {
            let _ = writeln!(out, "command: {}", self.command);
        }
        if !self.extension.is_empty() {
            let _ = writeln!(out, "extension: {}", self.extension);
        }
        if !self.filter_name.is_empty() {
            let _ = writeln!(out, "filter: {}", self.filter_name);
        }
        if !self.program.is_empty() {
            let _ = writeln!(out, "program: {}", self.program);
        }
        if !self.args.is_empty() {
            let _ = writeln!(out, "args: {}", self.args);
        }
        if !self.runner.is_empty() {
            let _ = writeln!(out, "runner: {}", self.runner);
        }
        if !self.wasm.is_empty() {
            let _ = writeln!(out, "wasm: {}", self.wasm);
        }
        if self.tier == Tier::Wasm {
            let _ = writeln!(out, "input: {}", self.input.as_str());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_three_tiers_and_round_trips() {
        let asset = Manifest::parse(
            "# comment\nid: academic-starter\nname: Academic Starter Pack\nversion: 1.2.0\ntier: assets\nkind: pack\nsummary: Helpful pack.\n",
        )
        .unwrap();
        assert_eq!(asset.tier, Tier::Assets);
        assert_eq!(asset.kind, Kind::Pack);
        assert_eq!(Manifest::parse(&asset.to_text()).unwrap(), asset);

        let tool = Manifest::parse(
            "id: word-export\nname: Export as Word (.docx)\nversion: 3.15\ntier: tool\nkind: exporter\nmenu: Export as Word (.docx)…\nextension: docx\nfilter: Word document\nprogram: pandoc\nrunner: pandoc-docx\n",
        )
        .unwrap();
        assert_eq!(tool.tier, Tier::Tool);
        assert_eq!(tool.kind, Kind::Exporter);
        assert_eq!(tool.extension, "docx");
        assert_eq!(tool.command, "Export as Word (.docx)");
        assert_eq!(Manifest::parse(&tool.to_text()).unwrap(), tool);

        let wasm =
            Manifest::parse("id: bibtex-clean\nname: Clean & Format BibTeX\nversion: 1.0.0\ntier: wasm\nkind: action\ninput: selection\n")
                .unwrap();
        assert_eq!(wasm.tier, Tier::Wasm);
        assert_eq!(wasm.wasm, "plugin.wasm");
        assert_eq!(wasm.input, WasmInput::Selection);
        assert_eq!(Manifest::parse(&wasm.to_text()).unwrap(), wasm);
    }

    #[test]
    fn rejects_invalid_manifests() {
        assert!(!valid_id(""));
        assert!(!valid_id("../bad"));
        assert!(!valid_id("BadCase"));
        assert!(!valid_id("-leading"));
        assert!(valid_id("word-export_2"));
        assert!(Manifest::parse("id: ../evil\nname: Evil\n").is_err());
        assert!(Manifest::parse("id: no-name\n").is_err());
        assert!(Manifest::parse("id: bad-exp\nname: X\ntier: tool\nkind: exporter\nprogram: p\nextension: ../x\n").is_err());
        assert!(Manifest::parse("id: bad-tool\nname: X\ntier: tool\n").is_err());
        assert!(Manifest::parse("id: bad-wasm\nname: X\ntier: wasm\nwasm: ../a.wasm\n").is_err());
    }
}
