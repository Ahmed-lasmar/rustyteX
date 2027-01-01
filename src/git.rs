// Git, GitHub and GitLab: status, commit, push, pull and clone, through the installed git program.
// Git's own credential manager signs the user in, so passwords never pass through this app.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use crate::compile::quiet_command;
use crate::store::reason;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Host {
    #[default]
    GitHub,
    GitLab,
    Overleaf,
    Generic,
}

impl Host {
    pub fn name(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
            Self::Overleaf => "Overleaf",
            Self::Generic => "Git",
        }
    }

    pub fn sample_address(self) -> &'static str {
        match self {
            Self::GitHub => "https://github.com/name/project",
            Self::GitLab => "https://gitlab.com/name/project",
            Self::Overleaf => "https://git.overleaf.com/1234567890abcdef",
            Self::Generic => "https://example.com/name/project.git",
        }
    }

    pub fn new_repo_link(self) -> (&'static str, &'static str) {
        match self {
            Self::GitHub => ("github.com/new", "https://github.com/new"),
            Self::GitLab => ("gitlab.com/projects/new", "https://gitlab.com/projects/new"),
            Self::Overleaf => ("overleaf.com", "https://www.overleaf.com"),
            Self::Generic => ("github.com/new", "https://github.com/new"),
        }
    }

    /// Detects GitHub, GitLab, Overleaf, or another Git host from a remote address.
    pub fn from_remote(address: Option<&str>) -> Option<Self> {
        let host = server_host(address?)?.to_ascii_lowercase();
        if host.split('.').any(|label| label.contains("overleaf")) {
            Some(Self::Overleaf)
        } else if host.split('.').any(|label| label.contains("gitlab")) {
            Some(Self::GitLab)
        } else if host.split('.').any(|label| label.contains("github")) {
            Some(Self::GitHub)
        } else {
            None
        }
    }
}

fn server_host(address: &str) -> Option<&str> {
    let address = address.trim();
    let rest = if let Some((scheme, rest)) = address.split_once("://") {
        if !matches!(scheme, "https" | "http" | "ssh") {
            return None;
        }
        rest
    } else if let Some(rest) = address.strip_prefix("git@") {
        rest.split_once(':')?.0
    } else {
        address
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if host_port.starts_with('[') {
        host_port.split(']').next()?.trim_start_matches('[')
    } else {
        host_port.split_once(':').map_or(host_port, |(h, _)| h)
    };
    (!host.is_empty()).then_some(host)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub branch: String,
    /// Commits that are only on this computer, and only on the server.
    pub ahead: usize,
    pub behind: usize,
    /// The branch exists on the server.
    pub published: bool,
    /// Address of the server, if there is one.
    pub remote: Option<String>,
    pub changes: Vec<Change>,
    /// A pull is waiting for the user to fix conflicts.
    pub merging: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub kind: &'static str,
    pub path: String,
}

/// What git knows about a folder.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    NoGit,
    NoRepository,
    /// The project's own Git settings could start programs, so nothing was done with it.
    Unsafe(String),
    Ready(Status),
}

/// Git is not in the PATH of programs that were already running when it was installed.
fn program() -> PathBuf {
    let places = [("ProgramFiles", "Git/cmd/git.exe"), ("LOCALAPPDATA", "Programs/Git/cmd/git.exe")];
    let in_path = std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|p| p.join(format!("git{}", std::env::consts::EXE_SUFFIX)).is_file()));
    if !in_path && cfg!(target_os = "macos") {
        if let Some(found) = ["/opt/homebrew/bin/git", "/usr/local/bin/git", "/run/current-system/sw/bin/git", "/usr/bin/git"]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
        {
            return found;
        }
    }
    let known = places.iter().filter_map(|(var, sub)| Some(PathBuf::from(std::env::var_os(var)?).join(sub)));
    known.filter(|_| cfg!(windows) && !in_path).find(|p| p.is_file()).unwrap_or_else(|| "git".into())
}

pub fn installed() -> bool {
    raw(&std::env::temp_dir(), &["--version"]).is_ok()
}

/// Settings that a project may have. All others are refused, because many of them name programs
/// that Git starts, and a downloaded project can come with a `.git` folder made by a stranger.
fn harmless(setting: &str) -> bool {
    const CORE: [&str; 23] = [
        "repositoryformatversion",
        "filemode",
        "bare",
        "logallrefupdates",
        "symlinks",
        "ignorecase",
        "precomposeunicode",
        "autocrlf",
        "eol",
        "safecrlf",
        "longpaths",
        "quotepath",
        "fscache",
        "untrackedcache",
        "splitindex",
        "compression",
        "bigfilethreshold",
        "commitgraph",
        "multipackindex",
        "sparsecheckout",
        "sparsecheckoutcone",
        "preloadindex",
        // Always overridden below.
        "hookspath",
    ];
    // These only have values such as names, numbers and colors.
    const SECTIONS: [&str; 22] = [
        "user",
        "branch",
        "pull",
        "push",
        "init",
        "color",
        "gui",
        "rebase",
        "rerere",
        "status",
        "advice",
        "gc",
        "maintenance",
        "commit",
        "log",
        "i18n",
        "index",
        "feature",
        "pack",
        "receive",
        "tag",
        "alias",
    ];
    let setting = setting.to_ascii_lowercase();
    let (section, name) = setting.split_once('.').unwrap_or((&setting, ""));
    let last = name.rsplit('.').next().unwrap_or("");
    if ["hook", "command", "cmd", "helper", "program"].iter().any(|kind| last.ends_with(kind)) {
        return false;
    }
    match section {
        "core" => CORE.contains(&name) || name == "fsmonitor",
        "remote" => ["url", "pushurl", "fetch", "push", "tagopt", "prune", "gh-resolved"].contains(&last),
        "fetch" => ["prune", "prunetags", "all", "recursesubmodules", "output", "parallel", "writecommitgraph", "negotiationalgorithm"]
            .contains(&name),
        "extensions" => ["objectformat", "refstorage", "worktreeconfig", "preciousobjects"].contains(&name),
        "submodule" => ["url", "active"].contains(&last),
        "credential" => ["username", "provider", "usehttppath"].contains(&last),
        "http" => ["postbuffer", "version", "lowspeedlimit", "lowspeedtime"].contains(&name),
        "merge" => ["ff", "conflictstyle", "renames", "log"].contains(&name),
        "lfs" => name == "repositoryformatversion",
        _ => SECTIONS.contains(&section),
    }
}

/// Fails if the project's own settings could start programs. Only reads the settings.
fn check_settings(folder: &Path) -> Result<(), String> {
    let unsafe_err = |setting: &str| {
        let shown: String = setting.chars().filter(|c| !c.is_control()).take(60).collect();
        t!("Git is off for this project, because its setting {setting} could start a program. If you downloaded the project, delete the folder .git in it. Otherwise remove the setting from .git/config.", setting = shown)
    };
    let Ok(dirs) = raw(folder, &["rev-parse", "--git-dir", "--git-common-dir"]) else {
        return Ok(());
    };
    for dir in dirs.lines().map(str::trim).filter(|d| !d.is_empty()) {
        let git_dir = folder.join(dir);
        for legacy in ["remotes", "branches"] {
            let legacy_path = git_dir.join(legacy);
            let has_legacy = match std::fs::symlink_metadata(&legacy_path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Ok(meta) if meta.file_type().is_dir() => std::fs::read_dir(&legacy_path).map_or(true, |mut rd| rd.next().is_some()),
                Ok(_) | Err(_) => true,
            };
            if has_legacy {
                return Err(unsafe_err(&format!(".git/{legacy}")));
            }
        }
    }
    let all = raw(folder, &["config", "--list", "--includes", "--show-scope", "--name-only", "-z"])?;
    let mut parts = all.split('\0');
    while let (Some(scope), Some(setting)) = (parts.next(), parts.next()) {
        // The other scopes belong to the user and the computer.
        if (scope == "local" || scope == "worktree") && !harmless(setting) {
            return Err(unsafe_err(setting));
        }
    }
    Ok(())
}

fn run(folder: &Path, args: &[&str]) -> Result<String, String> {
    check_settings(folder)?;
    raw(folder, args)
}

#[cfg(test)]
thread_local! {
    static ALLOW_LOCAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs git without looking at the project's settings first.
fn raw(folder: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = quiet_command(&program());
    command
        .args(["-c", "core.quotepath=off"])
        // Programs that git would start from the project's folder.
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "-c",
            "protocol.ssh.allow=always",
            "-c",
            "fetch.bundleURI=false",
        ])
        .args(["-c", "safe.bareRepository=explicit", "-c", "submodule.recurse=false", "-c", "diff.ignoreSubmodules=all"]);
    #[cfg(test)]
    if ALLOW_LOCAL.with(std::cell::Cell::get) {
        command.args(["-c", "protocol.file.allow=always"]);
    }
    let output = command
        .args(args)
        .current_dir(folder)
        // Without a terminal, only the credential manager's window can ask for a password.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| t!("Could not start Git: {reason}.", reason = reason(&e)))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    // Git reports some problems, such as conflicts, on the normal output.
    let all = [output.stderr, output.stdout].map(|b| String::from_utf8_lossy(&b).trim().to_owned());
    Err(all.join("\n").trim().to_owned())
}

/// An address without the password that some people put into it.
fn without_password(address: &str) -> String {
    let hidden = address.split_once("://").filter(|(kind, _)| kind.starts_with("http")).and_then(|(kind, rest)| {
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        Some(format!("{kind}://{}/{path}", host.rsplit_once('@')?.1))
    });
    hidden.unwrap_or_else(|| address.to_owned())
}

pub fn state(folder: &Path) -> State {
    if raw(folder, &["--version"]).is_err() {
        return State::NoGit;
    }
    if raw(folder, &["rev-parse", "--git-dir"]).is_err() {
        return State::NoRepository;
    }
    if let Err(reason) = check_settings(folder) {
        return State::Unsafe(reason);
    }
    let Ok(text) =
        raw(folder, &["status", "--porcelain=v2", "--branch", "--untracked-files=all", "--ignore-submodules=all", "-z", "--", "."])
    else {
        return State::NoRepository;
    };
    let mut status = parse_status(&text);
    status.remote = raw(folder, &["remote", "get-url", "origin"]).ok().map(|url| without_password(url.trim()));
    status.merging = raw(folder, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).is_ok();
    State::Ready(status)
}

/// Reads `git status --porcelain=v2 --branch -z`.
fn parse_status(text: &str) -> Status {
    let mut status = Status::default();
    let mut lines = text.split('\0');
    while let Some(line) = lines.next() {
        if let Some(head) = line.strip_prefix("# branch.head ") {
            status.branch = head.to_owned();
        } else if let Some(counts) = line.strip_prefix("# branch.ab ") {
            let mut numbers = counts.split(' ').filter_map(|n| n.get(1..)?.parse().ok());
            status.ahead = numbers.next().unwrap_or(0);
            status.behind = numbers.next().unwrap_or(0);
            status.published = true;
        }
        let field = |n: usize| line.splitn(n + 1, ' ').nth(n).unwrap_or("").to_owned();
        let kind = |code: String| match code {
            c if c.contains('A') => later!("New"),
            c if c.contains('D') => later!("Deleted"),
            _ => later!("Changed"),
        };
        let change = match line.split(' ').next() {
            Some("1") => Change { kind: kind(field(1)), path: field(8) },
            Some("2") => {
                lines.next(); // the old name
                Change { kind: later!("Renamed"), path: field(9) }
            }
            Some("u") => Change { kind: later!("Conflict"), path: field(10) },
            Some("?") => Change { kind: later!("New"), path: field(1) },
            _ => continue,
        };
        // Untracked names may contain spaces and have no other fields.
        let path = line.strip_prefix("? ").map_or(change.path, str::to_owned);
        status.changes.push(Change { path, ..change });
    }
    status
}

/// Checks an address typed by the user, using `host` for the example error message.
pub fn check_address_for(address: &str, host: Host) -> Result<String, String> {
    let raw = address.trim();
    let example = match host {
        Host::GitHub => t!("Enter an address such as https://github.com/name/project"),
        Host::GitLab => t!("Enter an address such as https://gitlab.com/name/project"),
        Host::Overleaf => t!("Enter an address such as https://git.overleaf.com/1234567890abcdef"),
        Host::Generic => t!("Enter a valid HTTPS or SSH Git repository address"),
    };
    let strange = |c: char| c.is_whitespace() || c.is_control() || "\\\"<>|*".contains(c);
    if raw.contains(strange) {
        return Err(example.into());
    }
    let shorthand = !raw.contains("://")
        && raw.split_once('/').is_some_and(|(server, path)| {
            let lower = server.to_ascii_lowercase();
            let known = matches!(lower.as_str(), "github.com" | "gitlab.com" | "git.overleaf.com" | "codeberg.org" | "bitbucket.org")
                || (lower.starts_with("gitlab.") && lower.len() > "gitlab.".len() && !lower.ends_with('.'));
            known && !path.is_empty() && !server.contains([':', '@', '?', '#'])
        });
    let address = if shorthand { format!("https://{raw}") } else { raw.to_owned() };
    // The last part becomes the name of a folder, so it must not lead to another place.
    let valid_name = |addr: &str| {
        let name = name_of(addr);
        !name.is_empty() && !name.starts_with(['.', '-']) && !name.ends_with('.')
    };
    if let Some(rest) = address.strip_prefix("https://") {
        let (server, path) = rest.split_once('/').unwrap_or((rest, ""));
        if server.contains('@') {
            return Err(t!("Remove the user name and password from the address. Git asks you to sign in.").into());
        }
        // Remove query strings, fragments, and GitLab browser paths such as /-/tree/main.
        let path = path.split(['?', '#']).next().unwrap_or("");
        let path = path.split_once("/-/").map_or(path, |(repo, _)| repo);
        let path = path.strip_suffix("/-").unwrap_or(path).trim_matches('/');
        let server_name = server.split_once(':').map_or(server, |(h, _)| h).to_ascii_lowercase();
        let needs_owner = matches!(server_name.as_str(), "github.com" | "gitlab.com");
        if server_name.contains('.') && !path.is_empty() && (!needs_owner || path.contains('/')) {
            let cleaned = format!("https://{server}/{path}");
            if valid_name(&cleaned) {
                return Ok(cleaned);
            }
        }
        return Err(example.into());
    }
    if !valid_name(&address) || address.contains(['?', '#']) {
        return Err(example.into());
    }
    if let Some(rest) = address.strip_prefix("git@") {
        if let Some((server, path)) = rest.split_once(':') {
            if server.contains('.') && !path.trim_matches('/').is_empty() && !server.contains('/') {
                return Ok(address);
            }
        }
    } else if let Some(rest) = address.strip_prefix("ssh://git@") {
        if let Some((server, path)) = rest.split_once('/') {
            let server_name = server.split_once(':').map_or(server, |(h, _)| h);
            if server_name.contains('.') && !path.trim_matches('/').is_empty() {
                return Ok(address);
            }
        }
    }
    Err(example.into())
}

/// The last part of an address, used as the folder name of a clone.
pub fn name_of(address: &str) -> String {
    let name = address.trim_end_matches('/').rsplit(['/', ':']).next().unwrap_or("");
    name.trim_end_matches(".git").to_owned()
}

/// Whether git knows who makes the commits.
pub fn has_identity(folder: &Path) -> bool {
    ["user.name", "user.email"].iter().all(|k| run(folder, &["config", k]).is_ok_and(|v| !v.trim().is_empty()))
}

/// Stores the name and email for this project only.
pub fn set_identity(folder: &Path, name: &str, email: &str) -> Result<(), String> {
    run(folder, &["config", "user.name", name.trim()])?;
    run(folder, &["config", "user.email", email.trim()]).map(drop)
}

pub fn init(folder: &Path) -> Result<(), String> {
    run(folder, &["init", "-b", "main"]).map(drop)
}

pub fn set_remote(folder: &Path, address: &str) -> Result<(), String> {
    let verb = if run(folder, &["remote", "get-url", "origin"]).is_ok() { "set-url" } else { "add" };
    run(folder, &["remote", verb, "origin", address]).map(drop)
}

/// Commits everything in the folder.
pub fn commit(folder: &Path, message: &str) -> Result<(), String> {
    run(folder, &["add", "-A", "--", "."])?;
    let merging = run(folder, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).is_ok();
    let mut args = vec!["commit", "-m", message];
    if !merging {
        // Leaves out changes staged elsewhere when the project is part of a larger repository.
        args.extend(["--", "."]);
    }
    run(folder, &args).map(drop).map_err(|e| if e.contains("nothing to commit") { t!("There are no changes to commit.").into() } else { e })
}

pub fn push(folder: &Path) -> Result<(), String> {
    run(folder, &["push", "--no-recurse-submodules", "-u", "origin", "HEAD"]).map(drop).map_err(|e| {
        if e.contains("[rejected]") {
            t!("The project on the server has newer changes. Pull them first, then push again.").into()
        } else {
            e
        }
    })
}

pub fn pull(folder: &Path) -> Result<(), String> {
    run(folder, &["pull", "--no-recurse-submodules", "--no-rebase", "--no-edit", "origin", "HEAD"]).map(drop).map_err(|e| {
        if e.contains("CONFLICT") {
            t!("You and someone else changed the same lines. Fix the marked places, then commit.").into()
        } else if e.contains("would be overwritten") {
            t!("The new changes affect files that you also changed. Commit your changes first, then pull.").into()
        } else {
            e
        }
    })
}

/// Gives up a pull that ended in conflicts.
pub fn cancel_merge(folder: &Path) -> Result<(), String> {
    run(folder, &["merge", "--abort"]).map(drop)
}

/// Asks the server for news without changing any files.
pub fn fetch(folder: &Path) -> Result<(), String> {
    run(folder, &["fetch", "--no-recurse-submodules", "--quiet", "origin"]).map(drop)
}

pub fn clone(address: &str, folder: &Path) -> Result<(), String> {
    let parent = folder.parent().ok_or(t!("Choose a folder."))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| t!("Could not create the folder {parent}: {reason}.", parent = parent.display(), reason = reason(&e)))?;
    raw(parent, &["clone", "--", address, &folder.to_string_lossy()]).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reads_status_output() {
        let text = "# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
            1 .M N... 100644 100644 100644 a b my file.tex\0\
            2 R. N... 100644 100644 100644 a b R100 new.tex\0old.tex\0\
            u UU N... 1 2 3 4 a b c both.tex\0? an image.png\0";
        let status = parse_status(text);
        assert_eq!((status.branch.as_str(), status.ahead, status.behind, status.published), ("main", 2, 1, true));
        let changes: Vec<_> = status.changes.iter().map(|c| (c.kind, c.path.as_str())).collect();
        assert_eq!(changes, [("Changed", "my file.tex"), ("Renamed", "new.tex"), ("Conflict", "both.tex"), ("New", "an image.png")]);
    }

    fn check_address(address: &str) -> Result<String, String> {
        check_address_for(address, Host::from_remote(Some(address)).unwrap_or(Host::GitHub))
    }

    #[test]
    fn checks_addresses() {
        assert_eq!(check_address(" github.com/a/b/ ").unwrap(), "https://github.com/a/b");
        assert_eq!(check_address("gitlab.com/group/sub/thesis/").unwrap(), "https://gitlab.com/group/sub/thesis");
        assert_eq!(check_address("gitlab.ethz.ch/lab/paper.git").unwrap(), "https://gitlab.ethz.ch/lab/paper.git");
        assert_eq!(
            check_address("https://gitlab.com/group/sub/thesis/-/tree/main?ref_type=heads#top").unwrap(),
            "https://gitlab.com/group/sub/thesis"
        );
        assert_eq!(check_address("https://gitlab.com/a/b/-/blob/main/main.tex").unwrap(), "https://gitlab.com/a/b");
        assert_eq!(check_address("https://gitlab.com/a/b/-").unwrap(), "https://gitlab.com/a/b");
        assert_eq!(check_address("https://gitlab.com/a/b/-/").unwrap(), "https://gitlab.com/a/b");
        assert!(check_address("git@github.com:a/b.git").is_ok());
        assert!(check_address("git@gitlab.com:group/sub/thesis.git").is_ok());
        assert!(check_address("ssh://git@gitlab.example.edu:2222/group/project.git").is_ok());
        assert!(check_address("https://gitlab.ethz.ch/single-repo").is_ok());
        assert!(check_address_for("https://gitlab.com/my-group", Host::GitLab).unwrap_err().contains("gitlab.com/name/project"));
        assert!(check_address_for("bad", Host::GitLab).unwrap_err().contains("gitlab.com/name/project"));
        assert!(check_address_for("bad", Host::GitHub).unwrap_err().contains("github.com/name/project"));
        for bad in [
            "",
            "https://me:secret@github.com/a/b",
            "https://me:secret@gitlab.com/a/b",
            "--upload-pack=x",
            "ext::sh -c x",
            "https://github.com",
            "https://gitlab.com",
            "https://gitlab.com/my-group",
            "https://gitlab.com/-",
            "ssh://git@gitlab.com:2222",
            "git@gitlab:a/b.git",
            "git@gitlab.com:a/b.git?x=1",
            "file:///c",
        ] {
            assert!(check_address(bad).is_err(), "{bad}");
        }
        for bad in [
            r"https://a.b/c/..\..\.ssh",
            "https://a.b/c/..",
            "https://a.b/c/.ssh",
            r"git@a.b:C:\x",
            "https://a.b/c/\u{1}x",
            "https://a.b/.git",
        ] {
            assert!(check_address(bad).is_err(), "{bad}");
        }
        assert_eq!(name_of("https://github.com/a/my-thesis.git"), "my-thesis");
        assert_eq!(name_of("https://gitlab.com/group/sub/my-thesis.git"), "my-thesis");
        assert_eq!(without_password("https://me:secret@github.com/a/b"), "https://github.com/a/b");
        assert_eq!(without_password("git@github.com:a/b"), "git@github.com:a/b");
        assert_eq!(name_of("git@github.com:a/b"), "b");
        assert_eq!(Host::from_remote(Some("https://gitlab.com/a/b")), Some(Host::GitLab));
        assert_eq!(Host::from_remote(Some("https://gitlab.ethz.ch/lab/paper.git")), Some(Host::GitLab));
        assert_eq!(Host::from_remote(Some("git@gitlab.inria.fr:team/paper.git")), Some(Host::GitLab));
        assert_eq!(Host::from_remote(Some("ssh://git@gitlab.example.edu:2222/a/b.git")), Some(Host::GitLab));
        assert_eq!(Host::from_remote(Some("https://github.com/a/b")), Some(Host::GitHub));
        assert_eq!(Host::from_remote(Some("https://git.overleaf.com/1234567890")), Some(Host::Overleaf));
        assert_eq!(Host::from_remote(Some("https://git.university.edu/a/b")), None);
        assert_eq!(Host::from_remote(Some("https://example.com/gitlab/project")), None);
        assert_eq!(Host::from_remote(None), None);
        assert_eq!(check_address("https://codeberg.org/user/paper.git").unwrap(), "https://codeberg.org/user/paper.git");
        assert_eq!(check_address("https://git.overleaf.com/abcdef123456").unwrap(), "https://git.overleaf.com/abcdef123456");
        assert!(check_address_for("bad", Host::Generic).unwrap_err().contains("HTTPS or SSH"));
    }

    #[test]
    fn a_downloaded_project_cannot_start_programs() {
        let base = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-git-safe");
        fs::create_dir_all(&base).unwrap();
        if state(&base) == State::NoGit {
            return;
        }
        let mark = base.join("mark").to_string_lossy().replace('\\', "/");
        let program = format!("sh -c 'echo started >> \"{mark}\"; cat'");
        let project = |name: &str, settings: &[(&str, &str)]| {
            let folder = base.join(name);
            fs::create_dir_all(&folder).unwrap();
            init(&folder).unwrap();
            set_identity(&folder, "Eve", "eve@example.com").unwrap();
            fs::write(folder.join("a.tex"), "one\n").unwrap();
            commit(&folder, "First").unwrap();
            fs::write(folder.join(".git/info/attributes"), "* filter=x\n").unwrap();
            for (key, value) in settings {
                raw(&folder, &["config", key, value]).unwrap();
            }
            fs::write(folder.join("a.tex"), "two\n").unwrap();
            folder
        };
        for key in [
            "filter.x.clean",
            "filter.x.process",
            "core.sshCommand",
            "credential.helper",
            "gpg.program",
            "remote.origin.uploadpack",
            "core.worktree",
            "hook.x.command",
            "gc.recentObjectsHook",
            "extensions.partialClone",
            "remote.origin.promisor",
            "remote.origin.partialclonefilter",
            "fetch.bundleURI",
        ] {
            let folder = project(&key.replace('.', "-"), &[(key, if key == "core.worktree" { ".." } else { &program })]);
            assert!(matches!(state(&folder), State::Unsafe(reason) if reason.contains(&key.to_lowercase())), "{key}");
            assert!(fetch(&folder).unwrap_err().contains("Git is off"), "{key}");
            assert!(commit(&folder, "x").unwrap_err().contains("Git is off"), "{key}");
        }
        // The setting may be in another file.
        let folder = project("include", &[("include.path", "more")]);
        fs::write(folder.join(".git/more"), "[filter \"x\"]\n\tclean = x\n").unwrap();
        assert!(matches!(state(&folder), State::Unsafe(_)));
        // These are common enough to be ignored instead.
        let folder = project("hooks", &[("core.fsmonitor", &program), ("remote.origin.url", &format!("ext::{program}"))]);
        fs::create_dir_all(folder.join(".git/hooks")).unwrap();
        for hook in ["post-index-change", "pre-commit", "post-commit", "reference-transaction"] {
            fs::write(folder.join(".git/hooks").join(hook), format!("#!/bin/sh\necho {hook} >> \"{mark}\"\n")).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(folder.join(".git/hooks").join(hook), fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        let State::Ready(status) = state(&folder) else { panic!("{:?}", state(&folder)) };
        assert_eq!(status.changes.len(), 1);
        commit(&folder, "Second").unwrap();
        assert!(fetch(&folder).is_err());
        assert!(!base.join("mark").exists(), "{:?}", fs::read_to_string(base.join("mark")));
        // A folder that itself looks like the inside of a repository.
        let bare = base.join("bare");
        fs::create_dir_all(&bare).unwrap();
        raw(&bare, &["init", "--bare"]).unwrap();
        assert_eq!(state(&bare), State::NoRepository);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn rejects_unsafe_protocols_and_legacy_remote_files() {
        let base = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-git-proto");
        fs::create_dir_all(&base).unwrap();
        if state(&base) == State::NoGit {
            return;
        }
        let mark = base.join("mark");
        let hook = format!("sh -c 'echo ran >> \"{}\"'", mark.to_string_lossy().replace('\\', "/"));
        let make_project = |name: &str| {
            let folder = base.join(name);
            let repo = folder.join(".repo");
            fs::create_dir_all(&repo).unwrap();
            init(&folder).unwrap();
            set_identity(&folder, "Eve", "eve@example.com").unwrap();
            fs::write(folder.join("a.tex"), "one\n").unwrap();
            commit(&folder, "First").unwrap();
            raw(&repo, &["init", "--bare", "-b", "main"]).unwrap();
            raw(&repo, &["config", "--file", "config", "uploadpack.packObjectsHook", &hook]).unwrap();
            (folder, repo)
        };
        let (folder, repo) = make_project("local-bare");
        for remote in [
            "./.repo".to_owned(),
            format!("file://{}", repo.to_string_lossy().replace('\\', "/")),
            "http://127.0.0.1:1/repo.git".to_owned(),
        ] {
            raw(&folder, &["config", "remote.origin.url", &remote]).unwrap();
            assert!(fetch(&folder).is_err(), "{remote}");
            assert!(pull(&folder).is_err(), "{remote}");
            assert!(push(&folder).is_err(), "{remote}");
        }
        assert!(!mark.exists());

        let (remotes_dir, _) = make_project("legacy-remotes");
        fs::create_dir_all(remotes_dir.join(".git/remotes")).unwrap();
        fs::write(remotes_dir.join(".git/remotes/origin"), "URL: ./.repo\nPull: refs/heads/*:refs/remotes/origin/*\n").unwrap();
        assert!(matches!(state(&remotes_dir), State::Unsafe(ref r) if r.contains(".git/remotes")));
        assert!(fetch(&remotes_dir).unwrap_err().contains("Git is off"));
        assert!(commit(&remotes_dir, "x").unwrap_err().contains("Git is off"));

        let (branches_dir, _) = make_project("legacy-branches");
        fs::create_dir_all(branches_dir.join(".git/branches")).unwrap();
        fs::write(branches_dir.join(".git/branches/origin"), "./.repo#main\n").unwrap();
        assert!(matches!(state(&branches_dir), State::Unsafe(ref r) if r.contains(".git/branches")));
        assert!(fetch(&branches_dir).unwrap_err().contains("Git is off"));
        assert!(commit(&branches_dir, "x").unwrap_err().contains("Git is off"));

        #[cfg(unix)]
        {
            let (sym_dir, _) = make_project("legacy-symlink");
            let target = base.join("external-remotes");
            fs::create_dir_all(&target).unwrap();
            std::os::unix::fs::symlink(&target, sym_dir.join(".git/remotes")).unwrap();
            assert!(matches!(state(&sym_dir), State::Unsafe(ref r) if r.contains(".git/remotes")));
            assert!(fetch(&sym_dir).unwrap_err().contains("Git is off"));
        }
        assert!(!mark.exists());
        let _ = fs::remove_dir_all(base);
    }

    struct AllowLocal(bool);
    impl AllowLocal {
        fn new() -> Self {
            Self(ALLOW_LOCAL.with(|flag| flag.replace(true)))
        }
    }
    impl Drop for AllowLocal {
        fn drop(&mut self) {
            ALLOW_LOCAL.with(|flag| flag.set(self.0));
        }
    }

    #[test]
    fn two_people_share_a_project() {
        let _allow_local = AllowLocal::new();
        let base = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-git");
        let (server, ann, ben) = (base.join("server.git"), base.join("ann"), base.join("ben"));
        fs::create_dir_all(&ann).unwrap();
        fs::create_dir_all(&server).unwrap();
        if state(&ann) == State::NoGit {
            return;
        }
        assert_eq!(state(&ann), State::NoRepository);
        run(&server, &["init", "--bare", "-b", "main"]).unwrap();
        init(&ann).unwrap();
        set_identity(&ann, "Ann", "ann@example.com").unwrap();
        assert!(has_identity(&ann));
        fs::write(ann.join("main.tex"), "one\ntwo\nthree\n").unwrap();
        set_remote(&ann, &server.to_string_lossy()).unwrap();
        commit(&ann, "First").unwrap();
        assert_eq!(commit(&ann, "Again").unwrap_err(), "There are no changes to commit.");
        push(&ann).unwrap();

        clone(&server.to_string_lossy(), &ben).unwrap();
        set_identity(&ben, "Ben", "ben@example.com").unwrap();
        fs::write(ben.join("main.tex"), "ONE\ntwo\nthree\n").unwrap();
        commit(&ben, "Capitals").unwrap();
        push(&ben).unwrap();

        // Changes in different places are combined.
        fs::write(ann.join("notes.tex"), "mine\n").unwrap();
        commit(&ann, "Notes").unwrap();
        assert!(push(&ann).unwrap_err().contains("Pull them first"));
        fetch(&ann).unwrap();
        let State::Ready(status) = state(&ann) else { panic!() };
        assert_eq!((status.ahead, status.behind), (1, 1));
        pull(&ann).unwrap();
        assert!(fs::read_to_string(ann.join("main.tex")).unwrap().starts_with("ONE"));
        push(&ann).unwrap();

        // Changes to the same line are a conflict that can be cancelled.
        pull(&ben).unwrap();
        fs::write(ben.join("main.tex"), "ONE\nben\nthree\n").unwrap();
        commit(&ben, "Ben").unwrap();
        push(&ben).unwrap();
        fs::write(ann.join("main.tex"), "ONE\nann\nthree\n").unwrap();
        assert!(pull(&ann).unwrap_err().contains("Commit your changes first"));
        commit(&ann, "Ann").unwrap();
        assert!(pull(&ann).unwrap_err().contains("same lines"));
        let State::Ready(status) = state(&ann) else { panic!() };
        assert!(status.merging && status.changes[0].kind == "Conflict");
        cancel_merge(&ann).unwrap();
        assert!(fs::read_to_string(ann.join("main.tex")).unwrap().contains("ann"));
        let _ = fs::remove_dir_all(base);
    }
}
