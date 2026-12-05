//! The command line's contract with scripts and agents (docs/cli/json.md; J14 in
//! docs/research/jobs/14-cli.md), run as a script would: the real binary, no terminal (stdin is
//! /dev/null, output piped), its own settings file (`SHOTSEER_CONFIG`), home, catalogs and a
//! synthetic card in a scratch folder. Nothing here touches the user's settings or media.

use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Scratch {
    t: tempfile::TempDir,
}

impl Scratch {
    fn new() -> Scratch {
        let s = Scratch { t: tempfile::tempdir().unwrap() };
        fs::create_dir_all(s.path("home")).unwrap();
        s
    }
    fn path(&self, p: &str) -> PathBuf {
        self.t.path().join(p)
    }
    fn cfg(&self) -> PathBuf {
        self.path("settings.json")
    }
    fn settings(&self, json: &str) {
        fs::write(self.cfg(), json).unwrap();
    }
    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_shotseer"));
        c.env("SHOTSEER_CONFIG", self.cfg())
            .env("SHOTSEER_CATALOGS", self.path("catalogs"))
            .env("SHOTSEER_TEST_INSTANCE", "1")
            .env("HOME", self.path("home"))
            .env("SHOTSEER_LOG", "warn")
            .stdin(Stdio::null());
        c
    }
    fn run(&self, args: &[&str]) -> Output {
        self.cmd().args(args).output().unwrap()
    }
    fn card(&self) -> PathBuf {
        let card = self.path("card");
        shotseer::testkit::Card::new(&card)
            .shot("DSC00001", "2026:11:21 10:00:00", true, "a")
            .shot("DSC00002", "2026:11:21 10:00:05", false, "b")
            .lone_jpeg("DSC00003", "2026:11:21 11:00:00", "c");
        card
    }
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn stdout_json(o: &Output) -> Value {
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout isn't one JSON document ({e}):\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    })
}

fn stderr_error(o: &Output) -> Value {
    let err = String::from_utf8_lossy(&o.stderr);
    let line = err.lines().rev().find(|l| l.starts_with('{')).unwrap_or_else(|| panic!("no JSON error on stderr:\n{err}"));
    let v: Value = serde_json::from_str(line).unwrap();
    assert_eq!(v["schema"], 1, "{v}");
    assert_eq!(v["error"]["exit"].as_i64(), o.status.code().map(i64::from), "{v}");
    v["error"].clone()
}

fn photos_in(dir: &Path) -> usize {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file() && !e.path().components().any(|c| c.as_os_str() == ".shotseer"))
        .count()
}

/// J14-02: with no terminal, a missing photo library is a usage error (exit 2) saying how to give
/// one; photos are never switched off and nothing is saved.
#[test]
fn unattended_first_import_without_a_library_says_so_and_changes_nothing() {
    let sc = Scratch::new();
    let card = sc.card();
    let o = sc.run(&["import", "--yes", "--json", s(&card)]);
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stderr));
    let e = stderr_error(&o);
    assert_eq!(e["code"], "no_library");
    assert!(e["hint"].as_str().unwrap().contains("--photos"), "{e}");
    assert!(!sc.cfg().exists(), "no settings were written (photos were never turned off)");
    // Without --json: the same, in words, and still nothing on stdout that looks like a prompt.
    let o = sc.run(&["import", "--yes", s(&card)]);
    assert_eq!(o.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&o.stdout).contains("Where should"), "no prompt without a terminal");
    assert!(String::from_utf8_lossy(&o.stderr).contains("No photos library set"), "{}", String::from_utf8_lossy(&o.stderr));
}

/// J14-03: --photos/--videos are this run's, the app's settings stay as they were; --save keeps them.
#[test]
fn photos_given_on_the_command_line_are_not_saved_unless_asked() {
    let sc = Scratch::new();
    let card = sc.card();
    let lib = sc.path("Photos");
    let o = sc.run(&["import", "--yes", "--json", "--photos", s(&lib), s(&card)]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = stdout_json(&o);
    assert_eq!((v["schema"].as_i64(), v["command"].as_str()), (Some(1), Some("import")));
    assert_eq!(v["saved_settings"], false);
    assert!(v["result"]["copied"].as_u64().unwrap() >= 3, "{v}");
    assert!(photos_in(&lib) >= 3);
    assert!(!sc.cfg().exists(), "the app's settings weren't touched");
    // J14-11: a script's output has no progress redraws.
    assert!(!o.stderr.contains(&b'\r') && !o.stdout.contains(&b'\r'));

    let lib2 = sc.path("Photos2");
    let o = sc.run(&["import", "--yes", "--save", "--photos", s(&lib2), s(&card)]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let saved: Value = serde_json::from_slice(&fs::read(sc.cfg()).unwrap()).unwrap();
    assert_eq!(saved["photos"]["dest"].as_str(), Some(s(&lib2)), "--save keeps it");
}

/// J14-04: declining, or a confirmation nobody can answer, is exit 4 and changes nothing; a dry
/// run is a complete JSON plan.
#[test]
fn a_confirmation_without_a_terminal_refuses_and_a_dry_run_is_the_whole_plan() {
    let sc = Scratch::new();
    let card = sc.card();
    let lib = sc.path("Photos");
    sc.settings(&format!(r#"{{"photos": {{"dest": {:?}, "enabled": true}}, "confirm": true}}"#, s(&lib)));
    let o = sc.run(&["import", "--json", s(&card)]);
    assert_eq!(o.status.code(), Some(4), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(stderr_error(&o)["code"], "needs_confirmation");
    assert_eq!(photos_in(&lib), 0, "nothing imported");

    let o = sc.run(&["import", "--dry-run", "--json", s(&card)]);
    assert!(o.status.success());
    let v = stdout_json(&o);
    assert_eq!(v["dry_run"], true);
    assert_eq!(v["copies"].as_array().unwrap().len(), v["streams"][0]["new_files"].as_u64().unwrap() as usize, "every copy listed, not 20");
    assert!(v.get("result").is_none());
    assert_eq!(photos_in(&lib), 0);
}

/// J14-04: usage errors are exit 2 (JSON under --json); a bare `shotseer` prints help, not an
/// endless card wait (J14-09); bad enum values are refused, not silently treated as "ask" (J14-13).
#[test]
fn usage_errors_exit_2() {
    let sc = Scratch::new();
    let o = sc.run(&["import", "--frobnicate", "--json"]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(stderr_error(&o)["code"], "usage");
    let o = sc.run(&[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("Usage:"));
    let o = sc.run(&["sync", "push", "--then", "Fre"]);
    assert_eq!(o.status.code(), Some(2), "a typo in --then is an error");
    let o = sc.run(&["stats", "--json"]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(stderr_error(&o)["code"], "no_library");
    // The help documents the exit codes and the environment.
    let o = sc.run(&["--help"]);
    let help = String::from_utf8_lossy(&o.stdout);
    assert!(
        o.status.success() && help.contains("EXIT STATUS") && help.contains("SHOTSEER_CONFIG") && help.contains("needs_confirmation"),
        "{help}"
    );
}

/// J14-04: `xmp` with a sidecar it couldn't write exits 1 (partly_failed), its JSON naming the photo.
#[cfg(unix)]
#[test]
fn a_failed_sidecar_is_exit_1() {
    use std::os::unix::fs::PermissionsExt;
    let sc = Scratch::new();
    let lib = sc.path("Photos");
    let day = lib.join("2026/2026-11-21");
    fs::create_dir_all(lib.join(".shotseer")).unwrap();
    fs::create_dir_all(&day).unwrap();
    fs::write(day.join("DSC1.ARW"), b"raw").unwrap();
    fs::write(lib.join(".shotseer/flags.json"), r#"{"2026/2026-11-21/DSC1.ARW": "pick"}"#).unwrap();
    fs::set_permissions(&day, fs::Permissions::from_mode(0o555)).unwrap();
    let o = sc.run(&["xmp", "--json", s(&lib)]);
    fs::set_permissions(&day, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(o.status.code(), Some(1), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(stderr_error(&o)["code"], "partly_failed");
    let v = stdout_json(&o);
    assert!(v["failed"][0]["photo"].as_str().unwrap().ends_with("DSC1.ARW"), "{v}");
    // Writable again: it works, exit 0.
    let o = sc.run(&["xmp", "--json", s(&lib)]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(stdout_json(&o)["created"], 1);
}

/// J14-12: secrets are never printed: `config` hides the camera password and sync keys, and
/// `tether` without a terminal (and always under --json) doesn't show the password.
#[test]
fn secrets_are_never_printed() {
    let sc = Scratch::new();
    let lib = sc.path("Photos");
    fs::create_dir_all(lib.join(".shotseer")).unwrap();
    sc.settings(&format!(
        r#"{{"photos": {{"dest": {:?}}}, "tether": {{"password": "hunter2-camera"}},
            "sync": {{"peers": [{{"id": "x", "name": "Main", "token": "sekrit-token", "addr": null}}]}}}}"#,
        s(&lib)
    ));
    for args in [&["config"][..], &["config", "--json"]] {
        let o = sc.run(args);
        let all = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(o.status.success() && !all.contains("hunter2") && !all.contains("sekrit") && all.contains("(hidden)"), "{all}");
    }
    for json in [false, true] {
        let mut c = sc.cmd();
        c.args(["tether", "--source", "ftp", "--port", "0"]).stdout(Stdio::piped()).stderr(Stdio::piped());
        if json {
            c.arg("--json");
        }
        let mut child = c.spawn().unwrap();
        let out = child.stdout.take().unwrap();
        let err = child.stderr.take().unwrap();
        // Read until the camera instructions (human) or the first event (JSON) are out, then stop it.
        let (tx, rx) = std::sync::mpsc::channel();
        for stream in [Box::new(out) as Box<dyn std::io::Read + Send>, Box::new(err)] {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for l in BufReader::new(stream).lines().map_while(Result::ok) {
                    let _ = tx.send(l);
                }
            });
        }
        let mut seen = String::new();
        while let Ok(l) = rx.recv_timeout(std::time::Duration::from_secs(20)) {
            seen += &l;
            seen.push('\n');
            if l.contains("Password") || l.contains("\"ready\"") {
                break;
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        assert!(seen.contains("Password") || seen.contains("\"ready\""), "{seen}");
        assert!(!seen.contains("hunter2"), "json={json}: {seen}");
    }
}

/// J14-06: `cull --json` speaks the app's words (`suggested`, never `pick`) and lists your own marks.
#[test]
fn cull_json_says_suggested_and_carries_your_marks() {
    let sc = Scratch::new();
    let root = sc.path("Photos");
    let day = root.join("DCIM/100MSDCF");
    shotseer::testkit::Card::new(&root)
        .photo("DSC1", "2026:11:21 10:00:00", 1, (320, 240), 0)
        .photo("DSC2", "2026:11:21 10:00:01", 2, (320, 240), 0)
        .photo("DSC3", "2026:11:21 12:00:00", 3, (320, 240), 0);
    fs::create_dir_all(root.join(".shotseer")).unwrap();
    fs::write(root.join(".shotseer/flags.json"), r#"{"DCIM/100MSDCF/DSC2.ARW": "pick"}"#).unwrap();
    fs::write(root.join(".shotseer/ratings.json"), r#"{"DCIM/100MSDCF/DSC2.ARW": 4}"#).unwrap();
    let o = sc.run(&["cull", "--no-faces", "--json", s(&day)]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = stdout_json(&o);
    let shots = v["shots"].as_array().unwrap();
    assert_eq!(shots.len(), 3, "{v}");
    for sh in shots {
        assert!(sh["verdict"]["suggested"].is_boolean() && sh["verdict"].get("pick").is_none(), "{sh}");
    }
    let dsc2 = shots.iter().find(|x| x["name"] == "DSC2").unwrap();
    assert_eq!((dsc2["marks"]["flag"].as_str(), dsc2["marks"]["stars"].as_u64()), (Some("pick"), Some(4)));
    assert!(shots.iter().find(|x| x["name"] == "DSC1").unwrap()["marks"]["flag"].is_null());
    assert!(v["stacks"].as_array().unwrap().iter().all(|st| st["best"].is_string()), "stacks name their shots: {}", v["stacks"]);
}

/// J14-07: commands that change things preview with --dry-run (keywords, segment rename,
/// collections), and J14-10: a person People doesn't know is an error, not "matches nothing".
#[test]
fn dry_runs_change_nothing_and_unknown_people_are_refused() {
    let sc = Scratch::new();
    let lib = sc.path("Photos");
    let day = lib.join("2026/2026-11-21");
    fs::create_dir_all(lib.join(".shotseer")).unwrap();
    fs::create_dir_all(day.join("02")).unwrap();
    fs::write(day.join("DSC1.ARW"), b"raw").unwrap();
    sc.settings(r#"{"xmp": {"sidecars": false}}"#);
    let snap = || {
        let mut v: Vec<(String, Vec<u8>)> = walkdir::WalkDir::new(&lib)
            .into_iter()
            .flatten()
            .map(|e| (e.path().display().to_string(), if e.file_type().is_file() { fs::read(e.path()).unwrap() } else { vec![] }))
            .collect();
        v.sort();
        v
    };
    let before = snap();
    let photo = day.join("DSC1.ARW");
    let o = sc.run(&["keywords", "--add", "Places|Sydney", "--caption", "Bondi", "--dry-run", "--json", s(&photo)]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = stdout_json(&o);
    assert_eq!(v["photos"][0]["keywords"], serde_json::json!(["Places|Sydney"]));
    assert_eq!(v["photos"][0]["iptc"]["caption"], "Bondi");
    let o = sc.run(&["segment", "rename", s(&day), "2", "--name", "Portraits", "--dry-run", "--json"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(stdout_json(&o)["to"].as_str().unwrap().ends_with("02 Portraits"));
    let o = sc.run(&["collections", "add", "Picks", "--flag", "pick", "--dry-run", "--json", "--library", s(&lib)]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(snap(), before, "the dry runs changed nothing");
    // The real keyword run does what the dry run said.
    let o = sc.run(&["keywords", "--add", "Places|Sydney", "--caption", "Bondi", "--json", s(&photo)]);
    assert!(o.status.success());
    assert_eq!(stdout_json(&o)["photos"][0]["keywords"], serde_json::json!(["Places|Sydney"]));

    let o = sc.run(&["collections", "add", "Anna", "--person", "Anna", "--json", "--library", s(&lib)]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(stderr_error(&o)["code"], "not_found");
    let o = sc.run(&["collections", "add", "X", "--label", "Pink", "--library", s(&lib)]);
    assert_eq!(o.status.code(), Some(2), "labels are checked by the parser");
}

/// J14-06: a script can act on the cull: set flags, stars and labels from the command line.
#[test]
fn marks_can_be_set_from_a_script() {
    let sc = Scratch::new();
    let lib = sc.path("Photos");
    let day = lib.join("2026/2026-11-21");
    fs::create_dir_all(lib.join(".shotseer")).unwrap();
    fs::create_dir_all(&day).unwrap();
    fs::write(day.join("DSC1.ARW"), b"raw").unwrap();
    fs::write(day.join("DSC2.ARW"), b"raw").unwrap();
    sc.settings(r#"{"xmp": {"sidecars": false}}"#);
    let (a, b) = (day.join("DSC1.ARW"), day.join("DSC2.ARW"));
    let o = sc.run(&["mark", "--flag", "reject", "--stars", "2", "--dry-run", "--json", s(&a), s(&b)]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(stdout_json(&o)["photos"][1]["flag"], "reject");
    assert!(shotseer::library::load_flags(&lib).is_empty(), "dry run");
    let o = sc.run(&["mark", "--flag", "reject", "--stars", "2", "--label", "red", "--json", s(&a), s(&b)]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(shotseer::library::load_flags(&lib).len(), 2);
    assert_eq!(shotseer::library::load_labels(&lib).get("2026/2026-11-21/DSC1.ARW").map(String::as_str), Some("Red"));
    let o = sc.run(&["mark", "--flag", "none", "--stars", "0", s(&a)]);
    assert!(o.status.success());
    assert_eq!(shotseer::library::load_flags(&lib).len(), 1);
    assert!(!shotseer::library::load_ratings(&lib).contains_key("2026/2026-11-21/DSC1.ARW"));
    assert_eq!(sc.run(&["mark", s(&a)]).status.code(), Some(2), "nothing to set is a usage error");
    assert_eq!(sc.run(&["mark", "--stars", "6", s(&a)]).status.code(), Some(2));
}

/// Stream LIVEPUB: `publish nexxara live` checks the sign-in and the gallery, `--dry-run` is the
/// plan alone, without a terminal it needs `--yes`; then a phone's shot over loopback (Shutterdrop's
/// protocol, never Bonjour under `SHOTSEER_TEST_INSTANCE`) is filed, waits until it's picked with
/// `mark`, and goes to the (fake) gallery once, without People's names; stopping says what's left.
#[test]
fn publish_live_sends_a_tethered_frame_once_it_is_picked() {
    use shotseer::publish::Publisher;
    let sc = Scratch::new();
    let lib = sc.path("Photos");
    fs::create_dir_all(lib.join(".shotseer")).unwrap();
    sc.settings(&format!(r#"{{"photos": {{"dest": {:?}, "enabled": true}}, "tether": {{"phone_port": 0}}}}"#, s(&lib)));
    let fake = shotseer::publish::fake::FakeNexxara::start();
    let keychain = sc.path("secrets.json");
    let n = shotseer::publish::nexxara::Nexxara::new(&fake.url, Box::new(shotseer::publish::secrets::FileStore::new(keychain.clone())))
        .with_poll(std::time::Duration::from_millis(20));
    let code = n.begin_sign_in("Shotseer on test").unwrap();
    assert!(fake.approve(&code.user_code, true));
    n.finish_sign_in(&code, &shotseer::publish::Cancel::new()).unwrap();
    let live = |extra: &[&str]| {
        let mut c = sc.cmd();
        c.env("SHOTSEER_TEST_KEYCHAIN", &keychain).env("SHOTSEER_NEXXARA_URL", &fake.url);
        c.args(["publish", "nexxara", "live", "--json", "--source", "phone"]).args(extra);
        c
    };

    let o = live(&["--edition", "ed-other-private", "--dry-run"]).output().unwrap();
    assert_eq!(stderr_error(&o)["code"], "usage", "another company's gallery is refused");
    let o = live(&["--edition", "ed-day-1", "--dry-run"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let plan: Value = serde_json::from_slice(o.stdout.split(|b| *b == b'\n').next().unwrap()).unwrap();
    assert_eq!((plan["event"].as_str(), plan["dry_run"].as_bool()), (Some("plan"), Some(true)), "{plan}");
    assert!(plan["plan"].get("which").is_none(), "picks only: there's no choice to make");
    assert_eq!(plan["plan"]["share"]["names"], false, "names stay home unless asked");
    let o = live(&["--edition", "ed-day-1"]).output().unwrap();
    assert_eq!(stderr_error(&o)["code"], "needs_confirmation");
    assert_eq!(fake.hits("/api/photos/"), 0, "nothing sent so far");

    // A paired phone, then the live session.
    let pair: Value = stdout_json(&sc.run(&["phone", "pair", "--json"]));
    let pin = pair["code"].as_str().unwrap().to_string();
    let mut child = live(&["--edition", "ed-day-1", "--yes"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<Value>();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&l) {
                let _ = tx.send(v);
            }
        }
    });
    let wait = |what: &str, ok: &dyn Fn(&Value) -> bool| -> Value {
        loop {
            let v = rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap_or_else(|_| panic!("no {what} line"));
            if ok(&v) {
                return v;
            }
        }
    };
    let ready = wait("ready", &|v| v["event"] == "ready");
    let port = ready["port"].as_u64().unwrap() as u16;
    let ask = |head: String, body: &[u8]| -> String {
        let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        std::io::Write::write_all(&mut c, head.as_bytes()).unwrap();
        std::io::Write::write_all(&mut c, body).unwrap();
        let mut r = String::new();
        let _ = std::io::Read::read_to_string(&mut c, &mut r);
        r
    };
    let body = serde_json::json!({ "code": pin, "peerName": "CLI Phone" }).to_string();
    let paired = ask(
        format!("POST /pair HTTP/1.1\r\nHost: t\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len()),
        body.as_bytes(),
    );
    let secret: Value = serde_json::from_str(paired.split_once("\r\n\r\n").unwrap().1).unwrap();
    let token = secret["secret"].as_str().unwrap().to_string();
    let shots = sc.path("shots");
    shotseer::testkit::photo_in(
        &shots,
        "P1",
        &shotseer::testkit::picture(5, 320, 240),
        &shotseer::testkit::Exif::at("2026:11:29 20:00:00"),
    );
    let jpg = fs::read(shots.join("P1.JPG")).unwrap();
    let mut form =
        b"--B\r\nContent-Disposition: form-data; name=\"photo\"; filename=\"x.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n".to_vec();
    form.extend_from_slice(&jpg);
    form.extend_from_slice(b"\r\n--B--\r\n");
    let sent = ask(
        format!(
            "POST /submit HTTP/1.1\r\nHost: t\r\nAuthorization: Bearer {token}\r\nContent-Type: multipart/form-data; boundary=B\r\nContent-Length: {}\r\n\r\n",
            form.len()
        ),
        &form,
    );
    assert!(sent.starts_with("HTTP/1.1 200"), "{sent}");
    let waiting = wait("a waiting frame", &|v| v["event"] == "frame" && v["frame"]["state"] == "waiting");
    let filed = waiting["frame"]["photo"].as_str().unwrap().to_string();
    assert!(Path::new(&filed).starts_with(&lib), "filed into the library: {filed}");
    assert_eq!(fake.hits("/api/photos/"), 0, "not picked: not sent");
    let o = sc.run(&["mark", "--flag", "pick", &filed]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    wait("the frame sent", &|v| v["event"] == "frame" && v["frame"]["state"] == "sent");
    let photos = fake.photos();
    assert_eq!(photos.len(), 1);
    assert!(photos[0].metadata.get("people").is_none());
    #[cfg(unix)]
    {
        // Ctrl+C: the session stops and says what's left (nothing: the pick went).
        // SAFETY: a signal to our own child process.
        unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
        let stopped = wait("stopped", &|v| v["event"] == "stopped");
        assert!(stopped["job"].is_string(), "{stopped}");
        assert_eq!(child.wait().unwrap().code(), Some(130));
    }
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(fake.photos().len(), 1, "sent once");
    assert!(n.account().unwrap().is_some());
}

/// `shotseer watermark`: two marks (a PNG logo bottom left, an SVG bottom right) kept as Shotseer's
/// own copies beside the test settings (the data folder for real users), so deleting the originals
/// loses nothing; a dry run copies and saves nothing; switched off and on by name or number; a
/// non-picture and a clashing name are usage errors; removing asks (refused without a terminal
/// unless --yes).
#[test]
fn watermark_add_list_set_remove_clear() {
    let w = Scratch::new();
    let downloads = w.path("Downloads");
    fs::create_dir_all(&downloads).unwrap();
    let logo = downloads.join("logo.png");
    image::RgbaImage::from_pixel(40, 16, image::Rgba([255, 0, 0, 200])).save(&logo).unwrap();
    let svg = downloads.join("festival.svg");
    fs::write(&svg, r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><filter id="g"><feGaussianBlur stdDeviation="2"/></filter><rect x="10" y="10" width="60" height="20" fill="#f0f" filter="url(#g)"/></svg>"##).unwrap();
    let marks = w.path("watermarks");
    let ok = |o: &Output| assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let v = stdout_json(&w.run(&["watermark", "list", "--json"]));
    assert_eq!((v["watermarks"].as_array().map(Vec::len), v["folder"].as_str()), (Some(0), Some(s(&marks))), "{v}");

    let o = w.run(&["watermark", "add", s(&logo), "--corner", "bottom-left", "--size", "0.12", "--dry-run", "--json"]);
    ok(&o);
    let v = stdout_json(&o);
    assert_eq!((v["dry_run"].as_bool(), v["watermark"]["corner"].as_str()), (Some(true), Some("bottom_left")), "{v}");
    assert!(!marks.exists() && !w.cfg().exists(), "a dry run copies and saves nothing");

    let o = w.run(&["watermark", "add", s(&logo), "--corner", "bottom-left", "--size", "0.12", "--opacity", "0.85", "--shadow", "--json"]);
    ok(&o);
    let v = stdout_json(&o);
    let m = &v["watermark"];
    let copy = PathBuf::from(m["image"].as_str().unwrap());
    assert_eq!(copy.parent(), Some(marks.as_path()), "{v}");
    assert_eq!(fs::read(&copy).unwrap(), fs::read(&logo).unwrap());
    assert_eq!(
        (m["name"].as_str(), m["size"].as_f64(), m["opacity"].as_f64(), m["shadow"].as_bool(), m["on"].as_bool(), v["number"].as_u64()),
        (Some("logo"), Some(0.12), Some(0.85), Some(true), Some(true), Some(1))
    );
    let o = w.run(&["watermark", "add", s(&svg), "--corner", "bottom-right", "--name", "Festival", "--json"]);
    ok(&o);
    let svg_copy = PathBuf::from(stdout_json(&o)["watermark"]["image"].as_str().unwrap().to_string());
    assert_eq!(svg_copy.extension().and_then(|e| e.to_str()), Some("svg"));

    fs::remove_dir_all(&downloads).unwrap();
    let v = stdout_json(&w.run(&["watermark", "list", "--json"]));
    let names: Vec<&str> = v["watermarks"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["logo", "Festival"]);
    assert!(copy.is_file() && svg_copy.is_file(), "the copies outlive the originals");

    let o = w.run(&["watermark", "set", "festival", "--off", "--json"]);
    ok(&o);
    assert_eq!(stdout_json(&o)["watermark"]["on"], false);
    let o = w.run(&["watermark", "set", "2", "--on", "--corner", "top-right", "--json"]);
    ok(&o);
    assert_eq!(
        (stdout_json(&o)["watermark"]["on"].as_bool(), stdout_json(&o)["watermark"]["corner"].as_str()),
        (Some(true), Some("top_right"))
    );
    assert_eq!(w.run(&["watermark", "set", "nope", "--on", "--json"]).status.code(), Some(2));
    assert_eq!(w.run(&["watermark", "set", "1", "--corner", "middle", "--json"]).status.code(), Some(2));

    let txt = w.path("logo.txt");
    fs::write(&txt, "not a picture").unwrap();
    let o = w.run(&["watermark", "add", s(&txt), "--json"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr_error(&o)["message"].as_str().unwrap().contains("PNG, JPEG or SVG"));
    let o = w.run(&["watermark", "add", "--text", "x", "--name", "LOGO", "--json"]);
    assert_eq!(o.status.code(), Some(2), "names are unique");
    ok(&w.run(&["watermark", "add", "--text", "© Test 2026", "--off", "--json"]));

    let o = w.run(&["watermark", "remove", "logo", "--json"]);
    assert_eq!((o.status.code(), stderr_error(&o)["code"].as_str()), (Some(4), Some("needs_confirmation")));
    let v = stdout_json(&w.run(&["watermark", "remove", "logo", "--dry-run", "--json"]));
    assert_eq!(v["removed"][0]["name"], "logo");
    let v = stdout_json(&w.run(&["watermark", "remove", "1", "--yes", "--json"]));
    assert_eq!(v["watermarks"].as_array().unwrap().len(), 2);
    assert_eq!(w.run(&["watermark", "clear", "--json"]).status.code(), Some(4));
    ok(&w.run(&["watermark", "clear", "--yes", "--json"]));
    assert_eq!(stdout_json(&w.run(&["watermark", "list", "--json"]))["watermarks"].as_array().unwrap().len(), 0);
}

/// `shotseer lens add-profile|profiles|remove-profile`: an Adobe .lcp from a lens maker is checked
/// and kept as Shotseer's own copy beside the test settings (the data folder for real users); a dry
/// run copies nothing; adding the same file again changes nothing, a different file of the same
/// name and a file that isn't a lens profile are usage errors; removing asks (refused without a
/// terminal unless --yes).
#[test]
fn lens_profiles_add_list_remove() {
    let w = Scratch::new();
    let downloads = w.path("Downloads");
    fs::create_dir_all(&downloads).unwrap();
    let lcp = |raw: &str, k1: &str| {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" xmlns:stCamera="http://ns.adobe.com/photoshop/1.0/camera-profile">
<photoshop:CameraProfiles><rdf:Seq><rdf:li rdf:parseType="Resource">
<stCamera:Make>SONY</stCamera:Make><stCamera:Model>ILCE-7M5</stCamera:Model><stCamera:Lens>Test 26mm F2.8 FE</stCamera:Lens>
<stCamera:LensPrettyName>Test 26mm F2.8 FE</stCamera:LensPrettyName><stCamera:CameraRawProfile>{raw}</stCamera:CameraRawProfile>
<stCamera:FocalLength>26</stCamera:FocalLength><stCamera:ApertureValue>6</stCamera:ApertureValue>
<stCamera:PerspectiveModel rdf:parseType="Resource"><stCamera:FocalLengthX>0.81</stCamera:FocalLengthX><stCamera:FocalLengthY>0.81</stCamera:FocalLengthY>
<stCamera:RadialDistortParam1>{k1}</stCamera:RadialDistortParam1>
<stCamera:VignetteModel rdf:parseType="Resource"><stCamera:VignetteModelParam1>-1.1</stCamera:VignetteModelParam1></stCamera:VignetteModel>
</stCamera:PerspectiveModel></rdf:li></rdf:Seq></photoshop:CameraProfiles></rdf:Description></rdf:RDF></x:xmpmeta>"#
        )
    };
    let raw = downloads.join("Test 26mm - RAW.lcp");
    fs::write(&raw, lcp("True", "-0.05")).unwrap();
    let jpeg = downloads.join("Test 26mm.lcp");
    fs::write(&jpeg, lcp("False", "-0.04")).unwrap();
    let store = w.path("lens-profiles");
    let ok = |o: &Output| assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let v = stdout_json(&w.run(&["lens", "profiles", "--json"]));
    assert_eq!((v["files"].as_array().map(Vec::len), v["folder"].as_str()), (Some(0), Some(s(&store))), "{v}");

    let o = w.run(&["lens", "add-profile", s(&raw), "--dry-run", "--json"]);
    ok(&o);
    let v = stdout_json(&o);
    let p = &v["added"]["profiles"][0];
    assert_eq!(
        (v["dry_run"].as_bool(), p["lens"].as_str(), p["raw"].as_bool(), p["camera"].as_str()),
        (Some(true), Some("Test 26mm F2.8 FE"), Some(true), Some("SONY ILCE-7M5")),
        "{v}"
    );
    assert_eq!(p["corrects"], serde_json::json!(["distortion", "vignetting"]));
    assert_eq!(p["apertures"], serde_json::json!([8.0]), "ApertureValue 6 (APEX) is f/8");
    assert!(!store.exists(), "a dry run copies nothing");

    let o = w.run(&["lens", "add-profile", s(&raw), "--json"]);
    ok(&o);
    let copy = PathBuf::from(stdout_json(&o)["added"]["file"].as_str().unwrap());
    assert_eq!(copy.parent(), Some(store.as_path()));
    assert_eq!(fs::read(&copy).unwrap(), fs::read(&raw).unwrap());
    let v = stdout_json(&w.run(&["lens", "add-profile", s(&raw), "--json"]));
    assert_eq!(v["already"], true);
    ok(&w.run(&["lens", "add-profile", s(&jpeg), "--json"]));

    fs::remove_dir_all(&downloads).unwrap();
    let v = stdout_json(&w.run(&["lens", "profiles", "--json"]));
    let raws: Vec<bool> = v["files"].as_array().unwrap().iter().map(|f| f["profiles"][0]["raw"].as_bool().unwrap()).collect();
    assert_eq!(raws, [true, false], "the copies outlive the originals, by file name");

    // A different file of a name already there; not a lens profile; not there at all.
    fs::create_dir_all(&downloads).unwrap();
    let clash = downloads.join("Test 26mm.lcp");
    fs::write(&clash, lcp("False", "-0.03")).unwrap();
    let o = w.run(&["lens", "add-profile", s(&clash), "--json"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr_error(&o)["message"].as_str().unwrap().contains("remove it first"), "{}", String::from_utf8_lossy(&o.stderr));
    let junk = downloads.join("junk.lcp");
    fs::write(&junk, "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>").unwrap();
    let o = w.run(&["lens", "add-profile", s(&junk), "--json"]);
    assert_eq!((o.status.code(), stderr_error(&o)["code"].as_str()), (Some(2), Some("usage")));
    let o = w.run(&["lens", "add-profile", s(&downloads.join("nope.lcp")), "--json"]);
    assert_eq!(stderr_error(&o)["code"].as_str(), Some("not_found"));

    let o = w.run(&["lens", "remove-profile", "1", "--json"]);
    assert_eq!((o.status.code(), stderr_error(&o)["code"].as_str()), (Some(4), Some("needs_confirmation")));
    let v = stdout_json(&w.run(&["lens", "remove-profile", "Test 26mm", "--dry-run", "--json"]));
    assert_eq!((v["removed"]["profiles"][0]["raw"].as_bool(), v["files"].as_array().map(Vec::len)), (Some(false), Some(2)));
    let v = stdout_json(&w.run(&["lens", "remove-profile", "Test 26mm - RAW.lcp", "--yes", "--json"]));
    assert_eq!(v["files"].as_array().map(Vec::len), Some(1));
    assert_eq!(w.run(&["lens", "remove-profile", "9", "--json"]).status.code(), Some(2));
    ok(&w.run(&["lens", "remove-profile", "1", "--yes", "--json"]));
    assert_eq!(stdout_json(&w.run(&["lens", "profiles", "--json"]))["files"].as_array().map(Vec::len), Some(0));
}

/// Nexxara contract v1.1 from the CLI, as an agent drives it: `destinations` lists the companies a
/// gallery can be created in; `create-edition` dry-runs, needs `--yes` without a terminal, then
/// creates once (the same names give back the same gallery); `edition-watermark` sends an SVG as a
/// PNG drawn from it (a dry run sends nothing); `upload --brackets` gives each photo its bracket and
/// `--bracket` the rest, and photos given none carry none.
#[test]
fn publish_create_edition_watermark_and_brackets_from_the_cli() {
    let sc = Scratch::new();
    let fake = shotseer::publish::fake::FakeNexxara::start();
    let keychain = sc.path("secrets.json");
    let n = shotseer::publish::nexxara::Nexxara::new(&fake.url, Box::new(shotseer::publish::secrets::FileStore::new(keychain.clone())))
        .with_poll(std::time::Duration::from_millis(20));
    let code = shotseer::publish::Publisher::begin_sign_in(&n, "Shotseer on test").unwrap();
    assert!(fake.approve(&code.user_code, true));
    shotseer::publish::Publisher::finish_sign_in(&n, &code, &shotseer::publish::Cancel::new()).unwrap();
    let run = |args: &[&str]| {
        let mut c = sc.cmd();
        c.env("SHOTSEER_TEST_KEYCHAIN", &keychain).env("SHOTSEER_NEXXARA_URL", &fake.url);
        c.args(["publish", "nexxara"]).args(args).output().unwrap()
    };
    let ok = |o: &Output| assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let d = stdout_json(&run(&["destinations", "--json"]));
    assert_eq!(d["companies"], serde_json::json!([{ "id": "co-zack", "name": "Zack Events" }, { "id": null, "name": "No company" }]));

    let make = [
        "create-edition",
        "--company",
        "zack events",
        "--event",
        "Winter Ball",
        "--edition",
        "Night 1",
        "--starts",
        "2026-12-05",
        "--json",
    ];
    let o = run(&[&make[..], &["--dry-run"]].concat());
    ok(&o);
    let v = stdout_json(&o);
    assert_eq!((v["dry_run"].as_bool(), v["company"]["id"].as_str(), v["existing"].is_null()), (Some(true), Some("co-zack"), true), "{v}");
    assert!(fake.made().is_empty(), "a dry run creates nothing");
    assert_eq!(stderr_error(&run(&make))["code"], "needs_confirmation");
    let o = run(&[&make[..], &["--yes"]].concat());
    ok(&o);
    let v = stdout_json(&o);
    let id = v["edition"]["id"].as_str().unwrap().to_string();
    assert_eq!((v["edition"]["created"].as_bool(), v["dry_run"].as_bool()), (Some(true), Some(false)), "{v}");
    assert!(v["url"].as_str().unwrap().ends_with(&id), "{v}");
    // Again: already there, so it needs no --yes and gives back the same gallery.
    let o = run(&make);
    ok(&o);
    let v = stdout_json(&o);
    assert_eq!((v["edition"]["id"].as_str(), v["edition"]["created"].as_bool()), (Some(id.as_str()), Some(false)), "{v}");
    assert_eq!(fake.made().len(), 1);
    assert_eq!(
        stderr_error(&run(&["create-edition", "--company", "Other Studio", "--event", "X", "--edition", "Y", "--yes", "--json"]))["code"],
        "not_found"
    );

    // The gallery's watermark: an SVG goes as a PNG drawn from it.
    let svg = sc.path("logo.svg");
    fs::write(
        &svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="100"><rect width="300" height="100" fill="white"/></svg>"#,
    )
    .unwrap();
    let o = run(&["edition-watermark", "--edition", &id, s(&svg), "--position", "top-right", "--opacity", "0.5", "--dry-run", "--json"]);
    ok(&o);
    let v = stdout_json(&o);
    assert_eq!(
        (v["rasterised"].as_bool(), v["content_type"].as_str(), v["dry_run"].as_bool()),
        (Some(true), Some("image/png"), Some(true))
    );
    assert!(fake.mark(&id).is_none(), "a dry run sends nothing");
    let o = run(&["edition-watermark", "--edition", &id, s(&svg), "--position", "top-right", "--opacity", "0.5", "--json"]);
    ok(&o);
    let v = stdout_json(&o);
    assert_eq!(v["watermark"]["position"], "top-right", "{v}");
    let m = fake.mark(&id).unwrap();
    assert_eq!((m.content_type.as_str(), m.file_name.as_str(), m.opacity), ("image/png", "logo.png", 0.5));
    assert_eq!(image::load_from_memory(&m.bytes).unwrap().width(), 1600);
    assert_eq!(run(&["edition-watermark", "--edition", &id, s(&svg), "--position", "middle"]).status.code(), Some(2));

    // Brackets per photo from a manifest, --bracket for the rest.
    let shots = sc.path("shots");
    for (i, name) in ["A", "B", "C", "D"].iter().enumerate() {
        shotseer::testkit::photo_in(
            &shots,
            name,
            &shotseer::testkit::picture(i as u64 * 40, 64, 48),
            &shotseer::testkit::Exif::at("2026:12:05 19:00:00"),
        );
    }
    let manifest = shots.join("brackets.json");
    fs::write(&manifest, r#"{ "A.JPG": "First dance", "B.JPG": { "name": "Speeches", "order": 1 } }"#).unwrap();
    let o = run(&[
        "upload",
        "--edition",
        &id,
        "--brackets",
        s(&manifest),
        "--bracket",
        "Candids",
        "--no-ai",
        "--json",
        s(&shots.join("C.JPG")),
    ]);
    ok(&o);
    let o = run(&["upload", "--edition", &id, "--no-ai", "--json", s(&shots.join("D.JPG"))]);
    ok(&o);
    let photos = fake.photos();
    let by = |n: &str| photos.iter().find(|p| p.file_name == n).unwrap_or_else(|| panic!("{n} not sent")).metadata.clone();
    assert_eq!(by("A.JPG")["bracket"], serde_json::json!({ "key": "first-dance", "name": "First dance" }), "manifest files go too");
    assert_eq!(by("B.JPG")["bracket"], serde_json::json!({ "key": "speeches", "name": "Speeches", "order": 1 }));
    assert_eq!(by("C.JPG")["bracket"]["name"], "Candids");
    assert!(by("D.JPG").get("bracket").is_none(), "no bracket given, none sent");
    assert_eq!(run(&["upload", "--edition", &id, "--bracket", "!!!", s(&shots.join("D.JPG"))]).status.code(), Some(2));
}

/// Nexxara contract v1.2 from the CLI: `upload --replace --dry-run` reads the gallery and says
/// what would be replaced (a changed photo, by Shotseer's record or by its name), skipped (as it
/// is in the gallery) or new, sending nothing; `match` remembers the name matches; `upload
/// --replace` then replaces in place and adds only the new photo.
#[test]
fn publish_upload_replace_from_the_cli() {
    let sc = Scratch::new();
    let fake = shotseer::publish::fake::FakeNexxara::start();
    let keychain = sc.path("secrets.json");
    let n = shotseer::publish::nexxara::Nexxara::new(&fake.url, Box::new(shotseer::publish::secrets::FileStore::new(keychain.clone())))
        .with_poll(std::time::Duration::from_millis(20));
    let code = shotseer::publish::Publisher::begin_sign_in(&n, "Shotseer on test").unwrap();
    assert!(fake.approve(&code.user_code, true));
    shotseer::publish::Publisher::finish_sign_in(&n, &code, &shotseer::publish::Cancel::new()).unwrap();
    let run = |args: &[&str]| {
        let mut c = sc.cmd();
        c.env("SHOTSEER_TEST_KEYCHAIN", &keychain).env("SHOTSEER_NEXXARA_URL", &fake.url);
        c.args(["publish", "nexxara"]).args(args).output().unwrap()
    };
    let ok = |o: &Output| assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let line = |o: &Output, event: &str| -> serde_json::Value {
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .find(|v| v["event"] == event)
            .unwrap_or_else(|| panic!("no {event} line in {}", String::from_utf8_lossy(&o.stdout)))
    };
    let edition = shotseer::publish::fake::EDITION;
    let shots = sc.path("shots");
    let shoot = |name: &str, seed: u64| {
        shotseer::testkit::photo_in(
            &shots,
            name,
            &shotseer::testkit::picture(seed, 64, 48),
            &shotseer::testkit::Exif::at("2026:12:05 19:00:00"),
        )
    };
    for (i, name) in ["E", "F", "H", "I"].iter().enumerate() {
        shoot(name, i as u64 * 40);
    }
    let file = |n: &str| shots.join(format!("{n}.JPG")).canonicalize().unwrap();
    // E and F went through Shotseer; H is in the gallery from before records (matched by name).
    ok(&run(&["upload", "--edition", edition, "--no-ai", "--json", s(&file("E")), s(&file("F"))]));
    let h = fake.seed_photo(edition, "h.jpg", "blake3:old-h", serde_json::json!({}));
    shoot("E", 200); // a new look for E
    let all = [file("E"), file("F"), file("H"), file("I")];
    let all: Vec<&str> = all.iter().map(|p| s(p)).collect();

    let o = run(&[&["upload", "--edition", edition, "--replace", "--dry-run", "--json"][..], &all].concat());
    ok(&o);
    let plan = &line(&o, "plan")["plan"];
    assert_eq!(plan["counts"], serde_json::json!({ "new": 1, "replace": 2, "skip": 1 }), "{plan}");
    assert_eq!((plan["dry_run"].as_bool(), plan["gallery_photos"].as_u64()), (Some(true), Some(3)));
    let item = |p: &serde_json::Value, name: &str| {
        p["items"].as_array().unwrap().iter().find(|i| i["photo"].as_str().unwrap().ends_with(name)).unwrap().clone()
    };
    assert_eq!((item(plan, "E.JPG")["action"].as_str(), item(plan, "E.JPG")["matched_by"].as_str()), (Some("replace"), Some("record")));
    assert_eq!((item(plan, "H.JPG")["action"].as_str(), item(plan, "H.JPG")["remote_id"].as_str()), (Some("replace"), Some(h.as_str())));
    assert_eq!(item(plan, "F.JPG")["action"], "skip");
    assert_eq!(item(plan, "I.JPG")["action"], "new");
    assert_eq!(fake.photos().len(), 3, "a dry run sends nothing");
    // Without --replace a dry run plans the changed photos as new.
    let o = run(&[&["upload", "--edition", edition, "--dry-run", "--json"][..], &all].concat());
    assert_eq!(line(&o, "plan")["plan"]["counts"], serde_json::json!({ "new": 3, "replace": 0, "skip": 1 }));

    // match remembers what each photo is (dry run: nothing).
    let o = run(&[&["match", "--edition", edition, "--dry-run", "--json"][..], &all].concat());
    ok(&o);
    assert_eq!(stdout_json(&o)["recorded"], 0);
    let o = run(&[&["match", "--edition", edition, "--json"][..], &all].concat());
    ok(&o);
    assert_eq!(stdout_json(&o)["recorded"], 3, "{}", String::from_utf8_lossy(&o.stdout));

    let o = run(&[&["upload", "--edition", edition, "--replace", "--no-ai", "--json"][..], &all].concat());
    ok(&o);
    let report = &line(&o, "end")["report"];
    assert_eq!((report["sent"].as_u64(), report["replaced"].as_u64()), (Some(1), Some(2)), "{report}");
    // F was left out as already in the gallery exactly as it is: it counts, though it never went.
    assert_eq!(line(&o, "end")["unchanged"], 1, "{}", String::from_utf8_lossy(&o.stdout));
    let photos = fake.photos();
    assert_eq!(photos.len(), 4, "E and H replaced in place, I added");
    assert_eq!(photos.iter().find(|p| p.id == h).unwrap().replaced, 1);
    // Everything is as it is now: nothing left to send.
    let o = run(&[&["upload", "--edition", edition, "--replace", "--dry-run", "--json"][..], &all].concat());
    assert_eq!(line(&o, "plan")["plan"]["counts"], serde_json::json!({ "new": 0, "replace": 0, "skip": 4 }));
}
