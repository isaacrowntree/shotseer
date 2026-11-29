//! What the tether bar says (decision D6): Off, Paused, Waiting for camera, a camera logging in,
//! Connected (its address or USB model), a USB camera that hasn't sent a shot yet, Wrong password /
//! Unknown user, Locked, Gave up before logging in, Out of reach, Failed: reason; plus when the last
//! shot arrived, how many are in the current segment, and whether filing is keeping up. Built only
//! from real signals: the receiver's accepted connections and libunftp's presence events (login,
//! logout, connection closed), [`super::Auth`]'s refusals and lockouts, the listening port's bind
//! error, a stalled upload, the importer's batches and the USB receiver's status; for phones, the
//! phone receiver's [`PhoneEvent`]s and its pairing window. [`Tracker`] folds them; it never guesses.

use super::phone::{PairingCode, PhoneEvent};
use super::usb::UsbStatus;
use crate::config::TetherSource;
use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Why a login was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The right user name with a wrong password.
    WrongPassword,
    /// A user name siftshot doesn't expect (what the camera sent).
    UnknownUser(String),
}

/// What the FTP receiver reports as it happens (see [`super::serve_bound_with`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FtpEvent {
    /// A camera at `camera` opened a connection to this computer's address `host`.
    Opened { camera: IpAddr, host: IpAddr },
    /// A camera logged in from this address (libunftp's `PresenceEvent::LoggedIn`).
    LoggedIn(IpAddr),
    /// A logged-in camera left: QUIT, the connection closed or timed out.
    LoggedOut(IpAddr),
    /// A connection that never logged in closed; `tried`: it sent a login (refused) first. One
    /// that closes without even trying is a camera that gave up before logging in, which is what a
    /// camera set to a secure protocol (FTPS, refused here) does.
    Closed { camera: IpAddr, tried: bool },
    /// A wrong user name or password from this address.
    Refused(IpAddr, Refusal),
    /// Too many wrong passwords: this address is turned away for this long.
    Locked(IpAddr, Duration),
    /// An upload from this address stopped arriving and was failed.
    Stalled(IpAddr, String),
}

/// Where the status is now (the bar's main words).
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum TetherState {
    /// Tethering is switched off.
    Off,
    /// Paused from the tether bar: cameras are turned away until resumed.
    Paused,
    /// Listening; no camera has logged in (and none is on USB).
    Waiting,
    /// A camera at `address` is connected and hasn't logged in yet.
    Trying { address: String },
    /// Cameras connected now: FTP addresses and USB models (`"10.0.0.5"`, `"ILCE-7M5 on USB"`).
    Connected { via: Vec<String> },
    /// Only USB cameras, and none has sent a shot yet: whether this body sends over USB at all is
    /// only known once a test shot arrives (Sony, Canon and Fujifilm may not).
    UsbNoShotYet { cameras: Vec<String> },
    /// A camera tried a wrong login (and none has logged in since). `user`: the user name it sent
    /// when that was the wrong part (`None`: the password was).
    LoginRefused { address: String, user: Option<String> },
    /// Too many wrong passwords from `address`: refused until `until_ms` (milliseconds since 1970).
    Locked { address: String, until_ms: f64 },
    /// A camera connected and closed again without logging in (and none has logged in since).
    GaveUp { address: String },
    /// A shot from `address` stopped mid-transfer: the camera likely walked out of range (it sends
    /// the shot again when it's back).
    OutOfReach { address: String },
    /// Not receiving: the reason in a sentence.
    Failed { reason: String },
    /// Phones: a pairing code is shown (enter it in Shutterdrop) until `until_ms`; `wrong`: wrong
    /// codes tried so far.
    Pairing { code: String, until_ms: f64, wrong: u32 },
    /// Phones: one at `address` tried to send without a token this computer gave (paired with
    /// another computer, or forgotten here).
    Unpaired { address: String },
    /// Phones: too many wrong codes from `address`; the code no longer works (show a new one).
    CodeBurned { address: String },
}

/// Shots the importer couldn't file.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type)]
pub struct Filing {
    /// Files waiting in staging.
    pub waiting: u32,
    /// The first error of the last batch, in a sentence.
    pub reason: String,
}

/// The tether bar's whole status.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type)]
pub struct TetherStatus {
    /// Where shots come from (the bar's words depend on it).
    pub source: TetherSource,
    pub state: TetherState,
    /// When the last shot arrived (milliseconds since 1970), over FTP or USB.
    pub last_shot_ms: Option<f64>,
    /// Shots in the folder the last batch was filed into (the current segment, or the day).
    pub in_segment: Option<u32>,
    /// The importer is falling behind: shots arrived but couldn't be filed.
    pub filing: Option<Filing>,
    /// Files left out since tethering was switched on (already in the library, or left out by the
    /// import rules: JPEGs when RAW only); kept in staging's `left-out` folder.
    pub left_out: u32,
    /// FTP isn't receiving while a USB camera is (the state then shows the USB camera).
    pub ftp_problem: Option<String>,
}

/// Folds the receiver's signals into a [`TetherStatus`].
#[derive(Debug, Default)]
pub struct Tracker {
    on: bool,
    paused: bool,
    /// The port couldn't be opened (or no library): nothing can arrive over FTP.
    failed: Option<String>,
    /// Logged-in sessions per address (a camera may hold more than one).
    sessions: HashMap<IpAddr, u32>,
    /// Open connections that haven't logged in, per address.
    trying: HashMap<IpAddr, u32>,
    refused: Option<(IpAddr, Refusal)>,
    locked: Option<(IpAddr, SystemTime)>,
    gave_up: Option<IpAddr>,
    /// The last upload stalled: cleared by the next shot or login.
    out_of_reach: Option<IpAddr>,
    usb: UsbStatus,
    last_shot: Option<SystemTime>,
    in_segment: Option<u32>,
    filing: Option<Filing>,
    left_out: u32,
    /// This computer's address the last camera connected to.
    host: Option<IpAddr>,
    source: TetherSource,
    /// Phones: each one seen (pinged or sent), where from and when.
    phones: HashMap<String, (IpAddr, SystemTime)>,
    /// Phones: the code being shown.
    pairing: Option<PairingCode>,
    /// Phones: the last address that sent without a token from here (cleared by a phone that's paired).
    unpaired: Option<IpAddr>,
    /// Phones: where the wrong codes that burned the last code came from.
    burned: Option<IpAddr>,
}

fn ms(t: SystemTime) -> f64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

fn down(m: &mut HashMap<IpAddr, u32>, ip: &IpAddr) {
    if let Some(n) = m.get_mut(ip) {
        *n = n.saturating_sub(1);
        if *n == 0 {
            m.remove(ip);
        }
    }
}

impl Tracker {
    /// Switched on or off (the app's setting).
    pub fn set_on(&mut self, on: bool) {
        self.on = on;
        if !on {
            self.paused = false;
            self.sessions.clear();
            self.trying.clear();
            self.left_out = 0;
            self.forget_login_problems();
            self.out_of_reach = None;
        }
    }
    /// The source in use (Settings). A change forgets everything the old source reported.
    pub fn set_source(&mut self, source: TetherSource) {
        if self.source == source {
            return;
        }
        let on = self.on;
        let (paused, last_shot, in_segment, filing) = (self.paused, self.last_shot, self.in_segment, self.filing.take());
        *self = Tracker { source, paused, last_shot, in_segment, filing, ..Tracker::default() };
        self.on = on;
    }
    pub fn source(&self) -> TetherSource {
        self.source
    }
    /// Phones: what the phone receiver reported.
    pub fn phone(&mut self, e: &PhoneEvent, now: SystemTime) {
        match e {
            PhoneEvent::Seen { phone, ip } => {
                self.phones.insert(phone.clone(), (*ip, now));
                self.unpaired = None;
            }
            PhoneEvent::Paired { phone, ip } => {
                self.phones.insert(phone.clone(), (*ip, now));
                self.unpaired = None;
                self.burned = None;
                self.pairing = None;
            }
            PhoneEvent::WrongCode { left, .. } => {
                if let Some(p) = self.pairing.as_mut() {
                    p.wrong = super::phone::PAIR_TRIES.saturating_sub(*left);
                }
            }
            PhoneEvent::CodeBurned { ip } => {
                self.burned = Some(*ip);
                self.pairing = None;
            }
            PhoneEvent::Unpaired { ip } => self.unpaired = Some(*ip),
            PhoneEvent::Stalled { ip, .. } => self.out_of_reach = Some(*ip),
        }
    }
    /// Phones: the pairing window as the store says (`None`: closed). A new code clears a burned one.
    pub fn set_pairing(&mut self, p: Option<PairingCode>) {
        if p.as_ref().is_some_and(|p| self.pairing.as_ref().is_none_or(|o| o.code != p.code)) {
            self.burned = None;
        }
        self.pairing = p;
    }
    /// Phones seen within [`super::phone::ONLINE`], by name, with the address each sent from.
    pub fn phones_online(&self, now: SystemTime) -> Vec<(String, IpAddr)> {
        let mut v: Vec<(String, IpAddr)> = self
            .phones
            .iter()
            .filter(|(_, (_, t))| now.duration_since(*t).is_ok_and(|d| d <= super::phone::ONLINE) || *t > now)
            .map(|(n, (ip, _))| (n.clone(), *ip))
            .collect();
        v.sort();
        v
    }
    /// Paused (cameras turned away) or resumed from the tether bar.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }
    /// Listening started (`None`) or failed with the reason (`tether::bind`'s error, no library).
    pub fn set_failed(&mut self, reason: Option<String>) {
        self.failed = reason;
    }
    /// Lockouts were lifted ("Let the camera try again") or the login changed in Settings: past
    /// refusals no longer say anything.
    pub fn forget_login_problems(&mut self) {
        self.refused = None;
        self.locked = None;
        self.gave_up = None;
    }
    pub fn ftp(&mut self, e: &FtpEvent, now: SystemTime) {
        match e {
            FtpEvent::Opened { camera, host } => {
                *self.trying.entry(*camera).or_default() += 1;
                self.host = Some(*host);
            }
            FtpEvent::LoggedIn(ip) => {
                down(&mut self.trying, ip);
                *self.sessions.entry(*ip).or_default() += 1;
                self.forget_login_problems();
                self.out_of_reach = None;
            }
            FtpEvent::LoggedOut(ip) => down(&mut self.sessions, ip),
            FtpEvent::Closed { camera, tried } => {
                down(&mut self.trying, camera);
                if !tried {
                    self.gave_up = Some(*camera);
                }
            }
            FtpEvent::Refused(ip, why) => {
                self.refused = Some((*ip, why.clone()));
                self.gave_up = None;
            }
            FtpEvent::Locked(ip, d) => {
                if self.refused.as_ref().is_none_or(|(r, _)| r != ip) {
                    self.refused = Some((*ip, Refusal::WrongPassword));
                }
                self.locked = Some((*ip, now + *d));
                self.gave_up = None;
            }
            FtpEvent::Stalled(ip, _) => self.out_of_reach = Some(*ip),
        }
    }
    /// A shot arrived (FTP or USB).
    pub fn received(&mut self, now: SystemTime) {
        self.last_shot = Some(now);
        self.out_of_reach = None;
    }
    /// The importer filed a batch: how many shots its folder now holds, what it left out, and
    /// whether anything is left waiting because filing failed.
    pub fn filed(&mut self, b: &super::Batch) {
        if b.in_segment.is_some() {
            self.in_segment = b.in_segment;
        }
        self.left_out += b.skipped as u32;
        self.filing = match b.errors.first() {
            Some(e) => Some(Filing { waiting: b.waiting as u32, reason: e.clone() }),
            None if b.waiting == 0 => None,
            None => self.filing.take(),
        };
    }
    /// A new segment started (or segments ended): nothing in it yet.
    pub fn segment_changed(&mut self) {
        self.in_segment = None;
    }
    /// The USB receiver's latest status.
    pub fn usb(&mut self, s: &UsbStatus) {
        self.usb = s.clone();
    }
    /// When a lockout ends, if one is running (the app re-sends the status then).
    pub fn lock_ends(&self) -> Option<SystemTime> {
        self.locked.map(|(_, t)| t)
    }
    /// This computer's address the last camera connected to.
    pub fn camera_used(&self) -> Option<IpAddr> {
        self.host
    }

    pub fn status(&self, now: SystemTime) -> TetherStatus {
        let usb_works = !self.usb.cameras.is_empty();
        TetherStatus {
            source: self.source,
            state: self.state(now),
            last_shot_ms: self.last_shot.map(ms),
            in_segment: self.in_segment,
            filing: if self.on { self.filing.clone() } else { None },
            left_out: self.left_out,
            ftp_problem: self.failed.clone().filter(|_| self.on && usb_works),
        }
    }

    fn state(&self, now: SystemTime) -> TetherState {
        if !self.on {
            return TetherState::Off;
        }
        if self.paused {
            return TetherState::Paused;
        }
        let usb_works = !self.usb.cameras.is_empty();
        if let Some(r) = &self.failed
            && !usb_works
        {
            return TetherState::Failed { reason: r.clone() };
        }
        if self.source == TetherSource::Phone {
            return self.phone_state(now);
        }
        if let Some((ip, until)) = self.locked
            && now < until
        {
            return TetherState::Locked { address: ip.to_string(), until_ms: ms(until) };
        }
        if let Some((ip, why)) = &self.refused {
            let user = match why {
                Refusal::WrongPassword => None,
                Refusal::UnknownUser(u) => Some(u.clone()),
            };
            return TetherState::LoginRefused { address: ip.to_string(), user };
        }
        if let Some(ip) = self.gave_up {
            return TetherState::GaveUp { address: ip.to_string() };
        }
        if let Some(ip) = self.out_of_reach {
            return TetherState::OutOfReach { address: ip.to_string() };
        }
        if let Some(r) = self.usb.cameras.iter().find_map(|c| c.error.as_ref().map(|e| format!("{} on USB: {e}", c.name))) {
            return TetherState::Failed { reason: r };
        }
        let mut ips: Vec<&IpAddr> = self.sessions.keys().collect();
        ips.sort();
        if ips.is_empty() && usb_works && self.usb.cameras.iter().all(|c| c.received == 0) {
            return TetherState::UsbNoShotYet { cameras: self.usb.cameras.iter().map(|c| c.name.clone()).collect() };
        }
        let via: Vec<String> =
            ips.into_iter().map(|ip| ip.to_string()).chain(self.usb.cameras.iter().map(|c| format!("{} on USB", c.name))).collect();
        if !via.is_empty() {
            return TetherState::Connected { via };
        }
        let mut trying: Vec<&IpAddr> = self.trying.keys().collect();
        trying.sort();
        if let Some(ip) = trying.first() {
            return TetherState::Trying { address: ip.to_string() };
        }
        TetherState::Waiting
    }

    /// Phones, in order of what matters: a burned code, the code being shown, an unpaired phone, a
    /// shot that stopped mid-way, the phones there now, else waiting.
    fn phone_state(&self, now: SystemTime) -> TetherState {
        if let Some(ip) = self.burned {
            return TetherState::CodeBurned { address: ip.to_string() };
        }
        if let Some(p) = self.pairing.as_ref().filter(|p| p.until_ms > ms(now)) {
            return TetherState::Pairing { code: p.code.clone(), until_ms: p.until_ms, wrong: p.wrong };
        }
        if let Some(ip) = self.unpaired {
            return TetherState::Unpaired { address: ip.to_string() };
        }
        if let Some(ip) = self.out_of_reach {
            return TetherState::OutOfReach { address: ip.to_string() };
        }
        let via: Vec<String> = self.phones_online(now).into_iter().map(|(n, _)| n).collect();
        if !via.is_empty() {
            return TetherState::Connected { via };
        }
        TetherState::Waiting
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tether::usb::UsbCamera;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn batch(in_segment: Option<u32>, skipped: usize, errors: &[&str], waiting: usize) -> crate::tether::Batch {
        crate::tether::Batch {
            imported: 0,
            days: vec![],
            skipped,
            errors: errors.iter().map(|e| e.to_string()).collect(),
            segment: None,
            paths: vec![],
            in_segment,
            waiting,
        }
    }

    #[test]
    fn states_in_order_of_what_matters() {
        let t0 = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let mut t = Tracker::default();
        assert_eq!(t.status(t0).state, TetherState::Off);
        t.set_on(true);
        assert_eq!(t.status(t0).state, TetherState::Waiting);
        t.ftp(&FtpEvent::LoggedIn(ip("10.0.0.5")), t0);
        t.ftp(&FtpEvent::LoggedIn(ip("10.0.0.5")), t0);
        assert_eq!(t.status(t0).state, TetherState::Connected { via: vec!["10.0.0.5".into()] });
        t.ftp(&FtpEvent::LoggedOut(ip("10.0.0.5")), t0);
        assert!(matches!(t.status(t0).state, TetherState::Connected { .. }), "one session still open");
        t.ftp(&FtpEvent::LoggedOut(ip("10.0.0.5")), t0);
        // A logout of a session that never logged in changes nothing.
        t.ftp(&FtpEvent::LoggedOut(ip("10.0.0.9")), t0);
        assert_eq!(t.status(t0).state, TetherState::Waiting);

        t.received(t0);
        t.filed(&batch(Some(4), 0, &[], 0));
        let st = t.status(t0);
        assert_eq!((st.last_shot_ms, st.in_segment), (Some(1_800_000_000_000.0), Some(4)));
        t.segment_changed();
        assert_eq!(t.status(t0).in_segment, None);

        t.ftp(&FtpEvent::Refused(ip("10.0.0.7"), Refusal::WrongPassword), t0);
        assert_eq!(t.status(t0).state, TetherState::LoginRefused { address: "10.0.0.7".into(), user: None });
        t.ftp(&FtpEvent::Locked(ip("10.0.0.7"), Duration::from_secs(300)), t0);
        let until = 1_800_000_300_000.0;
        assert_eq!(t.status(t0).state, TetherState::Locked { address: "10.0.0.7".into(), until_ms: until });
        // The lockout ends by itself; the refusal stays until someone logs in.
        assert_eq!(t.status(t0 + Duration::from_secs(301)).state, TetherState::LoginRefused { address: "10.0.0.7".into(), user: None });
        t.ftp(&FtpEvent::LoggedIn(ip("10.0.0.5")), t0);
        assert!(matches!(t.status(t0).state, TetherState::Connected { .. }));

        // The port couldn't be opened: nothing else matters.
        t.set_failed(Some("can't listen on port 2121: Address already in use".into()));
        assert!(matches!(t.status(t0).state, TetherState::Failed { reason } if reason.contains("in use")));
        t.set_failed(None);
        // Paused from the bar.
        t.set_paused(true);
        assert_eq!(t.status(t0).state, TetherState::Paused);
        t.set_paused(false);
        t.set_on(false);
        assert_eq!(t.status(t0).state, TetherState::Off);
        t.set_on(true);
        assert_eq!(t.status(t0).state, TetherState::Waiting, "switching off forgets sessions and refusals");
    }

    /// J7-08: the bar says which half of the login is wrong, and "Let the camera try again" clears it.
    #[test]
    fn refusals_say_which_part_and_can_be_cleared() {
        let now = SystemTime::now();
        let mut t = Tracker::default();
        t.set_on(true);
        t.ftp(&FtpEvent::Refused(ip("10.0.0.7"), Refusal::UnknownUser("ftpuser".into())), now);
        assert_eq!(t.status(now).state, TetherState::LoginRefused { address: "10.0.0.7".into(), user: Some("ftpuser".into()) });
        t.ftp(&FtpEvent::Locked(ip("10.0.0.7"), Duration::from_secs(300)), now);
        assert!(matches!(t.status(now).state, TetherState::Locked { .. }));
        assert!(t.lock_ends().is_some());
        t.forget_login_problems();
        assert_eq!(t.status(now).state, TetherState::Waiting);
        assert_eq!(t.lock_ends(), None);
    }

    /// J7-03: a camera connecting shows as logging in; one that closes without trying a login (a
    /// camera set to a secure protocol) is reported as giving up, until a camera logs in.
    #[test]
    fn connections_before_login_are_reported() {
        let now = SystemTime::now();
        let (cam, host) = (ip("192.168.1.23"), ip("192.168.1.10"));
        let mut t = Tracker::default();
        t.set_on(true);
        t.ftp(&FtpEvent::Opened { camera: cam, host }, now);
        assert_eq!(t.status(now).state, TetherState::Trying { address: "192.168.1.23".into() });
        assert_eq!(t.camera_used(), Some(host));
        t.ftp(&FtpEvent::Closed { camera: cam, tried: false }, now);
        assert_eq!(t.status(now).state, TetherState::GaveUp { address: "192.168.1.23".into() });
        // Still giving up while it reconnects (no flicker), until it logs in.
        t.ftp(&FtpEvent::Opened { camera: cam, host }, now);
        assert!(matches!(t.status(now).state, TetherState::GaveUp { .. }));
        t.ftp(&FtpEvent::LoggedIn(cam), now);
        assert_eq!(t.status(now).state, TetherState::Connected { via: vec!["192.168.1.23".into()] });
        t.ftp(&FtpEvent::LoggedOut(cam), now);
        assert_eq!(t.status(now).state, TetherState::Waiting, "the logged-in connection is no longer trying");
        // A refused login that then closes isn't "gave up": the refusal says more.
        t.ftp(&FtpEvent::Opened { camera: cam, host }, now);
        t.ftp(&FtpEvent::Refused(cam, Refusal::WrongPassword), now);
        t.ftp(&FtpEvent::Closed { camera: cam, tried: true }, now);
        assert!(matches!(t.status(now).state, TetherState::LoginRefused { .. }));
    }

    /// J7-10: a stalled shot is "out of reach" (the camera resends it), not "Failed".
    #[test]
    fn a_stalled_shot_is_out_of_reach_until_the_next_one() {
        let now = SystemTime::now();
        let mut t = Tracker::default();
        t.set_on(true);
        t.ftp(&FtpEvent::LoggedIn(ip("10.0.0.5")), now);
        t.ftp(&FtpEvent::Stalled(ip("10.0.0.5"), "the camera sent nothing for 30 s".into()), now);
        assert_eq!(t.status(now).state, TetherState::OutOfReach { address: "10.0.0.5".into() });
        t.received(now);
        assert!(matches!(t.status(now).state, TetherState::Connected { .. }), "the next shot clears it");
    }

    /// J7-09: filing that falls behind shows on the bar, and what was left out is counted.
    #[test]
    fn filing_problems_and_left_out_files_are_reported() {
        let now = SystemTime::now();
        let mut t = Tracker::default();
        t.set_on(true);
        t.filed(&batch(None, 0, &["not enough free space in the library"], 12));
        assert_eq!(t.status(now).filing, Some(Filing { waiting: 12, reason: "not enough free space in the library".into() }));
        t.filed(&batch(Some(3), 2, &[], 0));
        let st = t.status(now);
        assert_eq!((st.filing, st.left_out, st.in_segment), (None, 2, Some(3)));
        t.filed(&batch(Some(4), 1, &[], 0));
        assert_eq!(t.status(now).left_out, 3);
        t.set_on(false);
        t.set_on(true);
        assert_eq!(t.status(now).left_out, 0);
    }

    #[test]
    fn usb_cameras_count_as_connected_once_a_shot_arrived() {
        let now = SystemTime::now();
        let mut t = Tracker::default();
        t.set_on(true);
        let cam = |received: u32, error: Option<&str>| UsbCamera { name: "ILCE-7M5".into(), received, error: error.map(str::to_string) };
        // J7-04: plugged in, nothing sent yet: not "Connected" until a test shot proves it.
        t.usb(&UsbStatus { available: true, error: None, cameras: vec![cam(0, None)] });
        assert_eq!(t.status(now).state, TetherState::UsbNoShotYet { cameras: vec!["ILCE-7M5".into()] });
        t.usb(&UsbStatus { available: true, error: None, cameras: vec![cam(1, None)] });
        t.ftp(&FtpEvent::LoggedIn(ip("10.0.0.5")), now);
        assert_eq!(t.status(now).state, TetherState::Connected { via: vec!["10.0.0.5".into(), "ILCE-7M5 on USB".into()] });
        t.usb(&UsbStatus { available: true, error: None, cameras: vec![cam(1, Some("the device was disconnected"))] });
        assert_eq!(t.status(now).state, TetherState::Failed { reason: "ILCE-7M5 on USB: the device was disconnected".into() });
    }

    /// Phones: the code while it's shown, wrong tries counted, a burned code until a new one, an
    /// unpaired phone until a paired one is seen, phones online for [`ONLINE`] after their last ping.
    #[test]
    fn phones_in_order_of_what_matters() {
        use crate::tether::phone::{ONLINE, PairingCode, PhoneEvent};
        let t0 = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let mut t = Tracker::default();
        t.set_on(true);
        t.ftp(&FtpEvent::Refused(ip("10.0.0.7"), Refusal::WrongPassword), t0);
        t.set_source(TetherSource::Phone);
        assert_eq!(t.status(t0).state, TetherState::Waiting, "the FTP refusal is forgotten");
        assert_eq!(t.status(t0).source, TetherSource::Phone);
        let code = PairingCode { code: "482917".into(), until_ms: ms(t0) + 300_000.0, wrong: 0 };
        t.set_pairing(Some(code.clone()));
        assert_eq!(t.status(t0).state, TetherState::Pairing { code: "482917".into(), until_ms: code.until_ms, wrong: 0 });
        t.phone(&PhoneEvent::WrongCode { ip: ip("10.0.0.9"), left: 3 }, t0);
        assert!(matches!(t.status(t0).state, TetherState::Pairing { wrong: 2, .. }));
        // The window ends by itself.
        assert_eq!(t.status(t0 + Duration::from_secs(301)).state, TetherState::Waiting);
        t.phone(&PhoneEvent::CodeBurned { ip: ip("10.0.0.9") }, t0);
        assert_eq!(t.status(t0).state, TetherState::CodeBurned { address: "10.0.0.9".into() });
        t.set_pairing(None);
        assert!(matches!(t.status(t0).state, TetherState::CodeBurned { .. }), "until a new code is shown");
        t.set_pairing(Some(PairingCode { code: "000001".into(), ..code.clone() }));
        assert!(matches!(t.status(t0).state, TetherState::Pairing { .. }));
        t.phone(&PhoneEvent::Paired { phone: "Pixel".into(), ip: ip("10.0.0.20") }, t0);
        assert_eq!(t.status(t0).state, TetherState::Connected { via: vec!["Pixel".into()] });
        assert_eq!(t.status(t0 + ONLINE + Duration::from_secs(1)).state, TetherState::Waiting, "no ping for a while: gone");
        t.phone(&PhoneEvent::Unpaired { ip: ip("10.0.0.30") }, t0);
        assert_eq!(t.status(t0).state, TetherState::Unpaired { address: "10.0.0.30".into() });
        t.phone(&PhoneEvent::Seen { phone: "Pixel".into(), ip: ip("10.0.0.20") }, t0);
        assert_eq!(t.status(t0).state, TetherState::Connected { via: vec!["Pixel".into()] });
        t.phone(&PhoneEvent::Stalled { ip: ip("10.0.0.20"), why: "x".into() }, t0);
        assert_eq!(t.status(t0).state, TetherState::OutOfReach { address: "10.0.0.20".into() });
        t.received(t0);
        assert!(matches!(t.status(t0).state, TetherState::Connected { .. }));
        t.set_paused(true);
        assert_eq!(t.status(t0).state, TetherState::Paused);
    }

    /// FTP can't listen but a USB camera is receiving: the bar stays on the USB camera and notes FTP.
    #[test]
    fn usb_keeps_the_bar_when_ftp_fails() {
        let now = SystemTime::now();
        let mut t = Tracker::default();
        t.set_on(true);
        t.set_failed(Some("can't listen on port 2121: Address already in use".into()));
        assert!(matches!(t.status(now).state, TetherState::Failed { .. }));
        assert_eq!(t.status(now).ftp_problem, None);
        t.usb(&UsbStatus { available: true, error: None, cameras: vec![UsbCamera { name: "Nikon Z 8".into(), received: 2, error: None }] });
        let st = t.status(now);
        assert_eq!(st.state, TetherState::Connected { via: vec!["Nikon Z 8 on USB".into()] });
        assert!(st.ftp_problem.is_some_and(|p| p.contains("2121")));
    }
}
