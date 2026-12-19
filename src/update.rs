//! Finding a newer release on GitHub and installing it. Nothing in here runs unless the
//! user asks for it: the app never checks by itself.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The version of this copy: the release tag for a released build, "dev" for one built
/// from source.
pub const VERSION: &str = match option_env!("MDE_VERSION") {
    Some(version) => version,
    None => "dev",
};
pub const REPO_URL: &str = "https://github.com/ohnotnow/mde-rust";
const LATEST_RELEASE_URL: &str = "https://api.github.com/repos/ohnotnow/mde-rust/releases/latest";
// These three match what the release workflow publishes and what build.sh assembles.
const ZIP_NAME: &str = "MDERust-macos-arm64.zip";
const SUMS_NAME: &str = "SHA256SUMS";
const APP_NAME: &str = "MDERust.app";
const BINARY: &str = "Contents/MacOS/mde-rust";

/// A release on GitHub.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    zip_url: Option<String>,
    sums_url: Option<String>,
}

/// "1.2.3" as numbers. Anything else, "dev" included, is not a release version.
fn parse_version(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.').map(|part| part.parse::<u64>().ok());
    let numbers = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(numbers)
}

/// Whether this copy is a released build, as opposed to one built from source.
pub fn is_release() -> bool {
    parse_version(VERSION).is_some()
}

/// Whether `latest` is a later release than `current`. A copy built from source has no
/// release version, so nothing counts as newer than it.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

/// Runs curl and returns what it printed. curl is used so the app carries no networking
/// code of its own.
fn curl(args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("curl")
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--max-time", "120"])
        .args(args)
        .output()
        .map_err(|error| format!("Could not run curl: {error}"))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

fn parse_release(json: &[u8]) -> Result<Release, String> {
    let json: serde_json::Value = serde_json::from_slice(json)
        .map_err(|error| format!("GitHub's answer could not be read: {error}"))?;
    let asset = |name: &str| {
        json["assets"]
            .as_array()?
            .iter()
            .find(|asset| asset["name"] == name)?["browser_download_url"]
            .as_str()
            .map(String::from)
    };
    Ok(Release {
        version: json["tag_name"]
            .as_str()
            .ok_or("GitHub's answer names no release")?
            .to_string(),
        notes: json["body"].as_str().unwrap_or_default().trim().to_string(),
        zip_url: asset(ZIP_NAME),
        sums_url: asset(SUMS_NAME),
    })
}

/// Asks GitHub for the latest release. This is the app's only use of the network.
pub fn latest_release() -> Result<Release, String> {
    let json = curl(&["--max-time", "15", LATEST_RELEASE_URL])
        .map_err(|error| format!("Could not ask GitHub for the latest release: {error}"))?;
    parse_release(&json)
}

/// The app this program is running from, if it can be replaced by an update. A copy built
/// from source is never replaced.
pub fn updatable_app() -> Result<PathBuf, String> {
    if !is_release() {
        return Err(
            "This copy was built from source, so it does not update itself. \
                    To update it, pull the latest code and run build.sh"
                .into(),
        );
    }
    let program = std::env::current_exe()
        .and_then(|path| path.canonicalize())
        .map_err(|error| format!("Could not find this program on disk: {error}"))?;
    // MDERust.app/Contents/MacOS/mde-rust
    program
        .ancestors()
        .nth(3)
        .filter(|app| app.extension().is_some_and(|ext| ext == "app") && program.ends_with(BINARY))
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            "This copy is not running from an app, so there is nothing to replace".into()
        })
}

/// The SHA-256 of a file, by way of the shasum that comes with macOS.
fn sha256(path: &Path) -> Result<String, String> {
    let output = Command::new("shasum")
        .args(["-a", "256"])
        .arg(path)
        .output()
        .map_err(|error| format!("Could not run shasum: {error}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    match text.split_whitespace().next() {
        Some(hash) if output.status.success() => Ok(hash.to_lowercase()),
        _ => Err("Could not work out the download's checksum".into()),
    }
}

/// The checksum a SHA256SUMS file gives for `name`.
fn expected_sum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.split_once(char::is_whitespace)?;
        (file.trim().trim_start_matches('*') == name).then(|| hash.to_lowercase())
    })
}

/// Starts the new app's program once to see that this Mac will run it. A managed Mac may
/// refuse a downloaded program, and it is better to find out before the swap than after.
pub fn try_run(app: &Path) -> Result<(), String> {
    let refused = "The new version would not start on this Mac, so the current one was kept";
    let mut child = Command::new(app.join(BINARY))
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("{refused}: {error}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("{refused}: it ended with {status}")),
            Ok(None) if started.elapsed() < Duration::from_secs(30) => {
                std::thread::sleep(Duration::from_millis(100))
            }
            Ok(None) => {
                // Best effort: it is already being reported as a failure.
                let _ = child.kill();
                return Err(format!("{refused}: it did not answer"));
            }
            Err(error) => return Err(format!("{refused}: {error}")),
        }
    }
}

/// Replaces the app at `app` with `release`. The download is checked against the
/// release's checksums and started once (`try_run`) before anything is swapped, and the
/// current app is put back if the swap fails part way.
pub fn install(
    release: &Release,
    app: &Path,
    try_run: impl Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let (Some(zip_url), Some(sums_url)) = (&release.zip_url, &release.sums_url) else {
        return Err(format!(
            "Release {} does not have both a download and its checksums, so it cannot be installed safely",
            release.version
        ));
    };
    let folder = app.parent().ok_or("The app has no folder to update in")?;
    // Beside the app, so the swap is a rename on one disk. Making it also proves the
    // folder can be written to, before anything is downloaded.
    let staging = folder.join(format!(".mde-rust-update-{}", std::process::id()));
    std::fs::create_dir(&staging)
        .map_err(|error| format!("Cannot write to {}: {error}", folder.display()))?;

    let swapped = (|| {
        let zip = staging.join(ZIP_NAME);
        let (zip_path, staging_path) = (zip.to_string_lossy(), staging.to_string_lossy());
        curl(&["--output", &zip_path, zip_url])
            .map_err(|error| format!("Could not download the update: {error}"))?;
        let sums = curl(&[sums_url])
            .map_err(|error| format!("Could not download the update's checksums: {error}"))?;
        let expected = expected_sum(&String::from_utf8_lossy(&sums), ZIP_NAME)
            .ok_or("The release's checksums do not mention the download")?;
        if sha256(&zip)? != expected {
            return Err("The download does not match its checksum, so it was not installed".into());
        }

        let unpacked = Command::new("ditto")
            .args(["-x", "-k", &zip_path, &staging_path])
            .status()
            .map_err(|error| format!("Could not run ditto: {error}"))?;
        let new_app = staging.join(APP_NAME);
        if !unpacked.success() || !new_app.join(BINARY).is_file() {
            return Err("The download could not be unpacked".into());
        }
        try_run(&new_app)?;

        let old_app = staging.join("previous.app");
        std::fs::rename(app, &old_app)
            .map_err(|error| format!("Could not move the current app aside: {error}"))?;
        if let Err(error) = std::fs::rename(&new_app, app) {
            // Put the current app back. If even that fails, say where it is.
            return Err(match std::fs::rename(&old_app, app) {
                Ok(()) => format!("Could not put the new app in place: {error}"),
                Err(_) => format!(
                    "Could not put the new app in place: {error}. The current app is now at {}",
                    old_app.display()
                ),
            });
        }
        Ok(())
    })();

    // The staging folder holds the download and, after a swap, the previous app. The
    // update's outcome does not depend on tidying it, so a failure here is only reported.
    if let Err(error) = std::fs::remove_dir_all(&staging) {
        eprintln!("mde: could not remove {}: {error}", staging.display());
    }
    swapped
}

/// Handles the command-line requests about the app itself. Returns the exit code if
/// `args` was one of them, or None if the app should start as usual.
pub fn run_command(args: &[String]) -> Option<i32> {
    match args.first().map(String::as_str) {
        Some("--version") => {
            println!("mde-rust {VERSION}");
            Some(0)
        }
        // 0: up to date, 1: a newer release exists, 2: the check failed.
        Some("--check-update") => Some(match latest_release() {
            Ok(release) if is_newer(&release.version, VERSION) => {
                println!("{} is available (this is {VERSION})", release.version);
                1
            }
            Ok(release) if !is_release() => {
                println!(
                    "This copy was built from source. The latest release is {}.",
                    release.version
                );
                0
            }
            Ok(_) => {
                println!("{VERSION} is the latest release");
                0
            }
            Err(error) => {
                eprintln!("mde: {error}");
                2
            }
        }),
        Some("--self-update") => {
            let yes = args[1..].iter().any(|arg| arg == "--yes" || arg == "-y");
            Some(self_update(yes))
        }
        _ => None,
    }
}

fn self_update(yes: bool) -> i32 {
    // Looked up first, so that a copy that cannot update still hears what is out.
    let release = match latest_release() {
        Ok(release) => release,
        Err(error) => {
            eprintln!("mde: {error}");
            return 2;
        }
    };
    let app = match updatable_app() {
        Ok(app) => app,
        Err(error) => {
            eprintln!("mde: {error}. The latest release is {}.", release.version);
            return 1;
        }
    };
    if !is_newer(&release.version, VERSION) {
        println!("{VERSION} is the latest release");
        return 0;
    }
    println!("Update {VERSION} to {}", release.version);
    if !release.notes.is_empty() {
        println!("\n{}\n", release.notes);
    }
    if !yes {
        print!("Install it? [y/N] ");
        let mut answer = String::new();
        let asked = std::io::stdout()
            .flush()
            .and_then(|_| std::io::stdin().read_line(&mut answer));
        if asked.is_err() || !answer.trim().eq_ignore_ascii_case("y") {
            println!("Nothing was changed");
            return 0;
        }
    }
    match install(&release, &app, try_run) {
        Ok(()) => {
            println!(
                "Installed {}. If the app is open, quit and reopen it to use the new version.",
                release.version
            );
            0
        }
        Err(error) => {
            eprintln!("mde: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(parse_version("1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("dev"), None);
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(parse_version("v1.2.3"), None);
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.1.1", "0.1.1"));
        assert!(!is_newer("0.1.0", "0.1.1"));
        // A copy built from source is never told it is out of date.
        assert!(!is_newer("9.9.9", "dev"));
    }

    #[test]
    fn a_release_is_read_from_githubs_json() {
        let json = br#"{
            "tag_name": "0.2.0",
            "body": "  Notes here.\n",
            "assets": [
                {"name": "SHA256SUMS", "browser_download_url": "https://example.com/sums"},
                {"name": "MDERust-macos-arm64.zip", "browser_download_url": "https://example.com/zip"}
            ]
        }"#;
        let release = parse_release(json).unwrap();
        assert_eq!(release.version, "0.2.0");
        assert_eq!(release.notes, "Notes here.");
        assert_eq!(release.zip_url.as_deref(), Some("https://example.com/zip"));
        assert_eq!(
            release.sums_url.as_deref(),
            Some("https://example.com/sums")
        );

        let bare = parse_release(br#"{"tag_name": "0.1.1", "assets": []}"#).unwrap();
        assert_eq!(bare.sums_url, None);
        assert!(parse_release(b"not json").is_err());
        assert!(parse_release(br#"{"message": "Not Found"}"#).is_err());
    }

    #[test]
    fn a_checksum_is_found_by_file_name() {
        let sums = "aaa  other.zip\nBBB *MDERust-macos-arm64.zip\n";
        assert_eq!(expected_sum(sums, ZIP_NAME).as_deref(), Some("bbb"));
        assert_eq!(expected_sum(sums, "missing.zip"), None);
    }

    /// A folder holding an installed app that says "old", and a release (served from
    /// disk) whose app says "new".
    struct Fixture {
        root: PathBuf,
        app: PathBuf,
        release: Release,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("mde-update-{name}-{}", std::process::id()));
            // Left over only if an earlier run of this test was killed.
            let _ = std::fs::remove_dir_all(&root);
            let write_app = |folder: &Path, says: &str| {
                let binary = folder.join(APP_NAME).join(BINARY);
                std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
                std::fs::write(binary, says).unwrap();
            };
            let (installed, served) = (root.join("Applications"), root.join("served"));
            write_app(&installed, "old");
            write_app(&served, "new");
            let zip = served.join(ZIP_NAME);
            let zipped = Command::new("ditto")
                .args(["-c", "-k", "--keepParent"])
                .arg(served.join(APP_NAME))
                .arg(&zip)
                .status()
                .unwrap();
            assert!(zipped.success());
            let sums = served.join(SUMS_NAME);
            std::fs::write(&sums, format!("{}  {ZIP_NAME}\n", sha256(&zip).unwrap())).unwrap();
            let url = |path: &Path| Some(format!("file://{}", path.display()));
            Self {
                app: installed.join(APP_NAME),
                release: Release {
                    version: "9.9.9".into(),
                    notes: String::new(),
                    zip_url: url(&zip),
                    sums_url: url(&sums),
                },
                root,
            }
        }

        fn installed_says(&self) -> String {
            std::fs::read_to_string(self.app.join(BINARY)).unwrap()
        }

        /// What is in the folder the app lives in: only the app, if nothing was left behind.
        fn folder_holds(&self) -> Vec<String> {
            let mut names: Vec<_> = std::fs::read_dir(self.app.parent().unwrap())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn an_update_replaces_the_app_and_leaves_nothing_behind() {
        let fixture = Fixture::new("happy");
        install(&fixture.release, &fixture.app, |app| {
            // The new app is offered for a trial run before the swap.
            assert_eq!(std::fs::read_to_string(app.join(BINARY)).unwrap(), "new");
            Ok(())
        })
        .unwrap();
        assert_eq!(fixture.installed_says(), "new");
        assert_eq!(fixture.folder_holds(), [APP_NAME]);
    }

    #[test]
    fn a_download_that_fails_its_checksum_is_not_installed() {
        let mut fixture = Fixture::new("checksum");
        let sums = fixture.root.join("served").join(SUMS_NAME);
        std::fs::write(&sums, format!("{}  {ZIP_NAME}\n", "0".repeat(64))).unwrap();
        fixture.release.sums_url = Some(format!("file://{}", sums.display()));
        let error = install(&fixture.release, &fixture.app, |_| {
            panic!("a download that fails its checksum must not be run")
        })
        .unwrap_err();
        assert!(error.contains("does not match its checksum"), "{error}");
        assert_eq!(fixture.installed_says(), "old");
        assert_eq!(fixture.folder_holds(), [APP_NAME]);
    }

    #[test]
    fn an_update_that_will_not_start_leaves_the_current_app() {
        let fixture = Fixture::new("refused");
        let error = install(&fixture.release, &fixture.app, |_| Err("blocked".into())).unwrap_err();
        assert_eq!(error, "blocked");
        assert_eq!(fixture.installed_says(), "old");
        assert_eq!(fixture.folder_holds(), [APP_NAME]);
    }

    #[test]
    fn a_release_without_checksums_is_refused_before_anything_is_written() {
        let mut fixture = Fixture::new("nosums");
        fixture.release.sums_url = None;
        let error = install(&fixture.release, &fixture.app, |_| Ok(())).unwrap_err();
        assert!(error.contains("checksums"), "{error}");
        assert_eq!(fixture.installed_says(), "old");
        assert_eq!(fixture.folder_holds(), [APP_NAME]);
    }

    #[test]
    fn a_download_that_cannot_be_fetched_leaves_the_current_app() {
        let mut fixture = Fixture::new("missing");
        fixture.release.zip_url = Some("file:///nowhere/at/all.zip".into());
        let error = install(&fixture.release, &fixture.app, |_| Ok(())).unwrap_err();
        assert!(error.contains("Could not download the update"), "{error}");
        assert_eq!(fixture.installed_says(), "old");
        assert_eq!(fixture.folder_holds(), [APP_NAME]);
    }
}
