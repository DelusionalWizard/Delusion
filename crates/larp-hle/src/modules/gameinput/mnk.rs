//! Mouse and keyboard as a pad, from `bindings.ini` (`LARP_MNK_BINDINGS`,
//! the file's path; unset or a file that does not read: off). Ported from
//! Darner's `mnk.rs` (v2026.12.04.01): keys and mouse buttons press the
//! pad's buttons, triggers and left stick as the file binds them; the
//! mouse's motion is the right stick (the cursor kept at the window's
//! centre and hidden while the game window has the focus); each wheel notch
//! is a short press of `WheelUp` or `WheelDown`.
//!
//! Keys are read from the keyboard state the poll already has, so the F10
//! menu, which takes the keys while open, takes these too; the mouse's look
//! rests while it is open.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

use super::menumouse::UiMode;
use super::{
    A, B, DOWN, KeyState, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PadState, RIGHT, RIGHT_SHOULDER, RIGHT_STICK, UP,
    VIEW, X, Y,
};

/// The settings menu (F10) takes the input: the mouse rests and the cursor
/// is left free. Set by the poll (`menu_input`).
pub(super) static MENU_OPEN: AtomicBool = AtomicBool::new(false);

pub(crate) fn menu_open() -> bool { MENU_OPEN.load(Relaxed) }
static CAPTURE: AtomicBool = AtomicBool::new(false);
static CAPTURED_KEY: AtomicU8 = AtomicU8::new(0);

pub(crate) fn capture(on: bool) {
    CAPTURED_KEY.store(0, Relaxed);
    CAPTURE.store(on, Relaxed);
}

pub(crate) fn captured_key() -> Option<u8> {
    let vk = CAPTURED_KEY.swap(0, Relaxed);
    (vk != 0).then_some(vk)
}

/// Whether `vk` names a mouse button (`Mouse1`..`Mouse5` are the virtual
/// keys 1, 2, 4, 5 and 6).
fn is_mouse_button(vk: u8) -> bool {
    matches!(vk, 1..=6)
}

/// The mouse buttons the window's message loop has seen down, a bit per
/// virtual key: a press the 8 ms poll races with is still seen, and a
/// release is the real button-up.
static LATCHED: AtomicU32 = AtomicU32::new(0);

fn latched(vk: u8) -> bool {
    LATCHED.load(Relaxed) & (1 << vk) != 0
}

/// Forgets every button: the focus is gone, so no button-up is coming.
pub(crate) fn forget_buttons() {
    LATCHED.store(0, Relaxed);
    if crate::native_actions::installed() {
        crate::native_actions::clear_wheel();
    }
}

/// A mouse message from the window's loop. Returns whether it was a button's.
pub(crate) fn note_button(message: u32, wparam: usize) -> bool {
    let (vk, held) = match message {
        wm::WM_LBUTTONDOWN => (1u8, true),
        wm::WM_LBUTTONUP => (1u8, false),
        wm::WM_RBUTTONDOWN => (2, true),
        wm::WM_RBUTTONUP => (2, false),
        wm::WM_MBUTTONDOWN => (4, true),
        wm::WM_MBUTTONUP => (4, false),
        // The high word of `wparam`: XBUTTON1 is Mouse4, XBUTTON2 Mouse5.
        wm::WM_XBUTTONDOWN | wm::WM_XBUTTONUP => {
            let which = ((wparam >> 16) & 0xffff) as u16;
            (if which == 2 { 6 } else { 5 }, message == wm::WM_XBUTTONDOWN)
        }
        _ => return false,
    };
    if held {
        super::note_keyboard_mouse();
        if CAPTURE.load(Relaxed) {
            CAPTURED_KEY.store(vk, Relaxed);
        }
        LATCHED.fetch_or(1 << vk, Relaxed);
    } else {
        LATCHED.fetch_and(!(1 << vk), Relaxed);
    }
    true
}

const BUTTONS: &[(&str, u32)] = &[
    ("A", A),
    ("B", B),
    ("X", X),
    ("Y", Y),
    ("LB", LEFT_SHOULDER),
    ("RB", RIGHT_SHOULDER),
    ("LS", LEFT_STICK),
    ("RS", RIGHT_STICK),
    ("Menu", MENU),
    ("View", VIEW),
    ("DpadUp", UP),
    ("DpadDown", DOWN),
    ("DpadLeft", LEFT),
    ("DpadRight", RIGHT),
];
/// The triggers, the left stick's four ways and the right stick's (look,
/// beside the mouse).
const AXES: [&str; 10] =
    ["LT", "RT", "MoveLeft", "MoveRight", "MoveDown", "MoveUp", "LookLeft", "LookRight", "LookDown", "LookUp"];
const DRIVE_KEYS: [&str; 6] = ["DriveAccelerate", "DriveBrake", "DriveLeft", "DriveRight", "DriveHandbrake", "DriveFire"];
const DRIVE_DEFAULTS: [u8; 6] = [b'W', b'S', b'A', b'D', 32, 1];

/// The wheel as two pseudo virtual keys (0x0E and 0x0F are unassigned).
const WHEEL_UP: u8 = 0x0E;
const WHEEL_DOWN: u8 = 0x0F;
/// One notch, as `WM_MOUSEWHEEL` counts.
const WHEEL_DELTA: i32 = 120;
/// A notch presses its key this long, then lets go this long.
const WHEEL_PULSE_MS: u64 = 70;
const WHEEL_GAP_MS: u64 = 40;
/// Notches waiting, at most.
const WHEEL_QUEUE_MAX: usize = 16;

/// Wheel deltas as presses: each whole notch one short press, one after
/// another.
#[derive(Default)]
struct Wheel {
    /// Delta short of a whole notch.
    rest: i32,
    queue: VecDeque<u8>,
    /// The key being pressed, and until when (ms).
    now: Option<(u8, u64)>,
    /// No new press before this (ms).
    free_at: u64,
}

impl Wheel {
    /// A delta (positive: up); a turn the other way drops what was left.
    fn scroll(&mut self, delta: i32) {
        if delta != 0 && self.rest != 0 && (delta < 0) != (self.rest < 0) {
            self.rest = 0;
        }
        self.rest = self.rest.saturating_add(delta);
        let key = if self.rest > 0 { WHEEL_UP } else { WHEEL_DOWN };
        let n = (self.rest / WHEEL_DELTA).unsigned_abs() as usize;
        self.rest %= WHEEL_DELTA;
        for _ in 0..n {
            if self.queue.len() < WHEEL_QUEUE_MAX {
                self.queue.push_back(key);
            }
        }
    }

    /// The pseudo key pressed at `ms`, if any.
    fn poll(&mut self, ms: u64) -> Option<u8> {
        if let Some((key, until)) = self.now {
            if ms < until {
                return Some(key);
            }
            self.now = None;
            self.free_at = until + WHEEL_GAP_MS;
        }
        if ms >= self.free_at
            && let Some(key) = self.queue.pop_front()
        {
            self.now = Some((key, ms + WHEEL_PULSE_MS));
            return Some(key);
        }
        None
    }
}

fn wheel() -> MutexGuard<'static, Wheel> {
    static WHEEL: OnceLock<Mutex<Wheel>> = OnceLock::new();
    WHEEL.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// A `WM_MOUSEWHEEL` delta from the window procedure: counted while mouse
/// and keyboard is on, the window has the focus and F10 is closed.
pub(crate) fn wheel_scroll(hwnd: HWND, delta: i32) {
    if CAPTURE.load(Relaxed) && MENU_OPEN.load(Relaxed) && delta != 0 {
        CAPTURED_KEY.store(if delta > 0 { WHEEL_UP } else { WHEEL_DOWN }, Relaxed);
        return;
    }
    if enabled() && !MENU_OPEN.load(Relaxed) && unsafe { wm::GetForegroundWindow() } == hwnd {
        if crate::native_actions::installed() && native_action_settings().is_some_and(|b| b.enabled && b.wheel_weapon_switch)
            && crate::mouselook::ui_mode() == UiMode::None
        {
            crate::native_actions::note_wheel(delta);
            return;
        }
        wheel().scroll(delta);
    }
}

/// The native look's settings (`crate::mouselook`): `NativeAim` (1, or 0
/// for the right stick only), `AimSensitivity` (radians per mouse count,
/// unset: 0.0015), `InvertY` (0 or 1) and `MenuMouse` (1, or 0 for the
/// pad's way on menus and the map).
#[derive(Clone, Copy, Debug)]
pub(crate) struct AimSettings {
    pub native: bool,
    pub sensitivity: Option<f32>,
    pub aim_scale: f32,
    pub vertical_scale: f32,
    pub invert_y: bool,
    pub menus: bool,
}

impl Default for AimSettings {
    fn default() -> Self {
        Self { native: true, sensitivity: None, aim_scale: 1.0, vertical_scale: 1.0, invert_y: false, menus: true }
    }
}

/// The native look's settings; `None` while mouse and keyboard is off.
pub(crate) fn aim_settings() -> Option<AimSettings> {
    config().map(|b| b.aim)
}

fn flag(input: &str) -> Option<bool> {
    match input.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

struct Bindings {
    buttons: Vec<(u8, u32)>,
    axes: [Vec<u8>; 10],
    sensitivity: f32,
    /// Keys that sprint: the left stick clicked as the player starts moving with one held.
    sprint: Vec<u8>,
    sprint_mode: SprintMode,
    aim: AimSettings,
    keyboard_driving: bool,
    drive: [Vec<u8>; 6],
    native: Arc<NativeActionSettings>,
}

#[derive(Clone)]
pub(crate) struct NativeActionSettings {
    pub enabled: bool,
    pub wheel_weapon_switch: bool,
    pub headlights: Vec<u8>,
    pub quick_throw: Vec<u8>,
    pub switch_shoulder: Vec<u8>,
    pub dive: Vec<u8>,
    pub vehicle_aim: Vec<u8>,
}

impl Default for NativeActionSettings {
    fn default() -> Self {
        Self {
            enabled: false, wheel_weapon_switch: true, headlights: vec![b'H'], quick_throw: vec![b'G'],
            switch_shoulder: vec![b'X'], dive: vec![0x11], vehicle_aim: vec![2],
        }
    }
}

pub(crate) fn native_action_settings() -> Option<Arc<NativeActionSettings>> {
    config().map(|b| b.native.clone())
}

pub(crate) fn held_mouse_button(vk: u8) -> bool {
    is_mouse_button(vk) && (latched(vk) || unsafe { GetAsyncKeyState(i32::from(vk)) } < 0)
}

pub(crate) const CONTROL_ROWS: &[(&str, &str)] = &[
    ("MoveUp", "Move forward"), ("MoveDown", "Move backward"),
    ("MoveLeft", "Move left"), ("MoveRight", "Move right"),
    ("Sprint", "Sprint"), ("LT", "Aim"), ("RT", "Fire"),
    ("B", "Reload / cancel"), ("X", "Jump / vault"), ("Y", "Enter / exit vehicle"),
    ("LB", "Weapon wheel"), ("RB", "Right shoulder / cover"),
    ("A", "Confirm"), ("Menu", "Pause"), ("View", "View / camera"),
    ("LS", "Left stick click"), ("RS", "Right stick click"),
    ("DpadUp", "Directional up"), ("DpadDown", "Directional down"),
    ("DpadLeft", "Directional left"), ("DpadRight", "Directional right"),
    ("LookUp", "Look up (key)"), ("LookDown", "Look down (key)"),
    ("LookLeft", "Look left (key)"), ("LookRight", "Look right (key)"),
    ("DriveAccelerate", "Driving: throttle"), ("DriveBrake", "Driving: brake"),
    ("DriveLeft", "Driving: steer left"), ("DriveRight", "Driving: steer right"),
    ("DriveHandbrake", "Driving: handbrake"), ("DriveFire", "Driving: fire"),
    ("Headlights", "Native: headlights"), ("QuickThrow", "Native: quick throw"),
    ("SwitchShoulder", "Native: switch shoulder"), ("Dive", "Native: dive"),
    ("VehicleAim", "Native: vehicle aim"),
];

fn keys_of(b: &Bindings, id: &str) -> Vec<u8> {
    if let Some((_, bit)) = BUTTONS.iter().find(|&&(name, _)| name == id) {
        return b.buttons.iter().filter_map(|&(vk, button)| (button == *bit).then_some(vk)).collect();
    }
    if let Some(at) = AXES.iter().position(|&name| name == id) {
        return b.axes[at].clone();
    }
    if let Some(at) = DRIVE_KEYS.iter().position(|&name| name == id) {
        return b.drive[at].clone();
    }
    match id {
        "Sprint" => &b.sprint,
        "Headlights" => &b.native.headlights,
        "QuickThrow" => &b.native.quick_throw,
        "SwitchShoulder" => &b.native.switch_shoulder,
        "Dive" => &b.native.dive,
        "VehicleAim" => &b.native.vehicle_aim,
        _ => return Vec::new(),
    }.clone()
}

pub(crate) fn key_text(vk: u8) -> String {
    match vk {
        b'0'..=b'9' | b'A'..=b'Z' => char::from(vk).to_string(),
        1 => "Mouse1".into(), 2 => "Mouse2".into(), 4 => "Mouse3".into(), 5 => "Mouse4".into(), 6 => "Mouse5".into(),
        WHEEL_UP => "WheelUp".into(), WHEEL_DOWN => "WheelDown".into(),
        8 => "Backspace".into(), 9 => "Tab".into(), 13 => "Enter".into(), 16 => "Shift".into(),
        17 => "Ctrl".into(), 18 => "Alt".into(), 27 => "Esc".into(), 32 => "Space".into(),
        37 => "Left".into(), 38 => "Up".into(), 39 => "Right".into(), 40 => "Down".into(),
        _ => format!("0x{vk:02X}"),
    }
}

pub(crate) fn binding_label(id: &str, slot: usize) -> String {
    config().and_then(|b| keys_of(&b, id).get(slot).copied()).map_or_else(|| "Unbound".into(), key_text)
}

pub(super) fn publish_prompt_keys() {
    if let Some(b) = config() {
        update_prompt_keys(&b);
    }
}

fn update_prompt_keys(b: &Bindings) {
    use larp_core::pad::PadControl as P;
    let icons = [
        (P::A, "A"), (P::B, "B"), (P::X, "X"), (P::Y, "Y"),
        (P::LeftShoulder, "LB"), (P::RightShoulder, "RB"), (P::LeftStick, "LS"), (P::RightStick, "RS"),
        (P::Menu, "Menu"), (P::View, "View"),
        (P::Up, "DpadUp"), (P::Down, "DpadDown"), (P::Left, "DpadLeft"), (P::Right, "DpadRight"),
        (P::LeftTrigger, "LT"), (P::RightTrigger, "RT"),
        (P::LeftStickUp, "MoveUp"), (P::LeftStickDown, "MoveDown"),
        (P::LeftStickLeft, "MoveLeft"), (P::LeftStickRight, "MoveRight"),
    ];
    larp_game::prompts::use_bound_keys(icons.into_iter().map(|(icon,id)| (icon,keys_of(b,id))).collect());
}

pub(crate) fn toggle_native() -> Result<(), String> {
    if !crate::native_actions::installed() {
        return Err("Native actions are unavailable on this title build.".into());
    }
    edit_binding("NativeActions", |b| (u8::from(!b.native.enabled)).to_string())
}

pub(crate) fn rebind(id: &str, slot: usize, vk: Option<u8>) -> Result<(), String> {
    edit_binding(id, |b| {
        let mut keys: Vec<_> = keys_of(b, id).into_iter().map(Some).collect();
        keys.resize(keys.len().max(2), None);
        if let Some(vk) = vk {
            for key in &mut keys {
                if *key == Some(vk) { *key = None; }
            }
        }
        keys[slot] = vk;
        keys.into_iter().flatten().map(key_text).collect::<Vec<_>>().join(", ")
    })
}

fn edit_binding(id: &str, value: impl FnOnce(&Bindings) -> String) -> Result<(), String> {
    let mut store = config_store().write().unwrap_or_else(|e| e.into_inner());
    let path = std::env::var_os("LARP_MNK_BINDINGS").map(std::path::PathBuf::from)
        .ok_or("Keyboard bindings are unavailable in this session.")?;
    let raw = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let value = value(&parse(&raw)?);
    let newline = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut output = Vec::new();
    let mut replaced = false;
    for line in raw.lines() {
        let (data, note) = line.split_once('#').map_or((line, None), |(k, v)| (k, Some(v)));
        if data.split_once('=').is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case(id)) {
            let note = note.map_or_else(String::new, |note| format!(" #{note}"));
            if !replaced {
                output.push(format!("{id} = {value}{note}"));
                replaced = true;
            } else if !note.is_empty() {
                output.push(note);
            }
        } else {
            output.push(line.to_owned());
        }
    }
    if !replaced { output.push(format!("{id} = {value}")); }
    let output = output.join(newline) + newline;
    let updated = Arc::new(parse(&output)?);
    let temp = path.with_extension("larp-bindings.tmp");
    std::fs::write(&temp, output).and_then(|()| std::fs::rename(&temp, &path)).map_err(|e| e.to_string())?;
    update_prompt_keys(&updated);
    *store = Some(updated);
    Ok(())
}

fn key(name: &str) -> Option<u8> {
    let name = name.trim().to_ascii_uppercase();
    if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() {
        return Some(name.as_bytes()[0]);
    }
    if let Some(hex) = name.strip_prefix("0X") {
        return u8::from_str_radix(hex, 16).ok().filter(|v| *v > 0 && *v < 255);
    }
    Some(match name.as_str() {
        "MOUSE1" => 1,
        "MOUSE2" => 2,
        "MOUSE3" => 4,
        "MOUSE4" => 5,
        "MOUSE5" => 6,
        "WHEELUP" => WHEEL_UP,
        "WHEELDOWN" => WHEEL_DOWN,
        "BACKSPACE" => 8,
        "TAB" => 9,
        "ENTER" => 13,
        "SHIFT" => 16,
        "CTRL" => 17,
        "ALT" => 18,
        "ESC" => 27,
        "SPACE" => 32,
        "LEFT" => 37,
        "UP" => 38,
        "RIGHT" => 39,
        "DOWN" => 40,
        _ => return None,
    })
}

fn parse(file: &str) -> Result<Bindings, String> {
    let mut b = Bindings {
        buttons: Vec::new(), axes: Default::default(), sensitivity: 0.045, sprint: Vec::new(),
        sprint_mode: SprintMode::default(), aim: AimSettings::default(),
        keyboard_driving: false, drive: DRIVE_DEFAULTS.map(|key| vec![key]),
        native: Arc::default(),
    };
    for (i, line) in file.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let err = || format!("line {}: {}", i + 1, line);
        let (out, input) = line.split_once('=').ok_or_else(err)?;
        let out = out.trim();
        if out.eq_ignore_ascii_case("Sensitivity") {
            b.sensitivity =
                input.trim().parse::<f32>().ok().filter(|s| s.is_finite() && *s > 0.0).ok_or_else(err)?;
            continue;
        }
        if out.eq_ignore_ascii_case("AimSensitivity") {
            b.aim.sensitivity = Some(
                input.trim().parse::<f32>().ok().filter(|s| s.is_finite() && *s > 0.0).ok_or_else(err)?,
            );
            continue;
        }
        if out.eq_ignore_ascii_case("AimMultiplier") || out.eq_ignore_ascii_case("VerticalSensitivity") {
            let value = input.trim().parse::<f32>().ok().filter(|v| (0.1..=4.0).contains(v)).ok_or_else(err)?;
            if out.eq_ignore_ascii_case("AimMultiplier") {
                b.aim.aim_scale = value;
            } else {
                b.aim.vertical_scale = value;
            }
            continue;
        }
        if out.eq_ignore_ascii_case("NativeAim") {
            b.aim.native = flag(input).ok_or_else(err)?;
            continue;
        }
        if out.eq_ignore_ascii_case("MenuMouse") {
            b.aim.menus = flag(input).ok_or_else(err)?;
            continue;
        }
        if out.eq_ignore_ascii_case("KeyboardDriving") {
            b.keyboard_driving = flag(input).ok_or_else(err)?;
            continue;
        }
        if out.eq_ignore_ascii_case("NativeActions") {
            Arc::make_mut(&mut b.native).enabled = flag(input).ok_or_else(err)?;
            continue;
        }
        if out.eq_ignore_ascii_case("WheelWeaponSwitch") {
            Arc::make_mut(&mut b.native).wheel_weapon_switch = flag(input).ok_or_else(err)?;
            continue;
        }
        if out.eq_ignore_ascii_case("SprintMode") {
            b.sprint_mode = SprintMode::parse(input).ok_or_else(err)?;
            continue;
        }
        if out.eq_ignore_ascii_case("InvertY") {
            b.aim.invert_y = flag(input).ok_or_else(err)?;
            continue;
        }
        let keys = if input.trim().is_empty() {
            Vec::new()
        } else {
            input.split(',').map(|k| key(k).ok_or_else(err)).collect::<Result<Vec<_>, _>>()?
        };
        let native_keys = match out.to_ascii_lowercase().as_str() {
            "headlights" => Some(&mut Arc::make_mut(&mut b.native).headlights),
            "quickthrow" => Some(&mut Arc::make_mut(&mut b.native).quick_throw),
            "switchshoulder" => Some(&mut Arc::make_mut(&mut b.native).switch_shoulder),
            "dive" => Some(&mut Arc::make_mut(&mut b.native).dive),
            "vehicleaim" => Some(&mut Arc::make_mut(&mut b.native).vehicle_aim),
            _ => None,
        };
        if let Some(action) = native_keys {
            *action = keys;
        } else if let Some(index) = DRIVE_KEYS.iter().position(|name| name.eq_ignore_ascii_case(out)) {
            b.drive[index] = keys;
        } else if out.eq_ignore_ascii_case("Sprint") {
            b.sprint.extend(keys);
        } else if let Some((_, bit)) = BUTTONS.iter().find(|(name, _)| name.eq_ignore_ascii_case(out)) {
            b.buttons.extend(keys.into_iter().map(|k| (k, *bit)));
        } else {
            let index = AXES.iter().position(|s| s.eq_ignore_ascii_case(out)).ok_or_else(err)?;
            b.axes[index].extend(keys);
        }
    }
    Ok(b)
}

/// The bindings, read once (`LARP_MNK_BINDINGS`); `None`: off.
fn config_store() -> &'static RwLock<Option<Arc<Bindings>>> {
    static CONFIG: OnceLock<RwLock<Option<Arc<Bindings>>>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let Some(file) = std::env::var_os("LARP_MNK_BINDINGS") else { return RwLock::new(None) };
            RwLock::new(
            match std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|s| parse(&s)) {
                Ok(b) => {
                    tracing::info!(
                        file = %std::path::Path::new(&file).display(),
                        buttons = b.buttons.len(),
                        sensitivity = b.sensitivity,
                        sprint = ?b.sprint_mode,
                        "mouse and keyboard: on, as bindings.ini binds them"
                    );
                    Some(Arc::new(b))
                }
                Err(e) => {
                    tracing::warn!("mouse and keyboard: off, bindings.ini does not read: {e}");
                    None
                }
            })
        })
}

fn config() -> Option<Arc<Bindings>> {
    config_store().read().unwrap_or_else(|e| e.into_inner()).clone()
}

pub(crate) fn enabled() -> bool {
    config().is_some()
}

/// The cursor is hidden: mouse and keyboard on, F10 closed, the cursor held
/// at the window's centre for the look.
pub(crate) fn hides_cursor() -> bool {
    enabled() && !MENU_OPEN.load(Relaxed) && (crate::mouselook::captured() || mouse().centered)
}

#[derive(Default)]
struct Mouse {
    window: usize,
    velocity: [f32; 2],
    stick: [f32; 2],
    last: Option<Instant>,
    last_motion: Option<Instant>,
    centered: bool,
}

fn mouse() -> MutexGuard<'static, Mouse> {
    static STATE: OnceLock<Mutex<Mouse>> = OnceLock::new();
    STATE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// The cursor's displacement from the client area's centre, and the cursor
/// put back there; `None` without the focus, or with the cursor outside
/// the client area before the look has it.
fn recenter(hwnd: HWND, centered: bool) -> Option<[i32; 2]> {
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let mut cursor = POINT { x: 0, y: 0 };
    // SAFETY: plain Win32 queries on a window of this process.
    unsafe {
        if wm::GetClientRect(hwnd, &mut rect) == 0 || rect.right <= 0 || rect.bottom <= 0 {
            return None;
        }
        let mut top_left = POINT { x: 0, y: 0 };
        let mut bottom_right = POINT { x: rect.right, y: rect.bottom };
        if windows_sys::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut top_left) == 0
            || windows_sys::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut bottom_right) == 0
            || wm::GetCursorPos(&mut cursor) == 0
            || wm::GetForegroundWindow() != hwnd
        {
            return None;
        }
        // Not pulled from the title bar or outside before the look has it.
        if !centered
            && (cursor.x < top_left.x || cursor.x >= bottom_right.x || cursor.y < top_left.y || cursor.y >= bottom_right.y)
        {
            return None;
        }
        let center = POINT {
            x: top_left.x + (bottom_right.x - top_left.x) / 2,
            y: top_left.y + (bottom_right.y - top_left.y) / 2,
        };
        let delta = [cursor.x - center.x, cursor.y - center.y];
        if delta != [0, 0] && wm::SetCursorPos(center.x, center.y) == 0 {
            return None;
        }
        Some(delta)
    }
}

impl Mouse {
    fn update_look(&mut self, delta: [i32; 2], now: Instant, elapsed: Duration, sensitivity: f32) {
        if delta != [0, 0] {
            self.last_motion = Some(now);
        }
        if self.last_motion.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(40)) {
            self.velocity = [0.0; 2];
            self.stick = [0.0; 2];
            return;
        }
        let seconds = elapsed.as_secs_f32().max(0.001);
        let weight = 1.0 - (-seconds / 0.020).exp();
        // Velocity filtered before it is limited: clamping bursts first
        // loses motion at low frame rates.
        for (v, d) in self.velocity.iter_mut().zip([delta[0] as f32, -(delta[1] as f32)]) {
            let target = d * sensitivity * 0.008 / seconds;
            *v += weight * (target - *v);
        }
        let length = self.velocity[0].hypot(self.velocity[1]);
        if length <= 0.001 {
            self.stick = [0.0; 2];
        } else {
            // Small movements past the controller's dead zone, direction kept.
            let gain = (0.24 + 0.76 * length.min(1.0)) / length;
            self.stick = self.velocity.map(|v| v * gain);
        }
    }
}

/// The pad mouse and keyboard make now, `keys` the keyboard's held keys as
/// the poll has them; `None` while off.
pub(super) fn sample(keys: &[KeyState]) -> Option<PadState> {
    let b = config()?;
    let mut m = mouse();
    // SAFETY: plain Win32 queries.
    let hwnd = unsafe { wm::GetForegroundWindow() };
    let mut pid = 0;
    unsafe { wm::GetWindowThreadProcessId(hwnd, &mut pid) };
    if MENU_OPEN.load(Relaxed) || hwnd.is_null() || pid != std::process::id() {
        crate::mouselook::set_aiming(false);
        crate::native_actions::publish_core([false; 4], [false; 6]);
        crate::mouselook::set_captured(hwnd, false);
        *m = Mouse::default();
        *wheel() = Wheel::default();
        return Some(PadState::default());
    }
    if m.window != hwnd as usize {
        *m = Mouse { window: hwnd as usize, ..Default::default() };
    }
    // The title's look takes the mouse 1:1 in the world; on its menus the
    // cursor is free, and on the weapon wheel the mouse is the stick.
    let native = crate::mouselook::installed() && crate::mouselook::menu_or_paused().is_none();
    crate::mouselook::set_captured(hwnd, native);
    let native = native && !crate::mouselook::radial_wheel_active() && !crate::native_actions::minigame_right_stick_active();
    let now = Instant::now();
    let elapsed = m.last.map_or(Duration::from_millis(8), |last| now.duration_since(last));
    if native {
        m.velocity = [0.0; 2];
        m.stick = [0.0; 2];
        m.centered = false;
        m.last = Some(now);
    } else if crate::mouselook::installed() && !crate::mouselook::captured() {
        // A menu: the cursor is the title's and the player's, not the look's.
        *m = Mouse { window: hwnd as usize, ..Default::default() };
    } else if elapsed >= Duration::from_millis(8) {
        let displacement = recenter(hwnd, m.centered);
        let delta = if m.centered { displacement.unwrap_or_default() } else { [0, 0] };
        m.centered = displacement.is_some();
        m.update_look(delta, now, elapsed, b.sensitivity);
        m.last = Some(now);
    }
    // The mouse buttons held now, a bit per virtual key.
    // SAFETY: plain Win32 queries.
    let physical = [1u8, 2, 4, 5, 6]
        .into_iter()
        .filter(|vk| unsafe { GetAsyncKeyState((*vk).into()) } < 0)
        .fold(0u32, |v, vk| v | 1 << vk);
    // On the title's menus and map the mouse is theirs (`menumouse`): its
    // buttons and wheel are not the bindings'. Back in the world, a button
    // still held from a menu's click does nothing until let go.
    let ui = crate::mouselook::ui_mode();
    let was_ui = UI_WAS_ON.swap(ui != UiMode::None, Relaxed);
    if ui != UiMode::None && !was_ui {
        forget_buttons();
        *wheel() = Wheel::default();
    } else if ui == UiMode::None && was_ui {
        SWALLOWED.store(physical, Relaxed);
        forget_buttons();
    }
    let swallowed = SWALLOWED.fetch_and(physical, Relaxed) & physical;
    let ui_pad = super::menumouse::pad(ui, physical);
    static START: OnceLock<Instant> = OnceLock::new();
    let ms = now.duration_since(*START.get_or_init(|| now)).as_millis() as u64;
    let wheel_key = wheel().poll(ms);
    let held = |vk: u8| match vk {
        _ if ui != UiMode::None && (is_mouse_button(vk) || vk == WHEEL_UP || vk == WHEEL_DOWN) => false,
        WHEEL_UP | WHEEL_DOWN => wheel_key == Some(vk),
        _ if is_mouse_button(vk) => swallowed & (1 << vk) == 0 && (latched(vk) || physical & (1 << vk) != 0),
        _ => key_held(keys, vk),
    };
    let axes = b.axes.each_ref().map(|keys| u8::from(keys.iter().copied().any(held)) as f32);
    let driving = b.keyboard_driving && ui == UiMode::None && native && crate::keyboard_driving::is_driver();
    crate::mouselook::set_aiming(ui == UiMode::None && !driving && axes[0] > 0.0);
    let moving = axes[2..6].iter().any(|a| *a != 0.0);
    let sprint_wanted = ui == UiMode::None && !driving && moving && b.sprint.iter().copied().any(held);
    let buttons = b.buttons.iter().filter(|(vk, _)| held(*vk)).fold(ui_pad.buttons, |v, (_, bit)| v | bit);
    let core_context = b.native.enabled && crate::native_actions::installed()
        && ui == UiMode::None && !crate::mouselook::radial_wheel_active()
        && crate::mouselook::menu_or_paused().is_none()
        && !crate::keyboard_driving::in_vehicle()
        && !crate::native_actions::minigame_right_stick_active();
    let routed = if core_context {
        crate::native_actions::publish_core(
            [axes[5] > 0.0, axes[4] > 0.0, axes[2] > 0.0, axes[3] > 0.0],
            [sprint_wanted, buttons & X != 0, axes[0] > 0.0, axes[1] > 0.0, buttons & B != 0, buttons & RIGHT_SHOULDER != 0],
        );
        crate::native_actions::core_routing()
    } else {
        crate::native_actions::publish_core([false; 4], [false; 6]);
        0
    };
    use crate::native_actions::{AIM, COVER, FIRE, JUMP, RELOAD, SPRINT, routes_movement};
    let takes = |slot: usize| routed & (1 << slot) != 0;
    let mute = [
        (JUMP, X), (RELOAD, B), (COVER, RIGHT_SHOULDER),
    ].into_iter().filter(|&(slot, _)| takes(slot)).fold(0, |bits, (_, button)| bits | button);
    let sprint_buttons = lock_sprint().step(sprint_wanted && !takes(SPRINT), now, b.sprint_mode);
    let mut pad = PadState {
        buttons: buttons & !mute | sprint_buttons,
        left_trigger: if takes(AIM) { 0.0 } else { axes[0].max(ui_pad.left_trigger) },
        right_trigger: if takes(FIRE) { 0.0 } else { axes[1].max(ui_pad.right_trigger) },
        left_x: if routes_movement(routed) { 0.0 } else { axes[3] - axes[2] },
        left_y: if routes_movement(routed) { 0.0 } else { axes[5] - axes[4] },
        // The look keys over the mouse while one is held.
        right_x: if axes[7] - axes[6] != 0.0 { axes[7] - axes[6] } else { m.stick[0] },
        right_y: if axes[9] - axes[8] != 0.0 { axes[9] - axes[8] } else { m.stick[1] },
    };
    if driving {
        apply_driving(&mut pad, &b, held);
    }
    Some(pad)
}

fn apply_driving(pad: &mut PadState, b: &Bindings, held: impl Fn(u8) -> bool) {
    let [accelerate, brake, left, right, handbrake, fire] = b.drive.each_ref().map(|keys| keys.iter().copied().any(&held));
    pad.right_trigger = u8::from(accelerate) as f32;
    pad.left_trigger = u8::from(brake) as f32;
    pad.left_x = u8::from(right) as f32 - u8::from(left) as f32;
    pad.left_y = 0.0;
    // Space is often both the on-foot jump (X) and the driving handbrake (A).
    // Suppress only that key's ordinary action while it acts as handbrake.
    if handbrake {
        pad.buttons = b.buttons.iter()
            .filter(|(vk, _)| held(*vk) && !b.drive[4].contains(vk))
            .fold(A, |bits, (_, button)| bits | button);
    }
    if fire {
        pad.buttons |= RIGHT_SHOULDER;
    }
}


/// Whether `vk` is held in `keys`. The poll reports Shift, Ctrl and Alt by
/// side only (`0xA0`..=`0xA5`, as devices do), so their generic keys
/// (`0x10`..=`0x12`, the names Shift, Ctrl and Alt) are either side's.
fn key_held(keys: &[KeyState], vk: u8) -> bool {
    let sides = match vk {
        0x10 => [0xA0, 0xA1],
        0x11 => [0xA2, 0xA3],
        0x12 => [0xA4, 0xA5],
        _ => [vk, vk],
    };
    keys.iter().any(|k| sides.contains(&k.virtual_key))
}

/// A sprint click starts this long after the player starts moving (the
/// stick already pushed when the game sees it in), and holds this long.
const SPRINT_DELAY: Duration = Duration::from_millis(60);
const SPRINT_CLICK: Duration = Duration::from_millis(120);
/// `tap`: A pressed this long, then let go this long, over and over.
const SPRINT_TAP_ON: Duration = Duration::from_millis(70);
const SPRINT_TAP_OFF: Duration = Duration::from_millis(90);

/// How the pad sprints (`SprintMode` in bindings.ini).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SprintMode {
    /// The left stick clicked once as the player starts moving.
    #[default]
    Click,
    /// The left stick held in while moving.
    HoldLs,
    /// A tapped over and over while moving (GTA V's way).
    TapA,
    /// A held while moving.
    HoldA,
}

impl SprintMode {
    fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "click" => Self::Click,
            "hold" | "holdls" => Self::HoldLs,
            "tap" | "tapa" => Self::TapA,
            "holda" => Self::HoldA,
            _ => return None,
        })
    }
}

/// Sprint as the pad does it, while the player moves with a sprint key held
/// (never standing still, where the stick's click is another action).
#[derive(Default)]
struct Sprint {
    /// Since when sprint has been wanted.
    since: Option<Instant>,
}

impl Sprint {
    /// The pad buttons sprint presses now.
    fn step(&mut self, wanted: bool, now: Instant, mode: SprintMode) -> u32 {
        if !wanted {
            self.since = None;
            return 0;
        }
        let since = *self.since.get_or_insert(now);
        let t = now.duration_since(since);
        match mode {
            SprintMode::Click => {
                if t >= SPRINT_DELAY && t < SPRINT_DELAY + SPRINT_CLICK {
                    LEFT_STICK
                } else {
                    0
                }
            }
            SprintMode::HoldLs => LEFT_STICK,
            SprintMode::HoldA => A,
            SprintMode::TapA => {
                let period = (SPRINT_TAP_ON + SPRINT_TAP_OFF).as_micros();
                if t.as_micros() % period < SPRINT_TAP_ON.as_micros() { A } else { 0 }
            }
        }
    }
}

fn lock_sprint() -> MutexGuard<'static, Sprint> {
    static SPRINT: OnceLock<Mutex<Sprint>> = OnceLock::new();
    SPRINT.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// The mouse was the menus' at the last poll.
static UI_WAS_ON: AtomicBool = AtomicBool::new(false);
/// Mouse buttons held since a menu let the mouse go: ignored until let go.
static SWALLOWED: AtomicU32 = AtomicU32::new(0);

/// The windows' message handler (`larp_gpu::on_window_input`): mouse
/// buttons and the wheel noted, the buttons forgotten with the focus, and
/// the cursor hidden over the client area while the look holds it. Every
/// message but a hidden cursor's goes on to the window as before.
pub(crate) fn window_message(hwnd: *mut std::ffi::c_void, message: u32, wparam: usize, lparam: isize) -> Option<isize> {
    if !enabled() {
        return None;
    }
    if CAPTURE.load(Relaxed) {
        if message == wm::WM_MOUSEWHEEL {
            wheel_scroll(hwnd, i32::from((wparam >> 16) as u16 as i16));
            return Some(0);
        }
        if note_button(message, wparam) {
            return Some(0);
        }
    }
    crate::mouselook::window_message(hwnd, message, lparam);
    // The title's menus and map: the cursor shows and is theirs.
    let ui = crate::mouselook::ui_mode();
    if ui != UiMode::None {
        match message {
            wm::WM_SETCURSOR if (lparam & 0xFFFF) as u32 == wm::HTCLIENT => {
                // SAFETY: plain Win32 calls on the window's thread; a system cursor.
                unsafe { wm::SetCursor(wm::LoadCursorW(std::ptr::null_mut(), wm::IDC_ARROW)) };
                return Some(1);
            }
            wm::WM_KILLFOCUS => forget_buttons(),
            _ => {
                super::menumouse::window_message(ui, hwnd, message, wparam, lparam);
            }
        }
        return None;
    }
    match message {
        wm::WM_MOUSEWHEEL => wheel_scroll(hwnd, i32::from((wparam >> 16) as u16 as i16)),
        wm::WM_KILLFOCUS => forget_buttons(),
        wm::WM_SETCURSOR if (lparam & 0xFFFF) as u32 == wm::HTCLIENT && hides_cursor() => {
            // SAFETY: a plain Win32 call on the window's thread.
            unsafe { wm::SetCursor(std::ptr::null_mut()) };
            return Some(1);
        }
        _ => {
            note_button(message, wparam);
        }
    }
    None
}

#[cfg(test)]
mod package_bindings {
    use super::*;

    #[test]
    fn driving_routes_pedals_and_uses_space_only_as_handbrake() {
        let b = parse("X = Space, K\nDriveFire = Mouse1\nDriveRight = D, Right\n").unwrap();
        let mut pad = PadState { buttons: X, left_y: 1.0, ..PadState::default() };
        apply_driving(&mut pad, &b, |vk| [b'W', 39, 32, 1].contains(&vk));
        assert_eq!((pad.right_trigger, pad.left_trigger, pad.left_x, pad.left_y), (1.0, 0.0, 1.0, 0.0));
        assert_eq!(pad.buttons, A | RIGHT_SHOULDER);
        apply_driving(&mut pad, &b, |vk| [32, b'K'].contains(&vk));
        assert_eq!(pad.buttons, A | X, "another binding for X remains usable");
    }

    /// The `bindings.ini` the package ships (`package/`): one key our parser doesn't know
    /// turns mouse and keyboard off for the whole run.
    #[test]
    fn the_shipped_bindings_parse() {
        let b = super::parse(include_str!("../../../../../package/bindings.ini")).expect("package/bindings.ini");
        assert!(b.aim.native && !b.buttons.is_empty() && !b.sprint.is_empty());
    }
}
