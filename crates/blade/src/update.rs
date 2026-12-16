//! Updates from GitHub releases, signed with Ed25519. See "Updating Blade"
//! in docs/spec/10-skill.md.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::client::{self, VERSION};
use crate::paths;

const RELEASES: &str = "https://github.com/aveekpatra/blade-cli/releases";
pub const MANIFEST: &str = "update-macos-arm64.json";
pub const ASSET: &str = "Blade-macos-arm64.zip";
const BUNDLE_ID: &str = "com.aveekpatra.blade";

/// The public keys whose signatures this build accepts, as hex. A new key
/// is added next to the old one, so copies that know only the old key can
/// still take the update that brings the new one.
/// The first key was made on 2026-12-16 for 0.5.0.
pub const KEYS: &[&str] = &["9a32ab727955c17e7ac6c4749d6414af1afd4cab10c91a903752bc5e2bebcfa6"];

/// How long the new app has to say it started before the old one goes back.
const START_WAIT: Duration = Duration::from_secs(30);

/// `update-macos-arm64.json` in a release.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Manifest {
    pub version: String,
    pub asset: String,
    pub size: u64,
    pub sha256: String,
    pub signature: String,
}

impl Manifest {
    fn message(version: &str, asset: &str, size: u64, sha256: &str) -> String {
        format!("blade-update\n{version}\n{asset}\n{size}\n{sha256}\n")
    }

    pub fn sign(key: &SigningKey, version: &str, asset: &str, size: u64, sha256: &str) -> Manifest {
        let signature = key.sign(Self::message(version, asset, size, sha256).as_bytes());
        Manifest {
            version: version.into(),
            asset: asset.into(),
            size,
            sha256: sha256.into(),
            signature: hex(&signature.to_bytes()),
        }
    }

    /// Checks the fields are well formed and one of `keys` signed them.
    pub fn verify(&self, keys: &[&str]) -> Result<()> {
        ensure!(is_version(&self.version), "the update has a bad version: {:?}", self.version);
        ensure!(
            !self.asset.is_empty()
                && !self.asset.starts_with('.')
                && self.asset.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)),
            "the update has a bad file name: {:?}",
            self.asset
        );
        ensure!(
            self.sha256.len() == 64 && self.sha256.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "the update has a bad SHA-256"
        );
        let signature: [u8; 64] = unhex(&self.signature)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| anyhow!("the update has a bad signature"))?;
        let signature = Signature::from_bytes(&signature);
        let message = Self::message(&self.version, &self.asset, self.size, &self.sha256);
        let trusted = keys.iter().filter_map(|k| public_key(k).ok()).any(|key| {
            key.verify(message.as_bytes(), &signature).is_ok()
        });
        ensure!(trusted, "the update's signature does not match any key this Blade trusts");
        Ok(())
    }
}

/// Digits and dots only, so it is safe in a URL and compares as numbers.
fn is_version(text: &str) -> bool {
    !text.is_empty()
        && text.split('.').count() <= 4
        && text.split('.').all(|part| !part.is_empty() && part.len() <= 6 && part.chars().all(|c| c.is_ascii_digit()))
}

pub fn public_key(text: &str) -> Result<VerifyingKey> {
    let bytes: [u8; 32] = unhex(text)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| anyhow!("a public key is 64 hex digits"))?;
    Ok(VerifyingKey::from_bytes(&bytes)?)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

// MARK: Where things go

fn dir() -> PathBuf {
    paths::cache_dir().join("update")
}

fn staged_dir() -> PathBuf {
    dir().join("staged")
}

fn previous_dir() -> PathBuf {
    dir().join("previous")
}

fn log(line: &str) {
    let _ = fs::create_dir_all(paths::logs_dir());
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths::logs_dir().join("update.log"))
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let _ = writeln!(file, "{now} {line}");
    }
}

/// The installed Blade.app this CLI sits in. Only a copy in an
/// `Applications` folder updates, so a development build is left alone.
fn installed() -> Result<PathBuf> {
    let bundle = paths::own_bundle().ok_or_else(|| {
        anyhow!("this blade is not inside Blade.app, so there is nothing to update. Install Blade with install.sh")
    })?;
    let in_applications = bundle
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "Applications");
    ensure!(
        in_applications,
        "{} is not in an Applications folder. Only an installed Blade updates itself; rebuild a development copy instead",
        bundle.display()
    );
    Ok(bundle)
}

// MARK: Downloads

fn manifest_url() -> String {
    match std::env::var("BLADE_UPDATE_URL") {
        Ok(base) => format!("{}/{MANIFEST}", base.trim_end_matches('/')),
        Err(_) => format!("{RELEASES}/latest/download/{MANIFEST}"),
    }
}

fn asset_url(manifest: &Manifest) -> String {
    match std::env::var("BLADE_UPDATE_URL") {
        Ok(base) => format!("{}/{}", base.trim_end_matches('/'), manifest.asset),
        Err(_) => format!("{RELEASES}/download/v{}/{}", manifest.version, manifest.asset),
    }
}

/// Downloads `url` to `out` with curl, which every Mac has. No `--retry`:
/// curl 8.14 with it exits 0 after a 404.
fn fetch(url: &str, out: &Path, seconds: u32) -> Result<()> {
    let _ = fs::remove_file(out);
    let mut curl = Command::new("/usr/bin/curl");
    curl.args(["-fsSL", "--max-time", &seconds.to_string(), "-o"])
        .arg(out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if url.starts_with("https://") {
        curl.args(["--proto", "=https", "--proto-redir", "=https"]);
    }
    let result = curl.arg(url).output().context("could not run curl")?;
    if !result.status.success() || !out.is_file() {
        let why = String::from_utf8_lossy(&result.stderr).trim().to_string();
        bail!("could not download {url}: {}", if why.is_empty() { "curl failed".into() } else { why });
    }
    Ok(())
}

/// The signed update file of the latest release, checked.
pub fn latest() -> Result<Manifest> {
    fs::create_dir_all(dir())?;
    let file = dir().join(format!("{MANIFEST}.part"));
    fetch(&manifest_url(), &file, 30)?;
    let text = fs::read_to_string(&file)?;
    let _ = fs::remove_file(&file);
    let manifest: Manifest =
        serde_json::from_str(&text).context("the update file is not what Blade expects")?;
    manifest.verify(KEYS)?;
    Ok(manifest)
}

fn sha256_of(path: &Path) -> Result<(u64, String)> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let size = std::io::copy(&mut file, &mut hasher)?;
    Ok((size, hex(&hasher.finalize())))
}

fn plist_value(app: &Path, key: &str) -> Result<String> {
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"))
        .output()?;
    ensure!(out.status.success(), "{} has no {key}", app.display());
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The unpacked app is the version the signature named, is Blade, and its
/// code signature holds.
fn check_bundle(app: &Path, version: &str) -> Result<()> {
    ensure!(app.join("Contents/Helpers/blade").is_file(), "the update has no Blade.app inside");
    let got = plist_value(app, "CFBundleShortVersionString")?;
    ensure!(got == version, "the update says {version} but its Blade.app is {got}");
    let id = plist_value(app, "CFBundleIdentifier")?;
    ensure!(id == BUNDLE_ID, "the update's app is {id}, not Blade");
    let signed = Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(app)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    ensure!(signed.success(), "the update's code signature does not check");
    Ok(())
}

/// Downloads and checks the update into the staged folder, unless that
/// version is staged already. Returns the staged Blade.app.
fn stage(manifest: &Manifest) -> Result<PathBuf> {
    let staged = staged_dir();
    let app = staged.join("Blade.app");
    let have = fs::read_to_string(staged.join("version")).unwrap_or_default();
    if have.trim() == manifest.version && check_bundle(&app, &manifest.version).is_ok() {
        return Ok(app);
    }
    let zip = dir().join(format!("{}.part", manifest.asset));
    fetch(&asset_url(manifest), &zip, 900)?;
    let (size, sha256) = sha256_of(&zip)?;
    if size != manifest.size || sha256 != manifest.sha256 {
        let _ = fs::remove_file(&zip);
        bail!("the download does not match the signed update ({size} bytes, SHA-256 {sha256})");
    }
    if staged.exists() {
        fs::remove_dir_all(&staged)?;
    }
    fs::create_dir_all(&staged)?;
    let unpacked = Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(&zip)
        .arg(&staged)
        .status()?;
    let _ = fs::remove_file(&zip);
    ensure!(unpacked.success(), "could not unpack the update");
    check_bundle(&app, &manifest.version)?;
    fs::write(staged.join("version"), &manifest.version)?;
    log(&format!("staged {}", manifest.version));
    Ok(app)
}

// MARK: Swapping

/// Renames, or copies and removes when the two places are on different disks.
fn move_dir(from: &Path, to: &Path) -> Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
            let copied = Command::new("/usr/bin/ditto").arg(from).arg(to).status()?;
            ensure!(copied.success(), "could not copy {} to {}", from.display(), to.display());
            fs::remove_dir_all(from)?;
            Ok(())
        }
        Err(error) => Err(error).with_context(|| format!("could not move {} to {}", from.display(), to.display())),
    }
}

/// Moves `bundle` to `previous` and `new` into its place. If the second move
/// fails, the first is undone.
pub fn swap(bundle: &Path, new: &Path, previous: &Path) -> Result<()> {
    if previous.exists() {
        fs::remove_dir_all(previous)?;
    }
    if let Some(parent) = previous.parent() {
        fs::create_dir_all(parent)?;
    }
    move_dir(bundle, previous)?;
    if let Err(error) = move_dir(new, bundle) {
        move_dir(previous, bundle).context("and could not put the old Blade.app back")?;
        return Err(error);
    }
    Ok(())
}

// MARK: The app and the engine

fn app_running() -> bool {
    Command::new("/usr/bin/pgrep")
        .args(["-x", "Blade"])
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn process_alive(pid: u32) -> bool {
    Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    done()
}

/// Exports and other jobs running in the engine, which a restart would stop.
fn running_jobs() -> u64 {
    client::connect_existing()
        .ok()
        .and_then(|mut c| c.request(&client::request(0, "jobs", Value::Null)).ok())
        .and_then(|r| r.result)
        .and_then(|r| r["running"].as_u64())
        .unwrap_or(0)
}

/// Asks the app to quit through the engine, like `blade app --quit`, and
/// falls back to a plain terminate signal.
fn quit_app() -> Result<()> {
    if let Ok(mut connection) = client::connect_existing() {
        let _ = connection.request(&client::request(0, "app", json!({ "quit": true })));
    }
    if wait_until(Duration::from_secs(5), || !app_running()) {
        return Ok(());
    }
    let _ = Command::new("/usr/bin/pkill").args(["-TERM", "-x", "Blade"]).status();
    ensure!(
        wait_until(Duration::from_secs(5), || !app_running()),
        "Blade did not quit. Quit it, then run blade update again"
    );
    Ok(())
}

/// Has the new CLI replace a running engine, so the app and the agent talk
/// to the new one. It opens the same projects.
fn restart_engine(bundle: &Path) {
    let _ = Command::new(bundle.join("Contents/Helpers/blade"))
        .args(["update", "--engine"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn open_app(bundle: &Path) {
    let _ = Command::new("/usr/bin/open").arg(bundle).status();
}

/// Swaps in the staged app and opens it if `reopen`. Waits for the new app to
/// say it started, and puts the old one back if it does not.
fn install(bundle: &Path, staged: &Path, version: &str, reopen: bool, say: &dyn Fn(&str)) -> Result<()> {
    let previous = previous_dir().join("Blade.app");
    swap(bundle, staged, &previous)?;
    let _ = fs::remove_dir_all(staged_dir());
    fs::write(previous_dir().join("version"), VERSION)?;
    let _ = fs::remove_file(dir().join("started"));
    log(&format!("installed {version} over {VERSION} at {}", bundle.display()));
    restart_engine(bundle);
    // BLADE_NO_OPEN, as in install.sh: tests swap the app without opening it.
    if !reopen || std::env::var_os("BLADE_NO_OPEN").is_some() {
        say(&format!("Blade {version} is installed. It was {VERSION}."));
        return Ok(());
    }
    open_app(bundle);
    let started = wait_until(START_WAIT, || {
        fs::read_to_string(dir().join("started")).is_ok_and(|v| v.trim() == version)
    });
    if started || app_running() {
        say(&format!("Blade {version} is installed and open. It was {VERSION}."));
        return Ok(());
    }
    log(&format!("{version} did not start, putting {VERSION} back"));
    let failed = dir().join("failed/Blade.app");
    let _ = fs::remove_dir_all(dir().join("failed"));
    swap(bundle, &previous, &failed)?;
    restart_engine(bundle);
    open_app(bundle);
    bail!("Blade {version} did not start, so {VERSION} is back")
}

// MARK: Commands

pub struct Options {
    pub check: bool,
    pub rollback: bool,
    pub download: bool,
    pub wait_pid: Option<u32>,
    pub started: bool,
    pub engine: bool,
    pub json: bool,
}

pub fn run(o: Options) -> Result<ExitCode> {
    if o.started {
        fs::create_dir_all(dir())?;
        fs::write(dir().join("started"), VERSION)?;
        return Ok(ExitCode::SUCCESS);
    }
    if o.engine {
        client::match_engine()?;
        return Ok(ExitCode::SUCCESS);
    }
    let json = o.json;
    let say = move |text: &str| {
        if !json {
            println!("{text}");
        }
    };

    if o.rollback {
        let bundle = installed()?;
        let previous = previous_dir().join("Blade.app");
        ensure!(previous.exists(), "there is no earlier version to go back to");
        let version = fs::read_to_string(previous_dir().join("version")).unwrap_or_default();
        let was_open = app_running();
        if was_open {
            quit_app()?;
        }
        let swapped_out = dir().join("rolled-back/Blade.app");
        let _ = fs::remove_dir_all(dir().join("rolled-back"));
        swap(&bundle, &previous, &swapped_out)?;
        let _ = fs::remove_dir_all(dir().join("rolled-back"));
        let _ = fs::remove_dir_all(previous_dir());
        log(&format!("rolled back from {VERSION} to {}", version.trim()));
        restart_engine(&bundle);
        if was_open {
            open_app(&bundle);
        }
        say(&format!("Blade {} is back. It was {VERSION}.", version.trim()));
        if json {
            println!("{}", json!({ "version": version.trim(), "was": VERSION }));
        }
        return Ok(ExitCode::SUCCESS);
    }

    // The app's second step: install what it staged, once it has quit.
    if let Some(pid) = o.wait_pid {
        let bundle = installed()?;
        let staged = staged_dir().join("Blade.app");
        let result = (|| {
            let version = fs::read_to_string(staged_dir().join("version"))
                .map(|v| v.trim().to_string())
                .unwrap_or_default();
            ensure!(client::is_newer(&version, VERSION), "nothing newer is staged");
            check_bundle(&staged, &version)?;
            wait_until(Duration::from_secs(60), || !process_alive(pid));
            if app_running() {
                quit_app()?;
            }
            // An export finishes before the engine restarts.
            wait_until(Duration::from_secs(3600), || running_jobs() == 0);
            install(&bundle, &staged, &version, true, &|line: &str| log(line))
        })();
        if let Err(error) = &result {
            log(&format!("update failed: {error:#}"));
            if !app_running() {
                open_app(&bundle);
            }
        }
        result?;
        return Ok(ExitCode::SUCCESS);
    }

    let manifest = latest()?;
    let available = client::is_newer(&manifest.version, VERSION);
    if o.check {
        if json {
            println!(
                "{}",
                json!({ "current": VERSION, "latest": manifest.version, "available": available })
            );
        } else if available {
            say(&format!("Blade {} is out. You have {VERSION}. Run: blade update", manifest.version));
        } else {
            say(&format!("Blade {VERSION} is the latest."));
        }
        return Ok(ExitCode::SUCCESS);
    }
    if !available {
        say(&format!("Blade {VERSION} is the latest."));
        if json {
            println!("{}", json!({ "current": VERSION, "latest": manifest.version, "available": false }));
        }
        return Ok(ExitCode::SUCCESS);
    }

    let bundle = installed()?;
    let lock = fs::File::create(dir().join("lock"))?;
    ensure!(lock.try_lock().is_ok(), "another update is running");
    say(&format!("Downloading Blade {}", manifest.version));
    let staged = stage(&manifest)?;
    if o.download {
        if json {
            println!("{}", json!({ "version": manifest.version, "staged": true }));
        } else {
            say(&format!("Blade {} is downloaded and checked.", manifest.version));
        }
        return Ok(ExitCode::SUCCESS);
    }
    let jobs = running_jobs();
    ensure!(
        jobs == 0,
        "{jobs} job(s) are running, like an export. Update once they finish (blade jobs)"
    );
    let was_open = app_running();
    if was_open {
        quit_app()?;
    }
    install(&bundle, &staged, &manifest.version, was_open, &say)?;
    if json {
        println!("{}", json!({ "version": manifest.version, "was": VERSION }));
    }
    Ok(ExitCode::SUCCESS)
}

// MARK: Releases

pub fn key_path(given: Option<&Path>) -> PathBuf {
    given
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os("BLADE_UPDATE_KEY").map(PathBuf::from))
        .unwrap_or_else(|| paths::home().join(".config/blade/update-key"))
}

fn read_key(path: &Path) -> Result<SigningKey> {
    let text = fs::read_to_string(path).with_context(|| format!("could not read the signing key at {}", path.display()))?;
    let seed: [u8; 32] = unhex(&text)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| anyhow!("{} does not hold a key", path.display()))?;
    Ok(SigningKey::from_bytes(&seed))
}

/// Makes a key pair. Writes the private key, readable by this user only,
/// and prints the public key for `KEYS`.
pub fn keygen(path: &Path) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt as _;
    ensure!(!path.exists(), "{} exists. Move it away first; it may be the key releases need", path.display());
    let mut seed = [0u8; 32];
    std::io::Read::read_exact(&mut fs::File::open("/dev/urandom")?, &mut seed)?;
    let key = SigningKey::from_bytes(&seed);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    writeln!(file, "{}", hex(&seed))?;
    println!("{}", hex(key.verifying_key().as_bytes()));
    eprintln!("Wrote the private key to {}. Back it up: without it, installed copies cannot update.", path.display());
    Ok(())
}

/// Prints the signed update file for `zip`.
pub fn sign(zip: &Path, version: &str, key: &Path) -> Result<()> {
    ensure!(is_version(version), "{version:?} is not a version like 0.5.0");
    let key = read_key(key)?;
    let public = hex(key.verifying_key().as_bytes());
    ensure!(
        KEYS.contains(&public.as_str()),
        "this key is not one this build trusts. Add {public} to KEYS in crates/blade/src/update.rs"
    );
    let (size, sha256) = sha256_of(zip)?;
    let asset = zip
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow!("{} has no file name", zip.display()))?;
    ensure!(asset == ASSET, "the release zip must be named {ASSET}, not {asset}");
    let manifest = Manifest::sign(&key, version, asset, size, &sha256);
    manifest.verify(KEYS)?;
    println!("{}", serde_json::to_string(&manifest)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u8) -> SigningKey {
        SigningKey::from_bytes(&[n; 32])
    }

    fn public(n: u8) -> String {
        hex(key(n).verifying_key().as_bytes())
    }

    const SHA: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    #[test]
    fn a_signed_update_checks_with_its_key_only() {
        let m = Manifest::sign(&key(1), "0.5.0", ASSET, 1234, SHA);
        let mine = public(1);
        let other = public(2);
        assert!(m.verify(&[mine.as_str()]).is_ok());
        assert!(m.verify(&[other.as_str(), mine.as_str()]).is_ok());
        assert!(m.verify(&[other.as_str()]).is_err());
        assert!(m.verify(&[]).is_err());
    }

    #[test]
    fn changing_any_signed_field_breaks_the_signature() {
        let m = Manifest::sign(&key(1), "0.5.0", ASSET, 1234, SHA);
        let keys = [public(1)];
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        let changes: Vec<Manifest> = vec![
            Manifest { version: "0.5.1".into(), ..m.clone() },
            Manifest { version: "0.4.0".into(), ..m.clone() },
            Manifest { size: 1235, ..m.clone() },
            Manifest { asset: "Other.zip".into(), ..m.clone() },
            Manifest { sha256: SHA.replace('9', "8"), ..m.clone() },
        ];
        for changed in changes {
            assert!(changed.verify(&keys).is_err(), "{changed:?}");
        }
    }

    #[test]
    fn bad_fields_are_refused_before_the_signature() {
        let keys = [public(1)];
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        for (version, asset, sha) in [
            ("0.5.0/../../x", ASSET, SHA),
            ("v0.5.0", ASSET, SHA),
            ("", ASSET, SHA),
            ("0.5.0", "../Blade.zip", SHA),
            ("0.5.0", "a/b.zip", SHA),
            ("0.5.0", ASSET, "abc"),
            ("0.5.0", ASSET, &SHA.to_uppercase()),
        ] {
            let m = Manifest::sign(&key(1), version, asset, 1, sha);
            assert!(m.verify(&keys).is_err(), "{version} {asset} {sha}");
        }
    }

    #[test]
    fn the_update_file_round_trips_through_json() {
        let m = Manifest::sign(&key(3), "1.2.3", ASSET, 99, SHA);
        let text = serde_json::to_string(&m).unwrap();
        let back: Manifest = serde_json::from_str(&text).unwrap();
        assert_eq!(back, m);
        let keys = [public(3)];
        assert!(back.verify(&[keys[0].as_str()]).is_ok());
    }

    #[test]
    fn hex_round_trips_and_rejects_junk() {
        assert_eq!(unhex(&hex(&[0, 1, 254, 255])).unwrap(), vec![0, 1, 254, 255]);
        assert!(unhex("abc").is_none());
        assert!(unhex("zz").is_none());
    }

    #[test]
    fn the_built_in_keys_are_keys() {
        for key in KEYS {
            assert!(public_key(key).is_ok(), "{key}");
        }
    }

    #[test]
    fn swap_keeps_the_old_app_and_can_undo() {
        let root = std::env::temp_dir().join(format!("blade-swap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let apps = root.join("Applications");
        let bundle = apps.join("Blade.app");
        let new = root.join("staged/Blade.app");
        let previous = root.join("previous/Blade.app");
        fs::create_dir_all(&bundle).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(bundle.join("v"), "old").unwrap();
        fs::write(new.join("v"), "new").unwrap();

        swap(&bundle, &new, &previous).unwrap();
        assert_eq!(fs::read_to_string(bundle.join("v")).unwrap(), "new");
        assert_eq!(fs::read_to_string(previous.join("v")).unwrap(), "old");
        assert!(!new.exists());

        // Rolling back is the same swap the other way.
        let out = root.join("out/Blade.app");
        swap(&bundle, &previous, &out).unwrap();
        assert_eq!(fs::read_to_string(bundle.join("v")).unwrap(), "old");

        // A missing new app leaves the old one where it was.
        let missing = root.join("nothing/Blade.app");
        assert!(swap(&bundle, &missing, &previous).is_err());
        assert_eq!(fs::read_to_string(bundle.join("v")).unwrap(), "old");
        let _ = fs::remove_dir_all(&root);
    }
}
