//! Tethering (stream C1).

use super::*;

/// This area's steps, in order (the run's order across areas is in `ui()`).
pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, tether_bar);
}

/// A camera's FTP transfer, as the camera drives it (std sockets: loopback only).
struct Camera {
    r: std::io::BufReader<std::net::TcpStream>,
    w: std::net::TcpStream,
}

impl Camera {
    fn connect(port: u16) -> Camera {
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
    fn cmd(&mut self, cmd: &str) -> String {
        std::io::Write::write_all(&mut self.w, format!("{cmd}\r\n").as_bytes()).unwrap();
        self.line()
    }
    fn stor(&mut self, name: &str, body: &[u8]) {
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

async fn tether_state(s: &Session, want: &str) -> String {
    s.wait_js("document.querySelector('#tether-status')?.dataset.state", 20, |v| v == &json!(want)).await;
    s.js("return document.querySelector('#tether-status').textContent").await.as_str().unwrap_or_default().trim().to_string()
}

async fn switch_tethering(s: &Session) {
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
    assert!(refused.contains("Login refused") && refused.contains("127.0.0.1"), "{refused}");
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

    // The camera leaves: waiting again, with the last shot still shown.
    assert!(cam.cmd("QUIT").starts_with("221"));
    tether_state(s, "waiting").await;
    s.wait_js("document.querySelector('#tether-last')?.textContent.startsWith('Last shot')", 5, TRUE).await;

    // Switched off: no bar.
    switch_tethering(s).await;
    s.wait_js("!document.querySelector('.tether-bar')", 10, TRUE).await;
}
