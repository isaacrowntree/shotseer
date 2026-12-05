//! `cargo xtask mac-install`: build Shotseer.app on this Mac, sign it with a stable local identity and
//! install it in /Applications (stream MACBUILD; `./build-mac.sh` checks the prerequisites, then runs this).
//!
//! Until there's a notarised release (ADR 0013), Mac users build their own copy. A locally built app isn't
//! quarantined, so Gatekeeper never stops it; what matters is a signature that stays the same from build to
//! build, because macOS ties privacy permissions (Removable Volumes, Local Network…) to it. So the first run
//! makes a self-signed code-signing certificate, "Shotseer Local Build", records its SHA-1 in
//! `~/.shotseer-signing`, and every rebuild signs with it. A machine that already has `~/.shotseer-signing`
//! (or `SHOTSEER_MAC_IDENTITY`) keeps using that identity.
//!
//! The app is built with `SHOTSEER_SELF_BUILT=1` baked in: its updater never offers the release feed's
//! official build (which would replace it), and says how to rebuild instead (`app/src/update.rs`).
//!
//! ```text
//! cargo xtask mac-install [--yes] [--no-install] [--cli]
//!   --yes         don't ask: replace an existing copy and quit it if it's running; no CLI link unless --cli
//!   --no-install  build and sign into target/ only
//!   --cli         also link /usr/local/bin/shotseer to the app's CLI (asks for your password)
//! ```
//! Test hooks: `SHOTSEER_SIGNING_FILE` (instead of `~/.shotseer-signing`) and `SHOTSEER_SIGNING_KEYCHAIN`
//! (a keychain file instead of the login keychain; the certificate isn't marked trusted there).

use super::{cargo, home, mac_entitlements, mac_nested_code, mac_target_dir, newest_metallib, oss, run, signing, ui};
use anyhow::{Context, Result, bail};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The certificate's name in Keychain Access.
pub const CERT_NAME: &str = "Shotseer Local Build";
/// Where the app goes.
const APPLICATIONS: &str = "/Applications/Shotseer.app";
/// The CLI's link on PATH (the same one Shotseer › Install Command Line Tool makes).
const CLI_LINK: &str = "/usr/local/bin/shotseer";

struct Opts {
    yes: bool,
    install: bool,
    cli: bool,
}

pub fn run_task(args: &[String]) -> Result<()> {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        bail!("mac-install builds the Mac app on a Mac with Apple silicon");
    }
    let mut o = Opts { yes: false, install: true, cli: false };
    for a in args {
        match a.as_str() {
            "--yes" | "-y" => o.yes = true,
            "--no-install" => o.install = false,
            "--cli" => o.cli = true,
            _ => bail!("mac-install: unknown option {a} (--yes, --no-install, --cli)"),
        }
    }
    // SAFETY: single-threaded task runner, before spawning anything.
    unsafe {
        std::env::set_var("MACOSX_DEPLOYMENT_TARGET", "14.0");
        // Baked into the app (option_env! in app/src/update.rs): no release-feed updates for this copy.
        std::env::set_var("SHOTSEER_SELF_BUILT", "1");
    }
    // Ask everything up front, so the long build runs unattended.
    let id = Identity::local(o.yes)?;
    let started = std::time::Instant::now();
    let app = build(&id)?;
    eprintln!("xtask: built and signed {} in {}", app.display(), mins(started.elapsed()));
    if !o.install {
        println!("→ {}", app.display());
        return Ok(());
    }
    let dest = install(&app, &o)?;
    if o.cli || (!o.yes && ask(&format!("Link the `shotseer` command ({CLI_LINK}; asks for your password)?"), false)) {
        link_cli(&dest)?;
    }
    next_steps(&dest);
    Ok(())
}

/// `cargo xtask cli`: the release CLI, set aside as `target/shotseer-cli` (on a case-insensitive disk
/// `target/release/shotseer` is the app's `Shotseer` once the app is built) and signed with the same
/// identity as the app (`~/.shotseer-signing`) under the bundle's identifier `shotseer-cli`. The keychain
/// knows code by its signature: an ad-hoc build is a new program every rebuild, so each one asked for
/// the Mac password again to read the Nexxara sign-in; signed this way, one "Always Allow" lasts.
pub fn cli_task(args: &[String]) -> Result<()> {
    let yes = args.iter().any(|a| a == "--yes" || a == "-y");
    run(cargo().args(["build", "-q", "--release", "--bin", "shotseer"]))?;
    let target = mac_target_dir();
    let cli = target.join("shotseer-cli");
    let tmp = target.join("shotseer-cli.new");
    std::fs::copy(target.join("release/shotseer"), &tmp)?;
    let id = if cfg!(target_os = "macos") { Identity::local(yes)? } else { Identity::adhoc() };
    if cfg!(target_os = "macos") {
        let mut c = Command::new("codesign");
        c.args(["--force", "--options", "runtime", "--timestamp=none", "--identifier", "shotseer-cli"]);
        if let Some(k) = &id.keychain {
            c.arg("--keychain").arg(k);
        }
        c.args(["--sign", &id.hash]).arg(&tmp);
        signing(&mut c, &id.hash)?;
    }
    // Renamed into place, never written over: a copy that's running keeps its pages.
    std::fs::rename(&tmp, &cli)?;
    let out = Command::new(&cli).arg("--version").output()?;
    if !out.status.success() || !String::from_utf8_lossy(&out.stdout).to_lowercase().contains("shotseer") {
        bail!("{} isn't the CLI", cli.display());
    }
    println!("→ {}", cli.display());
    Ok(())
}

fn mins(d: std::time::Duration) -> String {
    format!("{}m{:02}s", d.as_secs() / 60, d.as_secs() % 60)
}

/// A yes/no question on the terminal. Without a terminal (CI), the default.
fn ask(q: &str, default: bool) -> bool {
    use std::io::IsTerminal as _;
    if !std::io::stdin().is_terminal() {
        return default;
    }
    eprint!("{q} [{}] ", if default { "Y/n" } else { "y/N" });
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        return default;
    }
    match line.trim().to_lowercase().as_str() {
        "" => default,
        a => a.starts_with('y'),
    }
}

// ---------- the signing identity ----------

/// What this build signs with: a certificate's SHA-1 (and the keychain it's in, if not the default list), or ad-hoc.
struct Identity {
    hash: String,
    keychain: Option<PathBuf>,
}

impl Identity {
    fn adhoc() -> Identity {
        eprintln!(
            "xtask: WARNING: signing ad-hoc. Every rebuild then looks like a new app to macOS, so it asks for its \
             privacy permissions (camera cards, local network) again after each one."
        );
        Identity { hash: "-".into(), keychain: None }
    }

    /// `SHOTSEER_MAC_IDENTITY`, else the identity recorded in `~/.shotseer-signing`, else a new (or found)
    /// "Shotseer Local Build" certificate, recorded there. Ad-hoc only if that fails or is declined.
    fn local(yes: bool) -> Result<Identity> {
        let keychain = std::env::var_os("SHOTSEER_SIGNING_KEYCHAIN").map(PathBuf::from);
        let record = record_file();
        let listed = list_identities(keychain.as_deref());
        // Existing machines keep their identity, whatever it is (the maintainer's is a development certificate).
        let recorded =
            std::env::var("SHOTSEER_MAC_IDENTITY").ok().or_else(|| std::fs::read_to_string(&record).ok()).map(|s| s.trim().to_string());
        if let Some(hash) = recorded {
            if listed.iter().any(|(h, n)| h.eq_ignore_ascii_case(&hash) || *n == hash) {
                eprintln!("xtask: signing with the identity recorded in {} ({hash})", record.display());
                return Ok(Identity { hash, keychain });
            }
            eprintln!("xtask: the identity recorded in {} ({hash:?}) isn't in the keychain.", record.display());
            eprintln!("xtask: delete that file to make a new one (macOS will then ask for Shotseer's permissions once more).");
            return Ok(Identity::adhoc());
        }
        // A certificate made by an earlier run whose record was deleted: use it again.
        if let Some((hash, _)) = listed.iter().find(|(_, n)| n == CERT_NAME) {
            write_record(&record, hash)?;
            eprintln!("xtask: signing with the existing \"{CERT_NAME}\" certificate ({hash})");
            return Ok(Identity { hash: hash.clone(), keychain });
        }
        let kc = keychain.clone().unwrap_or_else(|| home().join("Library/Keychains/login.keychain-db"));
        eprintln!(
            "xtask: Shotseer signs your build with a certificate of its own, so macOS remembers the permissions you give \
             it across rebuilds. This makes a self-signed code-signing certificate \"{CERT_NAME}\" (valid 10 years) in \
             {} and records it in {}.",
            kc.display(),
            record.display()
        );
        if !yes && !ask("Create it?", true) {
            return Ok(Identity::adhoc());
        }
        match create_certificate(&kc, keychain.is_none() && !yes) {
            Ok(hash) => {
                write_record(&record, &hash)?;
                eprintln!("xtask: created \"{CERT_NAME}\" ({hash}), recorded in {}", record.display());
                Ok(Identity { hash, keychain })
            }
            Err(e) => {
                eprintln!("xtask: couldn't create the certificate: {e:#}");
                Ok(Identity::adhoc())
            }
        }
    }
}

/// `~/.shotseer-signing` (or `SHOTSEER_SIGNING_FILE`): the SHA-1 of the identity every build signs with.
fn record_file() -> PathBuf {
    std::env::var_os("SHOTSEER_SIGNING_FILE").map(PathBuf::from).unwrap_or_else(|| crate::old_name::signing_record(&home()))
}

/// Only ever written when there's none (callers check): the maintainer's must never change.
fn write_record(record: &Path, hash: &str) -> Result<()> {
    if record.exists() {
        bail!("{} already exists; not replacing it", record.display());
    }
    std::fs::write(record, format!("{hash}\n")).with_context(|| format!("writing {}", record.display()))
}

/// Every code-signing identity (trusted or not: a self-signed certificate signs fine untrusted).
fn list_identities(keychain: Option<&Path>) -> Vec<(String, String)> {
    let mut c = Command::new("security");
    c.args(["find-identity", "-p", "codesigning"]);
    if let Some(k) = keychain {
        c.arg(k);
    }
    let out = c.output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    identities(&out)
}

/// (SHA-1, name) from `security find-identity` output, valid or not, each once.
fn identities(listed: &str) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = vec![];
    for l in listed.lines() {
        let Some((_, rest)) = l.trim().split_once(") ") else { continue };
        let Some((hash, name)) = rest.split_once(' ') else { continue };
        // `"Name"` or `"Name" (CSSMERR_TP_NOT_TRUSTED)`
        let name = name.trim().strip_prefix('"').and_then(|n| n.split('"').next()).unwrap_or_default().to_string();
        if hash.len() == 40 && !v.iter().any(|(h, _)| h == hash) {
            v.push((hash.to_string(), name));
        }
    }
    v
}

/// A self-signed code-signing certificate and its key, into `keychain`, with codesign allowed to use the key.
/// `trust`: also mark it trusted for code signing for this user (macOS asks for the password).
fn create_certificate(keychain: &Path, trust: bool) -> Result<String> {
    let dir = std::env::temp_dir().join(format!("shotseer-cert-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let r = (|| -> Result<String> {
        std::fs::write(
            dir.join("cert.cnf"),
            format!(
                "[req]\ndistinguished_name=dn\nprompt=no\nx509_extensions=ext\n[dn]\nCN={CERT_NAME}\n[ext]\n\
                 basicConstraints=critical,CA:false\nkeyUsage=critical,digitalSignature\n\
                 extendedKeyUsage=critical,codeSigning\nsubjectKeyIdentifier=hash\n"
            ),
        )?;
        // macOS's own LibreSSL: its PKCS#12 encryption is what `security import` reads (OpenSSL 3's default isn't).
        let ssl = "/usr/bin/openssl";
        run(Command::new(ssl).current_dir(&dir).args([
            "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "3650", "-config", "cert.cnf", "-keyout", "key.pem", "-out",
            "cert.pem",
        ]))?;
        let pass = format!("shotseer-{}", std::process::id()); // only protects the temporary .p12
        run(Command::new(ssl)
            .current_dir(&dir)
            .args(["pkcs12", "-export", "-inkey", "key.pem", "-in", "cert.pem", "-name", CERT_NAME, "-out", "id.p12", "-passout"])
            .arg(format!("pass:{pass}")))?;
        run(Command::new("security")
            .current_dir(&dir)
            .args(["import", "id.p12", "-f", "pkcs12", "-P", &pass, "-T", "/usr/bin/codesign", "-k"])
            .arg(keychain))?;
        let fp = super::output(Command::new(ssl).current_dir(&dir).args(["x509", "-in", "cert.pem", "-noout", "-fingerprint", "-sha1"]))?;
        let hash = fp.split('=').nth(1).context("no fingerprint")?.replace(':', "").trim().to_uppercase();
        if trust {
            eprintln!("xtask: marking it trusted for code signing (for you only); macOS asks for your password.");
            let st = Command::new("security")
                .args(["add-trusted-cert", "-r", "trustRoot", "-p", "codeSign", "-k"])
                .arg(keychain)
                .arg(dir.join("cert.pem"))
                .status();
            if !st.is_ok_and(|s| s.success()) {
                eprintln!("xtask: not marked trusted (signing works without it; Keychain Access shows it as untrusted).");
            }
        }
        Ok(hash)
    })();
    let _ = std::fs::remove_dir_all(&dir); // the private key's only copy outside the keychain
    r
}

// ---------- build and sign ----------

/// The release app with its CLI and metallib, signed inside-out with the hardened runtime. Same bundle as
/// `package_mac`'s, minus Velopack (a self-built copy never takes the feed's updates).
fn build(id: &Identity) -> Result<PathBuf> {
    ui()?;
    run(cargo().args(["build", "-q", "--release", "--bin", "shotseer"]))?;
    let target = mac_target_dir();
    // macOS disks ignore case: target/release/shotseer (CLI) and Shotseer (app) are one file. Set the CLI aside.
    let cli = target.join("shotseer-cli");
    std::fs::copy(target.join("release/shotseer"), &cli)?;
    run(cargo().current_dir(super::root().join("app")).args([
        "tauri",
        "build",
        "--bundles",
        "app",
        "-c",
        r#"{"build":{"beforeBuildCommand":""},"bundle":{"active":true}}"#,
    ]))?;
    let app = target.join("release/bundle/macos/Shotseer.app");
    std::fs::copy(&cli, app.join("Contents/MacOS/shotseer-cli"))?;
    oss::ship(&app.join("Contents/Resources"))?;
    let out = Command::new(app.join("Contents/MacOS/shotseer-cli")).arg("--version").output()?;
    if !out.status.success() || !String::from_utf8_lossy(&out.stdout).to_lowercase().contains("shotseer") {
        bail!("Contents/MacOS/shotseer-cli isn't the CLI");
    }
    // MLX's kernels (ADR 0015) in Resources, linked beside the executable where MLX looks.
    let metallib = newest_metallib().context("no mlx.metallib in the build folder (is MLX built?)")?;
    std::fs::copy(&metallib, app.join("Contents/Resources/mlx.metallib"))?;
    let link = app.join("Contents/MacOS/mlx.metallib");
    let _ = std::fs::remove_file(&link);
    #[cfg(unix)]
    std::os::unix::fs::symlink("../Resources/mlx.metallib", &link)?;
    #[cfg(not(unix))]
    bail!("a Mac app is built on a Mac (no symlinks here for {})", link.display());
    for exe in ["Shotseer", "shotseer-cli"] {
        run(Command::new("strip").arg("-x").arg(app.join("Contents/MacOS").join(exe)))?;
    }
    sign(&app, id)?;
    Ok(app)
}

/// Inside-out, hardened runtime, the app's entitlements; no secure timestamp (it needs Apple's server and a
/// local build has no use for one), so it builds offline.
fn sign(app: &Path, id: &Identity) -> Result<()> {
    let main = app.join("Contents/MacOS/Shotseer");
    let codesign = |path: &Path, entitlements: bool| {
        let mut c = Command::new("codesign");
        c.args(["--force", "--options", "runtime", "--timestamp=none"]);
        if entitlements {
            c.arg("--entitlements").arg(mac_entitlements());
        }
        if let Some(k) = &id.keychain {
            c.arg("--keychain").arg(k);
        }
        c.args(["--sign", &id.hash]).arg(path);
        c
    };
    for f in mac_nested_code(app)? {
        if f != main {
            signing(&mut codesign(&f, false), &id.hash)?;
        }
    }
    signing(&mut codesign(app, true), &id.hash)?;
    run(Command::new("codesign").args(["--verify", "--deep", "--strict", "-vv"]).arg(app))
}

// ---------- install ----------

/// PIDs of a running Shotseer from exactly this bundle (another copy, e.g. a test build in target/, is left alone).
fn running_from(app: &Path) -> Vec<u32> {
    let exe = app.join("Contents/MacOS/Shotseer");
    let out = Command::new("ps").args(["-axo", "pid=,comm="]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    out.unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (pid, comm) = l.trim().split_once(' ')?;
            (Path::new(comm.trim()) == exe).then(|| pid.parse().ok()).flatten()
        })
        .collect()
}

/// Copy the app to /Applications (or ~/Applications when /Applications isn't writable), asking before replacing a
/// copy or quitting it. Returns where it went.
fn install(app: &Path, o: &Opts) -> Result<PathBuf> {
    let mut dest = PathBuf::from(APPLICATIONS);
    let writable = |d: &Path| {
        let probe = d.join(format!(".shotseer-write-{}", std::process::id()));
        let ok = std::fs::write(&probe, b"").is_ok();
        let _ = std::fs::remove_file(&probe);
        ok
    };
    if !dest.parent().is_some_and(writable) {
        let user = home().join("Applications");
        std::fs::create_dir_all(&user)?;
        eprintln!("xtask: /Applications isn't writable for you; installing in {}", user.display());
        dest = user.join("Shotseer.app");
    }
    if dest.exists() && !o.yes && !ask(&format!("Replace the Shotseer in {}?", dest.parent().unwrap_or(&dest).display()), true) {
        bail!("not installed; the new build is in {}", app.display());
    }
    let pids = running_from(&dest);
    if !pids.is_empty() {
        if !o.yes && !ask("Shotseer is running from there. Quit it now?", true) {
            bail!("not installed (Shotseer is running); the new build is in {}", app.display());
        }
        for p in &pids {
            let _ = Command::new("kill").args(["-TERM", &p.to_string()]).status();
        }
        let t = std::time::Instant::now();
        while !running_from(&dest).is_empty() {
            if t.elapsed() > std::time::Duration::from_secs(20) {
                bail!("Shotseer didn't quit (pid {pids:?}); quit it and run this again");
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
    // Copy beside it, then swap: an interrupted copy never leaves a half app in Applications.
    let tmp = dest.with_extension("app.new");
    let _ = std::fs::remove_dir_all(&tmp);
    run(Command::new("ditto").arg(app).arg(&tmp))?;
    if dest.exists() {
        std::fs::remove_dir_all(&dest).with_context(|| format!("removing the old {}", dest.display()))?;
    }
    std::fs::rename(&tmp, &dest)?;
    run(Command::new("codesign").args(["--verify", "--deep", "--strict"]).arg(&dest))?;
    eprintln!("xtask: installed {}", dest.display());
    Ok(dest)
}

/// /usr/local/bin/shotseer → the app's CLI (sudo: the folder belongs to the system). Skipped when it's there already.
fn link_cli(app: &Path) -> Result<()> {
    let cli = app.join("Contents/MacOS/shotseer-cli");
    if std::fs::read_link(CLI_LINK).is_ok_and(|t| t == cli) {
        eprintln!("xtask: {CLI_LINK} already points at {}", cli.display());
        return Ok(());
    }
    run(Command::new("sudo").args(["mkdir", "-p", "/usr/local/bin"]))?;
    run(Command::new("sudo").args(["ln", "-sf"]).arg(&cli).arg(CLI_LINK))
}

fn next_steps(app: &Path) {
    println!(
        "\nShotseer is installed: {app}\n\
         \n\
         Open it from Applications or Spotlight. The first time, macOS asks once for each of these (allow them):\n\
         - reading a camera card (\"access files on a removable volume\"),\n\
         - finding your other computers for travel sync (\"find devices on your local network\"),\n\
         - a library in Documents, Desktop or on a network drive, if yours is there.\n\
         Because every rebuild is signed with the same certificate, macOS remembers your answers.\n\
         \n\
         Settings › Updates & components downloads ffmpeg and the AI model. To update Shotseer itself:\n\
         git pull && ./build-mac.sh",
        app = app.display()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identities_valid_or_not() {
        let listed = r#"Policy: Code Signing
  Matching identities
  1) 5D78E92144BA2B00E533C7075C01EB4732959697 "Shotseer Local Build" (CSSMERR_TP_NOT_TRUSTED)
  2) 0A1B2C3D4E5F60718293A4B5C6D7E8F901234567 "Apple Development: Someone (ABCDE12345)"
     2 identities found

  Valid identities only
  1) 0A1B2C3D4E5F60718293A4B5C6D7E8F901234567 "Apple Development: Someone (ABCDE12345)"
     1 valid identities found"#;
        let ids = identities(listed);
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], ("5D78E92144BA2B00E533C7075C01EB4732959697".into(), CERT_NAME.into()));
        assert!(ids[1].1.starts_with("Apple Development"));
    }

    #[test]
    fn record_is_never_replaced() {
        let f = std::env::temp_dir().join(format!("shotseer-record-{}", std::process::id()));
        let _ = std::fs::remove_file(&f);
        write_record(&f, "AAAA").unwrap();
        assert!(write_record(&f, "BBBB").is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap().trim(), "AAAA");
        let _ = std::fs::remove_file(&f);
    }

    /// Only the app at the given path counts as running there.
    #[test]
    fn running_only_from_that_path() {
        assert!(running_from(Path::new("/nonexistent/Shotseer.app")).is_empty());
    }
}
