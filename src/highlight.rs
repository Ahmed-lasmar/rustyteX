// Lightweight LaTeX syntax coloring for the editor.

use std::ops::Range;

use eframe::egui::text::{ByteIndex, LayoutJob, LayoutSection, TextFormat};
use eframe::egui::{Color32, FontId};

use crate::latex::{literal, Literal};
use crate::math::ENVIRONMENTS;
use crate::theme::Palette;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Syntax {
    #[default]
    Plain,
    Latex,
    Typst,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Text,
    /// Settings in square brackets, such as `[width=3cm]`, and program code.
    Setting,
    Command,
    Argument,
    Math,
    Comment,
    Brace,
}

/// Whether a command's arguments are names, files or settings rather than text.
/// `Some(true)` applies to all consecutive arguments; `Some(false)` only to the first.
fn named_command(name: &str) -> Option<bool> {
    match name {
        "begin"
        | "end"
        | "ref"
        | "eqref"
        | "pageref"
        | "autoref"
        | "cref"
        | "Cref"
        | "nameref"
        | "vref"
        | "label"
        | "cite"
        | "citep"
        | "citet"
        | "Citet"
        | "citeauthor"
        | "citeyear"
        | "autocite"
        | "footcite"
        | "fullcite"
        | "supercite"
        | "parencite"
        | "textcite"
        | "nocite"
        | "bibitem"
        | "gls"
        | "Gls"
        | "glspl"
        | "url"
        | "usepackage"
        | "RequirePackage"
        | "documentclass"
        | "input"
        | "include"
        | "subfile"
        | "includegraphics"
        | "includepdf"
        | "graphicspath"
        | "lstinputlisting"
        | "inputminted"
        | "bibliography"
        | "bibliographystyle"
        | "addbibresource"
        | "hypersetup"
        | "geometry"
        | "lstset"
        | "lstdefinestyle"
        | "lstdefinelanguage"
        | "sisetup"
        | "captionsetup"
        | "setlist"
        | "tikzset"
        | "usetikzlibrary"
        | "pgfplotsset"
        | "tcbset"
        | "tcbuselibrary"
        | "definecolor"
        | "colorlet"
        | "color"
        | "pagecolor"
        | "setlength"
        | "addtolength"
        | "setcounter"
        | "addtocounter"
        | "newcounter"
        | "numberwithin"
        | "hspace"
        | "vspace"
        | "pagestyle"
        | "thispagestyle"
        | "pagenumbering"
        | "selectlanguage"
        | "setmainlanguage"
        | "setdefaultlanguage"
        | "setotherlanguage"
        | "setmainfont"
        | "setsansfont"
        | "setmonofont"
        | "usetheme"
        | "usecolortheme"
        | "usefonttheme"
        | "useinnertheme"
        | "useoutertheme"
        | "setbeamertemplate"
        | "setbeamercolor"
        | "setbeamerfont"
        | "theoremstyle"
        | "DeclareMathOperator"
        | "cmidrule" => Some(true),
        "href" | "hyperref" | "textcolor" | "colorbox" | "newtheorem" | "foreignlanguage" | "newacronym" | "resizebox" | "adjustbox" => {
            Some(false)
        }
        _ => None,
    }
}

/// Drawings, in which most words are commands.
const DRAWINGS: [&str; 4] = ["tikzpicture", "circuitikz", "pgfpicture", "axis"];

/// Whether the arguments of the last command are names.
#[derive(Clone, Copy, Default, PartialEq)]
enum Named {
    #[default]
    No,
    /// An argument may follow, and more behind it.
    Next(bool),
    /// Inside that many braces of an argument.
    Inside(usize, bool),
}

/// The name in the braces at the start of the text. Names are short.
fn argument(text: &str) -> &str {
    let end = text.bytes().take(40).position(|b| b == b'}');
    end.and_then(|end| text[..end].strip_prefix('{')).unwrap_or("")
}

const CHECKPOINT_STRIDE: usize = 8_192;
/// Maximum bytes a LaTeX token can peek ahead (`argument()` takes up to 40 bytes).
const LOOKAHEAD: usize = 48;

const SPECIAL: [bool; 256] = {
    let mut table = [false; 256];
    table[b'%' as usize] = true;
    table[b'\\' as usize] = true;
    table[b'$' as usize] = true;
    table[b'{' as usize] = true;
    table[b'}' as usize] = true;
    table[b'[' as usize] = true;
    table[b']' as usize] = true;
    table[b'\n' as usize] = true;
    table
};

#[derive(Clone, Copy, Default, PartialEq)]
struct State {
    math: bool,
    named: Named,
    setting: bool,
    drawing: bool,
}

#[derive(Clone, Copy)]
struct Checkpoint {
    byte: usize,
    state: State,
}

fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let mut i = 0;
    let n = a.len().min(b.len());
    while i + 8 <= n && a[i..i + 8] == b[i..i + 8] {
        i += 8;
    }
    while i < n && a[i] == b[i] {
        i += 1;
    }
    i
}

/// Lexes LaTeX from `from` up to at least `limit`, emitting runs covering `emit_from..end`.
/// Returns the byte offset where lexing stopped (always `>= limit`).
fn lex_latex(
    text: &str,
    from: Checkpoint,
    limit: usize,
    emit_from: usize,
    checkpoints: &mut Vec<Checkpoint>,
    out: &mut Vec<(usize, Kind)>,
) -> usize {
    let bytes = text.as_bytes();
    let limit = limit.min(bytes.len());
    let mut push = |start: usize, end: usize, kind: Kind| {
        let s = start.max(emit_from);
        if end <= s {
            return;
        }
        let len = end - s;
        match out.last_mut() {
            Some(last) if last.1 == kind => last.0 += len,
            _ => out.push((len, kind)),
        }
    };
    let mut i = from.byte;
    let State { mut math, mut named, mut setting, mut drawing } = from.state;
    // A block of program code that starts after `\begin{…}`.
    let mut code: Option<Range<usize>> = None;
    let mut next_checkpoint = checkpoints.last().map_or(0, |c| c.byte).saturating_add(CHECKPOINT_STRIDE);
    while i < limit {
        if code.is_none() && i >= next_checkpoint {
            checkpoints.push(Checkpoint { byte: i, state: State { math, named, setting, drawing } });
            next_checkpoint = i.saturating_add(CHECKPOINT_STRIDE);
        }
        if let Some(block) = code.take_if(|block| block.start <= i) {
            let end = block.end.max(i);
            push(i, end, Kind::Setting);
            i = end;
            (named, setting, math) = (Named::No, false, false);
            continue;
        }
        // Before `emit_from`, skip spans that cannot change lexer state.
        if i < emit_from && code.is_none() && named == Named::No && !setting {
            let stop = emit_from.min(limit);
            let hit = if !math {
                bytes[i..stop].iter().position(|&b| matches!(b, b'%' | b'\\' | b'$'))
            } else {
                bytes[i..stop].iter().position(|&b| matches!(b, b'%' | b'\\' | b'$' | b'\n'))
            };
            if let Some(rel) = hit {
                i += rel;
            } else {
                i = stop;
                continue;
            }
        }
        let start = i;
        let kind = match bytes[i] {
            b'%' => {
                i += text[i..].find('\n').unwrap_or(text.len() - i);
                Kind::Comment
            }
            b'\\' => {
                i += 1;
                let letters = bytes[i..].iter().take_while(|b| b.is_ascii_alphabetic() || **b == b'@').count();
                if letters > 0 {
                    let name = &text[i..i + letters];
                    if name == "begin" || name.starts_with("verb") || name.starts_with("lstinline") {
                        match literal(text, start) {
                            Some(literal) if name == "begin" => code = Some(literal.code),
                            Some(Literal { code, end }) => {
                                push(start, code.start, Kind::Command);
                                push(code.start, code.end, Kind::Setting);
                                push(code.end, end, Kind::Command);
                                i = end;
                                continue;
                            }
                            None => {}
                        }
                    }
                    // Commands inside an argument belong to it.
                    if !matches!(named, Named::Inside(..)) {
                        named = named_command(name).map_or(Named::No, Named::Next);
                    }
                    i += letters;
                    if name == "begin" || name == "end" {
                        let environment = argument(&text[i..]).trim_end_matches('*');
                        if ENVIRONMENTS.contains(&environment) {
                            math = name == "begin";
                        } else if DRAWINGS.contains(&environment) {
                            drawing = name == "begin";
                        }
                    }
                } else if let Some(c) = text[i..].chars().next() {
                    match c {
                        '[' | '(' => math = true,
                        ']' | ')' => math = false,
                        _ => {}
                    }
                    i += c.len_utf8();
                }
                Kind::Command
            }
            b'$' => {
                i += if bytes.get(i + 1) == Some(&b'$') { 2 } else { 1 };
                math = !math;
                Kind::Math
            }
            b'{' | b'}' | b'[' | b']' => {
                // More arguments may follow directly, as in \begin{tabular}[t]{rcc}.
                let next = matches!(bytes.get(i + 1), Some(b'{' | b'['));
                setting = bytes[i] == b'[' && matches!(named, Named::Next(_));
                named = match (bytes[i], named) {
                    (b'{', Named::Next(more)) => Named::Inside(1, more),
                    (b'{', Named::Inside(depth, more)) => Named::Inside(depth + 1, more),
                    (b'}', Named::Inside(depth, more)) if depth > 1 => Named::Inside(depth - 1, more),
                    (b'}', Named::Inside(_, true)) if next => Named::Next(true),
                    (b'}', _) => Named::No,
                    (b']', Named::Next(_)) if !next => Named::No,
                    (_, state) => state,
                };
                i += 1;
                Kind::Brace
            }
            _ => {
                i += bytes[i..].iter().take_while(|&&b| !SPECIAL[b as usize]).count();
                if i == start {
                    i += 1; // a line break
                            // A blank line ends math, so one missing $ does not color the whole file.
                    if bytes.get(i) == Some(&b'\n') {
                        math = false;
                        named = Named::No;
                        setting = false;
                    }
                }
                match named {
                    Named::Inside(..) => Kind::Argument,
                    _ if setting => Kind::Setting,
                    _ if math => Kind::Math,
                    _ if drawing => Kind::Setting,
                    _ => Kind::Text,
                }
            }
        };
        push(start, i, kind);
    }
    i
}

/// Splits the text into colored runs. The lengths always add up to the length of the text.
#[cfg(test)]
fn runs(text: &str) -> Vec<(usize, Kind)> {
    let mut out = Vec::new();
    let mut checkpoints = vec![Checkpoint { byte: 0, state: State::default() }];
    lex_latex(text, checkpoints[0], text.len(), 0, &mut checkpoints, &mut out);
    out
}

/// Whether a bare link starts here, which Typst does not read as a comment.
fn starts_link(b: &[u8]) -> bool {
    b.starts_with(b"http://") || b.starts_with(b"https://")
}

/// The length of the link at the start of `b`. It may contain brackets that it also closes.
fn link_len(b: &[u8]) -> usize {
    let (mut round, mut square) = (0usize, 0usize);
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'(' => round += 1,
            b'[' => square += 1,
            b')' if round > 0 => round -= 1,
            b']' if square > 0 => square -= 1,
            b')' | b']' | b'"' | b'<' | b'>' => return i,
            c if c.is_ascii_whitespace() => return i,
            _ => {}
        }
    }
    b.len()
}

/// Lightweight Typst syntax coloring over `emit_from..end` (where `end >= limit`).
fn runs_typst_range(text: &str, limit: usize, emit_from: usize, out: &mut Vec<(usize, Kind)>) -> usize {
    let b = text.as_bytes();
    let limit = limit.min(b.len());
    let mut i = 0;
    let push = |out: &mut Vec<(usize, Kind)>, start: usize, end: usize, kind: Kind| {
        let s = start.max(emit_from);
        if end <= s {
            return;
        }
        let len = end - s;
        if let Some((last_len, _)) = out.last_mut().filter(|(_, k)| *k == kind) {
            *last_len += len;
        } else {
            out.push((len, kind));
        }
    };
    while i < limit {
        // Link: https://...
        if starts_link(&b[i..]) {
            let end = i + link_len(&b[i..]);
            push(out, i, end, Kind::Argument);
            i = end;
            continue;
        }
        // Line comment: // ...
        if b[i..].starts_with(b"//") {
            let end = b[i..].iter().position(|&c| c == b'\n').map_or(b.len(), |n| i + n);
            push(out, i, end, Kind::Comment);
            i = end;
            continue;
        }
        // Block comment: /* ... */
        if b[i..].starts_with(b"/*") {
            let mut end = i + 2;
            while end + 1 < b.len() && &b[end..end + 2] != b"*/" {
                end += 1;
            }
            end = (end + 2).min(b.len());
            push(out, i, end, Kind::Comment);
            i = end;
            continue;
        }
        // Headings at start of line: = Heading
        let at_line_start = i == 0 || b[i - 1] == b'\n';
        if at_line_start && b[i] == b'=' {
            let eqs = b[i..].iter().take_while(|&&c| c == b'=').count();
            if b.get(i + eqs) == Some(&b' ') {
                let end = b[i..].iter().position(|&c| c == b'\n').map_or(b.len(), |n| i + n);
                push(out, i, i + eqs, Kind::Command);
                push(out, i + eqs, end, Kind::Argument);
                i = end;
                continue;
            }
        }
        // Escaped character: \x
        if b[i] == b'\\' && i + 1 < b.len() {
            let ch_len = text[i + 1..].chars().next().map_or(1, char::len_utf8);
            push(out, i, i + 1 + ch_len, Kind::Command);
            i += 1 + ch_len;
            continue;
        }
        // Math: $...$
        if b[i] == b'$' {
            let mut end = i + 1;
            while end < b.len() {
                if b[end] == b'\\' && end + 1 < b.len() {
                    end += 2;
                } else if b[end] == b'$' {
                    end += 1;
                    break;
                } else {
                    end += 1;
                }
            }
            push(out, i, end, Kind::Math);
            i = end;
            continue;
        }
        // Raw code: `...`
        if b[i] == b'`' {
            let mut end = i + 1;
            while end < b.len() && b[end] != b'`' {
                end += 1;
            }
            end = (end + 1).min(b.len());
            push(out, i, end, Kind::Setting);
            i = end;
            continue;
        }
        // Code expression / keyword: #ident
        if b[i] == b'#' {
            let end = i + 1 + b[i + 1..].iter().take_while(|&&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-').count();
            push(out, i, end, Kind::Command);
            i = end;
            continue;
        }
        if matches!(b[i], b'{' | b'}' | b'[' | b']' | b'(' | b')') {
            push(out, i, i + 1, Kind::Brace);
            i += 1;
            continue;
        }
        let plain = b[i..]
            .iter()
            .enumerate()
            .take_while(|&(n, &c)| {
                !matches!(c, b'/' | b'\\' | b'$' | b'`' | b'#' | b'{' | b'}' | b'[' | b']' | b'(' | b')' | b'\n' | b'=')
                    && !(c == b'h' && starts_link(&b[i + n..]))
            })
            .count();
        let step = if plain > 0 { plain } else { text[i..].chars().next().map_or(1, char::len_utf8) };
        push(out, i, i + step, Kind::Text);
        i += step;
    }
    i
}

/// Byte ranges of normal text, without commands, math and comments.
#[cfg(test)]
pub fn prose(text: &str) -> Vec<Range<usize>> {
    Cache::default().prose(text, true, &(0..text.len()))
}

/// How many lines above and below the visible ones are colored too.
const AROUND: usize = 250;

/// The colored text of the last frame, which is usually still right.
///
/// Colors do not move any letters. So in long files only the lines around the visible ones have
/// them, because every color is one more piece to go through for each key.
#[derive(Default)]
pub struct Cache {
    syntax: Syntax,
    checkpoints: Vec<Checkpoint>,
    runs: Vec<(usize, Kind)>,
    runs_range: Range<usize>,
    key: Option<(FontId, [Color32; 6], f32)>,
    /// The visible lines of the last frame, and those with colors.
    visible: Range<usize>,
    colored: Range<usize>,
    /// Cached `(line_start, byte_start)` for `colored.start` to skip rescanning the prefix.
    colored_start: Option<(usize, usize)>,
    job: LayoutJob,
}

impl Cache {
    #[cfg(test)]
    pub fn layout(&mut self, text: &str, latex: bool, font: FontId, p: &Palette, wrap_width: f32) -> LayoutJob {
        self.layout_syntax(text, if latex { Syntax::Latex } else { Syntax::Plain }, font, p, wrap_width)
    }

    pub fn layout_syntax(&mut self, text: &str, syntax: Syntax, font: FontId, p: &Palette, wrap_width: f32) -> LayoutJob {
        let key = Some((font.clone(), [p.text, p.command, p.argument, p.math, p.comment, p.muted], wrap_width));
        if self.sync_text(text, syntax) {
            self.key = None;
        }
        // Colored again before the end of the colored lines comes into view.
        let near = self.visible.start.saturating_sub(AROUND / 4)..self.visible.end + AROUND / 4;
        let enough = self.colored.start <= near.start && self.colored.end >= near.end;
        if !enough {
            self.colored = self.visible.start.saturating_sub(AROUND)..self.visible.end + AROUND;
        }
        if !enough || self.key != key {
            let start_byte = match self.colored_start {
                Some((ls, bs)) if ls == self.colored.start && bs <= text.len() => bs,
                _ => lines(text, &(self.colored.start..self.colored.start)).start,
            };
            let colored_bytes = start_byte..start_byte + lines(&text[start_byte..], &(0..self.colored.len())).end;
            self.colored_start = Some((self.colored.start, start_byte));
            self.ensure_runs(text, syntax, colored_bytes.clone());
            layout_into(&mut self.job, self.runs_range.start, &self.runs, colored_bytes, font, p, wrap_width);
            self.key = key;
        }
        self.job.clone()
    }

    /// Remembers which lines are visible, counted from 0. Returns whether all of them have colors.
    pub fn show(&mut self, visible: Range<usize>) -> bool {
        self.visible = visible;
        self.colored.start <= self.visible.start && self.visible.end <= self.colored.end
    }

    /// Normal text in a part of the text, without commands, math and comments.
    #[cfg(test)]
    pub fn prose(&mut self, text: &str, latex: bool, part: &Range<usize>) -> Vec<Range<usize>> {
        self.prose_syntax(text, if latex { Syntax::Latex } else { Syntax::Plain }, part)
    }

    pub fn prose_syntax(&mut self, text: &str, syntax: Syntax, part: &Range<usize>) -> Vec<Range<usize>> {
        if self.sync_text(text, syntax) {
            self.key = None;
        }
        self.ensure_runs(text, syntax, part.clone());
        let mut start = self.runs_range.start;
        let mut out = Vec::new();
        for (len, kind) in &self.runs {
            let range = part.start.max(start)..part.end.min(start + len);
            if *kind == Kind::Text && !range.is_empty() {
                out.push(range);
            }
            start += len;
        }
        out
    }

    /// Updates the cached text and discards stale lexer checkpoints after the common prefix.
    fn sync_text(&mut self, text: &str, syntax: Syntax) -> bool {
        if self.syntax != syntax {
            self.checkpoints.clear();
            self.checkpoints.push(Checkpoint { byte: 0, state: State::default() });
            self.runs.clear();
            self.runs_range = 0..0;
            self.colored_start = None;
            self.job.text.clear();
            self.job.text.push_str(text);
            self.syntax = syntax;
            return true;
        }
        if self.job.text != text {
            let prefix = common_prefix(self.job.text.as_bytes(), text.as_bytes());
            self.checkpoints.retain(|cp| cp.byte == 0 || cp.byte.saturating_add(LOOKAHEAD) <= prefix);
            if self.checkpoints.is_empty() {
                self.checkpoints.push(Checkpoint { byte: 0, state: State::default() });
            }
            if self.colored_start.is_some_and(|(_, bs)| prefix <= bs) {
                self.colored_start = None;
            }
            self.runs.clear();
            self.runs_range = 0..0;
            self.job.text.clear();
            self.job.text.push_str(text);
            return true;
        }
        if self.checkpoints.is_empty() {
            self.checkpoints.push(Checkpoint { byte: 0, state: State::default() });
        }
        false
    }

    fn ensure_runs(&mut self, text: &str, syntax: Syntax, range: Range<usize>) {
        if range.is_empty() || (self.runs_range.start <= range.start && range.end <= self.runs_range.end) {
            return;
        }
        self.runs.clear();
        match syntax {
            Syntax::Plain => {
                self.runs.push((text.len(), Kind::Text));
                self.runs_range = 0..text.len();
            }
            Syntax::Latex => {
                let idx = self.checkpoints.partition_point(|cp| cp.byte <= range.start).saturating_sub(1);
                let cp = self.checkpoints.get(idx).copied().unwrap_or(Checkpoint { byte: 0, state: State::default() });
                let end = lex_latex(text, cp, range.end, range.start, &mut self.checkpoints, &mut self.runs);
                self.runs_range = range.start..end;
            }
            Syntax::Typst => {
                let end = runs_typst_range(text, range.end, range.start, &mut self.runs);
                self.runs_range = range.start..end;
            }
        }
    }
}

/// The byte range of some lines, counted from 0.
pub fn lines(text: &str, lines: &Range<usize>) -> Range<usize> {
    let bytes = text.as_bytes();
    let mut line = 0;
    let mut i = 0;
    let start = if lines.start == 0 {
        0
    } else {
        loop {
            let Some(nl) = bytes[i..].iter().position(|&b| b == b'\n') else {
                return bytes.len()..bytes.len();
            };
            i += nl + 1;
            line += 1;
            if line == lines.start {
                break i;
            }
        }
    };
    if lines.is_empty() {
        return start..start;
    }
    while line < lines.end {
        let Some(nl) = bytes[i..].iter().position(|&b| b == b'\n') else {
            return start..bytes.len();
        };
        i += nl + 1;
        line += 1;
    }
    start..i
}

/// Fills `job.sections` (reusing `job.text` and section capacity) with colors in `colored`.
fn layout_into(
    job: &mut LayoutJob,
    runs_start: usize,
    runs: &[(usize, Kind)],
    colored: Range<usize>,
    font: FontId,
    p: &Palette,
    wrap_width: f32,
) {
    let text_len = job.text.len();
    let line_height = Some((font.size * 1.35).round());
    job.wrap.max_width = wrap_width;
    job.sections.clear();
    let needed = runs.len() + 2;
    if job.sections.capacity() < needed {
        job.sections.reserve(needed);
    }
    let mut add = |range: Range<usize>, color: Color32| {
        if range.is_empty() {
            return;
        }
        if let Some(last) = job.sections.last_mut().filter(|last| last.format.color == color) {
            last.byte_range.end = ByteIndex(range.end);
            return;
        }
        let format = TextFormat { font_id: font.clone(), color, line_height, ..Default::default() };
        job.sections.push(LayoutSection {
            leading_space: 0.0,
            wrap_indent: 0.0,
            byte_range: ByteIndex(range.start)..ByteIndex(range.end),
            format,
        });
    };
    add(0..colored.start, p.text);
    let mut start = runs_start;
    for (len, kind) in runs {
        let end = start + len;
        let color = match kind {
            Kind::Text | Kind::Setting => p.text,
            Kind::Command => p.command,
            Kind::Argument => p.argument,
            Kind::Math => p.math,
            Kind::Comment => p.comment,
            Kind::Brace => p.muted,
        };
        add(start.max(colored.start)..end.min(colored.end), color);
        start = end;
    }
    add(colored.end..text_len, p.text);
    job.debug_sanity_check();
}

/// The text with colors in a part of it.
#[cfg(test)]
fn layout(
    text: &str,
    runs_start: usize,
    runs: &[(usize, Kind)],
    colored: Range<usize>,
    font: FontId,
    p: &Palette,
    wrap_width: f32,
) -> LayoutJob {
    let mut job = LayoutJob { text: text.to_owned(), ..Default::default() };
    layout_into(&mut job, runs_start, runs, colored, font, p, wrap_width);
    job
}

/// Tests that the visible lines look the same as with colors everywhere.
#[cfg(test)]
pub fn check(text: &str, visible: Range<usize>) {
    let p = crate::theme::palette(false);
    let color = |job: &LayoutJob, at: usize| job.sections.iter().find(|s| at < s.byte_range.end.0).map(|s| s.format.color);
    let everything = layout(text, 0, &runs(text), 0..text.len(), FontId::monospace(14.0), p, 700.0);
    let mut cache = Cache::default();
    cache.show(visible.clone());
    let job = cache.layout(text, true, FontId::monospace(14.0), p, 700.0);
    assert!(cache.show(visible.clone()));
    assert_eq!(job.text, text);
    assert_eq!(job.sections.last().map_or(0, |s| s.byte_range.end.0), text.len());
    assert!(job.sections.windows(2).all(|s| s[0].byte_range.end == s[1].byte_range.start));
    for at in lines(text, &visible).step_by(7) {
        assert_eq!(color(&job, at), color(&everything, at), "at {at} of {text:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colored(text: &str) -> Vec<(&str, Kind)> {
        let mut start = 0;
        runs(text)
            .into_iter()
            .map(|(len, kind)| {
                start += len;
                (&text[start - len..start], kind)
            })
            .collect()
    }

    #[test]
    fn colors_latex() {
        assert_eq!(
            colored("\\cite{key} is 5\\% % note\n$x$"),
            [
                ("\\cite", Kind::Command),
                ("{", Kind::Brace),
                ("key", Kind::Argument),
                ("}", Kind::Brace),
                (" is 5", Kind::Text),
                ("\\%", Kind::Command),
                (" ", Kind::Text),
                ("% note", Kind::Comment),
                ("\n", Kind::Text),
                ("$x$", Kind::Math),
            ]
        );
    }

    #[test]
    fn program_code_is_not_latex() {
        assert_eq!(
            colored("\\verb|\\a $x%|, $x$"),
            [("\\verb|", Kind::Command), ("\\a $x%", Kind::Setting), ("|", Kind::Command), (", ", Kind::Text), ("$x$", Kind::Math)]
        );
        let block = "\\begin{lstlisting}[language=C]\nint x = 5 % 2; // {$\n\\end{lstlisting}";
        let shown = colored(block);
        assert_eq!(shown[4], ("[language=C]\nint x = 5 % 2; // {$\n", Kind::Setting));
        assert_eq!(shown[5], ("\\end", Kind::Command));
        // Being written, or with a mistake.
        for text in ["\\verb", "\\verb|", "\\verb|x\ny", "\\begin{verbatim}", "\\lstinline[a", "\\lstinline{$}", "\\verbatiminput{x}"] {
            assert_eq!(colored(text).iter().map(|r| r.0.len()).sum::<usize>(), text.len(), "{text}");
        }
        assert_eq!(colored("\\verb|x\ny").last(), Some(&("\ny", Kind::Text)));
    }

    #[test]
    fn settings_are_not_text() {
        let words = |text| prose(text).into_iter().map(|r| &text[r]).collect::<String>();
        assert_eq!(words("\\hypersetup{pdftitle={A \\b c}, linkcolor=blue}Yes"), "Yes");
        assert_eq!(words("\\textcolor{red}{Yes}\\href{https://a.b}{and}\\setlength{\\parindent}{2 cm}"), "Yesand");
        assert_eq!(words("\\cite[page 5]{key} a \\begin{tikzpicture}\\draw (0,0) node {x};\\end{tikzpicture}b"), " a b");
        assert_eq!(words("\\caption{\\label{fig:a} Yes}"), " Yes");
    }

    #[test]
    fn unfinished_math_ends_at_a_blank_line() {
        assert_eq!(colored("$x\n\ny").last(), Some(&("\n\ny", Kind::Text)));
    }

    #[test]
    fn covers_any_text_exactly() {
        for text in ["", "\\", "é\\é%é", "{[$$", "\\begin", "\\begin{", "a\r\n\r\nb", "\\[ü\\]\n"] {
            assert_eq!(runs(text).iter().map(|r| r.0).sum::<usize>(), text.len(), "{text:?}");
            assert!(colored(text).iter().all(|r| !r.0.is_empty()));
        }
    }

    #[test]
    fn finds_the_place_of_lines() {
        let text = "é\n\nthree\n";
        let part = |from, to| &text[lines(text, &(from..to))];
        assert_eq!((part(0, 1), part(0, 2), part(1, 2), part(2, 3)), ("é\n", "é\n\n", "\n", "three\n"));
        assert_eq!((part(0, 9), part(3, 9), part(7, 9), part(1, 1)), (text, "", "", ""));
        assert_eq!((lines("", &(0..5)), lines("one", &(0..1)), lines("one", &(1..2))), (0..0, 0..3, 3..3));
    }

    #[test]
    fn long_files_have_colors_where_they_are_visible() {
        let text = "Some \\textbf{text}, $x$ and more. % note\n".repeat(2000);
        for visible in [0..40, 900..940, 1980..2001] {
            check(&text, visible);
        }
        let p = crate::theme::palette(false);
        let mut cache = Cache::default();
        let shown = |cache: &mut Cache, text: &str, visible: Range<usize>| {
            let before = cache.show(visible);
            let count = cache.layout(text, true, FontId::monospace(14.0), p, 700.0).sections.len();
            (before, count < 8000)
        };
        assert_eq!(shown(&mut cache, &text, 0..40), (false, true), "the first time");
        assert_eq!(shown(&mut cache, &text, 100..140), (true, true), "scrolling has no gaps");
        assert_eq!(shown(&mut cache, &text, 240..280), (true, true), "scrolling has no gaps");
        assert_eq!(shown(&mut cache, &text, 1500..1540), (false, true), "a jump needs new colors");
        assert_eq!(shown(&mut cache, &text.replace("Some", "Any"), 1500..1540), (true, true), "after writing");
        // Colors do not change the size of the text.
        let lines = |colored| layout(&text, 0, &runs(&text), colored, FontId::monospace(14.0), p, 200.0);
        let mut heights = Vec::new();
        let _ = eframe::egui::Context::default().run_ui(Default::default(), |ui| {
            heights = [0..0, 0..text.len()].map(|c| ui.fonts_mut(|f| f.layout_job(lines(c))).rect).to_vec();
        });
        assert_eq!(heights[0], heights[1]);
    }

    #[test]
    fn incremental_edits_match_full_lexing() {
        let p = crate::theme::palette(false);
        let font = FontId::monospace(14.0);
        let mut text = "Some \\textbf{text}, $x$ and \\verb@a$b@ here. % note\n".repeat(700);
        let mut cache = Cache::default();
        let verify = |cache: &mut Cache, text: &str, visible: Range<usize>| {
            cache.show(visible.clone());
            let job = cache.layout(text, true, font.clone(), p, 700.0);
            let full = layout(text, 0, &runs(text), 0..text.len(), font.clone(), p, 700.0);
            let color = |j: &LayoutJob, at: usize| j.sections.iter().find(|s| at < s.byte_range.end.0).map(|s| s.format.color);
            let part = lines(text, &visible);
            for at in part.clone().step_by(5) {
                assert_eq!(color(&job, at), color(&full, at), "color mismatch at byte {at}");
            }
            let got_prose = cache.prose(text, true, &part);
            let mut full_cache = Cache::default();
            let exp_prose = full_cache.prose(text, true, &part);
            assert_eq!(got_prose, exp_prose, "prose mismatch for {visible:?}");
        };
        verify(&mut cache, &text, 300..360);
        // Edit near the middle of the file.
        let mid = text.len() / 2;
        let mid = (0..=mid).rev().find(|&i| text.is_char_boundary(i)).unwrap();
        text.replace_range(mid..mid, "\n\n$open\n");
        verify(&mut cache, &text, 300..360);
        // Edit right at a CHECKPOINT_STRIDE boundary.
        let at = CHECKPOINT_STRIDE.min(text.len());
        let at = (0..=at).rev().find(|&i| text.is_char_boundary(i)).unwrap();
        text.replace_range(at..at, "\\begin{verbatim}\n$x$\n\\end{verbatim}\n");
        verify(&mut cache, &text, 140..200);
        // Break the verbatim closing tag after it was cached.
        let end = text.find("\\end{verbatim}").unwrap();
        text.replace_range(end..end + 14, "\\end{verbatix}");
        verify(&mut cache, &text, 140..360);
        // Edit at the start of the file.
        text.replace_range(0..0, "$x ");
        verify(&mut cache, &text, 0..40);
        // Typst incremental check.
        let typst = "= Heading\nSome text with `code` and $math$ and #emph[hi]. // note\n".repeat(40);
        let mut typst_cache = Cache::default();
        typst_cache.show(10..30);
        let job = typst_cache.layout_syntax(&typst, Syntax::Typst, font, p, 700.0);
        let mut full_runs = Vec::new();
        runs_typst_range(&typst, typst.len(), 0, &mut full_runs);
        let full = layout(&typst, 0, &full_runs, 0..typst.len(), FontId::monospace(14.0), p, 700.0);
        let color = |j: &LayoutJob, at: usize| j.sections.iter().find(|s| at < s.byte_range.end.0).map(|s| s.format.color);
        for at in lines(&typst, &(10..30)).step_by(3) {
            assert_eq!(color(&job, at), color(&full, at), "typst color mismatch at byte {at}");
        }
    }

    #[test]
    fn typst_links_are_not_comments() {
        let text = "See https://typst.app/docs and #link(\"https://a.b/c\")[here] // note";
        let prose: String = Cache::default().prose_syntax(text, Syntax::Typst, &(0..text.len())).into_iter().map(|r| &text[r]).collect();
        assert!(prose.contains(" and ") && prose.contains("here"), "{prose}");
        assert!(!prose.contains("typst.app") && !prose.contains("note"), "{prose}");
    }
}
