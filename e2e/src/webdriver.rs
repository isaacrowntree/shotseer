//! Windows and Linux: tauri-driver (WebDriver) in front of msedgedriver (WebView2) or WebKitWebDriver
//! (WebKitGTK). Input goes through WebDriver actions and element send-keys: trusted events, dispatched to
//! the focused element as a real keyboard and mouse would.

use crate::keys::Key;
use fantoccini::actions::{
    Actions, InputSource, KeyAction, KeyActions, MOUSE_BUTTON_LEFT, MOUSE_BUTTON_RIGHT, MouseActions, PointerAction,
};
use fantoccini::key::Key as K;
use fantoccini::{Client, ClientBuilder, Locator};
use serde_json::{Value, json};
use std::time::Duration;

pub struct WebDriver {
    pub c: Client,
}

impl WebDriver {
    /// Connect to tauri-driver on 127.0.0.1:4444 and start `application` (retrying while the driver starts).
    pub async fn connect(application: &str) -> WebDriver {
        let mut caps = serde_json::Map::new();
        caps.insert("tauri:options".into(), json!({ "application": application }));
        let mut last = None;
        for _ in 0..60 {
            match ClientBuilder::rustls().unwrap().capabilities(caps.clone()).connect("http://127.0.0.1:4444").await {
                Ok(c) => return WebDriver { c },
                Err(e) => {
                    last = Some(e);
                    tokio::time::sleep(Duration::from_millis(500)).await
                }
            }
        }
        panic!("connect to tauri-driver: {last:?}");
    }

    pub async fn js(&self, script: &str) -> Value {
        self.c.execute(script, vec![]).await.unwrap_or(Value::Null)
    }

    pub async fn screenshot(&self) -> Vec<u8> {
        self.c.screenshot().await.expect("screenshot")
    }

    async fn find(&self, css: &str) -> fantoccini::elements::Element {
        self.c.find(Locator::Css(css)).await.unwrap_or_else(|e| panic!("find {css}: {e} ({e:?})"))
    }

    /// WebDriver's Element Click; where the driver refuses one (WebKitWebDriver and a control nested in a
    /// button), the same click as pointer actions at the element's centre.
    pub async fn click(&self, css: &str) {
        let el = self.find(css).await;
        // WebKitWebDriver scrolls only the page into view, not a scrolling panel inside it (the
        // sidebar): an element below that panel's fold is "not interactable". Scrolled to first, always.
        let arg = serde_json::to_value(&el).unwrap_or_default();
        let _ = self.c.execute("arguments[0].scrollIntoView({ block: 'nearest' })", vec![arg]).await;
        if let Err(e) = el.clone().click().await {
            eprintln!("  element click on {css} refused ({e:?}); clicking with pointer actions");
            let m = MouseActions::new("mouse".into())
                .then(PointerAction::MoveToElement { element: el, duration: None, x: 0.0, y: 0.0 })
                .then(PointerAction::Down { button: MOUSE_BUTTON_LEFT })
                .then(PointerAction::Up { button: MOUSE_BUTTON_LEFT });
            self.c.perform_actions(m).await.unwrap_or_else(|e| panic!("click {css}: {e:?}"));
            let _ = self.c.release_actions().await;
        }
    }

    /// A click with modifier keys held (Shift-click, Ctrl-click): one action chain, the keys pressed
    /// in the tick before the button goes down and released after it comes up.
    pub async fn click_with(&self, css: &str, k: &Key) {
        let el = self.find(css).await;
        let mods = modifiers(k);
        let tick = Duration::from_millis(10);
        let mut keys = KeyActions::new("keyboard".into());
        for m in &mods {
            keys = keys.then(KeyAction::Down { value: *m });
        }
        let mut mouse = MouseActions::new("mouse".into());
        for _ in &mods {
            mouse = mouse.pause(tick);
        }
        mouse = mouse
            .then(PointerAction::MoveToElement { element: el, duration: None, x: 0.0, y: 0.0 })
            .then(PointerAction::Down { button: MOUSE_BUTTON_LEFT })
            .then(PointerAction::Up { button: MOUSE_BUTTON_LEFT });
        for _ in 0..3 {
            keys = keys.pause(tick);
        }
        for m in mods.iter().rev() {
            keys = keys.then(KeyAction::Up { value: *m });
        }
        self.c.perform_actions(Actions::from(keys).and(mouse)).await.unwrap_or_else(|e| panic!("click {css} with {k:?}: {e:?}"));
        let _ = self.c.release_actions().await;
    }

    /// A right-click (the secondary button) at the element's centre: its context menu.
    pub async fn context_click(&self, css: &str) {
        let el = self.find(css).await;
        let m = MouseActions::new("mouse".into())
            .then(PointerAction::MoveToElement { element: el, duration: None, x: 0.0, y: 0.0 })
            .then(PointerAction::Down { button: MOUSE_BUTTON_RIGHT })
            .then(PointerAction::Up { button: MOUSE_BUTTON_RIGHT });
        self.c.perform_actions(m).await.unwrap_or_else(|e| panic!("right-click {css}: {e:?}"));
        let _ = self.c.release_actions().await;
    }

    pub async fn double_click(&self, css: &str) {
        let el = self.find(css).await;
        let m = MouseActions::new("mouse".into())
            .then(PointerAction::MoveToElement { element: el, duration: None, x: 0.0, y: 0.0 })
            .then(PointerAction::Down { button: MOUSE_BUTTON_LEFT })
            .then(PointerAction::Up { button: MOUSE_BUTTON_LEFT })
            .then(PointerAction::Down { button: MOUSE_BUTTON_LEFT })
            .then(PointerAction::Up { button: MOUSE_BUTTON_LEFT });
        self.c.perform_actions(m).await.unwrap_or_else(|e| panic!("double-click {css}: {e:?}"));
        let _ = self.c.release_actions().await;
    }

    /// Press at `(fx, fy)` of the element (fractions of its size, 0.5 = centre), move by `(dx, dy)` px in steps, release.
    pub async fn drag(&self, css: &str, from: (f64, f64), by: (f64, f64), pause: Duration) {
        let el = self.find(css).await;
        // As for a click: a control below a scrolling panel's fold (Edit's sliders under the Looks
        // panel) is out of bounds for pointer actions until it's scrolled to.
        let arg = serde_json::to_value(&el).unwrap_or_default();
        let _ = self.c.execute("arguments[0].scrollIntoView({ block: 'nearest' })", vec![arg]).await;
        let r = el.rectangle().await.unwrap_or_else(|e| panic!("rect of {css}: {e}"));
        let (x, y) = ((from.0 - 0.5) * r.2, (from.1 - 0.5) * r.3);
        let mut m = MouseActions::new("mouse".into())
            .then(PointerAction::MoveToElement { element: el, duration: None, x: x.round(), y: y.round() })
            .then(PointerAction::Down { button: MOUSE_BUTTON_LEFT });
        for _ in 0..8 {
            m = m.then(PointerAction::MoveBy {
                duration: Some(Duration::from_millis(20)),
                x: (by.0 / 8.0).round(),
                y: (by.1 / 8.0).round(),
            });
            // A slow hand holds still between moves (no events at all: a timer in the app can fire).
            if pause > Duration::from_millis(20) {
                m = m.then(PointerAction::Pause { duration: pause });
            }
        }
        m = m.then(PointerAction::Up { button: MOUSE_BUTTON_LEFT });
        self.c.perform_actions(m).await.unwrap_or_else(|e| panic!("drag {css}: {e:?}"));
        let _ = self.c.release_actions().await;
    }

    /// Move the pointer over `(fx, fy)` of the element.
    pub async fn hover(&self, css: &str, at: (f64, f64)) {
        let el = self.find(css).await;
        let r = el.rectangle().await.unwrap_or_else(|e| panic!("rect of {css}: {e}"));
        let (x, y) = ((at.0 - 0.5) * r.2, (at.1 - 0.5) * r.3);
        let m = MouseActions::new("mouse".into()).then(PointerAction::MoveToElement {
            element: el,
            duration: None,
            x: x.round(),
            y: y.round(),
        });
        self.c.perform_actions(m).await.unwrap_or_else(|e| panic!("hover {css}: {e:?}"));
    }

    /// A key to whatever has focus.
    pub async fn press(&self, k: &Key) {
        let mods = modifiers(k);
        let mut a = KeyActions::new("keyboard".into());
        for m in &mods {
            a = a.then(KeyAction::Down { value: *m });
        }
        let ch = key_char(k);
        a = a.then(KeyAction::Down { value: ch }).then(KeyAction::Up { value: ch });
        for m in mods.iter().rev() {
            a = a.then(KeyAction::Up { value: *m });
        }
        self.c.perform_actions(a).await.unwrap_or_else(|e| panic!("press {k:?}: {e:?}"));
        let _ = self.c.release_actions().await;
    }

    /// Focus the element, then a real key press (as on macOS: WebKitWebDriver refuses send-keys to elements
    /// WebKit doesn't count as keyboard-focusable, such as buttons).
    pub async fn press_on(&self, css: &str, k: &Key) {
        let ok = self
            .js(&format!("const e = document.querySelector({}); if (!e) return 'missing'; e.focus(); return document.activeElement === e || ['not focused', e.outerHTML.slice(0, 160), document.activeElement?.outerHTML.slice(0, 160)]", json!(css)))
            .await;
        assert_eq!(ok, json!(true), "focus {css}");
        self.press(k).await;
    }

    pub async fn close(&self) {
        let _ = self.c.clone().close().await;
    }
}

fn modifiers(k: &Key) -> Vec<char> {
    let mut v = vec![];
    if k.ctrl {
        v.push(K::Control.into());
    }
    if k.shift {
        v.push(K::Shift.into());
    }
    if k.alt {
        v.push(K::Alt.into());
    }
    if k.meta {
        v.push(K::Meta.into());
    }
    v
}

fn key_char(k: &Key) -> char {
    if k.is_char() {
        return k.key.chars().next().unwrap();
    }
    let named = match k.key.as_str() {
        "Escape" => K::Escape,
        "Enter" => K::Enter,
        "Tab" => K::Tab,
        "Backspace" => K::Backspace,
        "Delete" => K::Delete,
        "ArrowLeft" => K::Left,
        "ArrowRight" => K::Right,
        "ArrowUp" => K::Up,
        "ArrowDown" => K::Down,
        "Home" => K::Home,
        "End" => K::End,
        "PageUp" => K::PageUp,
        "PageDown" => K::PageDown,
        "F1" => K::F1,
        "F2" => K::F2,
        "F3" => K::F3,
        "F4" => K::F4,
        "F5" => K::F5,
        "F6" => K::F6,
        "F7" => K::F7,
        "F8" => K::F8,
        "F9" => K::F9,
        "F10" => K::F10,
        "F11" => K::F11,
        "F12" => K::F12,
        other => panic!("no WebDriver key for {other:?}"),
    };
    named.into()
}
