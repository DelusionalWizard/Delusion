//! Editable controls backed by the same bindings file as the game.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

pub const PAGES: &[&str] = &["Movement", "Combat", "Interface", "Mouse", "Driving"];

pub const MOVEMENT: &[(&str, &str)] = &[
    ("MoveUp", "Move forward"),
    ("MoveDown", "Move backward"),
    ("MoveLeft", "Move left"),
    ("MoveRight", "Move right"),
    ("Sprint", "Sprint"),
    ("LS", "Left stick click"),
    ("X", "Jump / vault"),
    ("Y", "Enter / exit vehicle"),
];
pub const COMBAT: &[(&str, &str)] = &[
    ("LT", "Aim"),
    ("RT", "Fire"),
    ("B", "Reload / cancel"),
    ("LB", "Left shoulder / weapon wheel"),
    ("RB", "Right shoulder / cover"),
    ("RS", "Right stick click"),
    ("View", "View / camera"),
];
pub const INTERFACE: &[(&str, &str)] = &[
    ("Menu", "Pause menu"),
    ("A", "Confirm"),
    ("DpadUp", "Directional up"),
    ("DpadDown", "Directional down"),
    ("DpadLeft", "Directional left"),
    ("DpadRight", "Directional right"),
];
pub const LOOK_KEYS: &[(&str, &str)] = &[
    ("LookUp", "Look up (keyboard)"),
    ("LookDown", "Look down (keyboard)"),
    ("LookLeft", "Look left (keyboard)"),
    ("LookRight", "Look right (keyboard)"),
];
pub const MOUSE: &[(&str, &str)] = &[
    ("NativeAim", "Raw mouse camera"),
    ("AimSensitivity", "Look sensitivity"),
    ("AimMultiplier", "Aim sensitivity multiplier"),
    ("VerticalSensitivity", "Vertical sensitivity multiplier"),
    ("InvertY", "Invert mouse Y"),
    ("MenuMouse", "Mouse in menus"),
    ("SprintMode", "Sprint behaviour"),
];
pub const DRIVING: &[(&str, &str)] = &[
    ("DriveAccelerate", "Accelerate"),
    ("DriveBrake", "Brake / reverse"),
    ("DriveLeft", "Steer left"),
    ("DriveRight", "Steer right"),
    ("DriveHandbrake", "Handbrake"),
    ("DriveFire", "Fire from vehicle"),
];

const DEFAULTS: &str = include_str!("../../package/bindings.ini");

#[derive(Default)]
pub struct Page {
    pub section: usize,
    pub capture: Option<(&'static str, usize)>,
    values: BTreeMap<String, String>,
    edits: BTreeMap<&'static str, String>,
}

fn entries(text: &str) -> BTreeMap<String, String> {
    let mut values = BTreeMap::<String, String>::new();
    for line in text.lines() {
        let content = line.split('#').next().unwrap_or_default();
        let Some((key, value)) = content.split_once('=') else { continue };
        let key = key.trim().trim_start_matches('\u{feff}').to_ascii_lowercase();
        let value = value.trim();
        // The runtime aggregates repeated binding definitions. Scalar
        // settings use their last value, matching the runtime parser.
        if MOUSE.iter().any(|(k, _)| k.eq_ignore_ascii_case(&key)) || matches!(key.as_str(), "sensitivity" | "keyboarddriving") {
            values.insert(key, value.to_owned());
        } else if let Some(prior) = values.get_mut(&key) {
            if !prior.is_empty() && !value.is_empty() {
                prior.push_str(", ");
            }
            prior.push_str(value);
        } else {
            values.insert(key, value.to_owned());
        }
    }
    values
}

impl Page {
    pub fn load(file: &Path) -> Self {
        let source = std::fs::read_to_string(file).unwrap_or_else(|_| DEFAULTS.to_owned());
        let mut values = entries(&source);
        let mut defaults = entries(DEFAULTS);
        for (id, _) in DRIVING {
            let key = id.to_ascii_lowercase();
            if let Some(value) = defaults.remove(&key) {
                values.entry(key).or_insert(value);
            }
        }
        Self { values, ..Self::default() }
    }

    pub fn dirty(&self) -> bool {
        !self.edits.is_empty()
    }

    fn value(&self, id: &str) -> &str {
        self.edits.get(id).or_else(|| self.values.get(&id.to_ascii_lowercase())).map_or("", String::as_str)
    }

    fn set(&mut self, id: &'static str, value: String) {
        if self.values.get(&id.to_ascii_lowercase()).map_or("", String::as_str) == value {
            self.edits.remove(id);
        } else {
            self.edits.insert(id, value);
        }
    }

    pub fn key_label(&self, id: &str, slot: usize) -> String {
        self.value(id).split(',').map(str::trim).nth(slot).filter(|s| !s.is_empty())
            .map(display_key).unwrap_or_else(|| "Unbound".into())
    }

    /// ESC cancels, Delete clears, and Enter/mouse/wheel can be bound.
    pub fn record_key(&mut self, vk: u16) -> Option<&'static str> {
        let (id, slot) = self.capture?;
        if matches!(vk, 0x78 | 0x79) {
            return Some("F9 and F10 are reserved by the game overlay.");
        }
        self.capture = None;
        if vk == 0x1b {
            return None;
        }
        let value = (vk != 0x2e).then(|| key_token(vk));
        let mut keys: Vec<Option<String>> = self.value(id).split(',').map(str::trim)
            .map(|k| (!k.is_empty()).then(|| k.to_owned())).collect();
        keys.resize(keys.len().max(2), None);
        let conflict = value.as_ref().is_some_and(|new| {
            let same_context = |(other, _): &(&str, &str)| {
                *other != id && self.value(other).split(',').any(|old| same_key(old.trim(), new))
            };
            if id.starts_with("Drive") {
                DRIVING.iter().any(same_context)
            } else {
                MOVEMENT.iter().chain(COMBAT).chain(INTERFACE).chain(LOOK_KEYS).any(same_context)
            }
        });
        if let Some(new) = &value {
            for (i, key) in keys.iter_mut().enumerate() {
                if i != slot && key.as_ref().is_some_and(|k| same_key(k, new)) {
                    *key = None;
                }
            }
        }
        keys[slot] = value;
        while keys.last() == Some(&None) { keys.pop(); }
        self.set(id, keys.into_iter().map(Option::unwrap_or_default).collect::<Vec<_>>().join(", "));
        conflict.then_some("This input is also bound to another action.")
    }

    pub fn setting_label(&self, id: &str) -> String {
        match id {
            "NativeAim" | "MenuMouse" => if self.flag(id, true) { "On" } else { "Off" }.into(),
            "InvertY" | "KeyboardDriving" => if self.flag(id, false) { "On" } else { "Off" }.into(),
            "AimSensitivity" => format!("{:.5}", self.number(id, 0.0015)),
            "AimMultiplier" | "VerticalSensitivity" => format!("{:.2}Ã—", self.number(id, 1.0)),
            "SprintMode" => match self.value(id).to_ascii_lowercase().as_str() {
                "hold" | "holdls" => "Hold stick click",
                "tap" | "tapa" => "Repeated tap",
                "holda" => "Hold action button",
                _ => "Click once",
            }.into(),
            _ => String::new(),
        }
    }

    fn number(&self, id: &str, default: f32) -> f32 {
        self.value(id).parse::<f32>().ok().filter(|v| v.is_finite()).unwrap_or(default)
    }

    fn flag(&self, id: &str, default: bool) -> bool {
        match self.value(id).to_ascii_lowercase().as_str() {
            "1" | "on" | "true" | "yes" => true,
            "0" | "off" | "false" | "no" => false,
            _ => default,
        }
    }

    pub fn adjust(&mut self, id: &'static str, step: i32) {
        let value = match id {
            "NativeAim" | "MenuMouse" | "InvertY" | "KeyboardDriving" => {
                u8::from(!self.flag(id, matches!(id, "NativeAim" | "MenuMouse"))).to_string()
            }
            "AimSensitivity" => format!("{:.5}", (self.number(id, 0.0015) + step as f32 * 0.0001).clamp(0.00005, 0.05)),
            "AimMultiplier" | "VerticalSensitivity" => format!("{:.2}", (self.number(id, 1.0) + step as f32 * 0.05).clamp(0.1, 4.0)),
            "SprintMode" => {
                let modes = ["click", "hold", "tap", "holda"];
                let current = match self.value(id).to_ascii_lowercase().as_str() {
                    "hold" | "holdls" => 1,
                    "tap" | "tapa" => 2,
                    "holda" => 3,
                    _ => 0,
                };
                modes[(current + step).rem_euclid(modes.len() as i32) as usize].to_owned()
            }
            _ => return,
        };
        self.set(id, value);
    }

    pub fn restore_defaults(&mut self) {
        let defaults = entries(DEFAULTS);
        for (id, _) in MOVEMENT.iter().chain(COMBAT).chain(INTERFACE).chain(LOOK_KEYS).chain(MOUSE).chain(DRIVING).chain(&[("KeyboardDriving", "")]) {
            let value = defaults.get(&id.to_ascii_lowercase()).cloned().unwrap_or_default();
            self.set(id, value);
        }
    }

    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        let text = match std::fs::read_to_string(path) {
            Ok(src) => src,
            Err(e) if e.kind() == io::ErrorKind::NotFound => DEFAULTS.to_owned(),
            Err(e) => return Err(e),
        };
        let text = update_text(&text, &self.edits);
        let tmp = path.with_extension("controls.tmp");
        std::fs::write(&tmp, &text)?;
        std::fs::rename(&tmp, path)?;
        let section = self.section;
        *self = Self::load(path);
        self.section = section;
        Ok(())
    }
}

fn update_text(text: &str, edits: &BTreeMap<&'static str, String>) -> String {
    let mut pending = edits.clone();
    let mut out = Vec::new();
    for line in text.lines() {
        let (raw, comment) = line.split_once('#').map_or((line, None), |(a, b)| (a, Some(b)));
        let id = raw.split_once('=').map(|(k, _)| k.trim().trim_start_matches('\u{feff}'));
        let Some(key) = edits.keys().find(|&&k| id.is_some_and(|id| id.eq_ignore_ascii_case(k))) else {
            out.push(line.to_owned());
            continue;
        };
        if let Some(value) = pending.remove(key) {
            let mut line = format!("{key} = {value}");
            if let Some(comment) = comment {
                line.push_str(" #");
                line.push_str(comment);
            }
            out.push(line);
        } else if let Some(comment) = comment {
            out.push(format!("#{comment}"));
        }
    }
    out.extend(pending.into_iter().map(|(key, value)| format!("{key} = {value}")));
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    out.join(nl) + nl
}

fn key_token(vk: u16) -> String {
    match vk {
        0x01 => "Mouse1", 0x02 => "Mouse2", 0x04 => "Mouse3", 0x05 => "Mouse4", 0x06 => "Mouse5",
        0x08 => "Backspace", 0x09 => "Tab", 0x0D => "Enter", 0x0E => "WheelUp", 0x0F => "WheelDown",
        0x10 => "Shift", 0x11 => "Ctrl", 0x12 => "Alt", 0x1B => "Esc", 0x20 => "Space",
        0x25 => "Left", 0x26 => "Up", 0x27 => "Right", 0x28 => "Down",
        0x30..=0x39 | 0x41..=0x5A => return char::from(vk as u8).to_string(),
        _ => return format!("0x{vk:02X}"),
    }.into()
}

fn same_key(a: &str, b: &str) -> bool {
    let normal = |v: &str| v.strip_prefix("0x").or_else(|| v.strip_prefix("0X"))
        .and_then(|s| u16::from_str_radix(s, 16).ok()).map_or_else(|| v.to_owned(), key_token);
    normal(a).eq_ignore_ascii_case(&normal(b))
}

fn display_key(key: &str) -> String {
    let Some(vk) = key.strip_prefix("0x").or_else(|| key.strip_prefix("0X")).and_then(|s| u16::from_str_radix(s, 16).ok()) else {
        return key.to_owned();
    };
    match vk {
        0x60..=0x69 => format!("Numpad {}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x6f),
        0xA0 => "Left Shift".into(),
        0xA1 => "Right Shift".into(),
        0xA2 => "Left Ctrl".into(),
        0xA3 => "Right Ctrl".into(),
        0xA4 => "Left Alt".into(),
        0xA5 => "Right Alt".into(),
        _ => key_token(vk),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_a_slot_preserves_other_bindings_and_comments() {
        let text = "moveUP = W, Up # movement\nmoveup = 0x65 # spare\nRT = Mouse1\n";
        let mut page = Page { values: entries(text), ..Page::default() };
        page.capture = Some(("MoveUp", 1));
        page.record_key(b'I'.into());
        assert_eq!(page.key_label("MoveUp", 1), "I");
        let changed = update_text(text, &page.edits);
        assert!(changed.contains("MoveUp = W, I, 0x65 # movement"));
        assert!(changed.contains("# spare\nRT = Mouse1"));
    }

    #[test]
    fn records_wheel_and_clears_a_binding() {
        let mut page = Page::default();
        page.capture = Some(("RB", 0));
        page.record_key(0x0e);
        assert_eq!(page.key_label("RB", 0), "WheelUp");
        page.capture = Some(("RB", 0));
        page.record_key(0x2e);
        assert_eq!(page.key_label("RB", 0), "Unbound");
        assert!(!page.dirty());
        page.capture = Some(("RB", 1));
        page.record_key(b'K'.into());
        let mut reopened = Page { values: entries(&update_text("", &page.edits)), ..Page::default() };
        assert_eq!(reopened.key_label("RB", 0), "Unbound");
        assert_eq!(reopened.key_label("RB", 1), "K");
        reopened.capture = Some(("RB", 0));
        reopened.record_key(b'J'.into());
        assert_eq!(reopened.key_label("RB", 0), "J");
        assert_eq!(reopened.key_label("RB", 1), "K");
    }
}
