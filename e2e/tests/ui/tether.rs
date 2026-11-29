//! Tethering (streams C1 and C2; phones: stream SHUTTERDROP).

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, tether_bar);
    step!(c, tether_calls_a_soft_frame); // stream E: E-A1
    step!(c, tether_live_login);
    step!(c, tether_phone_calls_a_soft_frame); // stream SHUTTERDROP
}

/// A camera's FTP transfer, as the camera drives it (std sockets: loopback only).
pub(super) struct Camera {
    r: std::io::BufReader<std::net::TcpStream>,
    w: std::net::TcpStream,
}

impl Camera {
    pub(super) fn connect(port: u16) -> Camera {
        let s = std::net::TcpStream::connect(("127.0.0.1", port)).expect("the app's FTP receiver");
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut c = Camera { r: std::io::BufReader::new(s.try_clone().unwrap()), w: s };
        assert!(c.line().starts_with("220"));
        c
    }
    fn line(&mut self) -> String {
        let mut l = String::new();
        std::io::BufRead::read_line(&mut self.r, &mut l).unwrap();
        l
    }
    pub(super) fn cmd(&mut self, cmd: &str) -> String {
        std::io::Write::write_all(&mut self.w, format!("{cmd}\r\n").as_bytes()).unwrap();
        self.line()
    }
    /// A command whose answer may be the server hanging up (the try that locks a login out).
    fn try_cmd(&mut self, cmd: &str) -> Option<String> {
        std::io::Write::write_all(&mut self.w, format!("{cmd}\r\n").as_bytes()).ok()?;
        let mut l = String::new();
        match std::io::BufRead::read_line(&mut self.r, &mut l) {
            Ok(n) if n > 0 => Some(l),
            _ => None,
        }
    }
    pub(super) fn stor(&mut self, name: &str, body: &[u8]) {
        let r = self.cmd("EPSV");
        assert!(r.starts_with("229"), "{r}");
        let port: u16 = r.split("|||").nth(1).unwrap().trim_end_matches(|c: char| !c.is_ascii_digit()).parse().unwrap();
        let mut d = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let r = self.cmd(&format!("STOR {name}"));
        assert!(r.starts_with("150"), "{r}");
        std::io::Write::write_all(&mut d, body).unwrap();
        drop(d);
        let r = self.line();
        assert!(r.starts_with("226"), "{r}");
    }
}

/// A card ARW as if just taken: every EXIF time in it set to now (so it's filed into today's segment).
fn shot_taken_now(arw: &Path) -> Vec<u8> {
    let mut b = std::fs::read(arw).unwrap();
    let now = chrono::Local::now().format("%Y:%m:%d %H:%M:%S").to_string();
    let is_time = |w: &[u8]| {
        w.iter().enumerate().all(|(i, c)| match i {
            4 | 7 | 13 | 16 => *c == b':',
            10 => *c == b' ',
            _ => c.is_ascii_digit(),
        })
    };
    let mut found = 0;
    for i in 0..b.len().saturating_sub(19) {
        if is_time(&b[i..i + 19]) {
            b[i..i + 19].copy_from_slice(now.as_bytes());
            found += 1;
        }
    }
    assert!(found > 0, "no EXIF time in {}", arw.display());
    b
}

pub(super) async fn tether_state(s: &Session, want: &str) -> String {
    s.wait_js("document.querySelector('#tether-status')?.dataset.state", 20, |v| v == &json!(want)).await;
    s.js("return document.querySelector('#tether-status').textContent").await.as_str().unwrap_or_default().trim().to_string()
}

pub(super) async fn switch_tethering(s: &Session) {
    s.press("Mod+,").await;
    s.wait_js("document.querySelector('#settings')?.open", 10, TRUE).await;
    s.click("#set-tether").await;
    s.click("#settings button[value=save]").await;
    s.wait_js("!document.querySelector('#settings')?.open", 10, TRUE).await;
    // "Settings saved" sits over the bar for a moment: wait until it's gone before clicking there.
    s.wait_js("document.querySelector('#toast').hidden", 10, TRUE).await;
}

/// D6 and R8: switching tethering on shows the bar ("Waiting for camera" with the address), a wrong
/// password shows "Login refused" in red with Open Settings, the camera's login "Connected"; a segment
/// name being typed survives a batch of shots arriving (R8), then Enter names the folder.
async fn tether_bar(c: &mut Ctx) {
    let s = &c.s;
    switch_tethering(s).await;
    let waiting = tether_state(s, "waiting").await;
    assert!(waiting.starts_with("Waiting for camera"), "{waiting}");
    let port: u16 = waiting.rsplit(':').next().unwrap().trim().parse().unwrap_or_else(|_| panic!("the bar shows the port: {waiting}"));
    s.shot("12-tether-waiting").await;

    let mut cam = Camera::connect(port);
    cam.cmd("USER camera");
    assert!(cam.cmd("PASS not-it").starts_with("530"));
    let refused = tether_state(s, "login-refused").await;
    assert!(refused.contains("Wrong password") && refused.contains("127.0.0.1"), "{refused}");
    s.wait_js("!!document.querySelector('.tether-bar.failed #tether-settings')", 5, TRUE).await;
    drop(cam);

    let mut cam = Camera::connect(port);
    cam.cmd("USER camera");
    assert!(cam.cmd(&format!("PASS {TETHER_PASSWORD}")).starts_with("230"));
    let connected = tether_state(s, "connected").await;
    assert_eq!(connected, "Connected · 127.0.0.1");
    s.wait_js("!document.querySelector('.tether-bar.failed, #tether-settings')", 5, TRUE).await;
    assert!(cam.cmd("TYPE I").starts_with("200"));

    // R8: type a segment's name, and while the field still has it, a shot arrives and is filed.
    s.click("#new-segment").await;
    // J7-17: Space / New segment says what it did.
    s.wait_js("document.querySelector('#toast')?.textContent", 10, |v| v.as_str().is_some_and(|t| t.contains("Segment 01 started"))).await;
    let name = ".tether-bar input[aria-label^='Name of segment']";
    s.wait_js(&format!("!!document.querySelector(\"{name}\")"), 10, TRUE).await;
    s.click(name).await;
    for k in ["V", "o", "w", "s"] {
        s.press(k).await;
    }
    s.wait_js(&format!("document.querySelector(\"{name}\").value"), 5, |v| v == &json!("Vows")).await;
    cam.stor("E2E00001.ARW", &shot_taken_now(&c.arws[0]));
    s.wait_js("document.querySelector('#tether-last')?.textContent", 30, |v| v.as_str().is_some_and(|t| t.contains("(1 in this segment)")))
        .await;
    let kept = s.js(&format!("const i = document.querySelector(\"{name}\"); return [i.value, document.activeElement === i]")).await;
    assert_eq!(kept, json!(["Vows", true]), "the name being typed survives a batch (R8)");
    s.shot("13-tether-connected").await;
    s.press("Enter").await;
    let photos = s.run().join("Photos");
    wait_for(15, || {
        walk_files(&photos).iter().any(|p| {
            p.file_name().is_some_and(|n| n == "E2E00001.ARW") && p.parent().and_then(|d| d.file_name()).is_some_and(|d| d == "01 Vows")
        })
    })
    .await;

    // "No segments" says what it does.
    assert_eq!(s.js("return document.querySelector('#tether-day-folder')?.textContent.trim()").await, json!("Back to day folder"));

    // The camera leaves: waiting again, with the last shot still shown.
    assert!(cam.cmd("QUIT").starts_with("221"));
    tether_state(s, "waiting").await;
    s.wait_js("document.querySelector('#tether-last')?.textContent.startsWith('Last shot')", 5, TRUE).await;

    // Switched off: no bar.
    switch_tethering(s).await;
    s.wait_js("!document.querySelector('.tether-bar')", 10, TRUE).await;
}

/// stream E (E-A1): frames are scored as they arrive. A sharp frame says so on the tether bar; the
/// next frame of the same burst, out of focus, is called soft (against its burst) while the camera
/// is still in hand.
async fn tether_calls_a_soft_frame(c: &mut Ctx) {
    let s = &c.s;
    switch_tethering(s).await;
    let waiting = tether_state(s, "waiting").await;
    let port: u16 = waiting.rsplit(':').next().unwrap().trim().parse().unwrap();
    let now = chrono::Local::now().format("%Y:%m:%d %H:%M:%S").to_string();
    let dir = s.run().join("e2e-burst");
    let frame = |name: &str, ms: u32, blur: f32| {
        let img = siftshot::testkit::burst_frame(11, 1200, 800, ms / 50, blur);
        siftshot::testkit::photo_in(&dir, name, &img, &siftshot::testkit::Exif::at(&now).ms(ms));
        std::fs::read(dir.join(format!("{name}.ARW"))).unwrap()
    };
    let (sharp, soft) = (frame("E2E00101", 0, 0.0), frame("E2E00102", 200, 6.0));
    let mut cam = Camera::connect(port);
    cam.cmd("USER camera");
    assert!(cam.cmd(&format!("PASS {TETHER_PASSWORD}")).starts_with("230"));
    assert!(cam.cmd("TYPE I").starts_with("200"));
    cam.stor("E2E00101.ARW", &sharp);
    s.wait_js("document.querySelector('#tether-calls')?.textContent.trim()", 60, |v| v == &json!("E2E00101 looks good")).await;
    cam.stor("E2E00102.ARW", &soft);
    let call = s
        .wait_js("document.querySelector('#tether-calls')?.textContent.trim()", 60, |v| v.as_str().is_some_and(|t| t.contains("E2E00102")))
        .await;
    assert_eq!(call, json!("E2E00102 soft"), "the soft frame is called against its burst");
    let why = s.js("return document.querySelector('#tether-calls').title").await;
    assert!(why.as_str().unwrap().contains("as sharp as the sharpest frame of its burst"), "{why}");
    s.shot("13b-tether-calls").await;
    assert!(cam.cmd("QUIT").starts_with("221"));
    switch_tethering(s).await;
    s.wait_js("!document.querySelector('.tether-bar')", 10, TRUE).await;
}

/// Type text into whatever has focus, a real key per character.
async fn type_text(s: &Session, text: &str) {
    for ch in text.chars() {
        s.press(&ch.to_string()).await;
    }
}

/// Replace a Settings field's text: focus it, select all, type.
async fn set_field(s: &Session, css: &str, text: &str) {
    s.press_on(css, "Mod+a").await;
    type_text(s, text).await;
    s.wait_js(&format!("document.querySelector('{css}').value"), 5, |v| v == &json!(text)).await;
}

/// C2 (J7-01, J7-03, J7-08, J7-05, pause): a port and password changed in Settings apply to the
/// running receiver on Save, without a restart; the old password is refused ("Wrong password"),
/// three wrong tries lock the camera out and "Let the camera try again" lifts it; "Open Settings"
/// lands on the camera's values; a camera that connects and gives up before logging in (Secure
/// Protocol on) is named; Pause turns cameras away until Resume.
async fn tether_live_login(c: &mut Ctx) {
    let s = &c.s;
    switch_tethering(s).await;
    let waiting = tether_state(s, "waiting").await;
    let old_port: u16 = waiting.rsplit(':').next().unwrap().trim().parse().unwrap();

    // A port nothing else holds (the OS's pick, released), and a new password.
    let new_port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    s.press("Mod+,").await;
    s.wait_js("document.querySelector('#settings')?.open && !!document.querySelector('#set-tether-password')", 10, TRUE).await;
    // Every address the camera could use is listed (loopback only under test).
    s.wait_js("document.querySelector('#set-tether-addresses li[data-ip]')?.dataset.ip", 10, |v| v == &json!("127.0.0.1")).await;
    set_field(s, "#set-tether-port", &new_port.to_string()).await;
    set_field(s, "#set-tether-password", NEW_PASSWORD).await;
    s.click("#settings button[value=save]").await;
    s.wait_js("!document.querySelector('#settings')?.open", 10, TRUE).await;
    s.wait_js("document.querySelector('#tether-status .src')?.textContent", 20, |v| {
        v.as_str().is_some_and(|t| t.ends_with(&format!(":{new_port}")))
    })
    .await;
    assert!(std::net::TcpStream::connect(("127.0.0.1", old_port)).is_err(), "the old port {old_port} was let go");

    // The old password: refused, and the bar says which part was wrong.
    let mut cam = Camera::connect(new_port);
    cam.cmd("USER camera");
    assert!(cam.cmd(&format!("PASS {TETHER_PASSWORD}")).starts_with("530"), "the old password is refused at once");
    let refused = tether_state(s, "login-refused").await;
    assert!(refused.starts_with("Wrong password"), "{refused}");
    // Open Settings from the bar lands on the camera's values.
    s.click("#tether-settings").await;
    s.wait_js("document.activeElement?.id", 10, |v| v == &json!("set-tether-password")).await;
    s.wait_js("document.querySelector('#tether-test')?.dataset.state", 10, |v| v == &json!("login-refused")).await;
    s.press("Escape").await;
    s.wait_js("!document.querySelector('#settings')?.open", 10, TRUE).await;
    // Two more wrong tries: locked out; "Let the camera try again" lifts it at once.
    for _ in 0..2 {
        if cam.try_cmd("USER camera").is_none() || cam.try_cmd("PASS nope").is_none() {
            cam = Camera::connect(new_port);
        }
    }
    tether_state(s, "locked").await;
    s.shot("14-tether-locked").await;
    // The camera hangs up (its connection was still open: "logging in" otherwise).
    drop(cam);
    s.click("#tether-unlock").await;
    tether_state(s, "waiting").await;

    // A camera with Secure Protocol on: connects, asks for TLS, gives up.
    let mut tls = Camera::connect(new_port);
    assert!(tls.cmd("AUTH TLS").starts_with('5'));
    drop(tls);
    let gave_up = tether_state(s, "gave-up").await;
    assert!(gave_up.contains("gave up") && gave_up.contains("127.0.0.1"), "{gave_up}");
    s.wait_js("document.querySelector('#tether-why')?.textContent", 5, |v| v.as_str().is_some_and(|t| t.contains("Secure Protocol"))).await;

    // The new password works, no restart.
    let mut cam = Camera::connect(new_port);
    cam.cmd("USER camera");
    assert!(cam.cmd(&format!("PASS {NEW_PASSWORD}")).starts_with("230"), "the new password works without a restart");
    tether_state(s, "connected").await;
    assert!(cam.cmd("QUIT").starts_with("221"));
    tether_state(s, "waiting").await;

    // Pause: cameras turned away until Resume.
    s.click("#tether-pause").await;
    tether_state(s, "paused").await;
    let mut cam = Camera::connect(new_port);
    cam.cmd("USER camera");
    assert!(cam.cmd(&format!("PASS {NEW_PASSWORD}")).starts_with("530"), "paused: turned away");
    drop(cam);
    s.click("#tether-resume").await;
    tether_state(s, "waiting").await;

    switch_tethering(s).await;
    s.wait_js("!document.querySelector('.tether-bar')", 10, TRUE).await;
}

/// The camera password `tether_live_login` sets in Settings (it stays for the rest of the run).
pub(super) const NEW_PASSWORD: &str = "kmrt-vbza";

/// A phone running Shutterdrop, as its apps speak (std sockets: loopback only, never Bonjour).
struct FakePhone {
    port: u16,
}

impl FakePhone {
    fn request(&self, head: &str, body: &[u8]) -> (u16, serde_json::Value) {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", self.port)).expect("the app's phone receiver");
        s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        let mut req = head.as_bytes().to_vec();
        req.extend_from_slice(body);
        std::io::Write::write_all(&mut s, &req).unwrap();
        let mut raw = Vec::new();
        let _ = std::io::Read::read_to_end(&mut s, &mut raw);
        let text = String::from_utf8_lossy(&raw).into_owned();
        let status = text.split(' ').nth(1).and_then(|v| v.parse().ok()).unwrap_or_else(|| panic!("no answer: {text}"));
        let json = text.split_once("\r\n\r\n").and_then(|(_, b)| serde_json::from_str(b).ok()).unwrap_or(json!(null));
        (status, json)
    }
    /// POST /pair, as the pairing screens send it.
    fn pair(&self, code: &str) -> (u16, serde_json::Value) {
        let body = json!({ "code": code, "peerName": "E2E Phone" }).to_string();
        self.request(
            &format!("POST /pair HTTP/1.1\r\nHost: e2e\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len()),
            body.as_bytes(),
        )
    }
    /// POST /submit, as UploadQueue sends a shot.
    fn submit(&self, token: Option<&str>, photo: &[u8]) -> u16 {
        let boundary = "----Shutterdrop-E2E";
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"photo\"; filename=\"capture.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(photo);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let auth = token.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
        let head = format!(
            "POST /submit HTTP/1.1\r\nHost: e2e\r\n{auth}Content-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        self.request(&head, &body).0
    }
}

/// Stream SHUTTERDROP: Phone as the tether source. Choosing it shows a pairing code (no phone paired
/// yet); a phone pairs with that code and is shown connected; its shots are filed and called on
/// arrival like a camera's (a sharp frame, then a soft one of the same burst); a phone that isn't
/// paired is refused and named on the bar; Forget in Settings stops the paired one. Loopback only:
/// the run's local-network check proves no Bonjour advertisement was made.
async fn tether_phone_calls_a_soft_frame(c: &mut Ctx) {
    let s = &c.s;
    s.press("Mod+,").await;
    s.wait_js("document.querySelector('#settings')?.open", 10, TRUE).await;
    s.click("#set-tether").await;
    s.wait_js("!!document.querySelector('#set-tether-source-phone')", 10, TRUE).await;
    s.click("#set-tether-source-phone").await;
    s.wait_js("!!document.querySelector('#set-phone-section')", 10, TRUE).await;
    s.click("#settings button[value=save]").await;
    s.wait_js("!document.querySelector('#settings')?.open", 10, TRUE).await;
    s.wait_js("document.querySelector('#toast').hidden", 10, TRUE).await;

    // No phone paired yet: the code shows on the bar straight away.
    let words = tether_state(s, "pairing").await;
    let code: String = words.chars().filter(|c| c.is_ascii_digit()).collect();
    assert_eq!(code.len(), 6, "{words}");
    let port: u16 = s
        .wait_js("document.querySelector('#tether-status')?.dataset.port", 20, |v| {
            v.as_str().is_some_and(|p| p.parse::<u16>().is_ok_and(|p| p > 0))
        })
        .await
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    s.shot("14b-tether-phone-pairing").await;
    let phone = FakePhone { port };
    let (status, wrong) = phone.pair(if code == "000000" { "111111" } else { "000000" });
    assert_eq!((status, wrong["error"].as_str()), (403, Some("wrong code")));
    let (status, paired) = phone.pair(&code);
    assert_eq!(status, 200, "{paired}");
    let token = paired["secret"].as_str().unwrap().to_string();
    assert!(paired["peer"].as_str().unwrap().starts_with("Siftshot on "), "{paired}");
    assert_eq!(tether_state(s, "connected").await, "Connected · E2E Phone");

    // Shots as a phone sends them: JPEGs taken now, a sharp frame then a soft one of its burst.
    let now = chrono::Local::now().format("%Y:%m:%d %H:%M:%S").to_string();
    let dir = s.run().join("e2e-phone-burst");
    let frame = |name: &str, ms: u32, blur: f32| {
        let img = siftshot::testkit::burst_frame(23, 1200, 800, ms / 50, blur);
        siftshot::testkit::photo_in(&dir, name, &img, &siftshot::testkit::Exif::at(&now).ms(ms));
        std::fs::read(dir.join(format!("{name}.JPG"))).unwrap()
    };
    let (sharp, soft) = (frame("PHONE1", 0, 0.0), frame("PHONE2", 200, 6.0));
    // Shots filed so far (a repeat of this step finds the last run's).
    let photos = s.run().join("Photos");
    let from_phones =
        || walk_files(&photos).iter().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("IMG_"))).count();
    let before = from_phones();
    assert_eq!(phone.submit(Some(&token), &sharp), 200);
    let call = s
        .wait_js("document.querySelector('#tether-calls')?.textContent.trim()", 60, |v| {
            v.as_str().is_some_and(|t| t.ends_with("looks good"))
        })
        .await;
    assert!(call.as_str().unwrap().starts_with("IMG_"), "named by arrival: {call}");
    s.wait_js("document.querySelector('#tether-last')?.textContent.startsWith('Last shot')", 10, TRUE).await;
    assert_eq!(phone.submit(Some(&token), &soft), 200);
    let call = s
        .wait_js("document.querySelector('#tether-calls .call')?.textContent.trim()", 60, |v| {
            v.as_str().is_some_and(|t| t.ends_with("soft"))
        })
        .await;
    assert!(call.as_str().unwrap().starts_with("IMG_"), "{call}");
    s.shot("14c-tether-phone-calls").await;
    wait_for(15, || from_phones() == before + 2).await;

    // A phone that isn't paired here: refused, and the bar says so.
    assert_eq!(phone.submit(None, &sharp), 401);
    let unpaired = tether_state(s, "unpaired").await;
    assert!(unpaired.contains("not paired") && unpaired.contains("127.0.0.1"), "{unpaired}");

    // Settings lists the phone; Forget stops it at once.
    s.press("Mod+,").await;
    s.wait_js("document.querySelector('#set-phone-list li[data-id] b')?.textContent", 10, |v| v == &json!("E2E Phone")).await;
    s.click("#set-phone-list li[data-id] button").await;
    s.wait_js("!document.querySelector('#set-phone-list li[data-id]')", 10, TRUE).await;
    assert_eq!(phone.submit(Some(&token), &sharp), 401, "a forgotten phone is refused");

    // Back to FTP, switched off: no bar, and the phone port is let go.
    s.click("#set-tether-source-ftp").await;
    s.click("#set-tether").await;
    s.click("#settings button[value=save]").await;
    s.wait_js("!document.querySelector('#settings')?.open", 10, TRUE).await;
    s.wait_js("!document.querySelector('.tether-bar')", 10, TRUE).await;
    wait_for(10, || std::net::TcpStream::connect(("127.0.0.1", port)).is_err()).await;
}
