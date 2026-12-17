//! The Delusion launcher. First run: choose the game folder, finish setup,
//! confirm the recommended settings, play. Later runs open on a home
//! screen with one Play button. Everything it sets is written to the files
//! the game and `series-x.cmd` already read (`model`), so both ways of
//! starting agree.

#![windows_subsystem = "windows"]

mod cache_transfer;
mod controller;
#[path = "../../crates/larp-core/src/controller_bindings.rs"]
mod controller_bindings;
mod controls;
mod game;
mod frame_prompt;
mod launch_control;
mod gfx;
mod gpufix;
#[path = "../../crates/larp-core/src/localization.rs"]
mod i18n;
#[path = "../../crates/larp-core/src/languages.rs"]
mod languages;
mod model;
#[path = "../../crates/larp-core/src/mods.rs"]
mod mod_catalog;
mod mods;
mod recommend;
mod save_transfer;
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

use controller_bindings::{Button, Family, Mapping};
use gfx::{Align, Color, Gfx, Rect, Weight};
use model::{Folder, Package, State};
use recommend::{Choice, FRAME_RATES, Hardware, MODES, OUTPUTS, TEXTURES, Upscaler};
use tasks::{Event, Fix, LaunchStage};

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
    Controls,
    Mods,
    Languages,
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
    Launch(model::LaunchSetting),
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
    GraphicsAdvanced(bool),
    Performance,
    FrameOptions,
    EditTimeline,
    Restore,
    Play,
    LaunchDefault,
    CancelLaunch,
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
    ControlsPage(usize),
    ControlsCapture(&'static str, usize),
    ControlsKey(u16),
    ControlsAdjust(&'static str, i32),
    ControlsRestore,
    ControlsSave,
    ControllerFamily(Family),
    PromptStyle(i32),
    ControllerCapture(Button),
    ControllerCancel,
    ControllerRestore,
    ControllerSave,
    ModsImport,
    SelectLauncherLanguage(&'static str),
    SelectGameLanguage(&'static str),
    ModsFolder,
    ModsRefresh,
    ModsScroll(i32),
    ModChange(String, mod_catalog::Change),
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
    launch_settings: model::LaunchSettings,
    graphics_advanced: bool,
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
    launch_stage: LaunchStage,
    close_after_launch: bool,
    launch_control: Option<std::sync::Arc<launch_control::LaunchControl>>,
    launch_animation: std::time::Instant,
    /// The launch-problem check: its report, and whether a step is running.
    check: Option<gpufix::Report>,
    check_job: Job,
    /// The game settings as read (`settings.ini` through `larp settings`) and their edits.
    game: game::Page,
    controls: controls::Page,
    controller: controller::Page,
    mod_list: Vec<mod_catalog::Entry>,
    mods_top: usize,
    mod_importing: bool,
    language: i18n::Locale,
    game_language: Option<&'static str>,
    language_return: Screen,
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
const CONTROLLER_PAGE: usize = 5;
const CONTROLLER_TIMER: usize = 1;
const LAUNCH_TIMER: usize = 2;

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
        let language = i18n::Locale::from_tag(
            model::read_ini(&pkg.state_file()).get("launcher_language").map(String::as_str).unwrap_or("en-US"),
        );
        let game_language = opts.get("game_language").and_then(|tag| languages::game_tag(tag));
        let game_dir = PathBuf::from(opts.get("game_dir").cloned().unwrap_or_default());
        let folder = model::check_folder(&game_dir);
        let initial_launch_settings = model::LaunchSettings::load(&pkg);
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
            launch_settings: initial_launch_settings,
            graphics_advanced: false,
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
            launch_stage: LaunchStage::Playing,
            launch_control: None,
            close_after_launch: false,
            launch_animation: std::time::Instant::now(),
            check: None,
            check_job: Job::Idle,
            game: game::Page::default(),
            controls: controls::Page::default(),
            controller: controller::Page::default(),
            mod_list: Vec::new(),
            mods_top: 0,
            mod_importing: false,
            language,
            game_language,
            language_return: screen,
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
        if !cfg!(feature = "release-updates") || self.screen != Screen::Home || !self.state.check_updates || self.update_checked_now {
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
        (cfg!(feature = "release-updates") && self.state.check_updates && update::is_newer(v, update::current()) && update::now() >= self.state.update_later).then_some(v)
    }

    fn probe_hardware(&mut self) {
        self.hardware_job = Job::Running;
        let (larp, dir) = (self.pkg.larp(), self.game_dir.clone());
        spawn(move || Event::Hardware(tasks::hardware(&larp, &dir)));
    }

    /// The settings in force: the player's own, else the recommendation.
    fn current(&self) -> Option<Choice> {
        let mut choice = self.state.custom.clone().or_else(|| self.recommended.as_ref().map(|r| r.0.clone()))?;
        choice.hdr = model::hdr_enabled(&self.pkg);
        Some(choice)
    }

    fn nvidia_rtx(&self) -> (bool, bool) {
        let Some(h) = &self.hardware else { return (false, false) };
        let rtx = h.vendor == recommend::NVIDIA && h.gpu.to_ascii_uppercase().contains("RTX");
        let new = ["RTX 40", "RTX 50"].iter().any(|s| h.gpu.to_ascii_uppercase().contains(s));
        (rtx, rtx && new)
    }

    fn frame_capabilities(&self, _hdr: bool) -> game::Can {
        game::Can::of(
            self.hardware.as_ref(),
            self.state.mfg && self.pkg.mfg_dll().is_file(),
            !self.state.mfg && self.pkg.streamline_installed(),
        )
    }

    fn on_event(&mut self, e: Event) {
        match e {
            Event::Hardware(Ok(h)) => {
                self.recommended = Some(recommend::recommend(&h));
                self.hardware = Some(h);
                self.hardware_job = Job::Idle;
            }
            Event::Hardware(Err(why)) => self.hardware_job = Job::Failed(why),
            Event::ModImported(result) => {
                self.mod_importing = false;
                self.refresh_mods();
                self.notice = Some(match result {
                    Ok(name) => format!("Installed {name}. Enable it in the Mods tab."),
                    Err(error) => format!("Couldn't import mod ({error})."),
                });
            }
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
                self.set_launch_stage(LaunchStage::Playing);
                let cancelled = code == tasks::LAUNCH_CANCELLED
                    && self.launch_control.as_ref().is_some_and(|control| control.cancelled());
                self.launch_control = None;
                if std::mem::take(&mut self.close_after_launch) {
                    // Return to the window procedure before destroying the window.
                    unsafe { let _ = PostMessageW(Some(window()), WM_CLOSE, WPARAM(0), LPARAM(0)); }
                    return;
                }
                restore_window();
                if code == tasks::LAUNCH_BUSY {
                    self.screen = Screen::Home;
                    self.notice = Some("This installation is already preparing shaders or running the game.".into());
                } else if cancelled {
                    self.screen = Screen::Home;
                    self.notice = Some("Launch cancelled.".into());
                } else if code == 0 {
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
            Event::LaunchProgress(stage) => {
                if self.screen == Screen::Running
                    && !matches!(self.launch_stage, LaunchStage::Playing | LaunchStage::Cancelling)
                {
                    self.set_launch_stage(stage);
                }
            }
            Event::GameStarted => {
                if self.screen == Screen::Running && self.launch_stage != LaunchStage::Playing {
                    self.set_launch_stage(LaunchStage::Playing);
                    minimize_window();
                }
            }
            Event::NvidiaDone(r) => {
                self.check_job = Job::Idle;
                match r {
                    Ok(s) => {
                        if let Some(c) = &mut self.check {
                            c.offer_nvidia_heap = false;
                            c.lines.retain(|l| !l.1.starts_with(gpufix::NVIDIA_LINE));
                            c.lines.push((gpufix::Mark::Fixed, s));
                        }
                    }
                    Err(e) => self.notice = Some(e),
                }
            }
        }
    }

    fn set_launch_stage(&mut self, stage: LaunchStage) {
        self.launch_stage = stage;
        // Repaint the moving indicator only when the launch stage has
        // no measurable total. Count updates already request a repaint.
        unsafe {
            if matches!(stage, LaunchStage::Preparing(None) | LaunchStage::Starting | LaunchStage::Cancelling) {
                SetTimer(Some(window()), LAUNCH_TIMER, 50, None);
            } else {
                let _ = KillTimer(Some(window()), LAUNCH_TIMER);
            }
        }
    }

    fn cancel_controller_capture(&mut self, hwnd: HWND) {
        if self.controller.capture.take().is_some() {
            let _ = unsafe { KillTimer(Some(hwnd), CONTROLLER_TIMER) };
        }
    }

    fn poll_controller_capture(&mut self, hwnd: HWND) {
        let Some(capture) = &mut self.controller.capture else { return };
        let before = capture.message();
        if let Some(pressed) = capture.poll(self.controller.family) {
            self.controller.edited.mapping_mut(self.controller.family).bind(capture.target, pressed);
            self.cancel_controller_capture(hwnd);
        } else if before == capture.message() {
            return;
        }
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    }

    fn refresh_mods(&mut self) {
        match mod_catalog::entries(&self.pkg.root.join(mod_catalog::FOLDER)) {
            Ok(list) => self.mod_list = list,
            Err(error) => {
                self.mod_list.clear();
                self.notice = Some(format!("Couldn't read mods ({error})."));
            }
        }
        self.mods_top = self.mods_top.min(self.mod_list.len().saturating_sub(MOD_ROWS));
    }

    fn act(&mut self, a: Action, hwnd: HWND) {
        self.notice = None;
        self.cancel_controller_capture(hwnd);
        match a {
            Action::SelectLauncherLanguage(tag) => {
                match model::set_ini(&self.pkg.state_file(), &[("launcher_language", tag.into())], None) {
                    Ok(()) => self.language = i18n::Locale::from_tag(tag),
                    Err(error) => self.notice = Some(format!("Couldn't save launcher language ({error}).")),
                }
            }
            Action::SelectGameLanguage(tag) => {
                let selected = languages::game_tag(tag);
                if tag == "auto" || selected.is_some() {
                    match model::set_ini(&self.pkg.options(), &[("game_language", tag.into())], None) {
                        Ok(()) => self.game_language = selected,
                        Err(error) => self.notice = Some(format!("Couldn't save game language ({error}).")),
                    }
                }
            }
            Action::ModsFolder => {
                let root = self.pkg.root.join(mod_catalog::FOLDER);
                match std::fs::create_dir_all(&root) {
                    Ok(()) => unsafe {
                        ShellExecuteW(Some(hwnd), w!("open"), &HSTRING::from(root.as_os_str()), None, None, SW_SHOWNORMAL);
                    },
                    Err(error) => self.notice = Some(format!("Couldn't open the mods folder ({error}).")),
                }
            }
            Action::ModsImport => {
                if !self.mod_importing && self.updating != Job::Running
                    && let Some(source) = pick_folder(hwnd, &self.pkg.root, self.language.text("Choose an extracted mod folder"))
                {
                    let root = self.pkg.root.join(mod_catalog::FOLDER);
                    let game = self.game_dir.clone();
                    self.mod_importing = true;
                    spawn(move || Event::ModImported(mods::import(&root, &source, &game).map_err(|error| error.to_string())));
                }
            }
            Action::ModsRefresh => self.refresh_mods(),
            Action::ModsScroll(step) => {
                self.mods_top = self.mods_top.saturating_add_signed(step as isize)
                    .min(self.mod_list.len().saturating_sub(MOD_ROWS));
            }
            Action::ModChange(name, change) => {
                self.notice = Some(match mod_catalog::change(&self.pkg.root.join(mod_catalog::FOLDER), &name, change) {
                    Ok(list) => {
                        self.mod_list = list;
                        "Mod load order saved for the next launch.".into()
                    }
                    Err(error) => format!("Couldn't update mod ({error})."),
                });
            }
            Action::ControllerFamily(family) => self.controller.family = family,
            Action::PromptStyle(delta) => self.controller.step_style(delta),
            Action::ControllerCapture(target) => {
                match controller::Capture::open(&self.pkg.bin().join("SDL3.dll"), target) {
                    Ok(capture) if unsafe { SetTimer(Some(hwnd), CONTROLLER_TIMER, 24, None) } != 0 => {
                        self.controller.capture = Some(capture);
                    }
                    Ok(_) => self.notice = Some("Couldn't start the controller capture timer.".into()),
                    Err(error) => self.notice = Some(error),
                }
            }
            Action::ControllerCancel => {}
            Action::ControllerRestore => {
                *self.controller.edited.mapping_mut(self.controller.family) = Mapping::default();
            }
            Action::ControllerSave => {
                self.notice = Some(match self.controller.save(&self.pkg.root.join("controller-bindings.ini"), &self.pkg.settings_ini().with_file_name("menu_style.ini")) {
                    Ok(()) => "Controller profiles saved for the next launch.".into(),
                    Err(error) => format!("Couldn't save controller profiles ({error})."),
                });
            }
            Action::ControlsPage(page) => {
                self.controls.section = page;
                self.controls.capture = None;
            }
            Action::ControlsCapture(id, slot) => self.controls.capture = Some((id, slot)),
            Action::ControlsKey(vk) => self.notice = self.controls.record_key(vk).map(str::to_owned),
            Action::ControlsAdjust(id, step) => self.controls.adjust(id, step),
            Action::ControlsRestore => self.controls.restore_defaults(),
            Action::ControlsSave => {
                self.notice = Some(match self.controls.save(&self.pkg.root.join("bindings.ini")) {
                    Ok(()) => "Controls saved for the next launch.".into(),
                    Err(error) => format!("Couldn't save bindings.ini ({error})."),
                });
            }
            Action::ChooseFolder => {
                if let Some(dir) = pick_folder(hwnd, &self.game_dir, self.language.text("Choose the game folder (the one with game_scarlett_master.exe)")) {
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
                let can = self.frame_capabilities(model::hdr_enabled(&self.pkg));
                self.game.step(i, d, can, &mut self.launch_settings);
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
                match self.save_game(None).and_then(|notes| {
                    self.launch_settings.save(&self.pkg).map(|()| notes)
                        .map_err(|e| format!("Couldn't save the settings ({e})."))
                }) {
                    Ok(n) => {
                        self.notice = Some(if n.is_empty() { "Game settings saved.".into() } else { format!("Saved. {n}.") });
                        self.load_game();
                        self.launch_settings = model::LaunchSettings::load(&self.pkg);
                    }
                    Err(e) => self.notice = Some(e),
                }
            }
            Action::GameDiscard => {
                self.game.edits.clear();
                self.launch_settings = model::LaunchSettings::load(&self.pkg);
            }
            Action::ChooseMfgDll | Action::EditTimeline | Action::Help | Action::TransferPick | Action::TransferExport => {}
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
                self.dirty |= !matches!(f, Field::Launch(_));
            }
            Action::GraphicsAdvanced(on) => self.graphics_advanced = on,
            Action::Performance => { self.go_settings(); self.graphics_advanced = true; },
            Action::FrameOptions => {
                self.go(Screen::Game);
                self.game.section=0;
                let rows=self.game.shown();
                let index=rows.iter().position(|i|self.game.options[*i].key=="frame_generation").unwrap_or(0);
                self.game.top=index.saturating_sub(2).min(rows.len().saturating_sub(GAME_ROWS));
            },
            Action::Restore => {
                self.dirty = true;
                if let Some((c, _)) = &self.recommended {
                    self.edit = Some(c.clone());
                }
                self.state.vulkan = false;
                self.vulkan_check = None;
                self.notice = Some("Recommended settings restored. Save to keep them.".into());
            }
            Action::Play => self.play(false),
            Action::LaunchDefault => self.play(true),
            Action::CancelLaunch => {
                if let Some(control) = &self.launch_control {
                    match control.cancel() {
                        Ok(true) => self.set_launch_stage(LaunchStage::Cancelling),
                        Ok(false) => self.set_launch_stage(LaunchStage::Starting),
                        Err(error) => self.notice = Some(format!("Couldn't cancel the launch ({error}).")),
                    }
                }
            }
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
                if !cfg!(feature = "release-updates") { return; }
                if self.updating == Job::Running || self.screen == Screen::Running {
                    return;
                }
                if self.transfer.job == Job::Running {
                    self.notice = Some("Wait for the saves and caches transfer to finish before updating.".into());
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
                if self.check_job != Job::Running && self.check.as_ref().is_some_and(|r| r.offer_nvidia_heap) {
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
        self.launch_settings = model::LaunchSettings::load(&self.pkg);
        self.graphics_advanced = false;
        self.dirty = false;
        self.screen = Screen::Settings;
    }

    /// Opens screen `s`. Changes left unsaved on Graphics or Game settings are dropped, and
    /// the player is told.
    fn go(&mut self, s: Screen) {
        if s != self.screen {
            if self.screen == Screen::Settings && (self.dirty || self.launch_settings.has_changes()) {
                let keep = (self.state.update_checked, self.state.update_latest.clone(), self.state.update_later);
                self.state = State::load(&self.pkg);
                (self.state.update_checked, self.state.update_latest, self.state.update_later) = keep;
                self.dirty = false;
                self.launch_settings = model::LaunchSettings::load(&self.pkg);
                self.notice = Some("Your unsaved Graphics changes were dropped.".into());
            }
            if self.screen == Screen::Controls && (self.controls.dirty() || self.controller.dirty()) {
                self.notice = Some("Your unsaved Controls changes were dropped.".into());
            }
            if self.screen == Screen::Game && (!self.game.edits.is_empty() || self.launch_settings.has_changes()) {
                self.notice = Some("Your unsaved game settings changes were dropped.".into());
            }
        }
        match s {
            Screen::Settings => self.go_settings(),
            Screen::Languages => {
                if self.screen != s {
                    self.language_return = self.screen;
                }
                self.screen = s;
            }
            Screen::Mods => {
                self.refresh_mods();
                self.screen = s;
            }
            Screen::Controls if self.screen != Screen::Controls => {
                self.controls = controls::Page::load(&self.pkg.root.join("bindings.ini"));
                self.controller = controller::Page::load(&self.pkg.root.join("controller-bindings.ini"), &self.pkg.settings_ini().with_file_name("menu_style.ini"));
                self.screen = s;
            }
            Screen::Game => {
                self.launch_settings = model::LaunchSettings::load(&self.pkg);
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
        spawn(move || Event::TransferScanned { here: true, scan: transfer::scan_player(&root), root });
    }

    /// The install at `root` is the one to copy from: counted off this thread.
    fn set_source(&mut self, root: PathBuf) {
        self.transfer.result = None;
        self.transfer.source = Some((root.clone(), None));
        spawn(move || Event::TransferScanned { here: false, scan: transfer::scan_player(&root), root });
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
        let backup = to.join("backups").join(transfer::unique_stamp());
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
        let to = dir.join(format!("Delusion transfer {}", transfer::unique_stamp()));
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
        if let Some(size) = v("resolution").and_then(|s| model::parse_size(&s)) { c.output=size; }
        match v("upscaler").as_deref() {
            Some("dlss") => c.upscaler = Upscaler::Dlss,
            Some("dlss-rr") => c.upscaler = Upscaler::DlssRr,
            Some("xess") => c.upscaler = Upscaler::Xess,
            Some("dittosr") => c.upscaler = Upscaler::Ditto,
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
        let mut want: Vec<(String, String)> = self.game.pending_edits().into_iter().collect();
        if let Some(c) = edit {
            let size = format!("{}x{}",c.output.0,c.output.1);
            if self.game.options.iter().any(|o| o.key=="resolution" && o.values.contains(&size)) {
                want.push(("resolution".into(),size));
            }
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
        if !self.dirty && !self.first_run && self.launch_settings.has_changes() {
            match self.launch_settings.save(&self.pkg) {
                Ok(()) => {
                    self.screen = Screen::Home;
                    self.notice = Some("Settings saved. They apply at the next launch.".into());
                }
                Err(e) => self.notice = Some(format!("Couldn't save the settings ({e}).")),
            }
            return;
        }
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
            .and_then(|()| self.launch_settings.save(&self.pkg))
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
        if let Field::Launch(field) = f {
            self.launch_settings.cycle(field, d);
            return;
        }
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
                let all = [Upscaler::Dlss, Upscaler::DlssRr, Upscaler::Fsr, Upscaler::Xess, Upscaler::Ditto, Upscaler::Off];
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
            Field::Renderer | Field::Updates | Field::RayTracing | Field::VramTrim | Field::Mfg | Field::Weather | Field::Launch(_) => {}
        }
        c.preset = "Custom";
    }

    fn play(&mut self, default_renderer: bool) {
        if self.screen == Screen::Running || self.launch_control.is_some() {
            return;
        }
        if self.transfer.job == Job::Running {
            self.notice = Some("Wait for the saves and caches transfer to finish before playing.".into());
            return;
        }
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
        let c=self.with_game_values(c);
        if c.upscaler==Upscaler::Xess && !self.pkg.bin().join("xess/libxess.dll").is_file() {
            self.notice=Some("XeSS upscaling needs bin\\xess\\libxess.dll. Choose a different upscaler in Graphics.".into());
            return;
        }
        if c.upscaler==Upscaler::Ditto && !self.pkg.bin().join("dittosr").is_dir() {
            self.notice=Some("DittoSR is not installed. Choose a different upscaler in Graphics.".into());
            return;
        }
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
        let control = match launch_control::LaunchControl::new() {
            Ok(control) => std::sync::Arc::new(control),
            Err(error) => {
                self.notice = Some(format!("Couldn't prepare the launch ({error})."));
                return;
            }
        };
        self.launch_control = Some(control.clone());
        self.screen = Screen::Running;
        self.launch_animation = std::time::Instant::now();
        let preparation = model::LaunchSettings::load(&self.pkg);
        self.set_launch_stage(if preparation.value(model::LaunchSetting::Prepare) == "auto"
            && self.pkg.root.join("cache-v06/pipelines/created-pipelines.bin").is_file() {
            LaunchStage::Preparing(None)
        } else {
            LaunchStage::Starting
        });
        let (bin, log, series_s) = (self.pkg.bin(), self.pkg.log(), c.series_s);
        let (root, game) = (self.pkg.root.clone(), self.game_dir.clone());
        // The launcher stays up (with the shader step's progress) until the game itself starts.
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let watch_done = done.clone();
        let watch_control = control.clone();
        let logs = tasks::LaunchLogs::new(control.path(), &self.pkg.root.join("logs"));
        std::thread::spawn(move || tasks::watch_launch(logs, &watch_control, &watch_done, &post));
        spawn(move || {
            let _done = DoneOnDrop(done);
            // The fixes that need no choice (`gpufix`): downloaded files unblocked, the
            // high-performance GPU for larp and the game. Each is a no-op once done.
            gpufix::quick(&root, &bin, &game);
            let started = std::time::Instant::now();
            let (code, errors) = tasks::play(&bin, series_s, &control);
            Event::GameEnded { code, log, errors, seconds: started.elapsed().as_secs() }
        });
    }
}

// ---- drawing ----------------------------------------------------------------

struct Ui<'a> {
    g: &'a mut Gfx,
    language: i18n::Locale,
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
        let label = self.language.text(label);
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
        let label = self.language.text(label);
        let hot = self.hover(r);
        self.g.fill(r, 10.0, if hot { Color(0x221D2E, 1.0) } else { PANEL });
        self.g.stroke(r, 10.0, if hot { ACCENT_A.a(0.6) } else { LINE }, 1.0);
        self.g.label(label, r, 14.0, Weight::Semi, Align::Center, TEXT);
        self.hits.push((r, a));
    }

    /// A text link; its width.
    fn link(&mut self, label: &str, x: f32, y: f32, a: Action) -> f32 {
        let label = self.language.text(label);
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
        let title = self.language.text(title);
        let hot = self.hover(r);
        self.g.fill(r, 14.0, if hot { Color(0x1D1928, 1.0) } else { PANEL });
        self.g.stroke(r, 14.0, if hot { ACCENT_A.a(0.6) } else { LINE }, 1.0);
        self.g.text(title, r.x + 22.0, r.y + 18.0, r.w - 44.0, 16.0, Weight::Semi, Align::Left, if hot { ACCENT_A } else { TEXT });
        self.g.text(body, r.x + 22.0, r.y + 46.0, r.w - 44.0, 13.0, Weight::Regular, Align::Left, MUTED);
        self.hits.push((r, a));
    }

    fn heading(&mut self, title: &str, body: &str, y: f32) -> f32 {
        let title = self.language.text(title);
        let h = self.g.text(title, PAD, y, WIDTH - 2.0 * PAD, 30.0, Weight::Semi, Align::Left, TEXT);
        let b = self.g.text(body, PAD, y + h + 10.0, 640.0, 15.0, Weight::Regular, Align::Left, MUTED);
        y + h + 10.0 + b
    }
}

fn draw_chrome(ui: &mut Ui, app: &App) {
    // the mirage: two soft glows that never quite meet
    ui.g.glow(WIDTH - 90.0, 40.0, 360.0, 260.0, ACCENT_A.a(0.16));
    ui.g.glow(WIDTH - 260.0, 130.0, 260.0, 200.0, ACCENT_B.a(0.09));
    ui.g.text("DELUSION   2.0", PAD, 30.0, 160.0, 13.0, Weight::Semi, Align::Left, TEXT.a(0.85));
    if !matches!(app.screen, Screen::Running | Screen::Languages) {
        ui.link(app.language.text("Languages"), PAD, 51.0, Action::Go(Screen::Languages));
    }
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
        && matches!(app.screen, Screen::Home | Screen::Settings | Screen::Game | Screen::Controls | Screen::Mods | Screen::Transfer | Screen::Tools | Screen::Check | Screen::Setup | Screen::Folder)
    {
        draw_tabs(ui, app);
    }
}

/// The tabs along the top: every part of the launcher one click away.
fn draw_tabs(ui: &mut Ui, app: &App) {
    const TABS: [(&str, Screen); 7] = [
        ("Home", Screen::Home),
        ("Graphics", Screen::Settings),
        ("Game settings", Screen::Game),
        ("Controls", Screen::Controls),
        ("Mods", Screen::Mods),
        ("Saves", Screen::Transfer),
        ("Help & tools", Screen::Tools),
    ];
    let active = match app.screen {
        Screen::Check | Screen::Setup | Screen::Folder => Screen::Tools,
        s => s,
    };
    let tabs = TABS.map(|(label, screen)| (app.language.text(label), screen));
    let widths = tabs.map(|(label, _)| ui.g.width(label, 13.5, Weight::Semi));
    let gap = 18.0;
    let mut x = WIDTH - PAD - widths.iter().sum::<f32>() - gap * (tabs.len() - 1) as f32;
    for ((label, s), w) in tabs.iter().zip(widths) {
        let zone = Rect::new(x - 10.0, 20.0, w + 20.0, 34.0);
        if *s == active {
            ui.g.text(label, x, 29.0, w + 2.0, 13.5, Weight::Semi, Align::Left, TEXT);
            ui.g.gradient(Rect::new(x, 50.0, w, 2.5), 1.25, ACCENT_A, ACCENT_B);
        } else {
            let c = if ui.hover(zone) { ACCENT_A } else { MUTED };
            ui.g.text(label, x, 29.0, w + 2.0, 13.5, Weight::Semi, Align::Left, c);
        }
        ui.hits.push((zone, Action::Go(*s)));
        x += w + gap;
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
        87.0,
    );
    let (rtx, new) = app.nvidia_rtx();
    let list = model::prereqs(rtx, new || (app.state.mfg && app.pkg.mfg_dll().is_file()));
    let mut row_y = y + 10.0;
    let step = ((HEIGHT - 99.0 - row_y) / list.len() as f32).min(70.0);
    let mut required_missing = false;
    for p in &list {
        let installed = app.pkg.installed(p);
        let job = app.installs.get(p.set).cloned().unwrap_or(Job::Idle);
        required_missing |= p.required && !installed;
        let r = Rect::new(PAD, row_y, WIDTH - 2.0 * PAD, step - 4.0);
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
        // Keep each runtime to two lines even on the seven-item RTX setup.
        let left = r.x + 42.0;
        let status = r.x + r.w - 240.0;
        let line_w = status - left - 10.0;
        let top = r.y + (r.h - 37.0) / 2.0;
        ui.g.circle(r.x + 24.0, r.y + r.h / 2.0, 5.0, dot);
        ui.g.text(p.label, left, top, line_w, 14.0, Weight::Semi, Align::Left, TEXT);
        let why = match &job {
            Job::Failed(e) if !installed => e.clone(),
            _ => p.why.to_owned(),
        };
        let why_col = if matches!(job, Job::Failed(_)) && !installed { BAD } else { MUTED };
        let detail = app.language.message(&why);
        if detail.contains(['\r', '\n']) || ui.g.width(&detail, 12.0, Weight::Regular) > line_w {
            // The full localized reason or download error remains on hover.
            let mut short: String = detail.lines().next().unwrap_or_default().chars().take(80).collect();
            while !short.is_empty() && ui.g.width(&short, 12.0, Weight::Regular) > line_w - 46.0 {
                short = short.chars().take(short.chars().count().saturating_sub(8)).collect();
            }
            short.push('\u{2026}');
            ui.g.text(&short, left, top + 19.0, line_w - 24.0, 12.0, Weight::Regular, Align::Left, why_col);
            ui.help(status - 30.0, top + 19.0, &why);
        } else {
            ui.g.text(&detail, left, top + 19.0, line_w, 12.0, Weight::Regular, Align::Left, why_col);
        }
        ui.g.label(app.language.text(&state), Rect::new(status, r.y, 108.0, r.h), 12.5, Weight::Semi, Align::Center, dot);
        if !installed && job != Job::Running {
            let label = if matches!(job, Job::Failed(_)) { "Try again" } else { "Install" };
            ui.secondary_button(label, Rect::new(r.x + r.w - 124.0, r.y + (r.h - 36.0) / 2.0, 104.0, 36.0), Action::Install(p.set));
            let x = ui.g.width(p.label, 14.0, Weight::Semi) + 12.0;
            ui.g.text(p.size, left + x, top + 2.0, line_w - x, 11.5, Weight::Regular, Align::Right, MUTED);
        }
        row_y += step;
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
    let hdr = if c.hdr { " · HDR" } else { "" };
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
        Field::Hdr => "HDR10 output requires Windows HDR. RC1 uses SDR for XeSS frame generation.",
        Field::Launch(field) => field.spec().help,
        Field::RayTracing => "Hardware uses your card's RT cores (fastest on RTX). Software runs the same rays in shader code, for cards without DXR 1.1. Off skips ray-traced shadows and lighting for the most FPS. Takes effect next start.",
        Field::VramTrim => "Off (recommended): video memory is only freed when the game is done with it, plus a small fixed texture cache, so use stays flat. On: larp also frees memory early whenever use nears your card's budget, which can cause brief stutters. Applies at once.",
        Field::Mfg => "Lets DLSS frame generation run 3x and 4x on RTX 30 and 40 cards, using your own copy of MFG Unlocker's winmm.dll (not included: choose it with the link below). RTX 50 cards have this already. Takes effect next start.",
        Field::Weather => "Fixes weather that stays stuck after missions, seasons that don't advance with the story, and other dynamic-weather bugs. Takes effect next start.",
        Field::Updates => "This release uses manual updates. Get the next release from the project page.",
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
    let title = app.language.text(if is_rec { "Graphics: recommended for your PC" } else { "Graphics: your settings" });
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
            "Native HDR",
            match (edit.hdr, windows_hdr) {
                (true, true) => "On (HDR10)".into(),
                (true, false) => "On (requires Windows HDR)".into(),
                (false, _) => "Off (SDR)".into(),
            },
        ),
    ];
    use model::LaunchSetting as Launch;
    let fg = Launch::FrameGeneration;
    let extras = vec![
        (Field::Launch(fg), fg.spec().label, frame_generation_label(app, edit.hdr)),
        (Field::Weather, "Weather fix", if app.state.weather { "On".into() } else { "Off".into() }),
    ];
    let advanced = [Launch::CpuMode,Launch::MemoryMode,Launch::GpuReuse,Launch::HybridUm, Launch::Vram, Launch::AliasSharing, Launch::TextureCache,
        Launch::PresentQueue,Launch::FrameWarp,Launch::Prepare,Launch::PhasePromotion,
        Launch::RtPhaseBoost,Launch::TimelineFrame].into_iter().map(|field| {
        let mut value = if field == model::LaunchSetting::TimelineFrame {
            let frame = app.launch_settings.value(field);
            if frame == "off" { "Off".to_owned() } else { frame.to_owned() }
        } else {
            app.launch_settings.label(field)
        };
        if field == model::LaunchSetting::RayReconstruction && edit.upscaler != Upscaler::Dlss && app.launch_settings.value(field) == "on" {
            value = "On (requires DLSS)".into();
        }
        (Field::Launch(field), field.spec().label, value)
    }).collect();
    for (i, (label, on)) in [("Picture", false), ("Performance", true)].into_iter().enumerate() {
        let label = app.language.text(label);
        let x = PAD + i as f32 * 124.0;
        if on == app.graphics_advanced {
            ui.g.text(label, x, 137.0, 95.0, 14.0, Weight::Semi, Align::Left, TEXT);
        } else {
            ui.link(label, x, 135.0, Action::GraphicsAdvanced(on));
        }
    }
    let groups = if app.graphics_advanced {
        vec![("APPLIES AT NEXT LAUNCH", advanced)]
    } else {
        vec![("PICTURE", picture), ("FRAME GENERATION AND FIXES", extras)]
    };
    let row_h = if app.graphics_advanced { 25.0 } else { 32.0 };
    let card = Rect::new(PAD, 160.0, WIDTH - 2.0 * PAD, 368.0);
    ui.g.fill(card, 16.0, PANEL);
    ui.g.stroke(card, 16.0, LINE, 1.0);
    let mut y = card.y + 10.0;
    for (group, rows) in groups {
        ui.g.text(group, card.x + 28.0, y + 2.0, 500.0, 11.0, Weight::Semi, Align::Left, ACCENT_A);
        y += 20.0;
        for (f, name, value) in rows {
            let name = app.language.text(name);
            let nw = ui.g.width(name, 14.0, Weight::Regular);
            ui.g.text(name, card.x + 28.0, y + 4.0, 260.0, 14.0, Weight::Regular, Align::Left, MUTED);
            ui.help(card.x + 28.0 + nw + 8.0, y + 5.0, field_help(f));
            if f == Field::Launch(model::LaunchSetting::TimelineFrame) {
                let r = Rect::new(card.x + 340.0, y, card.w - 408.0, row_h - 1.0);
                ui.g.fill(r, 7.0, if ui.hover(r) { LINE } else { BG });
                ui.g.label(&value, Rect::new(r.x + 12.0, r.y, r.w - 152.0, r.h), 14.0, Weight::Semi, Align::Left, TEXT);
                ui.g.label("Edit…", Rect::new(r.x + r.w - 140.0, r.y, 128.0, r.h), 13.0, Weight::Semi, Align::Right, ACCENT_A);
                ui.hits.push((r, Action::EditTimeline));
                y += row_h;
                continue;
            }
            let left = Rect::new(card.x + 300.0, y, 34.0, row_h - 1.0);
            let right = Rect::new(card.x + card.w - 62.0, y, 34.0, row_h - 1.0);
            for (r, d, s) in [(left, -1, "‹"), (right, 1, "›")] {
                ui.g.fill(r, 8.0, if ui.hover(r) { Color(0x2A2438, 1.0) } else { Color(0x1E1A28, 1.0) });
                ui.g.label(s, r, 18.0, Weight::Semi, Align::Center, TEXT);
                ui.hits.push((r, Action::Cycle(f, d)));
            }
            ui.g.label(app.language.text(&value), Rect::new(card.x + 340.0, y, card.w - 408.0, row_h - 1.0), 14.0, Weight::Semi, Align::Center, TEXT);
            y += row_h;
        }
        y += 4.0;
    }
    let ly = HEIGHT - 50.0;
    if !app.graphics_advanced {
        let x = PAD + ui.link("Restore recommended", PAD, ly, Action::Restore) + 28.0;
        if app.state.mfg {
            let label = if app.pkg.mfg_dll().is_file() { "Replace MFG Unlocker's winmm.dll" } else { "Choose MFG Unlocker's winmm.dll" };
            ui.link(label, x, ly, Action::ChooseMfgDll);
        }
    }
    let save = Rect::new(WIDTH - PAD - 220.0, HEIGHT - 82.0, 220.0, 48.0);
    if app.dirty || app.launch_settings.has_changes() {
        ui.g.text(app.language.text("Unsaved changes"), save.x - 150.0, save.y + 15.0, 140.0, 13.0, Weight::Semi, Align::Left, ACCENT_B);
    }
    let label = if app.first_run { "Save and continue" } else { "Save" };
    ui.primary_button(label, save, Action::Next, true);
}

fn draw_languages(ui: &mut Ui, app: &App) {
    let tr = |text| app.language.text(text);
    ui.g.text(tr("Languages"), PAD, 96.0, 800.0, 25.0, Weight::Semi, Align::Left, TEXT);
    let left = Rect::new(PAD, 155.0, 414.0, 355.0);
    let right = Rect::new(WIDTH / 2.0 + 10.0, left.y, left.w, left.h);
    for (card, title) in [(left, "Launcher language"), (right, "Game language")] {
        ui.g.fill(card, 14.0, PANEL);
        ui.g.stroke(card, 14.0, LINE, 1.0);
        ui.g.text(tr(title), card.x + 16.0, card.y + 14.0, card.w - 32.0, 17.0, Weight::Semi, Align::Left, TEXT);
    }
    let pick = |ui: &mut Ui, card: Rect, index, label, selected, action| {
        let rect = Rect::new(card.x + 16.0 + (index % 2) as f32 * 194.0, card.y + 52.0 + (index / 2) as f32 * 34.0, 188.0, 28.0);
        ui.g.fill(rect, 7.0, if selected || ui.hover(rect) { LINE } else { BG });
        ui.g.label(label, rect, 13.0, Weight::Semi, Align::Center, if selected { ACCENT_B } else { TEXT });
        ui.hits.push((rect, action));
    };
    for (n, language) in languages::LANGUAGES.iter().enumerate() {
        pick(ui, left, n, language.name, app.language.tag() == language.tag, Action::SelectLauncherLanguage(language.tag));
    }
    pick(ui, right, 0, tr("System default"), app.game_language.is_none(), Action::SelectGameLanguage("auto"));
    for (n, language) in languages::LANGUAGES.iter().filter(|language| language.game).enumerate() {
        pick(ui, right, n + 1, language.name, app.game_language == Some(language.tag), Action::SelectGameLanguage(language.tag));
    }
    ui.g.text(tr("Only languages shipped with the game are available here."), right.x + 16.0, right.y + 242.0,
        right.w - 32.0, 13.0, Weight::Regular, Align::Left, MUTED);
    ui.g.text(tr("The game uses this language the next time it starts."), right.x + 16.0, right.y + 295.0,
        right.w - 32.0, 13.0, Weight::Regular, Align::Left, MUTED);
    ui.link(tr("Back"), PAD, HEIGHT - 52.0, Action::Go(app.language_return));
}

fn draw_controls(ui: &mut Ui, app: &App) {
    let controls = &app.controls;
    let show_controller = controls.section == CONTROLLER_PAGE;
    let title = app.language.text(if show_controller { "Controller" } else { "Mouse & keyboard" });
    ui.g.text(title, PAD, 82.0, 600.0, 24.0, Weight::Semi, Align::Left, TEXT);
    let help = if show_controller {
        app.controller.capture.as_ref().map_or(
            "Auto follows the last device used. Pick a button style to lock the icons. Saved changes apply on the next launch.",
            controller::Capture::message,
        )
    } else if controls.capture.is_some() {
        "Press a key, mouse button or wheel direction. Esc cancels. Delete clears."
    } else if controls.section == 4 {
        "Separate driving bindings require raw mouse camera and a supported land vehicle."
    } else {
        "Click a binding to change it. Saved controls apply on the next launch."
    };
    ui.g.text(app.language.text(help), PAD, 119.0, WIDTH - 2.0 * PAD, 13.0, Weight::Regular, Align::Left, MUTED);
    let mut x = PAD;
    for (i, label) in controls::PAGES.iter().copied().chain(["Controller"]).enumerate() {
        let label = app.language.text(label);
        let w = ui.g.width(label, 14.0, Weight::Semi);
        if i == controls.section {
            ui.g.text(label, x, 158.0, w + 4.0, 14.0, Weight::Semi, Align::Left, TEXT);
        } else {
            ui.link(label, x, 156.0, Action::ControlsPage(i));
        }
        x += w + 28.0;
    }
    if show_controller {
        draw_controller(ui, &app.controller);
        return;
    }
    let card = Rect::new(PAD, 186.0, WIDTH - 2.0 * PAD, 328.0);
    ui.g.fill(card, 14.0, PANEL);
    ui.g.stroke(card, 14.0, LINE, 1.0);
    let draw_button = |ui: &mut Ui, rect: Rect, text: &str, action, active: bool| {
        ui.g.fill(rect, 7.0, if active || ui.hover(rect) { LINE } else { BG });
        ui.g.label(text, rect, 13.0, Weight::Semi, Align::Center, if active { ACCENT_B } else { TEXT });
        ui.hits.push((rect, action));
    };
    let label = |ui: &mut Ui, text: &str, y: f32| {
        ui.g.text(text, card.x + 20.0, y + 6.0, 280.0, 13.5, Weight::Regular, Align::Left, TEXT);
    };
    let keys = match controls.section {
        0 => controls::MOVEMENT,
        1 => controls::COMBAT,
        2 => controls::INTERFACE,
        4 => controls::DRIVING,
        _ => controls::LOOK_KEYS,
    };
    let mut y = card.y + 12.0;
    let columns = [card.x + 315.0, card.x + 556.0];
    if controls.section == 4 {
        label(ui, "Use separate driving bindings", y);
        draw_button(ui, Rect::new(columns[0], y, 201.0, 25.0), &controls.setting_label("KeyboardDriving"),
            Action::ControlsAdjust("KeyboardDriving", 1), false);
        y += 39.0;
    }
    if controls.section == 3 {
        for (id, name) in controls::MOUSE {
            label(ui, name, y);
            let start = columns[0];
            draw_button(ui, Rect::new(start, y, 34.0, 24.0), "‹", Action::ControlsAdjust(id, -1), false);
            ui.g.label(&controls.setting_label(id), Rect::new(start + 42.0, y, 186.0, 24.0), 13.0, Weight::Semi, Align::Center, TEXT);
            draw_button(ui, Rect::new(start + 236.0, y, 34.0, 24.0), "›", Action::ControlsAdjust(id, 1), false);
            y += 27.0;
        }
        y += 8.0;
    } else {
        for (x, text) in columns.into_iter().zip(["Primary", "Alternate"]) {
            ui.g.label(app.language.text(text), Rect::new(x, y, 201.0, 20.0), 12.0, Weight::Semi, Align::Center, MUTED);
        }
        y += 23.0;
    }
    for (id, name) in keys {
        label(ui, name, y);
        for (slot, x) in columns.into_iter().enumerate() {
            let active = controls.capture == Some((id, slot));
            let value = if active { "Press an input".to_owned() } else { controls.key_label(id, slot) };
            draw_button(ui, Rect::new(x, y, 201.0, 25.0), &value, Action::ControlsCapture(id, slot), active);
        }
        y += if controls.section == 3 { 27.0 } else { 33.0 };
    }
    ui.link(app.language.text("Restore defaults"), PAD, HEIGHT - 52.0, Action::ControlsRestore);
    ui.primary_button(app.language.text("Save controls"), Rect::new(WIDTH - PAD - 220.0, HEIGHT - 82.0, 220.0, 48.0), Action::ControlsSave, controls.dirty());
}

fn draw_controller(ui: &mut Ui, page: &controller::Page) {
    let mut x = PAD;
    for family in Family::ALL {
        let name = family.label();
        let rect = Rect::new(x, 190.0, ui.g.width(name, 13.0, Weight::Semi) + 26.0, 30.0);
        let selected = page.family == family;
        ui.g.fill(rect, 7.0, if selected || ui.hover(rect) { LINE } else { PANEL });
        ui.g.label(name, rect, 13.0, Weight::Semi, Align::Center, if selected { ACCENT_B } else { TEXT });
        ui.hits.push((rect, Action::ControllerFamily(family)));
        x += rect.w + 10.0;
    }

    let right=WIDTH-PAD;
    ui.g.label("Button prompts",Rect::new(right-327.0,190.0,118.0,30.0),13.0,Weight::Regular,Align::Right,MUTED);
    let picker=Rect::new(right-196.0,190.0,196.0,30.0);
    ui.g.fill(picker,8.0,PANEL);
    ui.g.label(page.label(),picker,13.0,Weight::Semi,Align::Center,ACCENT_A);
    for (x,step,label) in [(picker.x,-1,"‹"),(right-30.0,1,"›")] {
        let r=Rect::new(x,picker.y,30.0,30.0);
        ui.g.fill(r,7.0,if ui.hover(r){LINE}else{PANEL});
        ui.g.label(label,r,18.0,Weight::Semi,Align::Center,TEXT);
        ui.hits.push((r,Action::PromptStyle(step)));
    }
    let card = Rect::new(PAD, 234.0, WIDTH - 2.0 * PAD, 284.0);
    ui.g.fill(card, 14.0, PANEL);
    ui.g.stroke(card, 14.0, LINE, 1.0);
    let mapping = page.edited.mapping(page.family);
    for column in 0..2 {
        let x = card.x + 16.0 + column as f32 * card.w / 2.0;
        ui.g.text(ui.language.text("Default button"), x, card.y + 10.0, 170.0, 12.0, Weight::Semi, Align::Left, MUTED);
        ui.g.text(ui.language.text("Mapped input"), x + 182.0, card.y + 10.0, 198.0, 12.0, Weight::Semi, Align::Center, MUTED);
        for (row, &target) in Button::ALL[column * 8..column * 8 + 8].iter().enumerate() {
            let y = card.y + 33.0 + row as f32 * 30.0;
            let rect = Rect::new(x + 182.0, y, 198.0, 25.0);
            let armed = page.capture.as_ref().is_some_and(|capture| capture.target == target);
            let source = if armed { "Listening…" } else { mapping.source(target).label(page.family) };
            ui.g.text(target.label(page.family), x, y + 5.0, 170.0, 13.0, Weight::Regular, Align::Left, TEXT);
            ui.g.fill(rect, 7.0, if armed || ui.hover(rect) { LINE } else { BG });
            ui.g.label(source, rect, 13.0, Weight::Semi, Align::Center, if armed { ACCENT_B } else { TEXT });
            ui.hits.push((rect, Action::ControllerCapture(target)));
        }
    }
    if let Some(error) = &page.error {
        ui.g.text(error, PAD, 525.0, card.w, 12.0, Weight::Regular, Align::Left, BAD);
    }
    if page.capture.is_some() {
        ui.link("Cancel capture", PAD, HEIGHT - 52.0, Action::ControllerCancel);
    } else {
        ui.link("Restore this profile", PAD, HEIGHT - 52.0, Action::ControllerRestore);
        ui.primary_button("Save controller profiles", Rect::new(WIDTH - PAD - 220.0, HEIGHT - 82.0, 220.0, 48.0),
            Action::ControllerSave, page.dirty());
    }
}

const MOD_ROWS: usize = 8;

fn draw_mods(ui: &mut Ui, app: &App) {
    ui.g.text(app.language.text("Mods"), PAD, 82.0, 600.0, 24.0, Weight::Semi, Align::Left, TEXT);
    ui.g.text(app.language.text("Use packages made for this game build. The top enabled mod wins when files overlap."),
        PAD, 119.0, 848.0, 13.0, Weight::Regular, Align::Left, MUTED);
    ui.g.text(app.language.text("Import an extracted mod folder with a files subfolder. Changes apply on the next launch."),
        PAD, 142.0, 848.0, 13.0, Weight::Regular, Align::Left, MUTED);
    let card = Rect::new(PAD, 177.0, WIDTH - 2.0 * PAD, 333.0);
    ui.g.fill(card, 14.0, PANEL);
    ui.g.stroke(card, 14.0, LINE, 1.0);
    if app.mod_list.is_empty() {
        ui.g.text(app.language.text("No mods installed"), PAD + 18.0, 197.0, 500.0, 15.0, Weight::Semi, Align::Left, TEXT);
    }
    let button = |ui: &mut Ui, label: &str, x, y, w, action| {
        let rect = Rect::new(x, y, w, 26.0);
        ui.g.fill(rect, 6.0, if ui.hover(rect) { LINE } else { BG });
        ui.g.label(label, rect, 13.0, Weight::Semi, Align::Center, TEXT);
        ui.hits.push((rect, action));
    };
    for (index, entry) in app.mod_list.iter().enumerate().skip(app.mods_top).take(MOD_ROWS) {
        let y = 192.0 + (index - app.mods_top) as f32 * 38.0;
        ui.g.text(&format!("{}   {}", index + 1, entry.name), PAD + 18.0, y + 5.0, 505.0, 14.0,
            Weight::Regular, Align::Left, if entry.enabled { TEXT } else { MUTED });
        button(ui, app.language.text(if entry.enabled { "Enabled" } else { "Disabled" }), WIDTH - PAD - 214.0, y, 108.0,
            Action::ModChange(entry.name.clone(), mod_catalog::Change::Toggle));
        if index > 0 {
            button(ui, "↑", WIDTH - PAD - 96.0, y, 33.0, Action::ModChange(entry.name.clone(), mod_catalog::Change::Earlier));
        }
        if index + 1 < app.mod_list.len() {
            button(ui, "↓", WIDTH - PAD - 53.0, y, 33.0, Action::ModChange(entry.name.clone(), mod_catalog::Change::Later));
        }
    }
    let w = ui.link(app.language.text("Open mods folder"), PAD, HEIGHT - 52.0, Action::ModsFolder);
    let x = PAD + w + 28.0;
    let w = ui.link(app.language.text("Refresh list"), x, HEIGHT - 52.0, Action::ModsRefresh);
    if app.mod_list.len() > MOD_ROWS {
        let x = x + w + 28.0;
        let w = ui.link(app.language.text("Previous"), x, HEIGHT - 52.0, Action::ModsScroll(-(MOD_ROWS as i32)));
        ui.link(app.language.text("Next"), x + w + 24.0, HEIGHT - 52.0, Action::ModsScroll(MOD_ROWS as i32));
    }
    let label = if app.mod_importing { "Importing…" } else { app.language.text("Import mod folder") };
    ui.primary_button(label, Rect::new(WIDTH - PAD - 220.0, HEIGHT - 82.0, 220.0, 48.0),
        Action::ModsImport, !app.mod_importing && app.updating != Job::Running && app.folder == Folder::Ok);
}

fn frame_generation_label(app: &App, hdr: bool) -> String {
    let field = model::LaunchSetting::FrameGeneration;
    let value = app.launch_settings.label(field);
    if app.launch_settings.value(field) == "xess" && !app.pkg.xess_fg_installed() {
        return format!("{value} (runtime missing)");
    }
    if hdr && app.launch_settings.value(field) == "xess" {
        return format!("{value} (requires SDR)");
    }
    value
}

/// Rows of the game settings shown at once.
const GAME_ROWS: usize = 10;

fn draw_game(ui: &mut Ui, app: &App) {
    ui.g.text(app.language.text("Game settings"), PAD, 82.0, 600.0, 24.0, Weight::Semi, Align::Left, TEXT);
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
    let hdr = model::hdr_enabled(&app.pkg);
    let can = app.frame_capabilities(hdr);
    let card = Rect::new(PAD, 186.0, WIDTH - 2.0 * PAD, GAME_ROWS as f32 * 30.0 + 12.0);
    ui.g.fill(card, 14.0, PANEL);
    ui.g.stroke(card, 14.0, LINE, 1.0);
    let mut y = card.y + 6.0;
    let backend = model::LaunchSetting::FrameGeneration;
    let override_fg = app.launch_settings.value(backend) != "game";
    let generator = app.game.frame_generator(&app.launch_settings);
    for &i in shown.iter().skip(top).take(GAME_ROWS) {
        let o = &app.game.options[i];
        let is_generator = o.key == "frame_generator";
        let locked = o.key == "frame_generation" && override_fg;
        let idle = if is_generator && override_fg { None } else { app.game.idle(o) };
        let value = match o.key.as_str() {
            "frame_generator" => generator.clone(),
            "frame_generation" => app.game.multiplier(),
            _ => app.game.value(&o.key),
        };
        let edited = app.game.edits.contains_key(&o.key) || (is_generator || locked) && app.launch_settings.changed(backend);
        let lw = ui.g.width(&o.label, 13.5, Weight::Regular).min(250.0);
        ui.g.text(&o.label, card.x + 20.0, y + 7.0, 300.0, 13.5, Weight::Regular, Align::Left, if idle.is_some() { MUTED.a(0.6) } else { TEXT });
        ui.help(card.x + 20.0 + lw + 8.0, y + 7.0, &game_help(app, o, &can));
        let left = Rect::new(card.x + 300.0, y + 1.0, 30.0, 26.0);
        let right = Rect::new(card.x + 706.0, y + 1.0, 30.0, 26.0);
        if !locked {
            for (r, d, s) in [(left, -1, "‹"), (right, 1, "›")] {
                ui.g.fill(r, 7.0, if ui.hover(r) { Color(0x2A2438, 1.0) } else { Color(0x1E1A28, 1.0) });
                ui.g.label(s, r, 16.0, Weight::Semi, Align::Center, TEXT);
                ui.hits.push((r, Action::GameCycle(i, d)));
            }
        }
        let shown_value = if is_generator && override_fg {
            frame_generation_label(app, hdr)
        } else if locked {
            if generator == "xess" && !hdr && app.pkg.xess_fg_installed() { "2×".into() } else { "Off".into() }
        } else if o.key == "frame_generation" && matches!(value.as_str(), "5x" | "6x") && generator != "mvfg" && !can.extended_mfg {
            // A saved request can come from another PC or an earlier session.
            format!("{value} · {}", app.language.text("Unavailable"))
        } else if value == "default" {
            format!("default ({})", o.default_is)
        } else {
            value
        };
        ui.g.label(&shown_value, Rect::new(card.x + 334.0, y, 368.0, 28.0), 13.0, Weight::Semi, Align::Center, if edited { ACCENT_B } else { TEXT });
        let (tag, tone) = match o.when.as_str() {
            _ if locked || is_generator && (override_fg || app.launch_settings.changed(backend)) => ("restart", BAD),
            "now" => ("at once", GOOD),
            "reset" => ("renderer reload", ACCENT_A),
            _ => ("restart", BAD),
        };
        ui.g.text(tag, card.x + 748.0, y + 8.0, 100.0, 11.5, Weight::Semi, Align::Left, tone);
        y += 30.0;
    }
    let changed = !app.game.edits.is_empty() || app.launch_settings.has_changes();
    if changed {
        ui.link("Discard changes", PAD, HEIGHT - 50.0, Action::GameDiscard);
    }
    ui.primary_button("Save", Rect::new(WIDTH - PAD - 220.0, HEIGHT - 82.0, 220.0, 48.0), Action::GameSave, changed);
}

/// What a game setting does, when a change made in the game takes effect, and anything
/// that stops it here: its (?).
fn game_help(app: &App, o: &game::GameOption, can: &game::Can) -> String {
    let mut notes = vec![o.about.clone(), format!("Changed in the game: {}.", o.when_text.to_lowercase().trim_end_matches('.'))];
    if o.key == "frame_generator" {
        notes.push(model::LaunchSetting::FrameGeneration.spec().help.to_owned());
    }
    if o.key == "frame_generation" && app.launch_settings.value(model::LaunchSetting::FrameGeneration) != "game" {
        notes.push("The selected launcher backend controls frame generation for the next session.".into());
        return notes.join("\n\n");
    }
    if let Some(n) = app.game.idle(o) {
        notes.push(format!("Now: {}.", n.trim_end_matches('.')));
    }
    let value_of = |k: &str| app.game.value(k);
    let mut reasons: Vec<(&str, Vec<&str>)> = Vec::new();
    for v in &o.values {
        if let Some(why) = can.not_here(&o.key, v, &value_of) {
            if let Some((_, choices)) = reasons.iter_mut().find(|(text, _)| *text == why) {
                choices.push(v);
            } else {
                reasons.push((why, vec![v]));
            }
        }
    }
    let blocked: Vec<String> = reasons.into_iter()
        .map(|(why, values)| format!("{} — {}", values.join(", "), app.language.text(why)))
        .collect();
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

// Decorative skyline drawn by the same Direct2D renderer as the controls.
fn skyline(ui: &mut Ui, x: f32, y: f32) {
    ui.g.glow(x + 148.0, y + 88.0, 162.0, 122.0, ACCENT_B.a(0.26));
    for i in 0..50 {
        let t = i as f32 / 49.0;
        let half = (1.0 - (2.0 * t - 1.0).powi(2)).max(0.0).sqrt() * 76.0;
        if half > 0.0 {
            ui.g.fill(
                Rect::new(
                    x + 153.0 - half,
                    y + 8.0 + t * 150.0,
                    half * 2.0,
                    if i < 21 { 3.25 } else { 2.05 },
                ),
                0.0,
                if i < 23 {
                    Color(0xffc6a4, 0.96 - t * 0.3)
                } else {
                    Color(0xff81b6, 1.0 - t * 0.35)
                },
            );
        }
    }
    for layer in 0..2 {
        let mut col = 0;
        let mut dx = 0.0;
        while dx < 292.0 {
            let n = (col * 71 + layer * 53 + col * col * 3) % 97;
            let w = (10.0 + (n % 22) as f32).min(300.0 - dx);
            let h = 18.0 + (n % 74) as f32 * (if layer == 0 { 1.0 } else { 0.62 });
            let top = y + 158.0 - h;
            let shade = if layer == 0 {
                Color(0x512963, 1.0)
            } else {
                Color(0x21172f, 1.0)
            };
            ui.g.fill(Rect::new(x + dx, top, w, h), 1.0, shade);
            if n % 3 == 0 {
                ui.g.fill(Rect::new(x + dx + 4.0, top - 12.0, 1.1, 15.0), 0.0, shade);
            }
            if layer == 1 {
                for j in 0..((h - 4.0) / 6.0) as i32 {
                    if (j + col) % 3 != 0 {
                        ui.g.fill(
                            Rect::new(x + dx + 4.0, top + 4.0 + j as f32 * 6.0, w * 0.37, 1.4),
                            0.0,
                            ACCENT_B.a(0.45),
                        );
                    }
                }
            }
            dx += w + 1.0;
            col += 1;
        }
    }
    for i in 0..10 {
        let n = ((i * 17) % 29) as f32;
        ui.g.fill(
            Rect::new(
                x + 92.0 + n + i as f32 * 3.0,
                y + 162.0 + i as f32 * 3.6,
                123.0 - i as f32 * 10.6,
                1.6,
            ),
            0.75,
            ACCENT_B.a(0.45 - i as f32 * 0.04),
        );
    }
}

fn draw_home(ui: &mut Ui, app: &App) {
    use model::LaunchSetting as L;
    let main = Rect::new(PAD, 94.0, WIDTH - 2.0 * PAD, 242.0);
    ui.g.gradient(main, 20.0, Color(0x1b1627, 1.0), Color(0x362045, 1.0));
    skyline(ui, main.x + 512.0, main.y + 17.0);
    ui.g.stroke(main, 20.0, ACCENT_A.a(0.22), 1.0);
    let current = app.current().map(|c| app.with_game_values(c));
    let profile = current.as_ref().map_or("System check", |c| {
        if c.series_s {
            "Xbox Series S"
        } else {
            "Xbox Series X"
        }
    });
    let launch = &app.launch_settings;
    let state = if current.is_some() { GOOD } else { MUTED };
    ui.g.circle(94.0, 131.0, 4.5, state);
    ui.g.text(
        profile,
        108.0,
        121.0,
        380.0,
        14.0,
        Weight::Semi,
        Align::Left,
        state,
    );
    ui.g.text(
        "Delusion 2.0 RC1",
        88.0,
        149.0,
        420.0,
        40.0,
        Weight::Semi,
        Align::Left,
        TEXT,
    );
    let hardware = if let Some(h) = &app.hardware {
        format!(
            "{}   /   {} GB VRAM   /   {} GB RAM",
            h.gpu_short(),
            (h.vram_mb + 512) / 1024,
            (h.ram_mb + 512) / 1024
        )
    } else {
        app.language.text("Checking your PC…").to_owned()
    };
    ui.g.label(
        &hardware,
        Rect::new(90.0, 204.0, 450.0, 28.0),
        14.0,
        Weight::Regular,
        Align::Left,
        TEXT.a(0.82),
    );
    ui.primary_button(
        "Play",
        Rect::new(88.0, 254.0, 212.0, 54.0),
        Action::Play,
        current.is_some() && app.updating != Job::Running,
    );
    ui.secondary_button(
        "Graphics",
        Rect::new(315.0, 254.0, 148.0, 54.0),
        Action::Go(Screen::Settings),
    );
    let fg = match launch.value(L::FrameGeneration) {
        "off" => "Off".to_owned(),
        "xess" => "XeSS 2×".to_owned(),
        _ => {
            let mult = app.game.value("frame_generation");
            if mult.is_empty() || mult == "default" || mult == "off" {
                "Off".to_owned()
            } else {
                {
                    let generator = match app.game.value("frame_generator").as_str() {
                        "" | "default" => "Auto".into(),
                        "skodar" => "Skodar".into(),
                        "ditto" => "DittoSR".into(),
                        v => v.to_uppercase(),
                    };
                    format!("{}  {}", generator, mult.replace('x', "×"))
                }
            }
        }
    };
    let picture = current.as_ref().map_or_else(
        || "—".into(),
        |c| format!("{} × {}   ·   {} FPS", c.output.0, c.output.1, c.frame_rate),
    );
    let up = current.as_ref().map_or_else(
        || "—".into(),
        |c| {
            if c.upscaler == Upscaler::Off {
                "Game default".into()
            } else {
                format!("{}  {}", c.upscaler.label(), MODES[c.mode].1)
            }
        },
    );
    for (i, (title, value, detail, action)) in [
        ("Picture", picture, up, Action::Go(Screen::Settings)),
        (
            "Frame generation",
            fg,
            "Choose generator and multiplier".to_owned(),
            Action::FrameOptions,
        ),
        (
            "Performance",
            format!(
                "{}  ·  {} RAM",
                launch.label(L::CpuMode),
                if launch.value(L::MemoryMode) == "on" {
                    "Low"
                } else {
                    "Auto"
                }
            ),
            launch.hybrid_um_detail(),
            Action::Performance,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let r = Rect::new(PAD + i as f32 * 288.0, 358.0, 272.0, 124.0);
        let hot = ui.hover(r);
        ui.g.fill(r, 14.0, if hot { Color(0x261d36, 1.0) } else { PANEL });
        ui.g.stroke(r, 14.0, if hot { ACCENT_A.a(0.7) } else { LINE }, 1.0);
        ui.g.label(
            app.language.text(title),
            Rect::new(r.x + 20.0, r.y + 13.0, 214.0, 24.0),
            13.0,
            Weight::Semi,
            Align::Left,
            ACCENT_A,
        );
        ui.g.text(
            "›",
            r.x + 239.0,
            r.y + 8.0,
            18.0,
            21.0,
            Weight::Semi,
            Align::Center,
            MUTED,
        );
        ui.g.label(
            &value,
            Rect::new(r.x + 20.0, r.y + 43.0, 234.0, 29.0),
            17.0,
            Weight::Semi,
            Align::Left,
            TEXT,
        );
        ui.g.label(
            &detail,
            Rect::new(r.x + 20.0, r.y + 79.0, 234.0, 24.0),
            13.0,
            Weight::Regular,
            Align::Left,
            MUTED,
        );
        ui.hits.push((r, action));
    }
    if let Job::Failed(why) = &app.hardware_job {
        ui.g.text(
            why,
            PAD,
            492.0,
            640.0,
            14.0,
            Weight::Regular,
            Align::Left,
            BAD,
        );
        ui.link("Check again", 710.0, 500.0, Action::RetryHardware);
    } else {
        ui.g.text(
            "F10   Quick settings       /       Shift + F10   All settings",
            PAD,
            523.0,
            600.0,
            13.0,
            Weight::Regular,
            Align::Left,
            MUTED,
        );
        ui.link("Help & tools", 786.0, 520.0, Action::Go(Screen::Tools));
    }
}

fn draw_tools(ui: &mut Ui, app: &App) {
    ui.g.text(app.language.text("Help & tools"), PAD, 82.0, 600.0, 24.0, Weight::Semi, Align::Left, TEXT);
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
        ("Saves & settings", "Import or back up saves, settings and key bindings.".into(), Action::Go(Screen::Transfer)),
    ];
    let (w, h, gap) = ((WIDTH - 2.0 * PAD - 16.0) / 2.0, 112.0, 16.0);
    for (n, (title, body, a)) in cards.into_iter().enumerate() {
        let r = Rect::new(PAD + (n % 2) as f32 * (w + gap), 148.0 + (n / 2) as f32 * (h + gap), w, h);
        ui.card_button(r, title, &body, a);
    }
}

fn draw_transfer(ui: &mut Ui, app: &App) {
    let t = &app.transfer;
    ui.g.text(app.language.text("Saves & settings"), PAD, 82.0, 600.0, 24.0, Weight::Semi, Align::Left, TEXT);
    ui.g.text(
        "Import your saves and settings from another install, or export them to a folder. Existing files are backed up before import.",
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
    for (i, (_, name, help, _)) in transfer::ITEMS.iter().take(2).enumerate() {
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
    ui.g.text("Shader cache",card.x+24.0,card.y+128.0,260.0,14.0,Weight::Semi,Align::Left,ACCENT_A);
    ui.g.text("This version builds its own cache. Your existing shader and streaming caches stay in place.",
        card.x+24.0,card.y+155.0,card.w-48.0,13.0,Weight::Regular,Align::Left,MUTED);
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
        let hint = "Choose the folder containing your data. Review the selected items before clicking Copy into this install.";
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
    } else if app.launch_stage == LaunchStage::Playing {
        ui.heading("Delusion is running", "This window comes back when the game closes.", 150.0);
    } else {
        let y = ui.heading(
            "Getting the game ready…",
            app.language.text("The game opens automatically when preparation finishes."),
            150.0,
        );
        let track = Rect::new(PAD, y + 45.0, 600.0, 12.0);
        ui.g.fill(track, 6.0, LINE);
        let stage = match app.launch_stage {
            LaunchStage::Preparing(_) => "Preparing shaders…",
            LaunchStage::Cancelling => "Cancelling launch…",
            _ => "Starting the game…",
        };
        ui.g.text(stage, track.x, track.y - 26.0, track.w - 196.0, 14.0, Weight::Semi, Align::Left, TEXT);
        let fill = if let LaunchStage::Preparing(Some(progress)) = app.launch_stage {
            let fraction = (progress.completed as f64 / progress.total as f64) as f32;
            let status = format!("{} / {} · {}%", progress.completed, progress.total,
                (u128::from(progress.completed) * 100) / u128::from(progress.total));
            ui.g.text(&status, track.x + track.w - 182.0, track.y - 25.0, 182.0, 12.0,
                Weight::Semi, Align::Right, MUTED);
            Rect::new(track.x, track.y, track.w * fraction, track.h)
        } else {
            let width = track.w * 0.20;
            let phase = (app.launch_animation.elapsed().as_secs_f32() % 2.4) / 1.2;
            let at = if phase <= 1.0 { phase } else { 2.0 - phase };
            Rect::new(track.x + (track.w - width) * at, track.y, width, track.h)
        };
        if fill.w > 0.0 {
            ui.g.gradient(fill, 6.0_f32.min(fill.w / 2.0), ACCENT_A, ACCENT_B);
        }
        if app.launch_stage != LaunchStage::Cancelling
            && app.launch_control.as_ref().is_some_and(|control| !control.started())
        {
            ui.secondary_button("Cancel", Rect::new(track.x, track.y + track.h + 47.0, 128.0, 40.0), Action::CancelLaunch);
        }
        if let LaunchStage::Preparing(progress) = app.launch_stage {
            let caption = match progress {
                Some(progress) if progress.completed == progress.total => None,
                Some(progress) if progress.seconds_left.is_some() => progress.seconds_left.map(|seconds| {
                    let hours = seconds / 3600;
                    let minutes = seconds / 60 % 60;
                    let seconds = seconds % 60;
                    let duration = if hours > 0 {
                        format!("{hours}:{minutes:02}:{seconds:02}")
                    } else {
                        format!("{minutes}:{seconds:02}")
                    };
                    format!("{} · {duration}", app.language.text("Estimated time left"))
                }),
                _ => Some(app.language.text("Estimating time left…").to_owned()),
            };
            if let Some(caption) = caption {
                ui.g.text(&caption, track.x, track.y + track.h + 10.0, track.w, 12.0,
                    Weight::Regular, Align::Right, MUTED);
            }
        }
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
    if r.offer_nvidia_heap {
        let label = if running { "Waiting for Windows…" } else { "Set NVIDIA shader heap to 2048 MiB (admin)" };
        ui.secondary_button(label, Rect::new(PAD, y + 8.0, 400.0, 44.0), Action::NvidiaAdmin);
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
    g.set_locale(app.language);
    if g.begin(hwnd, dpi, BG).is_ok() {
        let mut ui = Ui { g: &mut g, language: app.language, hits: Vec::new(), primary: None, mouse: app.mouse, tip: None };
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
            Screen::Controls => draw_controls(&mut ui, app),
            Screen::Mods => draw_mods(&mut ui, app),
            Screen::Languages => draw_languages(&mut ui, app),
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

fn pick_folder(hwnd: HWND, start: &std::path::Path, title: &str) -> Option<PathBuf> {
    // SAFETY: the shell's folder picker, on this (COM apartment) thread.
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        let _ = dialog.SetTitle(&HSTRING::from(title));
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
fn pick_file(hwnd: HWND, language: i18n::Locale, title: &str) -> Option<PathBuf> {
    // SAFETY: the shell's file picker, on this (COM apartment) thread.
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST).ok()?;
        let _ = dialog.SetTitle(&HSTRING::from(language.text(title)));
        let libraries = HSTRING::from(language.text("Libraries"));
        let types = [
            windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC { pszName: w!("winmm.dll"), pszSpec: w!("winmm.dll") },
            windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC { pszName: PCWSTR(libraries.as_ptr()), pszSpec: w!("*.dll") },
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
            WM_TIMER if wparam.0 == LAUNCH_TIMER => {
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == CONTROLLER_TIMER => {
                app.poll_controller_capture(hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN if app.controller.capture.is_some() && wparam.0 == 0x1b => {
                drop(slot);
                run_action(hwnd, Action::ControllerCancel);
                Some(LRESULT(0))
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if app.screen == Screen::Controls && app.controls.capture.is_some() => {
                drop(slot);
                run_action(hwnd, Action::ControlsKey(wparam.0 as u16));
                Some(LRESULT(0))
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP | WM_MOUSEWHEEL
                if app.screen == Screen::Controls && app.controls.capture.is_some() =>
            {
                let high = (wparam.0 >> 16) as u16;
                let vk = match msg {
                    WM_LBUTTONUP => 1,
                    WM_RBUTTONUP => 2,
                    WM_MBUTTONUP => 4,
                    WM_XBUTTONUP if high == 2 => 6,
                    WM_XBUTTONUP => 5,
                    _ if high as i16 > 0 => 0x0e,
                    _ => 0x0f,
                };
                drop(slot);
                run_action(hwnd, Action::ControlsKey(vk));
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL if app.screen == Screen::Mods => {
                let delta = ((wparam.0 >> 16) & 0xffff) as u16 as i16;
                drop(slot);
                run_action(hwnd, Action::ModsScroll(if delta > 0 { -3 } else { 3 }));
                Some(LRESULT(0))
            }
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
            WM_CLOSE => {
                let control = app.launch_control.as_ref();
                match control.map(|control| control.cancel()) {
                    Some(Ok(true)) => {
                        app.close_after_launch = true;
                        app.set_launch_stage(LaunchStage::Cancelling);
                        Some(LRESULT(0))
                    }
                    Some(Err(error)) => {
                        app.notice = Some(format!("Couldn't cancel the launch ({error})."));
                        Some(LRESULT(0))
                    }
                    _ => None,
                }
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
    let language = APP.with(|app| app.borrow().as_ref().map(|app| app.language).unwrap_or_default());
    if a == Action::EditTimeline {
        let field = model::LaunchSetting::TimelineFrame;
        let previous = APP.with(|c| c.borrow().as_ref().map(|app| app.launch_settings.value(field).to_owned()));
        if let Some(value) = previous.as_deref().and_then(|value| frame_prompt::show(hwnd, value, language)) {
            APP.with(|c| {
                if let Some(app) = c.borrow_mut().as_mut() {
                    app.launch_settings.select(field, &value);
                    app.notice = None;
                }
            });
        }
    } else if a == Action::ChooseMfgDll {
        let picked = pick_file(hwnd, language, "Choose your MFG Unlocker winmm.dll");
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
        let title = if export { "Choose a folder to export to" } else { "Choose another Delusion folder" };
        let picked = pick_folder(hwnd, &start, language.text(title));
        APP.with(|c| {
            if let (Some(app), Some(dir)) = (c.borrow_mut().as_mut(), picked) {
                if export {
                    app.export(dir);
                } else {
                    match transfer::root_of(&dir) {
                        Some(root) => app.set_source(root),
                        None => app.notice = Some("No Delusion or larp saves or settings in that folder.".into()),
                    }
                }
            }
        });
    } else if a == Action::ChooseFolder {
        let start = APP.with(|c| c.borrow().as_ref().map(|a| a.game_dir.clone())).unwrap_or_default();
        let picked = pick_folder(hwnd, &start, language.text("Choose the game folder (the one with game_scarlett_master.exe)"));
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
    // Handle the one fixed-purpose request before the single-instance guard.
    if std::env::args_os().skip(1).eq([std::ffi::OsString::from(gpufix::HEAP_HELPER)]) {
        std::process::exit(gpufix::run_heap_helper());
    }
    let ready = std::env::current_exe().ok().is_some_and(|exe| {
        exe.parent().is_some_and(|p| p.join("bin/larp.exe").is_file()
            && p.join("bin/bcpack-tables.bin").is_file() && p.join("bin/launch.ps1").is_file())
    });
    if !ready {
        // SAFETY: no parent, both strings are static and terminated.
        unsafe { let _ = MessageBoxW(None, w!("Run Setup.cmd in this folder first. It builds the local engine. See README.md for prerequisites."), w!("Delusion 2.0 RC1"), MB_OK | MB_ICONINFORMATION); }
        return;
    }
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


