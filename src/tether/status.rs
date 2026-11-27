//! What the tether bar says (decision D6): Off, Waiting for camera, Connected (its address or USB
//! model), Login refused, Locked, Failed: reason, plus when the last shot arrived and how many are in
//! the current segment. Built only from real signals: libunftp's presence events (login, logout,
//! connection closed), [`super::Auth`]'s refusals and lockouts, the listening port's bind error, a
//! stalled upload, and the USB receiver's status. [`Tracker`] folds them; it never guesses.

use super::usb::UsbStatus;
use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// What the FTP receiver reports as it happens (see [`super::serve_bound_with`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FtpEvent {
    /// A camera logged in from this address (libunftp's `PresenceEvent::LoggedIn`).
    LoggedIn(IpAddr),
    /// A logged-in camera left: QUIT, the connection closed or timed out.
    LoggedOut(IpAddr),
    /// A wrong user name or password from this address.
    Refused(IpAddr),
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
    /// Listening; no camera has logged in (and none is on USB).
    Waiting,
    /// Cameras connected now: FTP addresses and USB models (`"10.0.0.5"`, `"ILCE-7M5 on USB"`).
    Connected { via: Vec<String> },
    /// A camera tried a wrong user name or password (and none has logged in since).
    LoginRefused { address: String },
    /// Too many wrong passwords from `address`: refused until `until_ms` (milliseconds since 1970).
    Locked { address: String, until_ms: f64 },
    /// Not receiving, or the last shot failed: the reason in a sentence.
    Failed { reason: String },
}

/// The tether bar's whole status.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type)]
pub struct TetherStatus {
    pub state: TetherState,
    /// When the last shot arrived (milliseconds since 1970), over FTP or USB.
    pub last_shot_ms: Option<f64>,
    /// Shots in the folder the last batch was filed into (the current segment, or the day).
    pub in_segment: Option<u32>,
}

/// Folds the receiver's signals into a [`TetherStatus`].
#[derive(Debug, Default)]
pub struct Tracker {
    on: bool,
    /// The port couldn't be opened (or no library): nothing can arrive.
    failed: Option<String>,
    /// Logged-in sessions per address (a camera may hold more than one).
    sessions: HashMap<IpAddr, u32>,
    refused: Option<IpAddr>,
    locked: Option<(IpAddr, SystemTime)>,
    /// The last upload failed (stalled, or a USB download): cleared by the next shot or login.
    upload_failed: Option<String>,
    usb: UsbStatus,
    last_shot: Option<SystemTime>,
    in_segment: Option<u32>,
}

fn ms(t: SystemTime) -> f64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

impl Tracker {
    /// Switched on or off (the app's setting).
    pub fn set_on(&mut self, on: bool) {
        self.on = on;
        if !on {
            self.sessions.clear();
            self.refused = None;
            self.locked = None;
            self.upload_failed = None;
        }
    }
    /// Listening started (`None`) or failed with the reason (`tether::bind`'s error, no library).
    pub fn set_failed(&mut self, reason: Option<String>) {
        self.failed = reason;
    }
    pub fn ftp(&mut self, e: &FtpEvent, now: SystemTime) {
        match e {
            FtpEvent::LoggedIn(ip) => {
                *self.sessions.entry(*ip).or_default() += 1;
                self.refused = None;
                self.locked = None;
                self.upload_failed = None;
            }
            FtpEvent::LoggedOut(ip) => {
                if let Some(n) = self.sessions.get_mut(ip) {
                    *n -= 1;
                    if *n == 0 {
                        self.sessions.remove(ip);
                    }
                }
            }
            FtpEvent::Refused(ip) => self.refused = Some(*ip),
            FtpEvent::Locked(ip, d) => {
                self.refused = Some(*ip);
                self.locked = Some((*ip, now + *d));
            }
            FtpEvent::Stalled(ip, why) => self.upload_failed = Some(format!("a shot from {ip} stopped arriving ({why})")),
        }
    }
    /// A shot arrived (FTP or USB).
    pub fn received(&mut self, now: SystemTime) {
        self.last_shot = Some(now);
        self.upload_failed = None;
    }
    /// The importer filed a batch: how many shots its folder now holds.
    pub fn filed(&mut self, in_segment: Option<u32>) {
        if in_segment.is_some() {
            self.in_segment = in_segment;
        }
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

    pub fn status(&self, now: SystemTime) -> TetherStatus {
        TetherStatus { state: self.state(now), last_shot_ms: self.last_shot.map(ms), in_segment: self.in_segment }
    }

    fn state(&self, now: SystemTime) -> TetherState {
        if !self.on {
            return TetherState::Off;
        }
        if let Some(r) = &self.failed {
            return TetherState::Failed { reason: r.clone() };
        }
        if let Some((ip, until)) = self.locked
            && now < until
        {
            return TetherState::Locked { address: ip.to_string(), until_ms: ms(until) };
        }
        if let Some(ip) = self.refused {
            return TetherState::LoginRefused { address: ip.to_string() };
        }
        let usb_error = self.usb.cameras.iter().find_map(|c| c.error.as_ref().map(|e| format!("{} on USB: {e}", c.name)));
        if let Some(r) = self.upload_failed.clone().or(usb_error) {
            return TetherState::Failed { reason: r };
        }
        let mut ips: Vec<&IpAddr> = self.sessions.keys().collect();
        ips.sort();
        let via: Vec<String> =
            ips.into_iter().map(|ip| ip.to_string()).chain(self.usb.cameras.iter().map(|c| format!("{} on USB", c.name))).collect();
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
        t.filed(Some(4));
        let st = t.status(t0);
        assert_eq!((st.last_shot_ms, st.in_segment), (Some(1_800_000_000_000.0), Some(4)));
        t.segment_changed();
        assert_eq!(t.status(t0).in_segment, None);

        t.ftp(&FtpEvent::Refused(ip("10.0.0.7")), t0);
        assert_eq!(t.status(t0).state, TetherState::LoginRefused { address: "10.0.0.7".into() });
        t.ftp(&FtpEvent::Locked(ip("10.0.0.7"), Duration::from_secs(300)), t0);
        let until = 1_800_000_300_000.0;
        assert_eq!(t.status(t0).state, TetherState::Locked { address: "10.0.0.7".into(), until_ms: until });
        // The lockout ends by itself; the refusal stays until someone logs in.
        assert_eq!(t.status(t0 + Duration::from_secs(301)).state, TetherState::LoginRefused { address: "10.0.0.7".into() });
        t.ftp(&FtpEvent::LoggedIn(ip("10.0.0.5")), t0);
        assert!(matches!(t.status(t0).state, TetherState::Connected { .. }));

        t.ftp(&FtpEvent::Stalled(ip("10.0.0.5"), "the camera sent nothing for 30 s".into()), t0);
        let TetherState::Failed { reason } = t.status(t0).state else { panic!("a stalled shot fails") };
        assert!(reason.contains("10.0.0.5") && reason.contains("30 s"), "{reason}");
        t.received(t0);
        assert!(matches!(t.status(t0).state, TetherState::Connected { .. }), "the next shot clears it");

        // The port couldn't be opened: nothing else matters.
        t.set_failed(Some("can't listen on port 2121: Address already in use".into()));
        assert!(matches!(t.status(t0).state, TetherState::Failed { reason } if reason.contains("in use")));
        t.set_failed(None);
        t.set_on(false);
        assert_eq!(t.status(t0).state, TetherState::Off);
        t.set_on(true);
        assert_eq!(t.status(t0).state, TetherState::Waiting, "switching off forgets sessions and refusals");
    }

    #[test]
    fn usb_cameras_count_as_connected() {
        let now = SystemTime::now();
        let mut t = Tracker::default();
        t.set_on(true);
        let cam = |error: Option<&str>| UsbCamera { name: "ILCE-7M5".into(), received: 0, error: error.map(str::to_string) };
        t.usb(&UsbStatus { available: true, error: None, cameras: vec![cam(None)] });
        t.ftp(&FtpEvent::LoggedIn(ip("10.0.0.5")), now);
        assert_eq!(t.status(now).state, TetherState::Connected { via: vec!["10.0.0.5".into(), "ILCE-7M5 on USB".into()] });
        t.usb(&UsbStatus { available: true, error: None, cameras: vec![cam(Some("the device was disconnected"))] });
        assert_eq!(t.status(now).state, TetherState::Failed { reason: "ILCE-7M5 on USB: the device was disconnected".into() });
    }
}
