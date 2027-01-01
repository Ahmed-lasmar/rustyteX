// Checks GitHub Releases for a newer version, and when the user clicks Update, downloads the
// matching installer, verifies its SHA-256 checksum, installs it, and relaunches the app.
// Nothing is ever downloaded or installed automatically.

use std::fs::{self, DirBuilder, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::compile::quiet_command;
use crate::project::unique_dir;
use crate::store::reason;

pub const RELEASES_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest");
pub const RELEASES_DOWNLOAD_BASE: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/download");

/// How this copy of rustyteX was installed, which determines which release package updates it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum InstallKind {
    WindowsSetup,
    LinuxDeb,
    LinuxRpm,
    LinuxArch,
    /// Portable archive, source build, or unrecognized package: fall back to the browser.
    Manual,
}

impl InstallKind {
    pub fn supports_in_app(self) -> bool {
        self != Self::Manual
    }
}

/// Status of the in-app update check, download, or install.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    CheckFailed(String),
    Downloading {
        version: String,
        downloaded: u64,
        total: Option<u64>,
    },
    Installing(String),
    Failed {
        version: String,
        message: String,
    },
}

/// How fast a download goes, smoothed so that the time left does not jump around.
#[derive(Clone, Copy, Debug)]
pub struct Speed {
    started: Instant,
    last: Instant,
    bytes: u64,
    /// Bytes per second, 0 until the first sample.
    rate: f64,
}

impl Speed {
    pub fn new(now: Instant) -> Self {
        Self { started: now, last: now, bytes: 0, rate: 0.0 }
    }

    /// Takes in how much has arrived. Samples closer than a quarter second are skipped.
    pub fn sample(&mut self, now: Instant, downloaded: u64) {
        let seconds = now.saturating_duration_since(self.last).as_secs_f64();
        if seconds < 0.25 || downloaded < self.bytes {
            return;
        }
        let now_rate = (downloaded - self.bytes) as f64 / seconds;
        self.rate = if self.rate == 0.0 { now_rate } else { 0.3 * now_rate + 0.7 * self.rate };
        self.last = now;
        self.bytes = downloaded;
    }

    /// Bytes per second, once there has been time enough to know.
    pub fn rate(&self, now: Instant) -> Option<f64> {
        (now.saturating_duration_since(self.started) >= Duration::from_millis(1500) && self.rate > 0.0).then_some(self.rate)
    }
}

/// A size in megabytes of 1,000,000 bytes, as browsers and GitHub show them: "247", "3.4".
pub fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    crate::lang::decimal(mb, if mb >= 10.0 { 0 } else { 1 })
}

/// "23 s left" or "about 4 min left". Empty when nothing is known.
pub fn time_left(remaining: u64, rate: f64) -> String {
    if rate <= 0.0 {
        return String::new();
    }
    let seconds = (remaining as f64 / rate).ceil() as u64;
    if seconds < 60 {
        t!("{seconds} s left", seconds = seconds.max(1))
    } else {
        t!("about {minutes} min left", minutes = (seconds + 30) / 60)
    }
}

/// The page that says what is new in a version.
pub fn release_notes_url(version: &str) -> String {
    format!("{}/releases/tag/v{version}", env!("CARGO_PKG_REPOSITORY"))
}

/// Progress and completion messages sent from the background update thread.
pub enum Event {
    Progress { downloaded: u64, total: Option<u64> },
    Installing,
    DoneRelaunch { kind: InstallKind },
    Failed(String),
}

/// Path of the running executable, captured before a package manager replaces it on disk.
pub fn original_exe() -> Option<&'static Path> {
    static EXE: OnceLock<Option<PathBuf>> = OnceLock::new();
    EXE.get_or_init(|| std::env::current_exe().ok()).as_deref()
}

/// Whether Windows installed the app as a package, as the Microsoft Store does.
pub fn from_store() -> bool {
    cfg!(windows) && original_exe().is_some_and(|exe| exe.components().any(|part| part.as_os_str() == "WindowsApps"))
}

pub fn install_kind() -> InstallKind {
    static KIND: OnceLock<InstallKind> = OnceLock::new();
    *KIND.get_or_init(|| match original_exe() {
        Some(exe) => detect_install_at(exe),
        None => InstallKind::Manual,
    })
}

#[cfg(any(windows, test))]
fn windows_has_uninstaller(exe: &Path) -> bool {
    let Some(dir) = exe.parent() else {
        return false;
    };
    dir.join("unins000.exe").is_file() || dir.join("unins001.exe").is_file()
}

fn detect_install_at(exe: &Path) -> InstallKind {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        if windows_has_uninstaller(exe) {
            return InstallKind::WindowsSetup;
        }
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        if Path::new("/usr/bin/apt-get").exists() && Path::new("/usr/bin/dpkg").exists() {
            if let Ok(out) = quiet_command(Path::new("/usr/bin/dpkg")).args(["-S"]).arg(exe).stdin(Stdio::null()).output() {
                if out.status.success() && String::from_utf8_lossy(&out.stdout).starts_with("rustytex:") {
                    return InstallKind::LinuxDeb;
                }
            }
        }
        if Path::new("/usr/bin/dnf").exists() && Path::new("/usr/bin/rpm").exists() {
            if let Ok(out) =
                quiet_command(Path::new("/usr/bin/rpm")).args(["-qf", "--qf", "%{NAME}"]).arg(exe).stdin(Stdio::null()).output()
            {
                if out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "rustytex" {
                    return InstallKind::LinuxRpm;
                }
            }
        }
        if Path::new("/usr/bin/pacman").exists() {
            if let Ok(out) = quiet_command(Path::new("/usr/bin/pacman")).args(["-Qoq"]).arg(exe).stdin(Stdio::null()).output() {
                let pkg = String::from_utf8_lossy(&out.stdout);
                if out.status.success() && matches!(pkg.trim(), "rustytex" | "rustytex-bin") {
                    return InstallKind::LinuxArch;
                }
            }
        }
    }
    let _ = exe;
    InstallKind::Manual
}

/// Exact release asset filename produced by `.github/workflows/build.yml`.
pub fn asset_name(version: &str, kind: InstallKind) -> Option<String> {
    parse(version)?;
    let name = match kind {
        InstallKind::WindowsSetup => format!("rustyteX-{version}-windows-x64-setup.exe"),
        InstallKind::LinuxDeb => format!("rustytex_{version}_amd64.deb"),
        InstallKind::LinuxRpm => format!("rustytex-{version}-1.x86_64.rpm"),
        InstallKind::LinuxArch => format!("rustytex-bin-{version}-1-x86_64.pkg.tar.zst"),
        InstallKind::Manual => return None,
    };
    Some(name)
}

pub fn asset_url(version: &str, kind: InstallKind) -> Option<String> {
    let name = asset_name(version, kind)?;
    Some(format!("{RELEASES_DOWNLOAD_BASE}/v{version}/{name}"))
}

pub fn checksums_url(version: &str) -> Option<String> {
    parse(version)?;
    Some(format!("{RELEASES_DOWNLOAD_BASE}/v{version}/SHA256SUMS.txt"))
}

fn curl_path() -> PathBuf {
    // curl comes with Windows 10 and later, and with our packages for Linux.
    match std::env::var_os("SystemRoot") {
        Some(root) if cfg!(windows) => PathBuf::from(root).join("System32").join("curl.exe"),
        _ => PathBuf::from("curl"),
    }
}

/// Returns the version of the latest release if it is newer than this app. Blocks for up to
/// 15 seconds, so call it from a background thread. Any failure, such as being offline, is None.
pub fn newer_version() -> Option<String> {
    check_latest().ok().flatten()
}

/// Checks GitHub Releases for the newest version, returning `Err` when the server cannot be reached.
pub fn check_latest() -> Result<Option<String>, String> {
    let failed = || t!("Could not check for updates. Check your internet connection and try again.").to_owned();
    // The "latest" page redirects to .../releases/tag/v1.2.3; only that address is needed.
    let output = quiet_command(&curl_path())
        .args(["--silent", "--show-error", "--head", "--proto", "=https", "--max-time", "15"])
        .args(["--write-out", "\n%{redirect_url}", RELEASES_URL])
        .stdin(Stdio::null())
        .output()
        .map_err(|_| failed())?;
    if !output.status.success() {
        return Err(failed());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let last = text.lines().last().ok_or_else(failed)?;
    let latest = tag_version(last).ok_or_else(failed)?;
    Ok(is_newer(&latest, env!("CARGO_PKG_VERSION")).then_some(latest))
}

fn tag_version(url: &str) -> Option<String> {
    let version = url.trim().rsplit_once("/releases/tag/v")?.1;
    parse(version).map(|_| version.to_string())
}

fn parse(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parse(candidate), parse(current)), (Some(a), Some(b)) if a > b)
}

/// Reads the expected 64-character lowercase SHA-256 hex digest for `asset` from `SHA256SUMS.txt`.
pub fn parse_checksum(text: &str, asset: &str) -> Option<String> {
    for line in text.lines() {
        let Some((hash, rest)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let rest = rest.trim();
        let name = rest.strip_prefix('*').unwrap_or(rest);
        if name == asset && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Computes the SHA-256 digest of a file as lowercase hex.
pub fn sha256_hex(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| t!("Could not read the downloaded update: {reason}.", reason = reason(&e)))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf).map_err(|e| t!("Could not read the downloaded update: {reason}.", reason = reason(&e)))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}

/// Checks a downloaded file against its expected SHA-256 digest, removing it on mismatch.
pub fn verify_sha256(path: &Path, expected: &str) -> Result<(), String> {
    let actual = sha256_hex(path)?;
    if actual != expected.to_ascii_lowercase() {
        let _ = fs::remove_file(path);
        return Err(t!("The downloaded update was damaged. Try again.").to_owned());
    }
    Ok(())
}

/// Creates a fresh temporary directory writable only by the current user (`0755` on Unix so
/// Debian's `_apt` sandbox can read a downloaded `.deb` without permission warnings).
fn make_temp_dir() -> Result<PathBuf, String> {
    let base = std::env::temp_dir();
    for _ in 0..8 {
        let candidate = unique_dir(&base, "rustytex-update");
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o755);
        }
        match builder.create(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(t!("Could not prepare a folder for the update: {reason}.", reason = reason(&e))),
        }
    }
    Err(t!("Could not prepare a folder for the update.").to_owned())
}

fn fetch_content_length(url: &str) -> Option<u64> {
    let output = quiet_command(&curl_path())
        .args(["--silent", "--head", "--location", "--proto", "=https", "--max-time", "15", url])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    // After redirects, the last Content-Length header belongs to the final asset.
    text.lines().rev().find_map(|line| {
        let (key, val) = line.split_once(':')?;
        key.trim().eq_ignore_ascii_case("content-length").then(|| val.trim().parse::<u64>().ok().filter(|n| *n > 0))?
    })
}

/// Downloads `SHA256SUMS.txt` and `asset`, verifying the checksum before returning `(temp_dir, file)`.
pub fn download_and_verify_from(
    checksums_url: &str,
    asset_url: &str,
    asset: &str,
    stop: &AtomicBool,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<(PathBuf, PathBuf), String> {
    let dir = make_temp_dir()?;
    let cleanup = |dir: &Path| {
        let _ = fs::remove_dir_all(dir);
    };
    let sums_out = quiet_command(&curl_path())
        .args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--max-time", "30", checksums_url])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            cleanup(&dir);
            t!("Could not download the update: {reason}.", reason = reason(&e))
        })?;
    if !sums_out.status.success() {
        cleanup(&dir);
        return Err(t!("Could not download the checksums for this update. Try again or download it in your browser.").to_owned());
    }
    if stop.load(Ordering::Relaxed) {
        cleanup(&dir);
        return Err(t!("Update cancelled.").to_owned());
    }
    let sums_text = String::from_utf8_lossy(&sums_out.stdout);
    let Some(expected) = parse_checksum(&sums_text, asset) else {
        cleanup(&dir);
        return Err(t!("Could not verify this update because its checksum is missing. Download it in your browser.").to_owned());
    };
    let total = fetch_content_length(asset_url);
    on_progress(0, total);
    let dest = dir.join(asset);
    let err_path = dir.join("curl.err");
    let err_file = File::create(&err_path).map_err(|e| {
        cleanup(&dir);
        t!("Could not download the update: {reason}.", reason = reason(&e))
    })?;
    let mut child = quiet_command(&curl_path())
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
        .arg(asset_url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(err_file))
        .spawn()
        .map_err(|e| {
            cleanup(&dir);
            t!("Could not download the update: {reason}.", reason = reason(&e))
        })?;
    let status = loop {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            cleanup(&dir);
            return Err(t!("Update cancelled.").to_owned());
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
                return Err(t!("Could not download the update: {reason}.", reason = reason(&e)));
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
            Err(t!("Could not download the update. Check your internet connection and try again.").to_owned())
        } else {
            Err(t!("Could not download the update: {detail}.", detail = detail))
        };
    }
    let _ = fs::remove_file(&err_path);
    if let Err(e) = verify_sha256(&dest, &expected) {
        cleanup(&dir);
        return Err(e);
    }
    Ok((dir, dest))
}

#[cfg(target_os = "linux")]
fn install_linux(kind: InstallKind, file: &Path) -> Result<(), String> {
    let command: &[&str] = match kind {
        InstallKind::LinuxDeb => &["/usr/bin/apt-get", "install", "-y"],
        InstallKind::LinuxRpm => &["/usr/bin/dnf", "install", "-y"],
        InstallKind::LinuxArch => &["/usr/bin/pacman", "-U", "--noconfirm"],
        _ => return Err(t!("Download this update in your browser.").to_owned()),
    };
    let root = quiet_command(Path::new("id")).arg("-u").output().is_ok_and(|o| o.stdout.trim_ascii() == b"0");
    let mut cmd = if root {
        let mut c = quiet_command(Path::new(command[0]));
        c.args(&command[1..]);
        c
    } else {
        let mut c = quiet_command(Path::new("pkexec"));
        c.args(command);
        c
    };
    let output =
        cmd.arg(file).stdin(Stdio::null()).output().map_err(|e| t!("Could not install the update: {reason}.", reason = reason(&e)))?;
    if output.status.success() {
        return Ok(());
    }
    let combined = format!("{}\n{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    if combined.contains("Not authorized") || combined.contains("dismissed") {
        return Err(t!("Nothing was installed, because the password was not entered.").to_owned());
    }
    let last = combined.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    if last.is_empty() {
        Err(t!("Could not install the update. Download it in your browser instead.").to_owned())
    } else {
        Err(t!("Could not install the update: {detail}", detail = last))
    }
}

#[cfg(not(target_os = "linux"))]
fn install_linux(_kind: InstallKind, _file: &Path) -> Result<(), String> {
    Err(t!("Download this update in your browser.").to_owned())
}

/// Launches a hidden PowerShell waiter that waits for the current process to exit, runs the
/// verified Inno Setup installer silently (showing only its progress bar), relaunches rustyteX,
/// and cleans up the temporary folder. Paths are passed through environment variables so spaces
/// and accented names are handled safely.
#[cfg(windows)]
fn launch_windows_installer(dir: &Path, setup: &Path, exe: &Path, project: Option<&Path>) -> Result<(), String> {
    let script = concat!(
        "Wait-Process -Id ([int]$env:RUSTYTEX_OLD_PID) -ErrorAction SilentlyContinue; ",
        "$p = Start-Process -FilePath $env:RUSTYTEX_SETUP -ArgumentList '/SILENT','/SUPPRESSMSGBOXES','/NORESTART','/SP-' -Wait -PassThru; ",
        "if ($env:RUSTYTEX_PROJECT) { Start-Process -FilePath $env:RUSTYTEX_EXE -ArgumentList ('\"' + $env:RUSTYTEX_PROJECT + '\"') } ",
        "else { Start-Process -FilePath $env:RUSTYTEX_EXE }; ",
        "Remove-Item -LiteralPath $env:RUSTYTEX_DIR -Recurse -Force -ErrorAction SilentlyContinue"
    );
    let powershell = match std::env::var_os("SystemRoot") {
        Some(root) => PathBuf::from(root).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe"),
        None => PathBuf::from("powershell.exe"),
    };
    quiet_command(&powershell)
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .env("RUSTYTEX_OLD_PID", std::process::id().to_string())
        .env("RUSTYTEX_SETUP", setup)
        .env("RUSTYTEX_DIR", dir)
        .env("RUSTYTEX_EXE", exe)
        .env("RUSTYTEX_PROJECT", project.map_or_else(Default::default, Path::as_os_str))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| t!("Could not start the installer: {reason}.", reason = reason(&e)))?;
    Ok(())
}

#[cfg(not(windows))]
fn launch_windows_installer(_dir: &Path, _setup: &Path, _exe: &Path, _project: Option<&Path>) -> Result<(), String> {
    Err(t!("Download this update in your browser.").to_owned())
}

/// Spawns the newly installed binary on Linux, reopening the current project if one was open.
pub fn spawn_relaunch(exe: &Path, project: Option<&Path>) -> Result<(), String> {
    let mut cmd = quiet_command(exe);
    if let Some(dir) = project {
        cmd.arg(dir);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| {
        t!("The update is installed, but rustyteX could not restart: {reason}. Open it again manually.", reason = reason(&e))
    })?;
    Ok(())
}

/// Full background update pipeline: download, verify SHA-256, and install.
pub fn run_update(version: &str, kind: InstallKind, exe: &Path, project: Option<&Path>, stop: &AtomicBool, send: impl Fn(Event)) {
    let (Some(asset), Some(url), Some(sums_url)) = (asset_name(version, kind), asset_url(version, kind), checksums_url(version)) else {
        send(Event::Failed(t!("Download this update in your browser.").to_owned()));
        return;
    };
    let (dir, file) = match download_and_verify_from(&sums_url, &url, &asset, stop, |downloaded, total| {
        send(Event::Progress { downloaded, total });
    }) {
        Ok(paths) => paths,
        Err(message) => {
            send(Event::Failed(message));
            return;
        }
    };
    match kind {
        InstallKind::LinuxDeb | InstallKind::LinuxRpm | InstallKind::LinuxArch => {
            send(Event::Installing);
            let result = install_linux(kind, &file);
            let _ = fs::remove_dir_all(&dir);
            match result {
                Ok(()) => send(Event::DoneRelaunch { kind }),
                Err(message) => send(Event::Failed(message)),
            }
        }
        InstallKind::WindowsSetup => match launch_windows_installer(&dir, &file, exe, project) {
            Ok(()) => send(Event::DoneRelaunch { kind }),
            Err(message) => {
                let _ = fs::remove_dir_all(&dir);
                send(Event::Failed(message));
            }
        },
        InstallKind::Manual => {
            let _ = fs::remove_dir_all(&dir);
            send(Event::Failed(t!("Download this update in your browser.").to_owned()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn speed_is_smoothed_and_waits_before_telling() {
        let start = Instant::now();
        let mut speed = Speed::new(start);
        speed.sample(start + Duration::from_millis(100), 1_000_000);
        assert!(speed.rate(start + Duration::from_millis(100)).is_none(), "too early");
        speed.sample(start + Duration::from_secs(1), 1_000_000);
        speed.sample(start + Duration::from_secs(2), 3_000_000);
        let rate = speed.rate(start + Duration::from_secs(2)).unwrap();
        // 1 MB/s first, then 2 MB/s, smoothed in between.
        assert!(rate > 1_000_000.0 && rate < 2_000_000.0, "{rate}");
    }

    #[test]
    fn sizes_and_time_left_read_well() {
        assert_eq!(megabytes(247_000_000), "247");
        assert_eq!(megabytes(3_450_000), "3.5");
        assert_eq!(time_left(100, 0.0), "");
        assert_eq!(time_left(10_000_000, 1_000_000.0), "10 s left");
        assert_eq!(time_left(1, 1_000_000.0), "1 s left");
        assert_eq!(time_left(240_000_000, 1_000_000.0), "about 4 min left");
        assert!(release_notes_url("3.1.5").ends_with("/releases/tag/v3.1.5"));
    }

    #[test]
    fn compares_versions_as_numbers() {
        assert!(is_newer("2.10.0", "2.9.3"));
        assert!(!is_newer("2.0.0", "2.0.0"));
        assert!(!is_newer("1.9.9", "2.0.0"));
        assert!(!is_newer("nonsense", "2.0.0"));
    }

    #[test]
    fn reads_version_from_release_address() {
        let url = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/tag/v2.1.0");
        assert_eq!(tag_version(url).as_deref(), Some("2.1.0"));
        assert_eq!(tag_version(concat!(env!("CARGO_PKG_REPOSITORY"), "/releases")), None);
        assert_eq!(tag_version(""), None);
    }

    #[test]
    fn formats_asset_names_and_urls() {
        let base = env!("CARGO_PKG_REPOSITORY");
        assert_eq!(
            asset_url("3.1.2", InstallKind::WindowsSetup).as_deref(),
            Some(format!("{base}/releases/download/v3.1.2/rustyteX-3.1.2-windows-x64-setup.exe").as_str())
        );
        assert_eq!(
            asset_url("3.1.2", InstallKind::LinuxDeb).as_deref(),
            Some(format!("{base}/releases/download/v3.1.2/rustytex_3.1.2_amd64.deb").as_str())
        );
        assert_eq!(
            asset_url("3.1.2", InstallKind::LinuxRpm).as_deref(),
            Some(format!("{base}/releases/download/v3.1.2/rustytex-3.1.2-1.x86_64.rpm").as_str())
        );
        assert_eq!(
            asset_url("3.1.2", InstallKind::LinuxArch).as_deref(),
            Some(format!("{base}/releases/download/v3.1.2/rustytex-bin-3.1.2-1-x86_64.pkg.tar.zst").as_str())
        );
        assert_eq!(asset_url("3.1.2", InstallKind::Manual), None);
        assert_eq!(asset_url("../bad", InstallKind::LinuxDeb), None);
        assert_eq!(checksums_url("3.1.2").as_deref(), Some(format!("{base}/releases/download/v3.1.2/SHA256SUMS.txt").as_str()));
        assert_eq!(checksums_url("3.1.2;rm"), None);
    }

    #[test]
    fn parses_real_sha256sums_format() {
        let sums = "\
a3cfde401d5543990f6e4cfbfc2d9322620d30f44b7799ebdf4952a85e18e41a  rustyteX-3.1.2-linux-x64-portable.tar.xz
2169dfedcbf9eb2424e04df93fe605552159d3dcc848f02d2b547eeb6d4d7a1c *rustyteX-3.1.2-windows-x64-setup.exe
61DED88425FA80DDF511B0635773B8126917863F02C4EE633632FBBA8DBD1740  rustytex-3.1.2-1.x86_64.rpm
1e2fb2b9ca5a4c8ca0f9a324d780d127cc02541e561b29eb090b8830bbdaf87f  rustytex_3.1.2_amd64.deb
short  broken.deb
";
        assert_eq!(
            parse_checksum(sums, "rustyteX-3.1.2-windows-x64-setup.exe").as_deref(),
            Some("2169dfedcbf9eb2424e04df93fe605552159d3dcc848f02d2b547eeb6d4d7a1c")
        );
        assert_eq!(
            parse_checksum(sums, "rustytex-3.1.2-1.x86_64.rpm").as_deref(),
            Some("61ded88425fa80ddf511b0635773b8126917863f02c4ee633632fbba8dbd1740")
        );
        assert_eq!(parse_checksum(sums, "broken.deb"), None);
        assert_eq!(parse_checksum(sums, "missing.deb"), None);
    }

    #[test]
    fn verifies_sha256_and_deletes_damaged_file() {
        let dir = make_temp_dir().unwrap();
        let file = dir.join("sample.bin");
        let mut out = File::create(&file).unwrap();
        out.write_all(b"hello rustytex").unwrap();
        drop(out);
        let good = sha256_hex(&file).unwrap();
        assert_eq!(good.len(), 64);
        assert!(verify_sha256(&file, &good.to_ascii_uppercase()).is_ok());
        assert!(file.exists());
        let bad = "0".repeat(64);
        assert!(verify_sha256(&file, &bad).unwrap_err().contains("damaged"));
        assert!(!file.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn detects_windows_uninstaller() {
        let dir = make_temp_dir().unwrap();
        let exe = dir.join("rustytex.exe");
        fs::write(&exe, b"").unwrap();
        assert!(!windows_has_uninstaller(&exe));
        fs::write(dir.join("unins000.exe"), b"").unwrap();
        assert!(windows_has_uninstaller(&exe));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    #[ignore]
    fn downloads_and_verifies_real_release_asset() {
        let asset = asset_name("3.1.2", InstallKind::LinuxRpm).unwrap();
        let url = asset_url("3.1.2", InstallKind::LinuxRpm).unwrap();
        let sums = checksums_url("3.1.2").unwrap();
        let stop = AtomicBool::new(false);
        let mut last_bytes = 0;
        let (dir, file) = download_and_verify_from(&sums, &url, &asset, &stop, |done, total| {
            assert!(done >= last_bytes);
            last_bytes = done;
            if let Some(t) = total {
                assert!(done <= t);
            }
        })
        .unwrap();
        assert!(file.is_file() && last_bytes > 1_000_000, "downloaded {last_bytes} bytes");
        let _ = fs::remove_dir_all(dir);
    }
}
