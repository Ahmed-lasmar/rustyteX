// Sources: when BibTeX or Biber has to run, and what it says.

use super::*;

const LARGEST_BIB_FILE: u64 = 32 << 20;
const LARGEST_BIB_TOTAL: u64 = 64 << 20;
const MOST_BIB_FILES: usize = 64;

fn safe_file_in(root: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel.contains('\0') {
        return None;
    }
    let canon_root = root.canonicalize().ok()?;
    let mut cur = root.to_path_buf();
    let mut saw_normal = false;
    for component in Path::new(rel).components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::Normal(part) => {
                saw_normal = true;
                cur.push(part);
                if fs::symlink_metadata(&cur).ok()?.file_type().is_symlink() {
                    return None;
                }
            }
            std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_) => return None,
        }
    }
    let meta = fs::symlink_metadata(&cur).ok()?;
    if !saw_normal || meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    cur.parent()?.canonicalize().ok()?.starts_with(&canon_root).then_some(cur)
}

fn read_bounded(root: &Path, rel: &str, max_bytes: u64) -> Option<Vec<u8>> {
    let path = safe_file_in(root, rel)?;
    if fs::symlink_metadata(&path).ok()?.len() > max_bytes {
        return None;
    }
    let mut buf = Vec::new();
    File::open(&path).ok()?.take(max_bytes + 1).read_to_end(&mut buf).ok()?;
    (buf.len() as u64 <= max_bytes).then_some(buf)
}

fn copy_bounded(from: &Path, to: &Path, file_limit: u64, remaining: &mut u64, allow_symlinks: bool) -> io::Result<()> {
    let max = file_limit.min(*remaining);
    let meta = if allow_symlinks { fs::metadata(from)? } else { fs::symlink_metadata(from)? };
    if !meta.file_type().is_file() || meta.len() > max {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "bibliography file rejected"));
    }
    let mut reader = File::open(from)?.take(max + 1);
    let mut out = File::create(to)?;
    let written = io::copy(&mut reader, &mut out)?;
    if written > max {
        let _ = fs::remove_file(to);
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "bibliography file too large"));
    }
    *remaining -= written;
    Ok(())
}

fn is_remote_or_unc(name: &str) -> bool {
    name.contains("://")
        || name.starts_with("\\\\")
        || name.starts_with("//")
        || matches!(
            Path::new(name).components().next(),
            Some(std::path::Component::Prefix(p))
                if matches!(
                    p.kind(),
                    std::path::Prefix::UNC(..) | std::path::Prefix::VerbatimUNC(..) | std::path::Prefix::DeviceNS(..)
                )
        )
}

fn harmless_tex_bib_name(name: &str) -> bool {
    !name.is_empty()
        && !is_remote_or_unc(name)
        && !name.contains(['\\', '/'])
        && Path::new(name).components().all(|c| matches!(c, std::path::Component::Normal(_)))
}

fn exists_in_project(project: &Path, name: &str) -> bool {
    fs::symlink_metadata(project.join(name)).is_ok()
        || (!name.ends_with(".bib") && fs::symlink_metadata(project.join(format!("{name}.bib"))).is_ok())
}

struct StagedBibliography {
    folder: PathBuf,
    names: Vec<String>,
    unreadable: Vec<String>,
    skipped: Vec<String>,
}

/// BibTeX and Biber cannot open every file: accents are a problem on Windows, and characters such as
/// `$` everywhere. This makes a folder in which everything they need has a simple name, and the
/// document is called `b`. Returns the folder, and the real names of the .bib files.
#[cfg(test)]
pub fn plain_names(project: &Path, out_dir: &Path, job: &str, biber: bool, shared: bool) -> Option<(PathBuf, Vec<String>)> {
    stage_bibliography(project, out_dir, job, biber, shared).map(|s| (s.folder, s.names))
}

fn stage_bibliography(project: &Path, out_dir: &Path, job: &str, biber: bool, shared: bool) -> Option<StagedBibliography> {
    let folder = out_dir.with_extension("bibliography");
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).ok()?;
    let mut names: Vec<String> = Vec::new();
    let mut unreadable: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut remaining = LARGEST_BIB_TOTAL;
    let note_unique = |list: &mut Vec<String>, message: String| {
        if !list.contains(&message) {
            list.push(message);
        }
    };
    let mut resolve_bib = |raw_name: &str, candidates: &[&str]| -> Result<Option<String>, ()> {
        if candidates.iter().all(|c| c.is_empty()) || candidates.iter().any(|c| c.contains('\0')) {
            return Err(());
        }
        if candidates.iter().any(|c| is_remote_or_unc(c)) {
            note_unique(
                &mut skipped,
                t!(
                    "The bibliography {name} was skipped, because rustyteX only reads local files. Save a copy on your computer instead.",
                    name = raw_name
                ),
            );
            return Err(());
        }
        for cand in candidates {
            if let Some(known) = names.iter().position(|n| n == cand) {
                return Ok(Some(format!("b{known}")));
            }
        }
        let found = candidates.iter().find_map(|cand| {
            let src = safe_file_in(project, cand).or_else(|| {
                if shared {
                    return None;
                }
                let candidate = project.join(cand);
                fs::metadata(&candidate).is_ok_and(|m| m.is_file()).then_some(candidate)
            })?;
            Some((*cand, src))
        });
        let Some((cand, src)) = found else {
            if harmless_tex_bib_name(raw_name) && !exists_in_project(project, raw_name) {
                return Ok(None);
            }
            if shared {
                note_unique(
                    &mut skipped,
                    t!(
                        "The bibliography {name} was skipped, because shared projects can only use files inside the project folder. Copy it into the project folder to use it here.",
                        name = raw_name
                    ),
                );
            } else {
                note_unique(&mut unreadable, raw_name.trim_start_matches("./").to_owned());
            }
            return Err(());
        };
        if names.len() >= MOST_BIB_FILES {
            note_unique(
                &mut skipped,
                t!("The bibliography {name} was skipped, because it is too large. Split it into smaller .bib files.", name = raw_name),
            );
            return Err(());
        }
        let number = names.len();
        let dest = folder.join(format!("b{number}.bib"));
        match patiently(|| copy_bounded(&src, &dest, LARGEST_BIB_FILE, &mut remaining, !shared)) {
            Ok(()) => {
                names.push(cand.to_owned());
                Ok(Some(format!("b{number}")))
            }
            Err(e) if e.kind() == io::ErrorKind::InvalidInput => {
                note_unique(
                    &mut skipped,
                    t!("The bibliography {name} was skipped, because it is too large. Split it into smaller .bib files.", name = raw_name),
                );
                Err(())
            }
            Err(_) => {
                let clean = src
                    .strip_prefix(project)
                    .ok()
                    .and_then(|p| p.to_str())
                    .map(|s| s.replace('\\', "/"))
                    .unwrap_or_else(|| raw_name.trim_start_matches("./").to_owned());
                note_unique(&mut unreadable, clean);
                Err(())
            }
        }
    };
    if biber {
        let bytes = read_bounded(out_dir, &format!("{job}.bcf"), LARGEST_BIB_FILE)?;
        let control = String::from_utf8_lossy(&bytes);
        let (mut text, mut rest) = (String::new(), &*control);
        while let Some(at) = rest.find("<bcf:datasource") {
            let start = at + rest[at..].find('>')? + 1;
            let end = start + rest[start..].find('<')?;
            let name = &rest[start..end];
            text += &rest[..start];
            let unescaped = name.replace("&amp;", "&");
            let chosen = if unescaped != name { resolve_bib(name, &[name, &unescaped]) } else { resolve_bib(name, &[name]) };
            match chosen {
                Ok(Some(simple)) => text += &format!("{simple}.bib"),
                Ok(None) => text += name,
                Err(()) => {}
            }
            rest = &rest[end..];
        }
        fs::write(folder.join("b.bcf"), text + rest).ok()?;
        return Some(StagedBibliography { folder, names, unreadable, skipped });
    }
    let mut lines = Vec::new();
    bibtex_lines(out_dir, &format!("{job}.aux"), 0, &mut lines);
    let mut text = "\\relax\n".to_owned();
    for line in &lines {
        let Some(list) = line.strip_prefix("\\bibdata{").and_then(|l| l.strip_suffix('}')) else {
            text += &format!("{line}\n");
            continue;
        };
        let files: Vec<String> = list
            .split(',')
            .filter_map(|name| {
                let name = name.trim().trim_matches('"');
                let file = if name.ends_with(".bib") { name.to_owned() } else { format!("{name}.bib") };
                match resolve_bib(name, &[&file]) {
                    Ok(Some(simple)) => Some(simple),
                    Ok(None) => Some(name.to_owned()),
                    Err(()) => None,
                }
            })
            .collect();
        if !files.is_empty() {
            text += &format!("\\bibdata{{{}}}\n", files.join(","));
        }
    }
    let mut bst_count = 0usize;
    for item in crate::project::list_tree(project).iter().filter(|i| i.rel.ends_with(".bst")) {
        if bst_count >= MOST_BIB_FILES || remaining == 0 {
            break;
        }
        let name = Path::new(&item.rel).file_name()?;
        if let Some(src) = safe_file_in(project, &item.rel) {
            if copy_bounded(&src, &folder.join(name), LARGEST_BIB_FILE, &mut remaining, false).is_ok() {
                bst_count += 1;
            }
        }
    }
    fs::write(folder.join("b.aux"), text).ok()?;
    Some(StagedBibliography { folder, names, unreadable, skipped })
}

/// Everything BibTeX reads from the notes of the document, also from those of its chapters.
pub fn bibtex_lines(out_dir: &Path, name: &str, depth: usize, lines: &mut Vec<String>) {
    let aux = read_bounded(out_dir, name, LARGEST_BIB_FILE).unwrap_or_default();
    for line in String::from_utf8_lossy(&aux).lines() {
        match line.strip_prefix("\\@input{").and_then(|l| l.strip_suffix('}')) {
            Some(inner) if depth < 5 => bibtex_lines(out_dir, inner.trim_matches('"'), depth + 1, lines),
            _ if ["\\citation{", "\\bibstyle{", "\\bibdata{"].iter().any(|c| line.starts_with(c)) => lines.push(line.to_owned()),
            _ => {}
        }
    }
}

/// Runs BibTeX or Biber when the first pass shows that the document needs it.
/// Returns the tool's output, or None if the document has no bibliography.
pub fn run_bibliography(texbin: &Path, project: &Path, out_dir: &Path, job: &str, shared: bool, stop: &Stop) -> Option<String> {
    let tool = if out_dir.join(format!("{job}.bcf")).is_file() {
        "biber"
    } else {
        let aux = fs::read(out_dir.join(format!("{job}.aux"))).ok()?;
        if !String::from_utf8_lossy(&aux).contains("\\bibdata{") {
            return None;
        }
        "bibtex"
    };
    // For files with only a part of their path. A trailing separator keeps the default search path.
    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut search = project.as_os_str().to_owned();
    search.push(sep);
    let program = texbin.join(format!("{tool}{}", std::env::consts::EXE_SUFFIX));
    let log_path = out_dir.join("__bib.log");
    // Not in the output folder, also because Biber starts kpsewhich, and the document chooses the
    // names of the files that it writes there.
    let Some(StagedBibliography { folder, names, unreadable, skipped }) =
        stage_bibliography(project, out_dir, job, tool == "biber", shared)
    else {
        return Some(format!("\nCould not run {tool}, because its files could not be written.\n"));
    };
    let outcome = File::create(&log_path).and_then(|out| {
        let err = out.try_clone()?;
        let mut child = tex_command(&program, texbin)
            .arg("b")
            .current_dir(&folder)
            .env("BIBINPUTS", &search)
            .env("BSTINPUTS", &search)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn()?;
        Ok(wait_or_stop(&mut child, None, stop))
    });
    let mut log = format!("\n--- {tool} ---\n");
    log.push_str(&read_lossy(&log_path));
    for kind in ["bbl", "blg"] {
        let _ = fs::copy(folder.join(format!("b.{kind}")), out_dir.join(format!("{job}.{kind}")));
    }
    let _ = fs::remove_dir_all(folder);
    for (i, name) in names.iter().enumerate().rev() {
        log = log.replace(&format!("b{i}.bib"), name);
    }
    // BibTeX stops there without a clear word.
    for item in crate::project::list_tree(project).iter().filter(|i| tool == "bibtex" && i.rel.ends_with(".bib")) {
        if log.contains(&item.rel) && File::open(project.join(&item.rel)).is_err() {
            log.push_str(&format!("\nI couldn't open database file {}\n", item.rel));
        }
    }
    for rel in unreadable {
        let marker = format!("I couldn't open database file {rel}");
        if !log.contains(&marker) {
            log.push_str(&format!("\n{marker}\n"));
        }
    }
    for msg in skipped {
        log.push_str(&own_line("", &msg));
    }
    let shown = if tool == "biber" { "Biber" } else { "BibTeX" };
    match outcome {
        Ok((_, true)) => log.push_str(&format!("\n{tool} timed out.\n")),
        Ok(_) => log.push_str(&needs_library(shown, &log).unwrap_or_default()),
        Err(e) => log.push_str(&not_started(shown, &e)),
    }
    Some(log)
}

/// The files that LaTeX writes in one run and reads in the next.
pub type Notes = std::collections::BTreeMap<PathBuf, Vec<u8>>;

pub fn notes(folder: &Path) -> Notes {
    // Everything else is output that no later run reads.
    const OUTPUT: [&str; 8] = ["fmt", "pdf", "log", "synctex", "xdv", "blg", "gz", "fls"];
    let mut found = Notes::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(next) = folders.pop() {
        for entry in fs::read_dir(&next).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push(path);
            } else if !path.extension().is_some_and(|e| OUTPUT.iter().any(|o| e == *o)) {
                if let Ok(bytes) = fs::read(&path) {
                    found.insert(path, bytes);
                }
            }
        }
    }
    found
}

/// Everything a bibliography depends on: the citations and the `.bib` and `.bst` files.
pub fn bibliography_input(notes: &Notes, project: &Path) -> Vec<u8> {
    let mut input = Vec::new();
    for (path, bytes) in notes {
        if path.extension().is_some_and(|e| e == "bcf") {
            input.extend(bytes);
        } else if path.extension().is_some_and(|e| e == "aux") {
            let text = String::from_utf8_lossy(bytes);
            for line in text.lines().filter(|l| ["\\citation", "\\bibdata", "\\bibstyle"].iter().any(|c| l.starts_with(c))) {
                input.extend(line.as_bytes());
            }
        }
    }
    let mut remaining = LARGEST_BIB_TOTAL;
    let mut count = 0usize;
    for item in crate::project::list_tree(project) {
        if count >= MOST_BIB_FILES || remaining == 0 {
            break;
        }
        if !item.is_dir && (item.rel.ends_with(".bib") || item.rel.ends_with(".bst")) {
            if let Some(bytes) = read_bounded(project, &item.rel, LARGEST_BIB_FILE.min(remaining)) {
                remaining -= bytes.len() as u64;
                count += 1;
                input.extend(item.rel.as_bytes());
                input.extend(bytes);
            }
        }
    }
    input
}

/// Whether the error is in a file from an earlier run, and not in the document.
pub fn blames_notes(log: &str) -> bool {
    let kinds = [".aux:", ".toc:", ".out:", ".bbl:", ".lof:", ".lot:", ".nav:"];
    log.contains("File ended while scanning") || log.lines().any(|l| kinds.iter().any(|k| l.contains(k)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_names_and_inputs_stay_inside_project() {
        let base = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-bib-safe");
        let (project, out) = (base.join("project"), base.join("out"));
        fs::create_dir_all(project.join("sub")).unwrap();
        fs::create_dir_all(&out).unwrap();
        let secret = base.join("secret.bib");
        fs::write(&secret, "SECRET").unwrap();
        fs::write(base.join("outside.aux"), "\\bibdata{../secret}\n").unwrap();
        fs::write(project.join("refs.bib"), "@book{a}").unwrap();
        fs::write(project.join("sub/réfs & 1.bib"), "@book{b}").unwrap();
        fs::write(project.join("style.bst"), "BST").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&secret, project.join("link.bib")).unwrap();
            std::os::unix::fs::symlink(&secret, project.join("link.bst")).unwrap();
        }

        // Shared Biber: allows valid project files (including &amp; unescaping and ./ prefix) and
        // harmless TeX-tree names, while skipping external, remote/UNC, and symlinked entries with clear messages.
        let bcf = format!(
            "<bcf:datasource>./refs.bib</bcf:datasource>\
             <bcf:datasource>sub/réfs &amp; 1.bib</bcf:datasource>\
             <bcf:datasource>xampl.bib</bcf:datasource>\
             <bcf:datasource>../secret.bib</bcf:datasource>\
             <bcf:datasource>{}</bcf:datasource>\
             <bcf:datasource>\\\\server\\share\\a.bib</bcf:datasource>\
             <bcf:datasource>https://evil.example/a.bib</bcf:datasource>\
             <bcf:datasource>link.bib</bcf:datasource>",
            secret.display()
        );
        fs::write(out.join("main.bcf"), bcf).unwrap();
        let StagedBibliography { folder, names, skipped, .. } = stage_bibliography(&project, &out, "main", true, true).unwrap();
        let rewritten = fs::read_to_string(folder.join("b.bcf")).unwrap();
        assert_eq!(names, ["./refs.bib", "sub/réfs & 1.bib"]);
        assert!(rewritten.contains("b0.bib") && rewritten.contains("b1.bib") && rewritten.contains("xampl.bib"));
        assert!(!rewritten.contains("secret.bib") && !rewritten.contains("evil.example") && !rewritten.contains("server"));
        assert!(skipped.iter().any(|m| m.contains("../secret.bib") && m.contains("shared projects")));
        assert!(skipped.iter().any(|m| m.contains("https://evil.example/a.bib") && m.contains("only reads local files")));
        assert!(skipped.iter().any(|m| m.contains("\\\\server\\share\\a.bib") && m.contains("only reads local files")));
        let rendered_log: String = skipped.iter().map(|m| own_line("", m)).collect();
        let found = crate::help::problems(&rendered_log, &project, "main.tex");
        assert!(found.iter().any(|p| p.title.contains("../secret.bib") && p.advice.contains("Copy it into the project folder")));
        #[cfg(unix)]
        {
            assert!(!rewritten.contains("link.bib"));
            assert!(skipped.iter().any(|m| m.contains("link.bib") && m.contains("shared projects")));
        }
        #[cfg(not(unix))]
        assert!(rewritten.contains("link.bib"));

        // Local (non-shared) Biber: allows ../secret.bib and absolute path, still rejects remote/UNC.
        let StagedBibliography { folder, names, skipped, .. } = stage_bibliography(&project, &out, "main", true, false).unwrap();
        let rewritten = fs::read_to_string(folder.join("b.bcf")).unwrap();
        assert!(names.contains(&"../secret.bib".to_owned()) && names.contains(&secret.display().to_string()));
        assert!(!rewritten.contains("evil.example") && !rewritten.contains("server"));
        assert!(skipped.iter().any(|m| m.contains("https://evil.example/a.bib")));
        assert!(skipped.iter().any(|m| m.contains("\\\\server\\share\\a.bib")));
        assert!(!skipped.iter().any(|m| m.contains("../secret.bib")));

        // Shared BibTeX: blocks escaping \@input and external \bibdata entries, keeps safe project files and xampl.
        let aux = format!(
            "\\@input{{../outside.aux}}\n\\bibdata{{refs,../secret,{},xampl,link,https://evil.example/a}}\n",
            secret.with_extension("").display()
        );
        fs::write(out.join("main.aux"), aux).unwrap();
        let StagedBibliography { folder, names, skipped, .. } = stage_bibliography(&project, &out, "main", false, true).unwrap();
        let rewritten = fs::read_to_string(folder.join("b.aux")).unwrap();
        assert_eq!(names, ["refs.bib"]);
        assert!(!rewritten.contains("secret") && !rewritten.contains("evil.example"));
        assert!(skipped.iter().any(|m| m.contains("../secret") && m.contains("shared projects")));
        assert!(skipped.iter().any(|m| m.contains("https://evil.example/a") && m.contains("only reads local files")));
        #[cfg(unix)]
        {
            assert!(rewritten.contains("\\bibdata{b0,xampl}"));
            assert!(!rewritten.contains("link"));
        }
        #[cfg(not(unix))]
        assert!(rewritten.contains("\\bibdata{b0,xampl,link}"));
        assert!(folder.join("style.bst").is_file());
        #[cfg(unix)]
        assert!(!folder.join("link.bst").exists());

        // Local (non-shared) BibTeX: allows ../secret and absolute path, still blocks escaping \@input and remote URLs.
        let StagedBibliography { folder, names, skipped, .. } = stage_bibliography(&project, &out, "main", false, false).unwrap();
        let rewritten = fs::read_to_string(folder.join("b.aux")).unwrap();
        assert!(names.contains(&"refs.bib".to_owned()));
        assert!(names.contains(&"../secret.bib".to_owned()));
        assert!(names.contains(&secret.to_string_lossy().into_owned()));
        assert!(!rewritten.contains("evil.example"));
        assert!(skipped.iter().any(|m| m.contains("https://evil.example/a")));
        assert!(!skipped.iter().any(|m| m.contains("../secret")));
        assert!(plain_names(&project, &out, "main", false, true).is_some());

        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let lock = fs::OpenOptions::new().read(true).share_mode(0).open(project.join("refs.bib")).unwrap();
            fs::write(out.join("locked.aux"), "\\bibdata{refs}\n").unwrap();
            let StagedBibliography { folder: locked_folder, names: locked_names, unreadable, .. } =
                stage_bibliography(&project, &out, "locked", false, false).unwrap();
            drop(lock);
            assert!(locked_names.is_empty());
            assert_eq!(unreadable, ["refs.bib"]);
            assert!(!fs::read_to_string(locked_folder.join("b.aux")).unwrap().contains("refs"));
        }

        // bibliography_input skips symlinked .bib/.bst files.
        let input = bibliography_input(&Notes::new(), &project);
        assert!(!String::from_utf8_lossy(&input).contains("SECRET"));
        let _ = fs::remove_dir_all(base);
    }
}
