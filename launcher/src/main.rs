//! The Delusion launcher. First run: choose the game folder, finish setup,
//! confirm the recommended settings, play. Later runs open on a home
//! screen with one Play button. Everything it sets is written to the files
//! the game and `series-x.cmd` already read (`model`), so both ways of
//! starting agree.

#![windows_subsystem = "windows"]

mod game;
mod gfx;
mod gpufix;
mod model;
mod recommend;
mod tasks;
mod transfer;
mod update;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ValidateRect};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use gfx::{Align, Color, Gfx, Rect, Weight};
use model::{Folder, Package, State};
use recommend::{Choice, FRAME_RATES, Hardware, MODES, OUTPUTS, TEXTURES, Upscaler};
use tasks::{Event, Fix};

// ---- look -------------------------------------------------------------------

const BG: Color = Color(0x0C0A11, 1.0);
const PANEL: Color = Color(0x16131E, 1.0);
const LINE: Color = Color(0x2A2438, 1.0);
const TEXT: Color = Color(0xEEEAF6, 1.0);
const MUTED: Color = Color(0x9E96B2, 1.0);
const ACCENT_A: Color = Color(0xA78BFA, 1.0);
const ACCENT_B: Color = Color(0xE879F9, 1.0);
const ON_ACCENT: Color = Color(0x140F1E, 1.0);
const GOOD: Color = Color(0x86EFAC, 1.0);
const BAD: Color = Color(0xFCA5A5, 1.0);
const WIDTH: f32 = 960.0;
const HEIGHT: f32 = 620.0;
const PAD: f32 = 56.0;

// ---- state ------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Screen {
    Folder,
    Setup,
    Settings,
    Home,
    Running,
    Failed,
    Vulkan,
    /// The launch-problem check (`gpufix`).
    Check,
    /// Every game setting (`game`): the in-game F10 menu's options.
    Game,
    /// Saves, settings and caches in from another install or out to a folder (`transfer`).
    Transfer,
    /// Help and tools: launch-problem check, downloads, game folder, log.
    Tools,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
    Output,
    Upscaler,
    Mode,
    FrameRate,
    Textures,
    Console,
    Hdr,
    RayTracing,
    /// VRAM trimming: the game setting `vram_trimming` (off unless turned on).
    VramTrim,
    /// MFG Unlocker: off, or on with the player's `winmm.dll`.
    Mfg,
    /// The weather fix (`weather_fix` in options.ini).
    Weather,
    /// The Vulkan choice: not offered while larp has no Vulkan backend (no `larp vulkan-check`).
    #[allow(dead_code)]
    Renderer,
    Updates,
}

#[derive(Clone, PartialEq, Debug)]
enum Action {
    ChooseFolder,
    UseFolder(PathBuf),
    Next,
    Install(&'static str),
    Back(Screen),
    Go(Screen),
    /// A help icon: hovering shows its text; a click does nothing.
    Help,
    OpenFolder,
    /// Saves & caches: tick item `i`; pick a folder to copy from; use plain larp's folder;
    /// copy in; export to a folder; forget the picked folder.
    TransferToggle(usize),
    TransferPick,
    TransferPlain,
    TransferImport,
    TransferExport,
    TransferCancel,
    Cycle(Field, i32),
    Restore,
    Play,
    LaunchDefault,
    OpenLog,
    RetryHardware,
    Update,
    UpdateLater,
    /// Runs the launch-problem check and shows it.
    Check,
    /// Sets NVIDIA's shader heap as administrator.
    NvidiaAdmin,
    /// Game settings: step option `i` by `d`; show a section; scroll by rows; save; discard.
    GameCycle(usize, i32),
    GameSection(usize),
    GameScroll(i32),
    GameSave,
    GameDiscard,
    /// Picks the player's MFG Unlocker `winmm.dll` and copies it into the package.
    ChooseMfgDll,
}

/// The Saves & caches screen.
struct TransferPage {
    chosen: [bool; 4],
    /// What this install holds (none: still counting).
    here: Option<transfer::Scan>,
    /// The install picked to copy from, and what it holds (none: still counting).
    source: Option<(PathBuf, Option<transfer::Scan>)>,
    job: Job,
    status: String,
    result: Option<Result<String, String>>,
}

impl Default for TransferPage {
    fn default() -> Self {
        TransferPage {
            chosen: transfer::ITEMS.map(|i| i.3),
            here: None,
            source: None,
            job: Job::Idle,
            status: String::new(),
            result: None,
        }
    }
}

#[derive(Clone, PartialEq)]
enum Job {
    Idle,
    Running,
    Failed(String),
}

#[derive(Clone)]
struct Failure {
    headline: String,
    step: String,
    fix: Fix,
}

struct App {
    pkg: Package,
    state: State,
    game_dir: PathBuf,
    folder: Folder,
    hardware: Option<Hardware>,
    hardware_job: Job,
    recommended: Option<(Choice, String)>,
    /// The settings being edited (Settings screen).
    edit: Option<Choice>,
    /// The Graphics screen has changes not saved yet.
    dirty: bool,
    transfer: TransferPage,
    installs: HashMap<&'static str, Job>,
    vulkan_check: Option<Result<String, String>>,
    vulkan_running: bool,
    vulkan_for_launch: Option<Result<String, String>>,
    failure: Option<Failure>,
    screen: Screen,
    first_run: bool,
    notice: Option<String>,
    /// The update line on Home: busy with a step, or why it failed.
    updating: Job,
    update_status: String,
    update_checked_now: bool,
    /// What a launch is doing before the game's window (the shader step's progress).
    launch_status: String,
    /// The launch-problem check: its report, and whether a step is running.
    check: Option<gpufix::Report>,
    check_job: Job,
    /// The game settings as read (`settings.ini` through `larp settings`) and their edits.
    game: game::Page,
    hits: Vec<(Rect, Action)>,
    primary: Option<Action>,
    mouse: (f32, f32),
    /// The help text shown last: its screen, its (?), its panel and text. It stays while the
    /// mouse is on the panel, so it can be read.
    tip: Option<(Screen, Rect, Rect, String)>,
    gfx: Option<Gfx>,
}

static HWND_RAW: AtomicIsize = AtomicIsize::new(0);
static INBOX: Mutex<Vec<Event>> = Mutex::new(Vec::new());
const WM_EVENT: u32 = WM_APP + 1;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Hands `e` to the window's thread and wakes it.
fn post(e: Event) {
    INBOX.lock().unwrap_or_else(|e| e.into_inner()).push(e);
    let hwnd = HWND(HWND_RAW.load(Ordering::Relaxed) as *mut _);
    // SAFETY: posting to our window, if it is still there.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_EVENT, WPARAM(0), LPARAM(0)) };
}

/// Runs `f` on another thread and wakes the window with its event.
fn spawn(f: impl FnOnce() -> Event + Send + 'static) {
    std::thread::spawn(move || post(f()));
}

impl App {
    fn new() -> App {
        let pkg = Package::find();
        let state = State::load(&pkg);
        let opts = model::read_ini(&pkg.options());
        let game_dir = PathBuf::from(opts.get("game_dir").cloned().unwrap_or_default());
        let folder = model::check_folder(&game_dir);
        let screen = if state.setup_done && folder == Folder::Ok { Screen::Home } else { Screen::Folder };
        let mut app = App {
            pkg,
            first_run: screen != Screen::Home,
            state,
            game_dir,
            folder,
            hardware: None,
            hardware_job: Job::Idle,
            recommended: None,
            edit: None,
            dirty: false,
            transfer: TransferPage::default(),
            installs: HashMap::new(),
            vulkan_check: None,
            vulkan_running: false,
            vulkan_for_launch: None,
            failure: None,
            screen,
            notice: None,
            updating: Job::Idle,
            update_status: String::new(),
            update_checked_now: false,
            launch_status: String::new(),
            check: None,
            check_job: Job::Idle,
            game: game::Page::default(),
            hits: Vec::new(),
            primary: None,
            mouse: (-1.0, -1.0),
            tip: None,
            gfx: None,
        };
        app.probe_hardware();
        app.maybe_check_for_update();
        if !app.first_run {
            app.load_game();
        }
        app
    }

    /// On Home, at most once a day and only with "Check for updates" on:
    /// asks GitHub for the latest release, off this thread.
    fn maybe_check_for_update(&mut self) {
        if self.screen != Screen::Home || !self.state.check_updates || self.update_checked_now {
            return;
        }
        self.update_checked_now = true;
        if update::now().saturating_sub(self.state.update_checked) < update::DAY {
            return;
        }
        self.state.update_checked = update::now();
        let _ = self.state.save_update(&self.pkg);
        let api = update::api();
        spawn(move || Event::UpdateCheck(update::check(&api)));
    }

    /// The newer version to offer on Home, if any.
    fn update_offer(&self) -> Option<&str> {
        let v = self.state.update_latest.as_str();
        (self.state.check_updates && update::is_newer(v, update::current()) && update::now() >= self.state.update_later).then_some(v)
    }

    fn probe_hardware(&mut self) {
        self.hardware_job = Job::Running;
        let (larp, dir) = (self.pkg.larp(), self.game_dir.clone());
        spawn(move || Event::Hardware(tasks::hardware(&larp, &dir)));
    }

    /// The settings in force: the player's own, else the recommendation.
    fn current(&self) -> Option<Choice> {
        self.state.custom.clone().or_else(|| self.recommended.as_ref().map(|r| r.0.clone()))
    }

    fn nvidia_rtx(&self) -> (bool, bool) {
        let Some(h) = &self.hardware else { return (false, false) };
        let rtx = h.vendor == recommend::NVIDIA && h.gpu.to_ascii_uppercase().contains("RTX");
        let new = ["RTX 40", "RTX 50"].iter().any(|s| h.gpu.to_ascii_uppercase().contains(s));
        (rtx, rtx && new)
    }

    fn on_event(&mut self, e: Event) {
        match e {
            Event::Hardware(Ok(h)) => {
                self.recommended = Some(recommend::recommend(&h));
                self.hardware = Some(h);
                self.hardware_job = Job::Idle;
            }
            Event::Hardware(Err(why)) => self.hardware_job = Job::Failed(why),
            Event::Installed(set, r) => {
                self.installs.insert(set, match r {
                    Ok(()) => Job::Idle,
                    Err(why) => Job::Failed(why),
                });
            }
            Event::Vulkan { for_launch: false, result } => {
                self.vulkan_running = false;
                if result.is_err() {
                    self.state.vulkan = false;
                }
                self.vulkan_check = Some(result);
            }
            Event::Vulkan { for_launch: true, result } => {
                self.vulkan_running = false;
                self.vulkan_for_launch = Some(result);
                self.screen = Screen::Vulkan;
                restore_window();
            }
            Event::GameEnded { code, log, errors, seconds } => {
                restore_window();
                if code == 0 {
                    self.screen = Screen::Home;
                    self.notice = Some("The game closed normally.".into());
                } else {
                    let d = tasks::diagnose(code, &tasks::log_tail(&log, 16 * 1024), &errors, seconds);
                    self.failure = Some(Failure { headline: d.headline, step: d.step, fix: d.fix });
                    self.screen = Screen::Failed;
                }
            }
            Event::UpdateCheck(Ok(r)) => {
                self.state.update_latest = r.version;
                let _ = self.state.save_update(&self.pkg);
            }
            // a failed check stays quiet: it's tried again tomorrow
            Event::UpdateCheck(Err(_)) => {}
            Event::UpdateProgress(s) => {
                if self.updating == Job::Running {
                    self.update_status = s;
                }
            }
            Event::UpdateDone(Ok(v)) => {
                self.updating = Job::Idle;
                self.state.update_latest = v.clone();
                let _ = self.state.save_update(&self.pkg);
                // the new launcher takes over; this one moved itself to Delusion.old.exe
                let exe = self.pkg.root.join("Delusion.exe");
                if std::process::Command::new(&exe).arg("--after-update").spawn().is_ok() {
                    // SAFETY: closes our window, which ends this process.
                    let _ = unsafe { DestroyWindow(window()) };
                } else {
                    self.notice = Some(format!("Delusion {v} is installed. Close this window and open Delusion again to finish."));
                }
            }
            Event::UpdateDone(Err(why)) => self.updating = Job::Failed(why),
            Event::Checked(r) => {
                self.check = Some(r);
                self.check_job = Job::Idle;
            }
            Event::TransferScanned { here, root, scan } => {
                if here {
                    self.transfer.here = Some(scan);
                } else if let Some((r, s)) = &mut self.transfer.source
                    && *r == root
                {
                    *s = Some(scan);
                }
            }
            Event::TransferProgress(s) => {
                if self.transfer.job == Job::Running {
                    self.transfer.status = s;
                }
            }
            Event::TransferDone(r) => {
                self.transfer.job = Job::Idle;
                self.transfer.result = Some(r);
                self.transfer.source = None;
                self.scan_here();
                self.load_game();
            }
            Event::LaunchProgress(s) => {
                if self.screen == Screen::Running {
                    self.launch_status = s;
                }
            }
            Event::GameStarted => {
                self.launch_status.clear();
                if self.screen == Screen::Running {
                    minimize_window();
                }
            }
            Event::NvidiaDone(r) => {
                self.check_job = Job::Idle;
                match r {
                    Ok(s) => {
                        if let Some(c) = &mut self.check {
                            c.nvidia_needs_admin = false;
                            c.lines.retain(|l| !l.1.starts_with("NVIDIA's"));
                            c.lines.push((gpufix::Mark::Fixed, s));
                        }
                    }
                    Err(e) => self.notice = Some(e),
                }
            }
        }
    }

    fn act(&mut self, a: Action, hwnd: HWND) {
        self.notice = None;
        match a {
            Action::ChooseFolder => {
                if let Some(dir) = pick_folder(hwnd, &self.game_dir) {
                    self.set_folder(dir);
                }
            }
            Action::UseFolder(dir) => self.set_folder(dir),
            Action::Next => match self.screen {
                Screen::Folder if self.folder == Folder::Ok => {
                    let _ = model::set_ini(&self.pkg.options(), &[("game_dir", self.game_dir.display().to_string())], None);
                    self.screen = Screen::Setup;
                }
                Screen::Setup => self.go_settings(),
                Screen::Settings => self.save_settings(),
                _ => {}
            },
            Action::Install(set) => {
                self.installs.insert(set, Job::Running);
                let bin = self.pkg.bin();
                spawn(move || Event::Installed(set, tasks::install(&bin, set)));
            }
            Action::Back(s) | Action::Go(s) => self.go(s),
            Action::GameCycle(i, d) => {
                let can = game::Can::of(self.hardware.as_ref(), self.state.mfg && self.pkg.mfg_dll().is_file());
                self.game.cycle(i, d, can);
            }
            Action::GameSection(n) => {
                self.game.section = n;
                self.game.top = 0;
            }
            Action::GameScroll(d) => {
                let n = self.game.shown().len();
                self.game.top = (self.game.top as i32 + d).clamp(0, n.saturating_sub(GAME_ROWS) as i32) as usize;
            }
            Action::GameSave => {
                match self.save_game(None) {
                    Ok(n) => self.notice = Some(if n.is_empty() { "Game settings saved.".into() } else { format!("Saved. {n}.") }),
                    Err(e) => self.notice = Some(e),
                }
                self.load_game();
            }
            Action::GameDiscard => self.game.edits.clear(),
            Action::ChooseMfgDll | Action::Help | Action::TransferPick | Action::TransferExport => {}
            Action::OpenFolder => {
                // SAFETY: opens the Delusion folder in Explorer.
                unsafe { ShellExecuteW(Some(hwnd), w!("explore"), &HSTRING::from(self.pkg.root.as_os_str()), None, None, SW_SHOWNORMAL) };
            }
            Action::TransferToggle(i) => {
                if self.transfer.job != Job::Running {
                    self.transfer.chosen[i] = !self.transfer.chosen[i];
                }
            }
            Action::TransferPlain => {
                if let Some(p) = transfer::plain_larp() {
                    self.set_source(p);
                }
            }
            Action::TransferCancel => {
                self.transfer.source = None;
                self.transfer.result = None;
            }
            Action::TransferImport => self.import(),
            Action::Cycle(f, d) => {
                self.cycle(f, d);
                self.dirty = true;
            }
            Action::Restore => {
                if let Some((c, _)) = &self.recommended {
                    self.edit = Some(c.clone());
                }
                self.state.vulkan = false;
                self.vulkan_check = None;
                self.notice = Some("Recommended settings restored. Save to keep them.".into());
            }
            Action::Play => self.play(false),
            Action::LaunchDefault => self.play(true),
            Action::OpenLog => {
                let log = self.pkg.log();
                if log.is_file() {
                    // SAFETY: opens the log with the user's text editor.
                    unsafe { ShellExecuteW(Some(hwnd), w!("open"), &HSTRING::from(log.as_os_str()), None, None, SW_SHOWNORMAL) };
                } else {
                    self.notice = Some("There's no log yet: it's written the first time the game starts.".into());
                }
            }
            Action::RetryHardware => self.probe_hardware(),
            Action::Update => {
                if self.updating == Job::Running || self.screen == Screen::Running {
                    return;
                }
                self.updating = Job::Running;
                self.update_status = "Looking at the latest release…".into();
                let (root, api) = (self.pkg.root.clone(), update::api());
                spawn(move || Event::UpdateDone(update::run(&root, &api, &|s| post(Event::UpdateProgress(s)))));
            }
            Action::UpdateLater => {
                self.updating = Job::Idle;
                self.state.update_later = update::now() + update::DAY;
                let _ = self.state.save_update(&self.pkg);
            }
            Action::Check => {
                self.screen = Screen::Check;
                if self.check_job != Job::Running {
                    self.check_job = Job::Running;
                    self.check = None;
                    let (root, bin, game) = (self.pkg.root.clone(), self.pkg.bin(), self.game_dir.clone());
                    spawn(move || Event::Checked(gpufix::check(&root, &bin, &game)));
                }
            }
            Action::NvidiaAdmin => {
                if self.check_job != Job::Running {
                    self.check_job = Job::Running;
                    let larp = self.pkg.larp();
                    spawn(move || Event::NvidiaDone(gpufix::nvidia_elevated(&larp)));
                }
            }
        }
    }

    fn set_folder(&mut self, dir: PathBuf) {
        self.folder = model::check_folder(&dir);
        self.game_dir = dir;
        if self.folder == Folder::Ok {
            self.probe_hardware();
        }
    }

    fn go_settings(&mut self) {
        self.load_game();
        self.edit = self.current().map(|c| self.with_game_values(c));
        self.dirty = false;
        self.screen = Screen::Settings;
    }

    /// Opens screen `s`. Changes left unsaved on Graphics or Game settings are dropped, and
    /// the player is told.
    fn go(&mut self, s: Screen) {
        if s != self.screen {
            if self.screen == Screen::Settings && self.dirty {
                let keep = (self.state.update_checked, self.state.update_latest.clone(), self.state.update_later);
                self.state = State::load(&self.pkg);
                (self.state.update_checked, self.state.update_latest, self.state.update_later) = keep;
                self.dirty = false;
                self.notice = Some("Your unsaved Graphics changes were dropped.".into());
            }
            if self.screen == Screen::Game && !self.game.edits.is_empty() {
                self.notice = Some("Your unsaved game settings changes were dropped.".into());
            }
        }
        match s {
            Screen::Settings => self.go_settings(),
            Screen::Game => {
                self.load_game();
                self.game.top = 0;
                self.screen = s;
            }
            Screen::Transfer => {
                if self.transfer.job != Job::Running {
                    self.transfer.result = None;
                    self.scan_here();
                }
                self.screen = s;
            }
            _ => self.screen = s,
        }
    }

    /// Counts what this install holds, off this thread.
    fn scan_here(&mut self) {
        self.transfer.here = None;
        let root = self.pkg.root.clone();
        spawn(move || Event::TransferScanned { here: true, scan: transfer::scan(&root), root });
    }

    /// The install at `root` is the one to copy from: counted off this thread.
    fn set_source(&mut self, root: PathBuf) {
        self.transfer.result = None;
        self.transfer.source = Some((root.clone(), None));
        spawn(move || Event::TransferScanned { here: false, scan: transfer::scan(&root), root });
    }

    /// Copies the chosen items in from the picked install; saves and settings here are backed
    /// up first.
    fn import(&mut self) {
        let Some((from, Some(_))) = self.transfer.source.clone() else { return };
        if self.transfer.job == Job::Running {
            return;
        }
        if transfer::game_running() {
            self.notice = Some("Close the game first: it may be writing its saves.".into());
            return;
        }
        let (to, chosen) = (self.pkg.root.clone(), self.transfer.chosen);
        let backup = to.join("backups").join(transfer::stamp());
        self.transfer.job = Job::Running;
        self.transfer.result = None;
        self.transfer.status = "Starting…".into();
        spawn(move || Event::TransferDone(transfer::copy(&from, &to, &chosen, Some(&backup), &|s| post(Event::TransferProgress(s)))));
    }

    /// Copies the chosen items of this install into a new folder inside `dir`.
    fn export(&mut self, dir: PathBuf) {
        if self.transfer.job == Job::Running {
            return;
        }
        if transfer::game_running() {
            self.notice = Some("Close the game first: it may be writing its saves.".into());
            return;
        }
        let to = dir.join(format!("Delusion transfer {}", transfer::stamp()));
        let (from, chosen) = (self.pkg.root.clone(), self.transfer.chosen);
        self.transfer.job = Job::Running;
        self.transfer.result = None;
        self.transfer.status = "Starting…".into();
        spawn(move || {
            let r = transfer::copy(&from, &to, &chosen, None, &|s| post(Event::TransferProgress(s)));
            Event::TransferDone(r.map(|m| format!("{m} Exported to {}. On the other PC, use Copy in from a folder and pick it.", to.display())))
        });
    }

    /// Reads the game settings afresh (what the game's menu wrote since is in them).
    fn load_game(&mut self) {
        self.game.edits.clear();
        match game::list(&self.pkg.bin(), &self.pkg.settings_ini()) {
            Ok(l) => {
                self.game.options = l;
                self.game.error = None;
            }
            Err(e) => {
                self.game.options.clear();
                self.game.error = Some(e);
            }
        }
    }

    /// `c` with the values the game settings file holds now: a change made in the game is
    /// what the launcher shows and keeps.
    fn with_game_values(&self, mut c: Choice) -> Choice {
        let v = |k: &str| self.game.options.iter().find(|o| o.key == k).map(|o| o.value.clone()).filter(|v| v != "default");
        let before = c.clone();
        match v("upscaler").as_deref() {
            Some("dlss") => c.upscaler = Upscaler::Dlss,
            Some("fsr") => c.upscaler = Upscaler::Fsr,
            Some("off") => c.upscaler = Upscaler::Off,
            _ => {}
        }
        if let Some(i) = v("upscaler_mode").and_then(|m| MODES.iter().position(|x| x.0 == m)) {
            c.mode = i;
        }
        if let Some(i) = v("texture_detail").and_then(|t| TEXTURES.iter().position(|x| x.0 == t)) {
            c.textures = i;
        }
        if let Some(f) = v("frame_rate").and_then(|f| f.parse::<u32>().ok()).filter(|f| FRAME_RATES.contains(f)) {
            c.frame_rate = f;
        }
        if c != before {
            c.preset = "Custom";
        }
        c
    }

    /// The game settings `edit` and the page's own edits ask for, as `(key, value, seen)`.
    fn game_changes(&self, edit: Option<&Choice>) -> Vec<(String, String, String)> {
        let mut want: Vec<(String, String)> = self.game.edits.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        if let Some(c) = edit {
            let mode = if c.upscaler == Upscaler::Off { "default" } else { MODES[c.mode].0 };
            for (k, v) in [
                ("upscaler", c.upscaler.key().to_owned()),
                ("upscaler_mode", mode.to_owned()),
                ("texture_detail", TEXTURES[c.textures].0.to_owned()),
                ("frame_rate", c.frame_rate.to_string()),
            ] {
                if !want.iter().any(|(wk, _)| wk == k) {
                    want.push((k.to_owned(), v));
                }
            }
        }
        want.into_iter()
            .filter_map(|(k, v)| {
                let seen = self.game.options.iter().find(|o| o.key == k)?.value.clone();
                (seen != v).then_some((k, v, seen))
            })
            .collect()
    }

    /// Writes the game settings' changes; a notice of what was kept from the game.
    fn save_game(&mut self, edit: Option<&Choice>) -> Result<String, String> {
        let changes = self.game_changes(edit);
        let saved = game::set(&self.pkg.bin(), &self.pkg.settings_ini(), &changes)?;
        let label = |k: &str| self.game.options.iter().find(|o| o.key == k).map_or(k.to_owned(), |o| o.label.clone());
        let mut notes = Vec::new();
        if !saved.kept.is_empty() {
            let kept: Vec<String> = saved.kept.iter().map(|(k, v)| format!("{} ({v})", label(k))).collect();
            notes.push(format!("Kept what you changed in the game: {}", kept.join(", ")));
        }
        if !saved.refused.is_empty() {
            let refused: Vec<String> = saved.refused.iter().map(|(k, why)| format!("{} ({why})", label(k))).collect();
            notes.push(format!("Not saved: {}", refused.join(", ")));
        }
        Ok(notes.join(". "))
    }

    fn save_settings(&mut self) {
        let Some(edit) = self.edit.clone() else { return };
        let is_recommended = self.recommended.as_ref().is_some_and(|(r, _)| *r == edit);
        self.state.custom = (!is_recommended).then(|| Choice { preset: "Custom", ..edit.clone() });
        self.state.setup_done = true;
        // The game settings through `larp settings` (one check with the game's menu, and a
        // newer in-game value is kept); the old way where this larp has no such command.
        let through_larp = !self.game.options.is_empty();
        let game_note = if through_larp {
            match self.save_game(Some(&edit)) {
                Ok(n) => n,
                Err(e) => {
                    self.notice = Some(e);
                    return;
                }
            }
        } else {
            String::new()
        };
        match model::apply(&self.pkg, &self.game_dir, &edit, !through_larp)
            .and_then(|()| model::apply_ray_tracing(&self.pkg, self.state.rt_off, self.state.soft_rt))
            .and_then(|()| model::apply_mfg(&self.pkg, self.state.mfg))
            .and_then(|()| model::apply_weather(&self.pkg, self.state.weather))
            .and_then(|()| self.state.save(&self.pkg))
        {
            Ok(()) => {
                self.first_run = false;
                self.dirty = false;
                self.screen = Screen::Home;
                self.notice = Some(if game_note.is_empty() { "Settings saved.".into() } else { format!("Settings saved. {game_note}.") });
                self.load_game();
            }
            Err(e) => self.notice = Some(format!("Couldn't save the settings ({e}). Is the Delusion folder read-only?")),
        }
    }

    fn cycle(&mut self, f: Field, d: i32) {
        let step = |i: usize, n: usize| ((i as i32 + d).rem_euclid(n as i32)) as usize;
        if f == Field::Updates {
            self.state.check_updates = !self.state.check_updates;
            return;
        }
        if f == Field::Mfg {
            self.state.mfg = !self.state.mfg;
            if self.state.mfg && !self.pkg.mfg_dll().is_file() {
                self.notice = Some("Choose your MFG Unlocker winmm.dll (the link under the list).".into());
            }
            return;
        }
        if f == Field::Weather {
            self.state.weather = !self.state.weather;
            return;
        }
        if f == Field::VramTrim {
            if let Some(i) = self.game.options.iter().position(|o| o.key == "vram_trimming") {
                // Off and on only here (default is off).
                let now = self.game.value("vram_trimming");
                let on = now == "on";
                let to = if on { "off" } else { "on" };
                if to == self.game.options[i].value {
                    self.game.edits.remove("vram_trimming");
                } else {
                    self.game.edits.insert("vram_trimming".into(), to.into());
                }
            } else {
                self.notice = self.game.error.clone();
            }
            return;
        }
        if f == Field::RayTracing {
            // Software, Hardware, Off, in that order either way round.
            let now = match (self.state.rt_off, self.state.soft_rt) {
                (true, _) => 2,
                (false, true) => 0,
                (false, false) => 1,
            };
            let next = step(now, 3);
            self.state.rt_off = next == 2;
            if next != 2 {
                self.state.soft_rt = next == 0;
            }
            return;
        }
        if f == Field::Renderer {
            self.state.vulkan = !self.state.vulkan;
            self.vulkan_check = None;
            if self.state.vulkan && !self.vulkan_running {
                self.vulkan_running = true;
                let larp = self.pkg.larp();
                spawn(move || Event::Vulkan { for_launch: false, result: tasks::vulkan(&larp, 1.5) });
            }
            return;
        }
        let Some(c) = self.edit.as_mut() else { return };
        match f {
            Field::Output => {
                let i = OUTPUTS.iter().position(|&o| o == c.output).unwrap_or(3);
                c.output = OUTPUTS[step(i, OUTPUTS.len())];
            }
            Field::Upscaler => {
                let all = [Upscaler::Dlss, Upscaler::Fsr, Upscaler::Off];
                let i = all.iter().position(|&u| u == c.upscaler).unwrap_or(0);
                c.upscaler = all[step(i, all.len())];
            }
            Field::Mode => c.mode = step(c.mode, MODES.len()),
            Field::FrameRate => {
                let i = FRAME_RATES.iter().position(|&r| r == c.frame_rate).unwrap_or(2);
                c.frame_rate = FRAME_RATES[step(i, FRAME_RATES.len())];
            }
            Field::Textures => c.textures = step(c.textures, TEXTURES.len()),
            Field::Console => c.series_s = !c.series_s,
            Field::Hdr => c.hdr = !c.hdr,
            Field::Renderer | Field::Updates | Field::RayTracing | Field::VramTrim | Field::Mfg | Field::Weather => {}
        }
        c.preset = "Custom";
    }

    fn play(&mut self, default_renderer: bool) {
        if self.updating == Job::Running {
            self.notice = Some("Delusion is updating: wait for it to finish, then press Play.".into());
            return;
        }
        let Some(c) = self.current() else {
            self.notice = Some("Still checking your PC: try again in a moment.".into());
            return;
        };
        if model::check_folder(&self.game_dir) != Folder::Ok {
            self.folder = model::check_folder(&self.game_dir);
            self.screen = Screen::Folder;
            return;
        }
        // Play writes the launch options only: the game settings are written when they are
        // saved (and changed in the game since then stay as the game left them). A larp
        // without `larp settings` gets them the old way.
        let through_larp = game::list(&self.pkg.bin(), &self.pkg.settings_ini()).is_ok();
        if let Err(e) = model::apply(&self.pkg, &self.game_dir, &c, !through_larp) {
            self.notice = Some(format!("Couldn't write the settings ({e})."));
            return;
        }
        if self.state.vulkan && !default_renderer {
            // The Vulkan backend's milestone: its own check; the game needs the default renderer.
            self.vulkan_running = true;
            self.screen = Screen::Running;
            let larp = self.pkg.larp();
            spawn(move || Event::Vulkan { for_launch: true, result: tasks::vulkan(&larp, 4.0) });
            return;
        }
        self.screen = Screen::Running;
        self.launch_status = "Starting…".into();
        let (bin, log, series_s) = (self.pkg.bin(), self.pkg.log(), c.series_s);
        let (root, game) = (self.pkg.root.clone(), self.game_dir.clone());
        // The launcher stays up (with the shader step's progress) until the game itself starts.
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (watch_done, logs, since) = (done.clone(), self.pkg.root.join("logs"), std::time::SystemTime::now() - std::time::Duration::from_secs(2));
        std::thread::spawn(move || tasks::watch_launch(&logs, since, &watch_done, &post));
        spawn(move || {
            let _done = DoneOnDrop(done);
            // The fixes that need no choice (`gpufix`): downloaded files unblocked, the
            // high-performance GPU for larp and the game. Each is a no-op once done.
            gpufix::quick(&root, &bin, &game);
            let started = std::time::Instant::now();
            let (code, errors) = tasks::play(&bin, series_s);
            Event::GameEnded { code, log, errors, seconds: started.elapsed().as_secs() }
        });
    }
}

// ---- drawing ----------------------------------------------------------------

struct Ui<'a> {
    g: &'a mut Gfx,
    hits: Vec<(Rect, Action)>,
    primary: Option<Action>,
    mouse: (f32, f32),
    /// The help text under the mouse and its icon, drawn over everything at the end.
    tip: Option<(Rect, String)>,
}

impl Ui<'_> {
    fn hover(&self, r: Rect) -> bool {
        r.contains(self.mouse)
    }

    /// The one primary action of a screen; Enter presses it too.
    fn primary_button(&mut self, label: &str, r: Rect, a: Action, enabled: bool) {
        if enabled {
            let lift = if self.hover(r) { 0.12 } else { 0.0 };
            self.g.glow(r.x + r.w / 2.0, r.y + r.h / 2.0 + 6.0, r.w * 0.6, r.h * 1.1, ACCENT_B.a(0.18 + lift));
            self.g.gradient(r, 12.0, ACCENT_A, ACCENT_B);
            if lift > 0.0 {
                self.g.fill(r, 12.0, Color(0xFFFFFF, 0.08));
            }
            self.g.label(label, r, 16.0, Weight::Semi, Align::Center, ON_ACCENT);
            self.hits.push((r, a.clone()));
            self.primary = Some(a);
        } else {
            self.g.fill(r, 12.0, LINE);
            self.g.label(label, r, 16.0, Weight::Semi, Align::Center, MUTED);
        }
    }

    fn secondary_button(&mut self, label: &str, r: Rect, a: Action) {
        let hot = self.hover(r);
        self.g.fill(r, 10.0, if hot { Color(0x221D2E, 1.0) } else { PANEL });
        self.g.stroke(r, 10.0, if hot { ACCENT_A.a(0.6) } else { LINE }, 1.0);
        self.g.label(label, r, 14.0, Weight::Semi, Align::Center, TEXT);
        self.hits.push((r, a));
    }

    /// A text link; its width.
    fn link(&mut self, label: &str, x: f32, y: f32, a: Action) -> f32 {
        let w = self.g.width(label, 14.0, Weight::Semi);
        let r = Rect::new(x - 4.0, y - 4.0, w + 8.0, 26.0);
        let c = if self.hover(r) { ACCENT_B } else { ACCENT_A };
        self.g.text(label, x, y, w + 2.0, 14.0, Weight::Semi, Align::Left, c);
        self.hits.push((r, a));
        w
    }

    /// A small (?) at `x, y`: hovering it shows `text`.
    fn help(&mut self, x: f32, y: f32, text: &str) {
        let icon = Rect::new(x, y, 16.0, 16.0);
        let zone = Rect::new(x - 4.0, y - 4.0, 24.0, 24.0);
        let hot = self.hover(zone);
        let c = if hot { ACCENT_B } else { MUTED.a(0.75) };
        if hot {
            self.g.fill(icon, 8.0, ACCENT_B.a(0.15));
            self.tip = Some((icon, text.to_owned()));
        }
        self.g.stroke(icon, 8.0, c, 1.2);
        self.g.label("?", icon, 10.5, Weight::Semi, Align::Center, c);
        self.hits.push((zone, Action::Help));
    }

    /// A clickable card with a title and a line of what it does.
    fn card_button(&mut self, r: Rect, title: &str, body: &str, a: Action) {
        let hot = self.hover(r);
        self.g.fill(r, 14.0, if hot { Color(0x1D1928, 1.0) } else { PANEL });
        self.g.stroke(r, 14.0, if hot { ACCENT_A.a(0.6) } else { LINE }, 1.0);
        self.g.text(title, r.x + 22.0, r.y + 18.0, r.w - 44.0, 16.0, Weight::Semi, Align::Left, if hot { ACCENT_A } else { TEXT });
        self.g.text(body, r.x + 22.0, r.y + 46.0, r.w - 44.0, 13.0, Weight::Regular, Align::Left, MUTED);
        self.hits.push((r, a));
    }

    fn heading(&mut self, title: &str, body: &str, y: f32) -> f32 {
        let h = self.g.text(title, PAD, y, WIDTH - 2.0 * PAD, 30.0, Weight::Semi, Align::Left, TEXT);
        let b = self.g.text(body, PAD, y + h + 10.0, 640.0, 15.0, Weight::Regular, Align::Left, MUTED);
        y + h + 10.0 + b
    }
}

fn draw_chrome(ui: &mut Ui, app: &App) {
    // the mirage: two soft glows that never quite meet
    ui.g.glow(WIDTH - 90.0, 40.0, 360.0, 260.0, ACCENT_A.a(0.16));
    ui.g.glow(WIDTH - 260.0, 130.0, 260.0, 200.0, ACCENT_B.a(0.09));
    ui.g.text("D E L U S I O N", PAD, 30.0, 300.0, 13.0, Weight::Semi, Align::Left, TEXT.a(0.85));
    if app.first_run && matches!(app.screen, Screen::Folder | Screen::Setup | Screen::Settings) {
        let steps = ["Game folder", "Setup", "Settings", "Play"];
        let at = match app.screen {
            Screen::Folder => 0,
            Screen::Setup => 1,
            _ => 2,
        };
        let mut x = WIDTH - PAD;
        for (i, s) in steps.iter().enumerate().rev() {
            let label = format!("{}  {s}", i + 1);
            let w = ui.g.width(&label, 12.5, Weight::Semi);
            x -= w;
            let c = if i == at { TEXT } else if i < at { ACCENT_A } else { MUTED.a(0.7) };
            ui.g.text(&label, x, 31.0, w + 2.0, 12.5, Weight::Semi, Align::Left, c);
            x -= 22.0;
        }
    } else if !app.first_run
        && matches!(app.screen, Screen::Home | Screen::Settings | Screen::Game | Screen::Transfer | Screen::Tools | Screen::Check | Screen::Setup | Screen::Folder)
    {
        draw_tabs(ui, app);
    }
}

/// The tabs along the top: every part of the launcher one click away.
fn draw_tabs(ui: &mut Ui, app: &App) {
    const TABS: [(&str, Screen); 5] = [
        ("Home", Screen::Home),
        ("Graphics", Screen::Settings),
        ("Game settings", Screen::Game),
        ("Saves & caches", Screen::Transfer),
        ("Help & tools", Screen::Tools),
    ];
    let active = match app.screen {
        Screen::Check | Screen::Setup | Screen::Folder => Screen::Tools,
        s => s,
    };
    let widths: Vec<f32> = TABS.iter().map(|t| ui.g.width(t.0, 13.5, Weight::Semi)).collect();
    let mut x = WIDTH - PAD - widths.iter().sum::<f32>() - 26.0 * (TABS.len() - 1) as f32;
    for ((label, s), w) in TABS.iter().zip(widths) {
        let zone = Rect::new(x - 10.0, 20.0, w + 20.0, 34.0);
        if *s == active {
            ui.g.text(label, x, 29.0, w + 2.0, 13.5, Weight::Semi, Align::Left, TEXT);
            ui.g.gradient(Rect::new(x, 50.0, w, 2.5), 1.25, ACCENT_A, ACCENT_B);
        } else {
            let c = if ui.hover(zone) { ACCENT_A } else { MUTED };
            ui.g.text(label, x, 29.0, w + 2.0, 13.5, Weight::Semi, Align::Left, c);
        }
        ui.hits.push((zone, Action::Go(*s)));
        x += w + 26.0;
    }
}

/// The help text under the mouse, in a panel beside its (?).
/// Its panel. It starts 2 px from the (?), inside the (?)'s hover zone, so the mouse can move
/// onto it without the help closing.
fn draw_tip(ui: &mut Ui, at: Rect, text: &str) -> Rect {
    let w = 340.0;
    let h = ui.g.measure(text, w - 28.0, 12.5, Weight::Regular) + 24.0;
    let x = (at.x + at.w + 2.0).min(WIDTH - 16.0 - w);
    let mut y = at.y + at.h + 2.0;
    if y + h > HEIGHT - 10.0 {
        y = (at.y - h - 2.0).max(10.0);
    }
    let r = Rect::new(x, y, w, h);
    ui.g.glow(x + w / 2.0, y + h / 2.0, w * 0.6, h, Color(0x000000, 0.35));
    ui.g.fill(r, 10.0, Color(0x221D2E, 1.0));
    ui.g.stroke(r, 10.0, ACCENT_A.a(0.5), 1.0);
    ui.g.text(text, x + 14.0, y + 12.0, w - 28.0, 12.5, Weight::Regular, Align::Left, TEXT);
    r
}

fn draw_folder(ui: &mut Ui, app: &App) {
    let found_before = app.folder == Folder::Ok && !app.game_dir.as_os_str().is_empty();
    let y = ui.heading(
        "Where is your game?",
        "Choose the folder you copied the game into: the one that holds game_scarlett_master.exe. Delusion doesn't change anything inside it.",
        120.0,
    );
    let card = Rect::new(PAD, y + 28.0, WIDTH - 2.0 * PAD, 112.0);
    ui.g.fill(card, 14.0, PANEL);
    ui.g.stroke(card, 14.0, LINE, 1.0);
    let path = if app.game_dir.as_os_str().is_empty() { "No folder chosen yet".to_owned() } else { app.game_dir.display().to_string() };
    ui.g.text(&path, card.x + 24.0, card.y + 22.0, card.w - 220.0, 16.0, Weight::Semi, Align::Left, TEXT);
    let (msg, col) = match &app.folder {
        Folder::Ok => (model::folder_message(&app.folder), GOOD),
        Folder::Empty => (model::folder_message(&app.folder), MUTED),
        f => (model::folder_message(f), BAD),
    };
    ui.g.text(&msg, card.x + 24.0, card.y + 52.0, card.w - 220.0, 14.0, Weight::Regular, Align::Left, col);
    ui.secondary_button("Choose folder…", Rect::new(card.x + card.w - 176.0, card.y + 34.0, 152.0, 44.0), Action::ChooseFolder);
    if let Folder::GameInside(p) = &app.folder {
        ui.link("Use that folder", card.x + 24.0, card.y + card.h - 30.0, Action::UseFolder(p.clone()));
    }
    if found_before {
        ui.g.text("Found from your earlier Delusion setup.", PAD, card.y + card.h + 16.0, 600.0, 13.0, Weight::Regular, Align::Left, MUTED);
    }
    ui.primary_button("Continue", Rect::new(WIDTH - PAD - 200.0, HEIGHT - 96.0, 200.0, 52.0), Action::Next, app.folder == Folder::Ok);
}

fn draw_setup(ui: &mut Ui, app: &App) {
    let y = ui.heading(
        "Finish setup",
        "Delusion needs a few files from their publishers. Each is checked against a known fingerprint before it's used.",
        110.0,
    );
    let (rtx, new) = app.nvidia_rtx();
    let list = model::prereqs(rtx, new);
    let mut row_y = y + 18.0;
    let mut required_missing = false;
    for p in &list {
        let installed = app.pkg.installed(p);
        let job = app.installs.get(p.set).cloned().unwrap_or(Job::Idle);
        required_missing |= p.required && !installed;
        let r = Rect::new(PAD, row_y, WIDTH - 2.0 * PAD, 62.0);
        ui.g.fill(r, 12.0, PANEL);
        ui.g.stroke(r, 12.0, LINE, 1.0);
        let (dot, state) = if installed {
            (GOOD, "Installed".to_owned())
        } else if job == Job::Running {
            (ACCENT_A, "Downloading…".to_owned())
        } else if p.required {
            (BAD, "Needed".to_owned())
        } else {
            (MUTED, "Recommended".to_owned())
        };
        ui.g.circle(r.x + 24.0, r.y + 21.0, 5.0, dot);
        ui.g.text(p.label, r.x + 42.0, r.y + 10.0, 380.0, 15.0, Weight::Semi, Align::Left, TEXT);
        let why = match &job {
            Job::Failed(e) if !installed => e.clone(),
            _ => p.why.to_owned(),
        };
        let why_col = if matches!(job, Job::Failed(_)) && !installed { BAD } else { MUTED };
        ui.g.text(&why, r.x + 42.0, r.y + 33.0, r.w - 260.0, 13.0, Weight::Regular, Align::Left, why_col);
        ui.g.text(&state, r.x + r.w - 214.0, r.y + 10.0, 80.0, 12.5, Weight::Semi, Align::Left, dot);
        if !installed && job != Job::Running {
            let label = if matches!(job, Job::Failed(_)) { "Try again" } else { "Install" };
            ui.secondary_button(label, Rect::new(r.x + r.w - 124.0, r.y + 11.0, 104.0, 40.0), Action::Install(p.set));
            ui.g.text(p.size, r.x + r.w - 214.0, r.y + 33.0, 86.0, 11.5, Weight::Regular, Align::Left, MUTED);
        }
        row_y += 70.0;
    }
    let note = if required_missing {
        "Install the items marked Needed to continue. Recommended ones can be added later from Setup."
    } else {
        "You can add or retry anything here later from the home screen."
    };
    ui.g.text(note, PAD, HEIGHT - 84.0, 520.0, 13.0, Weight::Regular, Align::Left, MUTED);
    ui.link("Back", PAD, HEIGHT - 52.0, Action::Back(if app.first_run { Screen::Folder } else { Screen::Home }));
    ui.primary_button("Continue", Rect::new(WIDTH - PAD - 200.0, HEIGHT - 96.0, 200.0, 52.0), Action::Next, !required_missing);
}

fn summary(c: &Choice) -> String {
    let (rw, rh) = c.render();
    let up = match c.upscaler {
        Upscaler::Off => "game's own upscaler".to_owned(),
        u => format!("{} {}", u.label(), c.mode_label()),
    };
    let console = if c.series_s { " · Series S profile" } else { "" };
    let hdr = if c.hdr { " · HDR10" } else { "" };
    format!("{}×{} · {up} (draws {rw}×{rh}) · {} FPS{hdr}{console}", c.output.0, c.output.1, c.frame_rate)
}

/// What each Graphics row does, for its (?).
fn field_help(f: Field) -> &'static str {
    match f {
        Field::Output => "The size of the picture sent to your screen. Match your display for the sharpest image.",
        Field::Upscaler => "DLSS (NVIDIA RTX) or FSR (any card) draws the game smaller and rebuilds it at full size: more FPS for little loss in sharpness. Off uses the game's own upscaler.",
        Field::Mode => "How much smaller the game draws before the upscaler rebuilds it. Quality looks best; Performance is fastest.",
        Field::FrameRate => "The FPS cap. A steady cap feels smoother than a higher, uneven frame rate; on an 8 GB card 30 or 40 is the steadiest.",
        Field::Textures => "Full uses the game's sharpest textures. One or two levels down use less video memory, for cards with 6 GB or less.",
        Field::Console => "Which Xbox the game thinks it runs on. Series S is lighter (lower internal detail); Series X looks better and costs more.",
        Field::Hdr => "HDR10 output for HDR displays. Windows HDR has to be on too.",
        Field::RayTracing => "Hardware uses your card's RT cores (fastest on RTX). Software runs the same rays in shader code, for cards without DXR 1.1. Off skips ray-traced shadows and lighting for the most FPS. Takes effect next start.",
        Field::VramTrim => "Off (recommended): video memory is only freed when the game is done with it, plus a small fixed texture cache, so use stays flat. On: larp also frees memory early whenever use nears your card's budget, which can cause brief stutters. Applies at once.",
        Field::Mfg => "Lets DLSS frame generation run 3x and 4x on RTX 30 and 40 cards, using your own copy of MFG Unlocker's winmm.dll (not included: choose it with the link below). RTX 50 cards have this already. Takes effect next start.",
        Field::Weather => "Fixes weather that stays stuck after missions, seasons that don't advance with the story, and other dynamic-weather bugs. Takes effect next start.",
        Field::Updates => "Looks once a day for a new Delusion release and shows a line on Home. Never updates without asking.",
        Field::Renderer => "",
    }
}

fn draw_settings(ui: &mut Ui, app: &App) {
    let Some(edit) = app.edit.clone() else {
        let y = ui.heading("Checking your PC…", "Looking at your graphics card, processor, memory and display.", 120.0);
        if let Job::Failed(why) = &app.hardware_job {
            ui.g.text(why, PAD, y + 24.0, 640.0, 14.0, Weight::Regular, Align::Left, BAD);
            ui.secondary_button("Check again", Rect::new(PAD, y + 64.0, 150.0, 44.0), Action::RetryHardware);
        }
        return;
    };
    let rec = app.recommended.clone();
    let is_rec = rec.as_ref().is_some_and(|(r, _)| *r == edit);
    let title = if is_rec { "Graphics: recommended for your PC" } else { "Graphics: your settings" };
    let tw = ui.g.width(title, 24.0, Weight::Semi);
    ui.g.text(title, PAD, 82.0, tw + 4.0, 24.0, Weight::Semi, Align::Left, TEXT);
    let why = if is_rec {
        rec.map(|r| r.1).unwrap_or_default()
    } else {
        "You've changed these from the recommendation. Restore recommended (below) puts it back.".into()
    };
    ui.help(PAD + tw + 12.0, 92.0, &why);
    if let Some(h) = &app.hardware {
        let line = format!(
            "{} · {} ({} GB) · {} GB RAM · {} · display {}×{} {} Hz",
            h.cpu.replace("(R)", "").replace("(TM)", "").replace("  ", " "),
            h.gpu_short(),
            (h.vram_mb + 512) / 1024,
            (h.ram_mb + 512) / 1024,
            match h.storage.as_str() {
                "nvme" => "NVMe SSD",
                "ssd" => "SSD",
                "hdd" => "hard drive",
                _ => "drive",
            },
            h.display.0,
            h.display.1,
            h.display.2
        );
        ui.g.text(&line, PAD, 118.0, WIDTH - 2.0 * PAD, 12.5, Weight::Regular, Align::Left, MUTED);
    }
    let windows_hdr = app.hardware.as_ref().is_some_and(|h| h.hdr);
    let picture: Vec<(Field, &str, String)> = vec![
        (Field::Output, "Output resolution", format!("{}×{}", edit.output.0, edit.output.1)),
        (Field::Upscaler, "Upscaler", edit.upscaler.label().to_owned()),
        (
            Field::Mode,
            "Upscaler mode",
            if edit.upscaler == Upscaler::Off { "two-thirds size".into() } else { format!("{} (draws {}×{})", MODES[edit.mode].1, edit.render().0, edit.render().1) },
        ),
        (Field::FrameRate, "Frame-rate target", format!("{} FPS", edit.frame_rate)),
        (Field::Textures, "Texture detail", TEXTURES[edit.textures].1.to_owned()),
        (Field::Console, "Console profile", if edit.series_s { "Xbox Series S (lighter)".into() } else { "Xbox Series X".into() }),
        (
            Field::Hdr,
            "HDR",
            match (edit.hdr, windows_hdr) {
                // This larp has no HDR swap chain yet: `launch.ps1` says so and runs SDR.
                (true, _) if !model::HDR_OUTPUT => "On (this build still shows SDR)".into(),
                (true, true) => "HDR10".into(),
                (true, false) => "HDR10 (turn on Windows HDR to see it)".into(),
                (false, _) => "Off (SDR)".into(),
            },
        ),
        (
            Field::RayTracing,
            "Ray tracing",
            match (app.state.rt_off, app.state.soft_rt) {
                (true, _) => "Off (no ray-traced shadows or lighting)".into(),
                (false, true) => "Software (in shader code)".into(),
                (false, false) => "Hardware (RT cores)".into(),
            },
        ),
    ];
    let extras: Vec<(Field, &str, String)> = vec![
        (
            Field::VramTrim,
            "VRAM trimming",
            match app.game.value("vram_trimming").as_str() {
                "on" => "On (frees memory near the budget)".into(),
                "" => "Off (unavailable: no game settings)".into(),
                _ => "Off".into(),
            },
        ),
        (
            Field::Mfg,
            "MFG Unlocker",
            match (app.state.mfg, app.pkg.mfg_dll().is_file()) {
                (false, _) => "Off".into(),
                (true, true) => "On".into(),
                (true, false) => "On, but no winmm.dll chosen yet".into(),
            },
        ),
        (Field::Weather, "Weather fix", if app.state.weather { "On".into() } else { "Off".into() }),
        (Field::Updates, "Check for updates", if app.state.check_updates { "On (once a day)".into() } else { "Off".into() }),
    ];
    let row_h = 26.0;
    let card = Rect::new(PAD, 140.0, WIDTH - 2.0 * PAD, 12.0 * row_h + 64.0);
    ui.g.fill(card, 16.0, PANEL);
    ui.g.stroke(card, 16.0, LINE, 1.0);
    let mut y = card.y + 10.0;
    for (group, rows) in [("PICTURE", picture), ("MEMORY, FRAME GENERATION AND FIXES", extras)] {
        ui.g.text(group, card.x + 28.0, y + 2.0, 500.0, 11.0, Weight::Semi, Align::Left, ACCENT_A);
        y += 20.0;
        for (f, name, value) in rows {
            let nw = ui.g.width(name, 14.0, Weight::Regular);
            ui.g.text(name, card.x + 28.0, y + 4.0, 260.0, 14.0, Weight::Regular, Align::Left, MUTED);
            ui.help(card.x + 28.0 + nw + 8.0, y + 5.0, field_help(f));
            let left = Rect::new(card.x + 300.0, y, 34.0, 24.0);
            let right = Rect::new(card.x + card.w - 62.0, y, 34.0, 24.0);
            for (r, d, s) in [(left, -1, "‹"), (right, 1, "›")] {
                ui.g.fill(r, 8.0, if ui.hover(r) { Color(0x2A2438, 1.0) } else { Color(0x1E1A28, 1.0) });
                ui.g.label(s, r, 18.0, Weight::Semi, Align::Center, TEXT);
                ui.hits.push((r, Action::Cycle(f, d)));
            }
            ui.g.label(&value, Rect::new(card.x + 340.0, y, card.w - 408.0, 24.0), 14.0, Weight::Semi, Align::Center, TEXT);
            y += row_h;
        }
        y += 4.0;
    }
    let ly = HEIGHT - 50.0;
    let mut x = PAD;
    x += ui.link("Restore recommended", x, ly, Action::Restore) + 28.0;
    if app.state.mfg {
        let label = if app.pkg.mfg_dll().is_file() { "Replace MFG Unlocker's winmm.dll" } else { "Choose MFG Unlocker's winmm.dll" };
        ui.link(label, x, ly, Action::ChooseMfgDll);
    }
    let save = Rect::new(WIDTH - PAD - 220.0, HEIGHT - 82.0, 220.0, 48.0);
    if app.dirty {
        ui.g.text("Unsaved changes", save.x - 150.0, save.y + 15.0, 140.0, 13.0, Weight::Semi, Align::Left, ACCENT_B);
    }
    let label = if app.first_run { "Save and continue" } else { "Save" };
    ui.primary_button(label, save, Action::Next, true);
}

/// Rows of the game settings shown at once.
const GAME_ROWS: usize = 10;

fn draw_game(ui: &mut Ui, app: &App) {
    ui.g.text("Game settings", PAD, 82.0, 600.0, 24.0, Weight::Semi, Align::Left, TEXT);
    ui.g.text(
        "The in-game F10 menu's options. A value you change in the game is kept, never overwritten.",
        PAD,
        118.0,
        WIDTH - 2.0 * PAD,
        12.5,
        Weight::Regular,
        Align::Left,
        MUTED,
    );
    if let Some(e) = &app.game.error {
        ui.g.text(e, PAD, 180.0, WIDTH - 2.0 * PAD, 14.0, Weight::Regular, Align::Left, BAD);
        ui.link("Back", PAD, HEIGHT - 52.0, Action::Back(Screen::Home));
        return;
    }
    let mut x = PAD;
    for (n, (_, name)) in game::SECTIONS.iter().enumerate() {
        let w = if n == app.game.section {
            let w = ui.g.width(name, 14.0, Weight::Semi);
            ui.g.text(name, x, 160.0, w + 2.0, 14.0, Weight::Semi, Align::Left, TEXT);
            w
        } else {
            ui.link(name, x, 160.0, Action::GameSection(n))
        };
        x += w + 28.0;
    }
    let shown = app.game.shown();
    let top = app.game.top.min(shown.len().saturating_sub(GAME_ROWS));
    ui.g.text(
        &format!("{}–{} of {} · scroll for more · tag: when a change made in the game takes effect", top + 1, (top + GAME_ROWS).min(shown.len()), shown.len()),
        x,
        162.0,
        WIDTH - PAD - x,
        11.5,
        Weight::Regular,
        Align::Left,
        MUTED,
    );
    let can = game::Can::of(app.hardware.as_ref(), app.state.mfg && app.pkg.mfg_dll().is_file());
    let card = Rect::new(PAD, 186.0, WIDTH - 2.0 * PAD, GAME_ROWS as f32 * 30.0 + 12.0);
    ui.g.fill(card, 14.0, PANEL);
    ui.g.stroke(card, 14.0, LINE, 1.0);
    let mut y = card.y + 6.0;
    for &i in shown.iter().skip(top).take(GAME_ROWS) {
        let o = &app.game.options[i];
        let idle = app.game.idle(o);
        let value = app.game.value(&o.key);
        let edited = app.game.edits.contains_key(&o.key);
        let lw = ui.g.width(&o.label, 13.5, Weight::Regular).min(250.0);
        ui.g.text(&o.label, card.x + 20.0, y + 7.0, 300.0, 13.5, Weight::Regular, Align::Left, if idle.is_some() { MUTED.a(0.6) } else { TEXT });
        ui.help(card.x + 20.0 + lw + 8.0, y + 7.0, &game_help(app, o, &can));
        let left = Rect::new(card.x + 300.0, y + 1.0, 30.0, 26.0);
        let right = Rect::new(card.x + 706.0, y + 1.0, 30.0, 26.0);
        for (r, d, s) in [(left, -1, "‹"), (right, 1, "›")] {
            ui.g.fill(r, 7.0, if ui.hover(r) { Color(0x2A2438, 1.0) } else { Color(0x1E1A28, 1.0) });
            ui.g.label(s, r, 16.0, Weight::Semi, Align::Center, TEXT);
            ui.hits.push((r, Action::GameCycle(i, d)));
        }
        let shown_value = if value == "default" { format!("default ({})", o.default_is) } else { value.clone() };
        ui.g.label(&shown_value, Rect::new(card.x + 334.0, y, 368.0, 28.0), 13.0, Weight::Semi, Align::Center, if edited { ACCENT_B } else { TEXT });
        let (tag, tone) = match o.when.as_str() {
            "now" => ("at once", GOOD),
            "reset" => ("renderer reload", ACCENT_A),
            _ => ("restart", BAD),
        };
        ui.g.text(tag, card.x + 748.0, y + 8.0, 100.0, 11.5, Weight::Semi, Align::Left, tone);
        y += 30.0;
    }
    if !app.game.edits.is_empty() {
        ui.link(&format!("Discard {} change{}", app.game.edits.len(), if app.game.edits.len() == 1 { "" } else { "s" }), PAD, HEIGHT - 50.0, Action::GameDiscard);
    }
    ui.primary_button("Save", Rect::new(WIDTH - PAD - 220.0, HEIGHT - 82.0, 220.0, 48.0), Action::GameSave, !app.game.edits.is_empty());
}

/// What a game setting does, when a change made in the game takes effect, and anything
/// that stops it here: its (?).
fn game_help(app: &App, o: &game::GameOption, can: &game::Can) -> String {
    let mut notes = vec![o.about.clone(), format!("Changed in the game: {}.", o.when_text.to_lowercase().trim_end_matches('.'))];
    if let Some(n) = app.game.idle(o) {
        notes.push(format!("Now: {}.", n.trim_end_matches('.')));
    }
    let value_of = |k: &str| app.game.value(k);
    let blocked: Vec<String> = o.values.iter().filter_map(|v| can.not_here(&o.key, v, &value_of).map(|why| format!("{v}: {why}"))).collect();
    if !blocked.is_empty() {
        notes.push(format!("Not on this PC: {}.", blocked.join("; ")));
    }
    if let Some(t) = &o.invalid {
        notes.push(format!("The file holds `{t}`, not a value of this setting; it's ignored."));
    }
    if o.key == "frame_rate" {
        let fixed = model::read_ini(&app.pkg.options()).get("frame_rate").cloned().filter(|v| v != "default");
        if let Some(f) = fixed {
            notes.push(format!("options.ini fixes it at {f}, which wins until Graphics is saved."));
        }
    }
    notes.join("\n\n")
}

fn draw_home(ui: &mut Ui, app: &App) {
    ui.g.text("Ready when you are.", PAD, 120.0, 700.0, 34.0, Weight::Semi, Align::Left, TEXT);
    let line = match app.current() {
        Some(c) => format!("{} · {}{}", c.preset, summary(&c), if app.state.vulkan { " · Vulkan test first" } else { "" }),
        None => match &app.hardware_job {
            Job::Failed(why) => why.clone(),
            _ => "Checking your PC…".into(),
        },
    };
    ui.g.text(&line, PAD, 170.0, 760.0, 15.0, Weight::Regular, Align::Left, MUTED);
    ui.primary_button("Play", Rect::new(PAD, 220.0, 300.0, 68.0), Action::Play, app.current().is_some() && app.updating != Job::Running);
    // What's on, at a glance; each opens Graphics.
    let rt = match (app.state.rt_off, app.state.soft_rt) {
        (true, _) => "Off",
        (false, true) => "Software",
        (false, false) => "Hardware",
    };
    let pills = [
        format!("Ray tracing: {rt}"),
        format!("VRAM trimming: {}", if app.game.value("vram_trimming") == "on" { "On" } else { "Off" }),
        format!("MFG Unlocker: {}", if app.state.mfg { "On" } else { "Off" }),
        format!("Weather fix: {}", if app.state.weather { "On" } else { "Off" }),
    ];
    let mut x = PAD;
    for p in &pills {
        let w = ui.g.width(p, 12.5, Weight::Semi) + 24.0;
        let r = Rect::new(x, 312.0, w, 28.0);
        let hot = ui.hover(r);
        ui.g.fill(r, 14.0, if hot { Color(0x221D2E, 1.0) } else { PANEL });
        ui.g.stroke(r, 14.0, if hot { ACCENT_A.a(0.6) } else { LINE }, 1.0);
        ui.g.label(p, r, 12.5, Weight::Semi, Align::Center, if hot { ACCENT_A } else { TEXT.a(0.85) });
        ui.hits.push((r, Action::Go(Screen::Settings)));
        x += w + 10.0;
    }
    draw_update_line(ui, app, 370.0);
    ui.g.text(
        "Everything else is in the tabs above. Hover a (?) to see what an option does.",
        PAD,
        HEIGHT - 52.0,
        WIDTH - 2.0 * PAD,
        13.0,
        Weight::Regular,
        Align::Left,
        MUTED,
    );
}

fn draw_tools(ui: &mut Ui, app: &App) {
    ui.g.text("Help & tools", PAD, 82.0, 600.0, 24.0, Weight::Semi, Align::Left, TEXT);
    ui.g.text("If something goes wrong, start with Fix launch problems.", PAD, 118.0, 700.0, 13.0, Weight::Regular, Align::Left, MUTED);
    let folder = if app.game_dir.as_os_str().is_empty() { "No game folder chosen yet.".to_owned() } else { app.game_dir.display().to_string() };
    let cards: [(&str, String, Action); 6] = [
        (
            "Fix launch problems",
            "Unblocks downloaded files, puts the game on your fast GPU and checks DirectX 12. Run it if the game won't start.".into(),
            Action::Check,
        ),
        ("Downloads", "DLSS, FSR and the other files Delusion fetches from their publishers. Install or retry them.".into(), Action::Go(Screen::Setup)),
        ("Game folder", format!("Where game_scarlett_master.exe is. Change it if you moved the game. Now: {folder}"), Action::Go(Screen::Folder)),
        ("Open the log", "The last run's log (logs\\play.log). Attach it when you report a problem.".into(), Action::OpenLog),
        ("Open the Delusion folder", "Settings files, caches, saves and backups all live here.".into(), Action::OpenFolder),
        ("Saves & caches", "Copy saves, settings and caches in from another install, or export them for another PC.".into(), Action::Go(Screen::Transfer)),
    ];
    let (w, h, gap) = ((WIDTH - 2.0 * PAD - 16.0) / 2.0, 112.0, 16.0);
    for (n, (title, body, a)) in cards.into_iter().enumerate() {
        let r = Rect::new(PAD + (n % 2) as f32 * (w + gap), 148.0 + (n / 2) as f32 * (h + gap), w, h);
        ui.card_button(r, title, &body, a);
    }
}

fn draw_transfer(ui: &mut Ui, app: &App) {
    let t = &app.transfer;
    ui.g.text("Saves & caches", PAD, 82.0, 600.0, 24.0, Weight::Semi, Align::Left, TEXT);
    ui.g.text(
        "Copy your saves, settings and caches in from another Delusion or larp install, or export them to a folder to take to another PC. Nothing is deleted.",
        PAD,
        118.0,
        WIDTH - 2.0 * PAD,
        13.0,
        Weight::Regular,
        Align::Left,
        MUTED,
    );
    let running = t.job == Job::Running;
    let source_scan = t.source.as_ref().and_then(|s| s.1);
    let card = Rect::new(PAD, 160.0, WIDTH - 2.0 * PAD, 4.0 * 44.0 + 32.0);
    ui.g.fill(card, 16.0, PANEL);
    ui.g.stroke(card, 16.0, LINE, 1.0);
    ui.g.text("THIS INSTALL", card.x + card.w - 360.0, card.y + 12.0, 160.0, 11.0, Weight::Semi, Align::Left, ACCENT_A);
    if t.source.is_some() {
        ui.g.text("THE OTHER INSTALL", card.x + card.w - 180.0, card.y + 12.0, 160.0, 11.0, Weight::Semi, Align::Left, ACCENT_A);
    }
    for (i, (_, name, help, _)) in transfer::ITEMS.iter().enumerate() {
        let y = card.y + 30.0 + i as f32 * 44.0;
        let row = Rect::new(card.x + 12.0, y, card.w - 24.0, 40.0);
        let nw = ui.g.width(name, 14.5, Weight::Semi);
        let hot = !running && ui.hover(row);
        if hot {
            ui.g.fill(row, 10.0, Color(0x1D1928, 1.0));
        }
        // after the row's highlight, so it isn't painted over
        ui.help(card.x + 62.0 + nw + 8.0, y + 12.0, help);
        let bx = Rect::new(card.x + 24.0, y + 10.0, 20.0, 20.0);
        if t.chosen[i] {
            ui.g.gradient(bx, 6.0, ACCENT_A, ACCENT_B);
            ui.g.label("✓", bx, 13.0, Weight::Bold, Align::Center, ON_ACCENT);
        } else {
            ui.g.stroke(bx, 6.0, if hot { ACCENT_A } else { MUTED.a(0.7) }, 1.4);
        }
        ui.g.text(name, card.x + 62.0, y + 10.0, nw + 4.0, 14.5, Weight::Semi, Align::Left, if t.chosen[i] { TEXT } else { MUTED });
        let here = match t.here {
            Some(s) => transfer::size_text(s[i]),
            None => "counting…".into(),
        };
        ui.g.text(&here, card.x + card.w - 360.0, y + 12.0, 170.0, 13.0, Weight::Regular, Align::Left, MUTED);
        if t.source.is_some() {
            let there = match source_scan {
                Some(s) => transfer::size_text(s[i]),
                None => "counting…".into(),
            };
            ui.g.text(&there, card.x + card.w - 180.0, y + 12.0, 170.0, 13.0, Weight::Regular, Align::Left, TEXT.a(0.9));
        }
        if !running {
            ui.hits.push((row, Action::TransferToggle(i)));
        }
    }
    let y = card.y + card.h + 22.0;
    let any = t.chosen.iter().any(|&c| c);
    if running {
        ui.g.text(&t.status, PAD, y, WIDTH - 2.0 * PAD, 14.0, Weight::Regular, Align::Left, TEXT);
        ui.g.text("Keep Delusion open until it finishes.", PAD, y + 24.0, 600.0, 12.5, Weight::Regular, Align::Left, MUTED);
        return;
    }
    if let Some((root, scan)) = &t.source {
        ui.g.text(&format!("Copy from: {}", root.display()), PAD, y, WIDTH - 2.0 * PAD, 14.0, Weight::Semi, Align::Left, TEXT);
        let has = scan.is_some_and(|s| s.iter().zip(t.chosen).any(|(x, c)| c && x.is_some()));
        let note = match scan {
            None => "Counting what it holds…",
            Some(_) if !has => "It has none of the ticked items.",
            Some(_) => "Your current saves and settings are backed up to backups\\ first. Close the game before copying.",
        };
        ui.g.text(note, PAD, y + 24.0, WIDTH - 2.0 * PAD - 280.0, 12.5, Weight::Regular, Align::Left, MUTED);
        ui.link("Cancel", PAD, HEIGHT - 50.0, Action::TransferCancel);
        ui.primary_button("Copy into this install", Rect::new(WIDTH - PAD - 260.0, HEIGHT - 82.0, 260.0, 48.0), Action::TransferImport, has && any);
    } else {
        let mut x = PAD;
        let b = |ui: &mut Ui, x: &mut f32, label: &str, a: Action| {
            let w = ui.g.width(label, 14.0, Weight::Semi) + 40.0;
            ui.secondary_button(label, Rect::new(*x, y, w, 44.0), a);
            *x += w + 12.0;
        };
        b(ui, &mut x, "Copy in from a folder…", Action::TransferPick);
        if transfer::plain_larp().is_some_and(|p| !p.starts_with(&app.pkg.root)) {
            b(ui, &mut x, "Copy in from larp (AppData)", Action::TransferPlain);
        }
        if any {
            b(ui, &mut x, "Export to a folder…", Action::TransferExport);
        }
        let hint = "Pick another Delusion folder, a larp data folder or an earlier export. Copying in asks nothing more: check the ticks first.";
        ui.g.text(hint, PAD, y + 58.0, WIDTH - 2.0 * PAD, 12.5, Weight::Regular, Align::Left, MUTED);
    }
    if let Some(r) = &t.result {
        let (text, c) = match r {
            Ok(m) => (m.as_str(), GOOD),
            Err(e) => (e.as_str(), BAD),
        };
        ui.g.text(text, PAD, HEIGHT - 118.0, WIDTH - 2.0 * PAD, 12.5, Weight::Regular, Align::Left, c);
    }
}

/// The quiet update line under Play: never a dialog.
fn draw_update_line(ui: &mut Ui, app: &App, y: f32) {
    let sep = |ui: &mut Ui, x: f32| ui.g.text("·", x, y, 12.0, 14.0, Weight::Regular, Align::Left, MUTED);
    match &app.updating {
        Job::Running => {
            ui.g.text(&app.update_status, PAD, y, 700.0, 14.0, Weight::Regular, Align::Left, MUTED);
        }
        Job::Failed(why) => {
            let h = ui.g.text(why, PAD, y, 760.0, 14.0, Weight::Regular, Align::Left, BAD);
            let mut x = PAD;
            x += ui.link("Try again", x, y + h + 10.0, Action::Update) + 28.0;
            ui.link("Update later", x, y + h + 10.0, Action::UpdateLater);
        }
        Job::Idle => {
            let Some(v) = app.update_offer() else { return };
            let text = format!("Delusion {v} is out");
            let w = ui.g.width(&text, 14.0, Weight::Regular);
            ui.g.text(&text, PAD, y, w + 2.0, 14.0, Weight::Regular, Align::Left, MUTED);
            let mut x = PAD + w + 10.0;
            sep(ui, x);
            x += 18.0;
            x += ui.link("Update", x, y, Action::Update) + 10.0;
            sep(ui, x);
            x += 18.0;
            ui.link("Update later", x, y, Action::UpdateLater);
        }
    }
}

/// Sets its flag when dropped: the launch watcher stops when the game ends, however it ends.
struct DoneOnDrop(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for DoneOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn draw_running(ui: &mut Ui, app: &App) {
    if app.vulkan_running {
        ui.heading("Testing Vulkan…", "A test window opens for a few seconds and shows a slowly changing colour. Leave it in front.", 150.0);
    } else if !app.launch_status.is_empty() {
        let y = ui.heading(
            "Getting the game ready…",
            "After an update or a driver change, Delusion prepares the game's shaders before it opens: usually a minute or two, longer the first time. The game opens by itself when it's done.",
            150.0,
        );
        ui.g.text(&app.launch_status, PAD, y + 28.0, WIDTH - 2.0 * PAD, 13.0, Weight::Regular, Align::Left, ACCENT_A);
    } else {
        ui.heading("Delusion is running", "This window comes back when the game closes.", 150.0);
    }
}

fn draw_failed(ui: &mut Ui, app: &App) {
    let Some(f) = app.failure.clone() else { return };
    let y = ui.heading(&f.headline, &f.step, 140.0);
    let (label, action) = match f.fix {
        Fix::ChooseFolder => ("Choose game folder", Action::Go(Screen::Folder)),
        Fix::Setup => ("Open setup", Action::Go(Screen::Setup)),
        Fix::Settings8Gb => ("Open settings", Action::Go(Screen::Settings)),
        Fix::OpenLog => ("Play again", Action::Play),
        Fix::CheckGpu => ("Check for launch problems", Action::Check),
    };
    ui.secondary_button("Open log", Rect::new(PAD, y + 36.0, 150.0, 46.0), Action::OpenLog);
    ui.link("Back to home", PAD, HEIGHT - 52.0, Action::Go(Screen::Home));
    ui.primary_button(label, Rect::new(WIDTH - PAD - 240.0, HEIGHT - 96.0, 240.0, 52.0), action, true);
}

fn draw_check(ui: &mut Ui, app: &App) {
    let running = app.check_job == Job::Running;
    let Some(r) = &app.check else {
        ui.heading(
            "Checking for launch problems…",
            "Unblocking downloaded files, setting the game to your high-performance GPU and asking each graphics card for DirectX 12.",
            140.0,
        );
        return;
    };
    let (title, body) = match r.worst() {
        gpufix::Mark::Ok => ("No launch problems found", "Everything the game needs to start is in place."),
        gpufix::Mark::Fixed => ("Launch problems fixed", "Press Play to try again."),
        gpufix::Mark::Warn => ("Mostly fine", "The game should start; the notes below may still matter."),
        gpufix::Mark::Bad => ("Something still needs you", "The red line below says what to do."),
    };
    let mut y = ui.heading(title, body, 120.0) + 24.0;
    for (mark, line) in &r.lines {
        let (sign, col) = match mark {
            gpufix::Mark::Ok => ("✓", GOOD),
            gpufix::Mark::Fixed => ("✓", ACCENT_A),
            gpufix::Mark::Warn => ("!", Color(0xFDE68A, 1.0)),
            gpufix::Mark::Bad => ("✕", BAD),
        };
        ui.g.text(sign, PAD, y, 20.0, 15.0, Weight::Semi, Align::Left, col);
        let h = ui.g.text(line, PAD + 26.0, y, WIDTH - 2.0 * PAD - 26.0, 14.0, Weight::Regular, Align::Left, TEXT);
        y += h.max(18.0) + 10.0;
    }
    if r.nvidia_needs_admin {
        let label = if running { "Waiting for Windows…" } else { "Set NVIDIA shader cache (admin)" };
        ui.secondary_button(label, Rect::new(PAD, y + 8.0, 300.0, 44.0), Action::NvidiaAdmin);
    }
    let mut x = PAD;
    x += ui.link("Back to home", x, HEIGHT - 52.0, Action::Go(Screen::Home)) + 28.0;
    ui.link("Check again", x, HEIGHT - 52.0, Action::Check);
    ui.primary_button("Play", Rect::new(WIDTH - PAD - 200.0, HEIGHT - 96.0, 200.0, 52.0), Action::Play, !running && app.current().is_some());
}

fn draw_vulkan(ui: &mut Ui, app: &App) {
    let (title, body, col) = match &app.vulkan_for_launch {
        Some(Ok(s)) => (
            "Vulkan works on your GPU",
            format!("{s} Delusion can't draw the game with Vulkan yet (it reached milestone 1 of the experimental backend), so the game starts with the default renderer."),
            GOOD,
        ),
        Some(Err(e)) => ("Vulkan couldn't start", format!("{e} You can play now with the default renderer."), BAD),
        None => return,
    };
    ui.g.text(title, PAD, 140.0, 760.0, 30.0, Weight::Semi, Align::Left, TEXT);
    ui.g.text(&body, PAD, 192.0, 720.0, 15.0, Weight::Regular, Align::Left, col.a(0.95));
    ui.link("Back to home", PAD, HEIGHT - 52.0, Action::Go(Screen::Home));
    ui.primary_button("Launch with default renderer", Rect::new(WIDTH - PAD - 300.0, HEIGHT - 96.0, 300.0, 52.0), Action::LaunchDefault, true);
}

fn paint(hwnd: HWND, app: &mut App) {
    if app.gfx.is_none() {
        app.gfx = Gfx::new().ok();
    }
    let Some(mut g) = app.gfx.take() else { return };
    // SAFETY: our window.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
    if g.begin(hwnd, dpi, BG).is_ok() {
        let mut ui = Ui { g: &mut g, hits: Vec::new(), primary: None, mouse: app.mouse, tip: None };
        draw_chrome(&mut ui, app);
        match app.screen {
            Screen::Folder => draw_folder(&mut ui, app),
            Screen::Setup => draw_setup(&mut ui, app),
            Screen::Settings => draw_settings(&mut ui, app),
            Screen::Home => draw_home(&mut ui, app),
            Screen::Running => draw_running(&mut ui, app),
            Screen::Failed => draw_failed(&mut ui, app),
            Screen::Vulkan => draw_vulkan(&mut ui, app),
            Screen::Check => draw_check(&mut ui, app),
            Screen::Game => draw_game(&mut ui, app),
            Screen::Transfer => draw_transfer(&mut ui, app),
            Screen::Tools => draw_tools(&mut ui, app),
        }
        if let Some(n) = &app.notice {
            let w = ui.g.width(n, 13.0, Weight::Regular) + 32.0;
            let r = Rect::new((WIDTH - w) / 2.0, 70.0, w, 34.0);
            ui.g.fill(r, 17.0, Color(0x221D2E, 1.0));
            ui.g.label(n, r, 13.0, Weight::Regular, Align::Center, TEXT);
        }
        // The help under the mouse, or the one it moved onto; over everything, and its panel
        // first among the hits so what lies under it isn't hovered or clicked through it.
        let kept = app.tip.as_ref().filter(|(s, _, panel, _)| *s == app.screen && panel.contains(app.mouse)).map(|(_, at, _, t)| (*at, t.clone()));
        app.tip = match ui.tip.take().or(kept) {
            Some((at, text)) => {
                let panel = draw_tip(&mut ui, at, &text);
                ui.hits.insert(0, (panel, Action::Help));
                Some((app.screen, at, panel, text))
            }
            None => None,
        };
        app.hits = std::mem::take(&mut ui.hits);
        app.primary = ui.primary.take();
        g.end();
    }
    app.gfx = Some(g);
}

// ---- window -----------------------------------------------------------------

fn pick_folder(hwnd: HWND, start: &std::path::Path) -> Option<PathBuf> {
    // SAFETY: the shell's folder picker, on this (COM apartment) thread.
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        let _ = dialog.SetTitle(w!("Choose the game folder (the one with game_scarlett_master.exe)"));
        if start.is_dir()
            && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(start.as_os_str()), None)
        {
            let _ = dialog.SetFolder(&item);
        }
        dialog.Show(Some(hwnd)).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path.map(PathBuf::from)
    }
}

/// The shell's file picker for one `.dll`.
fn pick_file(hwnd: HWND, title: PCWSTR) -> Option<PathBuf> {
    // SAFETY: the shell's file picker, on this (COM apartment) thread.
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST).ok()?;
        let _ = dialog.SetTitle(title);
        let types = [
            windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC { pszName: w!("winmm.dll"), pszSpec: w!("winmm.dll") },
            windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC { pszName: w!("Libraries"), pszSpec: w!("*.dll") },
        ];
        let _ = dialog.SetFileTypes(&types);
        dialog.Show(Some(hwnd)).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path.map(PathBuf::from)
    }
}

fn window() -> HWND {
    HWND(HWND_RAW.load(Ordering::Relaxed) as *mut _)
}

fn minimize_window() {
    // SAFETY: our window.
    let _ = unsafe { ShowWindow(window(), SW_MINIMIZE) };
}

fn restore_window() {
    // SAFETY: our window.
    unsafe {
        let _ = ShowWindow(window(), SW_RESTORE);
        let _ = SetForegroundWindow(window());
    }
}

fn to_dip(hwnd: HWND, lparam: LPARAM) -> (f32, f32) {
    // SAFETY: our window.
    let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
    let x = (lparam.0 & 0xffff) as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xffff) as i16 as f32;
    (x / scale, y / scale)
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let handled = APP.with(|cell| {
        let Ok(mut slot) = cell.try_borrow_mut() else { return None };
        let app = slot.as_mut()?;
        match msg {
            WM_PAINT => {
                paint(hwnd, app);
                // SAFETY: our window.
                let _ = unsafe { ValidateRect(Some(hwnd), None) };
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                let p = to_dip(hwnd, lparam);
                let before = app.hits.iter().position(|(r, _)| r.contains(app.mouse));
                let after = app.hits.iter().position(|(r, _)| r.contains(p));
                app.mouse = p;
                // SAFETY: the system cursors.
                unsafe {
                    let cursor = if after.is_some() { IDC_HAND } else { IDC_ARROW };
                    SetCursor(LoadCursorW(None, cursor).ok());
                }
                if before != after {
                    // SAFETY: our window.
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
                Some(LRESULT(0))
            }
            WM_SETCURSOR if (lparam.0 & 0xffff) as u32 == HTCLIENT => Some(LRESULT(1)),
            WM_MOUSEWHEEL if app.screen == Screen::Game => {
                let delta = ((wparam.0 >> 16) & 0xffff) as u16 as i16;
                drop(slot);
                run_action(hwnd, Action::GameScroll(if delta > 0 { -3 } else { 3 }));
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let p = to_dip(hwnd, lparam);
                let hit = app.hits.iter().find(|(r, _)| r.contains(p)).map(|(_, a)| a.clone());
                if let Some(a) = hit {
                    drop(slot);
                    run_action(hwnd, a);
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN if wparam.0 == VK_RETURN.0 as usize => {
                if let Some(a) = app.primary.clone() {
                    drop(slot);
                    run_action(hwnd, a);
                }
                Some(LRESULT(0))
            }
            WM_EVENT => {
                let events: Vec<Event> = std::mem::take(&mut *INBOX.lock().unwrap_or_else(|e| e.into_inner()));
                for e in events {
                    app.on_event(e);
                }
                app.maybe_check_for_update();
                // the Settings screen opened before the PC was checked
                if app.screen == Screen::Settings && app.edit.is_none() {
                    app.edit = app.current();
                }
                // SAFETY: our window.
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                Some(LRESULT(0))
            }
            WM_GETMINMAXINFO => None,
            _ => None,
        }
    });
    if let Some(r) = handled {
        return r;
    }
    if msg == WM_DESTROY {
        // SAFETY: ends our message loop.
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    // SAFETY: the default handling.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Acts outside the window procedure's borrow (an action may open a modal
/// dialog, which sends messages back here).
fn run_action(hwnd: HWND, a: Action) {
    if a == Action::ChooseMfgDll {
        let picked = pick_file(hwnd, w!("Choose your MFG Unlocker winmm.dll"));
        APP.with(|c| {
            if let (Some(app), Some(file)) = (c.borrow_mut().as_mut(), picked) {
                let name_ok = file.file_name().is_some_and(|n| n.eq_ignore_ascii_case("winmm.dll"));
                app.notice = Some(if !name_ok {
                    "That isn't a winmm.dll. MFG Unlocker ships as winmm.dll.".into()
                } else {
                    match model::install_mfg(&app.pkg, &file) {
                        Ok(()) => {
                            app.state.mfg = true;
                            "MFG Unlocker's winmm.dll copied into the package. Save to keep it on.".into()
                        }
                        Err(e) => format!("Couldn't copy it ({e})."),
                    }
                });
            }
        });
    } else if a == Action::TransferPick || a == Action::TransferExport {
        let export = a == Action::TransferExport;
        let start = transfer::plain_larp().unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()));
        let picked = pick_folder(hwnd, &start);
        APP.with(|c| {
            if let (Some(app), Some(dir)) = (c.borrow_mut().as_mut(), picked) {
                if export {
                    app.export(dir);
                } else {
                    match transfer::root_of(&dir) {
                        Some(root) => app.set_source(root),
                        None => app.notice = Some("No Delusion or larp saves or caches in that folder.".into()),
                    }
                }
            }
        });
    } else if a == Action::ChooseFolder {
        let start = APP.with(|c| c.borrow().as_ref().map(|a| a.game_dir.clone())).unwrap_or_default();
        let picked = pick_folder(hwnd, &start);
        APP.with(|c| {
            if let (Some(app), Some(dir)) = (c.borrow_mut().as_mut(), picked) {
                app.set_folder(dir);
            }
        });
    } else {
        APP.with(|c| {
            if let Some(app) = c.borrow_mut().as_mut() {
                app.act(a, hwnd);
                app.maybe_check_for_update();
            }
        });
    }
    // SAFETY: our window.
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

fn main() {
    // SAFETY: process and thread set-up before any window exists.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    // Started by an update: the old launcher is closing, so wait for it.
    let after_update = std::env::args().any(|a| a == "--after-update");
    // One launcher at a time: a second start brings the first one forward.
    // SAFETY: a named mutex held for the life of the process; window lookups.
    unsafe {
        let mut _held = CreateMutexW(None, false, w!("DelusionLauncherSingleInstance"));
        for _ in 0..if after_update { 40 } else { 0 } {
            if GetLastError() != ERROR_ALREADY_EXISTS {
                break;
            }
            if let Ok(h) = _held {
                let _ = CloseHandle(h);
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
            _held = CreateMutexW(None, false, w!("DelusionLauncherSingleInstance"));
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(other) = FindWindowW(w!("DelusionLauncher"), None) {
                let _ = ShowWindow(other, SW_RESTORE);
                let _ = SetForegroundWindow(other);
            }
            return;
        }
        std::mem::forget(_held);
    }
    let root = Package::find().root;
    std::thread::spawn(move || update::cleanup_at_start(&root));
    APP.with(|c| {
        let mut app = App::new();
        if after_update {
            app.notice = Some(format!("Delusion updated to {}.", update::current()));
        }
        *c.borrow_mut() = Some(app);
    });
    // SAFETY: plain window creation and the message loop of this thread.
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
            lpszClassName: w!("DelusionLauncher"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("DelusionLauncher"),
            w!("Delusion"),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            WIDTH as i32,
            HEIGHT as i32,
            None,
            None,
            Some(instance.into()),
            None,
        ) else {
            return;
        };
        HWND_RAW.store(hwnd.0 as isize, Ordering::Relaxed);
        // size the client area to WIDTH x HEIGHT DIPs at this monitor's DPI
        let dpi = GetDpiForWindow(hwnd).max(96);
        let mut r = RECT { left: 0, top: 0, right: (WIDTH * dpi as f32 / 96.0) as i32, bottom: (HEIGHT * dpi as f32 / 96.0) as i32 };
        let _ = AdjustWindowRectExForDpi(&mut r, style, false, WINDOW_EX_STYLE(0), dpi);
        // centred in the work area of its monitor
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let (x, y) = if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            let a = mi.rcWork;
            (a.left + ((a.right - a.left - w) / 2).max(0), a.top + ((a.bottom - a.top - h) / 2).max(0))
        } else {
            (CW_USEDEFAULT, CW_USEDEFAULT)
        };
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER);
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark).cast(), 4);
        let caption: u32 = 0x00110A0C; // COLORREF of BG
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, (&raw const caption).cast(), 4);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}


