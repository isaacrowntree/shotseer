//! Key specs for [`crate::Session::press`]: `"p"`, `"Shift+p"`, `"Mod+z"`, `"Escape"`, `"ArrowRight"`, `"\\"`.
//!
//! `Mod` is Ctrl on Windows and Linux and ⌘ on macOS (what `mod: true` means in `app/frontend/src/lib/keys.ts`),
//! so one step reads the same on every platform. Key names are the DOM's `KeyboardEvent.key` values.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// A DOM key name (`"Escape"`, `"ArrowRight"`, `"F6"`, `"Enter"`) or one character (`"p"`, `"\\"`, `"5"`).
    pub key: String,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// ⌘ on macOS, the Windows key elsewhere.
    pub meta: bool,
}

impl Key {
    pub fn parse(spec: &str) -> Key {
        let mut k = Key { key: String::new(), ctrl: false, shift: false, alt: false, meta: false };
        // The last part is the key itself, even when it is "+" ("Mod++").
        let (mods, key) = match spec.rfind('+') {
            Some(i) if i + 1 < spec.len() => (&spec[..i], &spec[i + 1..]),
            Some(i) if i > 0 => (&spec[..i - 1], "+"),
            _ => ("", spec),
        };
        for m in mods.split('+').filter(|m| !m.is_empty()) {
            match m.to_ascii_lowercase().as_str() {
                "mod" => {
                    if cfg!(target_os = "macos") {
                        k.meta = true
                    } else {
                        k.ctrl = true
                    }
                }
                "ctrl" | "control" => k.ctrl = true,
                "shift" => k.shift = true,
                "alt" | "option" => k.alt = true,
                "cmd" | "meta" => k.meta = true,
                other => panic!("unknown modifier {other:?} in key spec {spec:?}"),
            }
        }
        k.key = match key {
            "Space" | "space" => " ".into(),
            "Esc" => "Escape".into(),
            "Return" => "Enter".into(),
            k => k.into(),
        };
        k
    }

    pub fn is_char(&self) -> bool {
        self.key.chars().count() == 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_specs() {
        let k = Key::parse("Mod+z");
        assert_eq!(k.key, "z");
        assert_eq!(k.meta, cfg!(target_os = "macos"));
        assert_eq!(k.ctrl, !cfg!(target_os = "macos"));
        assert_eq!(Key::parse("Mod++").key, "+");
        assert_eq!(Key::parse("\\").key, "\\");
        let k = Key::parse("Shift+Alt+ArrowLeft");
        assert!(k.shift && k.alt && !k.ctrl && k.key == "ArrowLeft");
        assert_eq!(Key::parse("Space").key, " ");
    }
}
