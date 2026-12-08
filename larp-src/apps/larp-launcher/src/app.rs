//! DelusionFix 9-language GUI Launcher Application Shell.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Instant;

use eframe::egui::{self, Align, Color32, CornerRadius, Id, Layout, RichText, Stroke, StrokeKind, Vec2};

use larp_core::i18n;

use crate::actions::{
    self, DownloadProgress, ElevationOutcome, ExitDiagnosis, LaunchParams, NvProfileAction,
};
use crate::config::{
    BudgetSelection, ConfigLocation, ConsoleSelection, FrameGenBackend, HardwarePreset,
    LauncherConfig, OptionalSdkStatus, ThemeMode, TriState, WarmMode, resolve_dlss_dir,
    resolve_dlss_nr_dir, resolve_fsr_dir, resolve_streamline_dir,
};
use crate::detect::{self, GameDirStatus, GpuInfo, GpuVendor, NvHeapStatus, RuntimeStatus};
use crate::gpu_fixer::{self, FixReport};
use crate::icons::{self, Icon};
use crate::options::{self, EnvKeyReject, OptionCategory, OptionControl, OptionSpec};
use crate::settings_sync;
use crate::theme::{self, Palette, SPACE_LG, SPACE_MD, SPACE_SM, alpha};
use crate::ui_kit::{self, Toast};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum NavPage {
    Overview,
    Performance,
    DisplayInput,
    Components,
    Advanced,
    Diagnostics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SdkKind {
    D3d12,
    Sdl3,
    Dlss,
    Streamline,
    Fsr,
}

enum BgEvent {
    GpuDetected(Option<GpuInfo>),
    NvHeapChecked(NvHeapStatus),
    CacheMeasured(actions::CacheUsage),
    CacheCleared(Result<u64, String>),
    NvFixFinished(NvProfileAction, Result<ElevationOutcome, String>),
    GpuFixFinished(FixReport),
    SdkProgress(SdkKind, DownloadProgress),
    SdkFinished(SdkKind, Result<Option<PathBuf>, String>),
    ZipLogsFinished(Result<String, String>),
    GameExited(Result<i32, String>),
}

pub struct LauncherApp {
    launcher_dir: PathBuf,
    config_loc: ConfigLocation,
    cfg: LauncherConfig,

    page: NavPage,
    active_palette: &'static Palette,
    applied_titlebar_dark: Option<bool>,
    reveal_countdown: u8,
    refresh_hz: Option<u32>,
    fps_custom_mode: bool,

    gpu: Option<GpuInfo>,
    runtime: RuntimeStatus,
    game_status: GameDirStatus,
    dlss_status: OptionalSdkStatus,
    streamline_status: OptionalSdkStatus,
    fsr_status: OptionalSdkStatus,
    dlss_nr_status: OptionalSdkStatus,
    nv_heap: NvHeapStatus,
    cache_usage: Option<actions::CacheUsage>,
    active_session: Option<(String, u32)>,

    show_clear_cache_modal: bool,
    d3d12_progress: Option<DownloadProgress>,
    sdl3_progress: Option<DownloadProgress>,
    dlss_progress: Option<DownloadProgress>,
    streamline_progress: Option<DownloadProgress>,
    fsr_progress: Option<DownloadProgress>,
    nv_busy: bool,
    fixer_busy: bool,
    fixer_report: Option<FixReport>,
    zip_busy: bool,
    game_running: bool,

    last_exit_code: Option<i32>,
    zip_result: Option<(bool, String)>,
    log_tail: Option<String>,

    opt_search: String,
    custom_env_key: String,
    custom_env_val: String,

    next_toast_id: u64,
    toasts: Vec<Toast>,

    tx: Sender<BgEvent>,
    rx: Receiver<BgEvent>,
}

impl LauncherApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        launcher_dir: PathBuf,
        config_loc: ConfigLocation,
        cfg: LauncherConfig,
    ) -> Self {
        theme::install_egui_themes(&cc.egui_ctx, cfg.theme);
        let active_palette = theme::resolve_palette(&cc.egui_ctx, cfg.theme);

        let (tx, rx) = mpsc::channel();
        let runtime = detect::inspect_runtime(&launcher_dir);
        let runtime_root = runtime.runtime_root().map(PathBuf::from);
        let game_status = detect::inspect_game_dir(cfg.game_dir.as_deref());
        let dlss_status = resolve_dlss_dir(cfg.dlss_dir.as_deref(), runtime_root.as_deref());
        let streamline_status =
            resolve_streamline_dir(cfg.streamline_dir.as_deref(), runtime_root.as_deref());
        let fsr_status = resolve_fsr_dir(cfg.fsr_dir.as_deref(), runtime_root.as_deref());
        let nr_fallback = streamline_status
            .resolved_path()
            .or_else(|| dlss_status.resolved_path());
        let dlss_nr_status = resolve_dlss_nr_dir(
            cfg.dlss_nr_dir.as_deref(),
            runtime_root.as_deref(),
            nr_fallback,
        );
        let logs_dir = actions::logs_folder_for(runtime.larp_exe.as_deref(), &launcher_dir);
        let log_tail = actions::read_play_log_tail(&logs_dir, 40);
        let active_session = detect::find_active_session_process();
        let refresh_hz = detect::detect_primary_refresh_hz();
        let fps_custom_mode = !is_preset_fps(&cfg.frame_rate, refresh_hz);

        let mut app = Self {
            launcher_dir,
            config_loc,
            cfg,
            page: NavPage::Overview,
            active_palette,
            applied_titlebar_dark: None,
            reveal_countdown: 2,
            refresh_hz,
            fps_custom_mode,
            gpu: None,
            runtime,
            game_status,
            dlss_status,
            streamline_status,
            fsr_status,
            dlss_nr_status,
            nv_heap: NvHeapStatus::Checking,
            cache_usage: None,
            active_session,
            show_clear_cache_modal: false,
            d3d12_progress: None,
            sdl3_progress: None,
            dlss_progress: None,
            streamline_progress: None,
            fsr_progress: None,
            nv_busy: false,
            fixer_busy: false,
            fixer_report: None,
            zip_busy: false,
            game_running: false,
            last_exit_code: None,
            zip_result: None,
            log_tail,
            opt_search: String::new(),
            custom_env_key: String::new(),
            custom_env_val: String::new(),
            next_toast_id: 1,
            toasts: Vec::new(),
            tx,
            rx,
        };

        app.sync_from_title_settings();
        app.sync_native_theme(&cc.egui_ctx, active_palette);
        app.spawn_gpu_detect(&cc.egui_ctx);
        app.spawn_nv_check(&cc.egui_ctx);
        app.spawn_cache_measure(&cc.egui_ctx);
        app
    }

    fn push_toast(&mut self, ok: bool, message: String) {
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(Toast {
            id,
            ok,
            message,
            created_at: Instant::now(),
        });
    }

    fn spawn_gpu_detect(&self, ctx: &egui::Context) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let gpu = detect::detect_gpu();
            let _ = tx.send(BgEvent::GpuDetected(gpu));
            ctx.request_repaint();
        });
    }

    fn spawn_nv_check(&self, ctx: &egui::Context) {
        let Some(larp_exe) = self.runtime.larp_exe.clone() else {
            return;
        };
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let status = detect::query_nv_heap(&larp_exe);
            let _ = tx.send(BgEvent::NvHeapChecked(status));
            ctx.request_repaint();
        });
    }

    fn spawn_cache_measure(&self, ctx: &egui::Context) {
        let Some(cache_dir) = self.cfg.effective_cache_dir(&self.config_loc) else {
            return;
        };
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let usage = actions::measure_cache_usage(&cache_dir);
            let _ = tx.send(BgEvent::CacheMeasured(usage));
            ctx.request_repaint();
        });
    }

    fn trigger_gpu_fixer(&mut self, ctx: &egui::Context, apply_nv: bool) {
        if self.fixer_busy {
            return;
        }
        self.fixer_busy = true;
        let launcher_dir = self.launcher_dir.clone();
        let runtime = self.runtime.clone();
        let game_exe = self.game_status.executable().map(PathBuf::from);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let report = gpu_fixer::run_full_fix(
                &launcher_dir,
                &runtime,
                game_exe.as_deref(),
                apply_nv,
            );
            let _ = tx.send(BgEvent::GpuFixFinished(report));
            ctx.request_repaint();
        });
    }

    fn save_config(&mut self) {
        if let Err(err) = self.cfg.save(&self.config_loc.path) {
            self.push_toast(false, format!("{err:#}"));
        }
    }

    fn sync_from_title_settings(&mut self) {
        let Some(data_dir) = self.cfg.effective_data_dir(&self.config_loc) else {
            return;
        };
        let Some(ts) = settings_sync::read_title_settings(&data_dir) else {
            return;
        };
        if let Some(res) = ts.resolution {
            self.cfg.resolution = res;
        }
        if let Some(fps) = ts.frame_rate
            && settings_sync::is_standard_f10_frame_rate(&self.cfg.frame_rate)
        {
            self.cfg.frame_rate = fps;
        }
        if let Some(fg) = ts.frame_generator {
            self.cfg.frame_generator = FrameGenBackend::parse(&fg);
        }
        if let Some(lang) = ts.language {
            let mapped = settings_sync::ini_lang_to_launcher(&lang);
            if mapped != self.cfg.language {
                self.cfg.language = mapped;
                i18n::set_language(Some(&self.cfg.language));
            }
        }
        self.fps_custom_mode = !is_preset_fps(&self.cfg.frame_rate, self.refresh_hz);
    }

    fn sync_to_title_settings(&self) {
        let Some(data_dir) = self.cfg.effective_data_dir(&self.config_loc) else {
            return;
        };
        let res_trimmed = self.cfg.resolution.trim();
        let fps_trimmed = self.cfg.frame_rate.trim();
        let patch = settings_sync::TitleSettings {
            resolution: Some(if res_trimmed.is_empty() {
                "default".to_owned()
            } else {
                res_trimmed.to_owned()
            }),
            frame_rate: settings_sync::is_standard_f10_frame_rate(fps_trimmed).then(|| {
                if fps_trimmed.is_empty() {
                    "default".to_owned()
                } else {
                    fps_trimmed.to_owned()
                }
            }),
            frame_generator: Some(self.cfg.frame_generator.as_str().to_owned()),
            language: Some(settings_sync::launcher_lang_to_ini(&self.cfg.language)),
        };
        let _ = settings_sync::write_title_settings(&data_dir, &patch);
    }

    fn sync_native_theme(&mut self, ctx: &egui::Context, pal: &Palette) {
        if self.applied_titlebar_dark != Some(pal.is_dark) {
            ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if pal.is_dark {
                egui::SystemTheme::Dark
            } else {
                egui::SystemTheme::Light
            }));
            theme::apply_native_title_bar_theme(pal);
            self.applied_titlebar_dark = Some(pal.is_dark);
        }
    }

    fn refresh_paths(&mut self, ctx: &egui::Context) {
        self.runtime = detect::inspect_runtime(&self.launcher_dir);
        let runtime_root = self.runtime.runtime_root().map(PathBuf::from);
        self.game_status = detect::inspect_game_dir(self.cfg.game_dir.as_deref());
        self.dlss_status = resolve_dlss_dir(cfg_path(&self.cfg.dlss_dir), runtime_root.as_deref());
        self.streamline_status =
            resolve_streamline_dir(cfg_path(&self.cfg.streamline_dir), runtime_root.as_deref());
        self.fsr_status = resolve_fsr_dir(cfg_path(&self.cfg.fsr_dir), runtime_root.as_deref());
        let nr_fallback = self
            .streamline_status
            .resolved_path()
            .or_else(|| self.dlss_status.resolved_path());
        self.dlss_nr_status = resolve_dlss_nr_dir(
            cfg_path(&self.cfg.dlss_nr_dir),
            runtime_root.as_deref(),
            nr_fallback,
        );
        self.active_session = detect::find_active_session_process();
        let logs_dir = actions::logs_folder_for(self.runtime.larp_exe.as_deref(), &self.launcher_dir);
        self.log_tail = actions::read_play_log_tail(&logs_dir, 40);
        self.sync_from_title_settings();
        self.spawn_cache_measure(ctx);
    }

    fn set_game_dir(&mut self, path: PathBuf, ctx: &egui::Context) {
        let dir = if path.is_file() {
            path.parent().map(PathBuf::from).unwrap_or(path)
        } else {
            path
        };
        self.cfg.game_dir = Some(dir);
        self.save_config();
        self.refresh_paths(ctx);
        match &self.game_status {
            GameDirStatus::ReadyManifest {
                title_name,
                title_id,
                ..
            } => {
                self.push_toast(
                    true,
                    i18n::format("launcher.game.ready_manifest", &[title_name, title_id]),
                );
            }
            GameDirStatus::ReadyFallback { exe } => {
                let name = exe.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                self.push_toast(
                    true,
                    i18n::format("launcher.game.ready_fallback", &[&name]),
                );
            }
            GameDirStatus::NoExecutable => {
                self.push_toast(false, i18n::text("launcher.game.no_exe").to_owned());
            }
            GameDirStatus::Unset => {}
        }
    }

    fn export_config(&mut self) {
        let initial = self.config_loc.path.parent();
        if let Some(dst) = actions::pick_save_ini(initial, "delusionfix.ini") {
            match self.cfg.save(&dst) {
                Ok(()) => self.push_toast(
                    true,
                    i18n::format("launcher.cfg.exported", &[&dst.display().to_string()]),
                ),
                Err(e) => self.push_toast(false, format!("{e:#}")),
            }
        }
    }

    fn import_config(&mut self, ctx: &egui::Context) {
        let initial = self.config_loc.path.parent();
        if let Some(src) = actions::pick_open_ini(initial) {
            match std::fs::read_to_string(&src) {
                Ok(text) => {
                    self.cfg = LauncherConfig::from_ini(&text);
                    i18n::set_language(Some(&self.cfg.language));
                    theme::set_egui_theme_mode(ctx, self.cfg.theme);
                    self.save_config();
                    self.refresh_paths(ctx);
                    self.push_toast(
                        true,
                        i18n::format("launcher.cfg.imported", &[&src.display().to_string()]),
                    );
                }
                Err(e) => self.push_toast(false, format!("{e}")),
            }
        }
    }

    fn handle_drag_and_drop(&mut self, ctx: &egui::Context, pal: &Palette) {
        let hovered = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });

        if let Some(first) = dropped.into_iter().next() {
            self.set_game_dir(first, ctx);
            return;
        }

        if hovered {
            let rect = ctx.content_rect();
            egui::Area::new(Id::new("drop_overlay"))
                .order(egui::Order::Foreground)
                .fixed_pos(rect.min)
                .show(ctx, |ui| {
                    ui.set_min_size(rect.size());
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::ZERO, alpha(pal.bg_canvas, 220));
                    let box_rect = rect.shrink(28.0);
                    let overlay_bg = if pal.is_dark {
                        pal.bg_card_elevated
                    } else {
                        pal.bg_card
                    };
                    p.rect_filled(box_rect, CornerRadius::same(14), alpha(overlay_bg, 238));
                    p.rect_stroke(
                        box_rect,
                        CornerRadius::same(14),
                        Stroke::new(2.0_f32, pal.accent_cyan),
                        StrokeKind::Inside,
                    );
                    ui.scope_builder(egui::UiBuilder::new().max_rect(box_rect), |ui| {
                        ui.centered_and_justified(|ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space(box_rect.height() * 0.34);
                                icons::widget(ui, Icon::DropFolder, 48.0, pal.accent_cyan);
                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new(i18n::text("launcher.drop.hint"))
                                        .size(17.0)
                                        .strong()
                                        .color(pal.text_primary),
                                );
                            });
                        });
                    });
                });
        }
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                BgEvent::GpuDetected(gpu) => self.gpu = gpu,
                BgEvent::NvHeapChecked(nv) => self.nv_heap = nv,
                BgEvent::CacheMeasured(usage) => self.cache_usage = Some(usage),
                BgEvent::CacheCleared(res) => {
                    match res {
                        Ok(freed) => {
                            let msg = i18n::format(
                                "launcher.cache.cleared",
                                &[&actions::format_bytes(freed)],
                            );
                            self.push_toast(true, msg);
                        }
                        Err(e) => self.push_toast(false, e),
                    }
                    self.spawn_cache_measure(ctx);
                }
                BgEvent::NvFixFinished(action, res) => {
                    self.nv_busy = false;
                    match res {
                        Ok(ElevationOutcome::Success) => {
                            self.nv_heap = NvHeapStatus::Checking;
                            self.spawn_nv_check(ctx);
                            let msg = match action {
                                NvProfileAction::SetMb(mb) => i18n::format("launcher.nv.ok", &[&mb]),
                                NvProfileAction::Remove => {
                                    i18n::text("launcher.nv.removed").to_owned()
                                }
                            };
                            self.push_toast(true, msg);
                        }
                        Ok(ElevationOutcome::Cancelled) => {
                            self.push_toast(
                                false,
                                i18n::text("launcher.nv.uac_cancelled").to_owned(),
                            );
                        }
                        Err(e) => {
                            self.push_toast(false, i18n::format("launcher.nv.fix_err", &[&e]));
                        }
                    }
                }
                BgEvent::GpuFixFinished(report) => {
                    self.fixer_busy = false;
                    self.nv_heap = report.nv_heap.clone();
                    let ok = report.missing_files.is_empty() && report.gpu_pref_errors.is_empty();
                    self.push_toast(
                        ok,
                        i18n::format("launcher.fixer.done_toast", &[&report.unblocked_files]),
                    );
                    self.fixer_report = Some(report);
                }
                BgEvent::SdkProgress(kind, prog) => match kind {
                    SdkKind::D3d12 => self.d3d12_progress = Some(prog),
                    SdkKind::Sdl3 => self.sdl3_progress = Some(prog),
                    SdkKind::Dlss => self.dlss_progress = Some(prog),
                    SdkKind::Streamline => self.streamline_progress = Some(prog),
                    SdkKind::Fsr => self.fsr_progress = Some(prog),
                },
                BgEvent::SdkFinished(kind, res) => match kind {
                    SdkKind::D3d12 => {
                        self.d3d12_progress = None;
                        match res {
                            Ok(_) => {
                                self.refresh_paths(ctx);
                                self.push_toast(true, i18n::text("launcher.d3d12.ready").to_owned());
                            }
                            Err(e) => self.push_toast(
                                false,
                                i18n::format("launcher.d3d12.download_err", &[&e]),
                            ),
                        }
                    }
                    SdkKind::Sdl3 => {
                        self.sdl3_progress = None;
                        match res {
                            Ok(_) => {
                                self.refresh_paths(ctx);
                                self.push_toast(true, i18n::text("launcher.sdl3.ready").to_owned());
                            }
                            Err(e) => self.push_toast(
                                false,
                                i18n::format("launcher.sdl3.download_err", &[&e]),
                            ),
                        }
                    }
                    SdkKind::Dlss => {
                        self.dlss_progress = None;
                        match res {
                            Ok(dir) => {
                                self.cfg.dlss_dir = dir;
                                self.save_config();
                                self.refresh_paths(ctx);
                                self.push_toast(
                                    true,
                                    i18n::text("launcher.dlss.installed").to_owned(),
                                );
                            }
                            Err(e) => self.push_toast(
                                false,
                                i18n::format("launcher.dlss.download_err", &[&e]),
                            ),
                        }
                    }
                    SdkKind::Streamline => {
                        self.streamline_progress = None;
                        match res {
                            Ok(dir) => {
                                self.cfg.streamline_dir = dir;
                                self.save_config();
                                self.refresh_paths(ctx);
                                self.push_toast(
                                    true,
                                    i18n::text("launcher.streamline.installed").to_owned(),
                                );
                            }
                            Err(e) => self.push_toast(
                                false,
                                i18n::format("launcher.streamline.download_err", &[&e]),
                            ),
                        }
                    }
                    SdkKind::Fsr => {
                        self.fsr_progress = None;
                        match res {
                            Ok(dir) => {
                                self.cfg.fsr_dir = dir;
                                self.save_config();
                                self.refresh_paths(ctx);
                                self.push_toast(
                                    true,
                                    i18n::text("launcher.fsr.installed").to_owned(),
                                );
                            }
                            Err(e) => self.push_toast(
                                false,
                                i18n::format("launcher.fsr.download_err", &[&e]),
                            ),
                        }
                    }
                },
                BgEvent::ZipLogsFinished(res) => {
                    self.zip_busy = false;
                    match res {
                        Ok(path) => {
                            let msg = i18n::format("launcher.diag.zip_done", &[&path]);
                            self.zip_result = Some((true, msg.clone()));
                            self.push_toast(true, msg);
                        }
                        Err(e) => {
                            let msg = i18n::format("launcher.diag.zip_err", &[&e]);
                            self.zip_result = Some((false, msg.clone()));
                            self.push_toast(false, msg);
                        }
                    }
                }
                BgEvent::GameExited(res) => {
                    self.game_running = false;
                    self.refresh_paths(ctx);
                    match res {
                        Ok(code) => {
                            self.last_exit_code = Some(code);
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                            if code != 0 {
                                self.page = NavPage::Diagnostics;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                            }
                        }
                        Err(e) => {
                            self.push_toast(false, e);
                            self.page = NavPage::Diagnostics;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        }
                    }
                }
            }
        }
    }

    fn trigger_sdk_install(&mut self, ctx: &egui::Context, kind: SdkKind) {
        let busy = match kind {
            SdkKind::D3d12 => self.d3d12_progress.is_some(),
            SdkKind::Sdl3 => self.sdl3_progress.is_some(),
            SdkKind::Dlss => self.dlss_progress.is_some(),
            SdkKind::Streamline => self.streamline_progress.is_some(),
            SdkKind::Fsr => self.fsr_progress.is_some(),
        };
        if busy {
            return;
        }
        let target_root = self
            .runtime
            .runtime_root()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.launcher_dir.clone());
        let initial = DownloadProgress {
            downloaded_bytes: 0,
            total_bytes: None,
        };
        match kind {
            SdkKind::D3d12 => self.d3d12_progress = Some(initial),
            SdkKind::Sdl3 => self.sdl3_progress = Some(initial),
            SdkKind::Dlss => self.dlss_progress = Some(initial),
            SdkKind::Streamline => self.streamline_progress = Some(initial),
            SdkKind::Fsr => self.fsr_progress = Some(initial),
        }

        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let mut emit = |p: DownloadProgress| {
                let _ = tx.send(BgEvent::SdkProgress(kind, p));
                ctx.request_repaint();
            };
            let res = match kind {
                SdkKind::D3d12 => actions::install_agility_sdk(&target_root, &mut emit)
                    .map(|()| None)
                    .map_err(|e| format!("{e:#}")),
                SdkKind::Sdl3 => actions::install_sdl3(&target_root, &mut emit)
                    .map(|()| None)
                    .map_err(|e| format!("{e:#}")),
                SdkKind::Dlss => actions::install_nvidia_dlss(&target_root, &mut emit)
                    .map(Some)
                    .map_err(|e| format!("{e:#}")),
                SdkKind::Streamline => actions::install_nvidia_streamline(&target_root, &mut emit)
                    .map(Some)
                    .map_err(|e| format!("{e:#}")),
                SdkKind::Fsr => actions::install_amd_fsr(&target_root, &mut emit)
                    .map(Some)
                    .map_err(|e| format!("{e:#}")),
            };
            let _ = tx.send(BgEvent::SdkFinished(kind, res));
            ctx.request_repaint();
        });
    }

    fn trigger_nv_action(&mut self, ctx: &egui::Context, action: NvProfileAction) {
        if self.nv_busy {
            return;
        }
        let Some(larp_exe) = self.runtime.larp_exe.clone() else {
            return;
        };
        self.nv_busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let res =
                actions::run_nv_profile_elevated(&larp_exe, action).map_err(|e| format!("{e:#}"));
            let _ = tx.send(BgEvent::NvFixFinished(action, res));
            ctx.request_repaint();
        });
    }

    fn trigger_clear_cache(&mut self, ctx: &egui::Context) {
        let (Some(cache), Some(data)) = (
            self.cfg.effective_cache_dir(&self.config_loc),
            self.cfg.effective_data_dir(&self.config_loc),
        ) else {
            return;
        };
        let game = self.cfg.game_dir.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let res = actions::clear_cache(&cache, &data, game.as_deref())
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(BgEvent::CacheCleared(res));
            ctx.request_repaint();
        });
    }

    fn trigger_zip_logs(&mut self, ctx: &egui::Context) {
        if self.zip_busy {
            return;
        }
        let (Some(larp_exe), Some(data_dir)) = (
            self.runtime.larp_exe.clone(),
            self.cfg.effective_data_dir(&self.config_loc),
        ) else {
            return;
        };
        self.zip_busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let res = actions::run_zip_logs(&larp_exe, &data_dir).map_err(|e| format!("{e:#}"));
            let _ = tx.send(BgEvent::ZipLogsFinished(res));
            ctx.request_repaint();
        });
    }

    fn launch_blocker(&self) -> Option<String> {
        if let Some((name, pid)) = &self.active_session {
            return Some(i18n::format("launcher.session.active", &[name, pid]));
        }
        if self.runtime.larp_exe.is_none() {
            return Some(i18n::text("launcher.larp_exe.missing").to_owned());
        }
        if self.runtime.shader_replace_dir.is_none() {
            return Some(i18n::text("launcher.shader_replace.missing").to_owned());
        }
        if self.runtime.d3d12_core_dll.is_none() {
            return Some(i18n::text("launcher.d3d12.missing").to_owned());
        }
        if self.runtime.sdl3_dll.is_none() {
            return Some(i18n::text("launcher.sdl3.missing").to_owned());
        }
        match &self.game_status {
            GameDirStatus::Unset => Some(i18n::text("launcher.game.missing").to_owned()),
            GameDirStatus::NoExecutable => Some(i18n::text("launcher.game.no_exe").to_owned()),
            GameDirStatus::ReadyManifest { .. } | GameDirStatus::ReadyFallback { .. } => None,
        }
    }

    fn has_health_attention(&self) -> bool {
        self.active_session.is_some()
            || self.runtime.larp_exe.is_none()
            || self.runtime.shader_replace_dir.is_none()
            || self.runtime.d3d12_core_dll.is_none()
            || self.runtime.sdl3_dll.is_none()
            || matches!(self.nv_heap, NvHeapStatus::Default512)
            || !matches!(
                self.game_status,
                GameDirStatus::ReadyManifest { .. } | GameDirStatus::ReadyFallback { .. }
            )
    }

    fn has_component_attention(&self) -> bool {
        self.runtime.d3d12_core_dll.is_none()
            || self.runtime.sdl3_dll.is_none()
            || matches!(self.dlss_status, OptionalSdkStatus::Invalid)
            || matches!(self.streamline_status, OptionalSdkStatus::Invalid)
            || matches!(self.fsr_status, OptionalSdkStatus::Invalid)
            || matches!(self.dlss_nr_status, OptionalSdkStatus::Invalid)
    }

    fn trigger_launch(&mut self, ctx: &egui::Context) {
        self.active_session = detect::find_active_session_process();
        if self.game_running || self.launch_blocker().is_some() {
            return;
        }
        let (Some(larp_exe), Some(shader_replace), Some(game_dir), Some(game_exe), Some(data_dir), Some(cache_dir)) = (
            self.runtime.larp_exe.as_ref(),
            self.runtime.shader_replace_dir.as_ref(),
            self.cfg.game_dir.as_ref(),
            self.game_status.executable(),
            self.cfg.effective_data_dir(&self.config_loc),
            self.cfg.effective_cache_dir(&self.config_loc),
        ) else {
            return;
        };

        let console = actions::effective_console(self.cfg.console_mode, self.gpu.as_ref());
        let stream_budget_mb =
            actions::effective_stream_budget(self.cfg.stream_budget, self.gpu.as_ref());

        let params = LaunchParams {
            larp_exe,
            game_dir,
            game_exe,
            data_dir: &data_dir,
            cache_dir: &cache_dir,
            shader_replace_dir: shader_replace,
            dlss_dir: self.dlss_status.resolved_path(),
            streamline_dir: self.streamline_status.resolved_path(),
            fsr_dir: self.fsr_status.resolved_path(),
            dlss_nr_dir: self.dlss_nr_status.resolved_path(),
            bindings_ini: self.runtime.bindings_ini.as_deref(),
            console,
            resolution: &self.cfg.resolution,
            frame_rate: &self.cfg.frame_rate,
            stream_budget_mb,
            warm: self.cfg.warm,
            licenses: &self.cfg.licenses,
            frame_generator: self.cfg.frame_generator,
            low_vram: self.cfg.low_vram,
            record_side: self.cfg.record_side,
            even_pacing: self.cfg.even_pacing,
            reflex_limit: self.cfg.reflex_limit,
            audio_lock: self.cfg.audio_lock,
            preload_threads: &self.cfg.preload_threads,
            pipeline_wait_ms: &self.cfg.pipeline_wait_ms,
            d3d12_adapter: &self.cfg.d3d12_adapter,
            language: &self.cfg.language,
            skip_intro: true,
            env_overrides: &self.cfg.env_overrides,
        };

        match actions::spawn_larp(&params) {
            Ok(mut child) => {
                if self.cfg.close_on_launch {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                self.game_running = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                let tx = self.tx.clone();
                let ctx = ctx.clone();
                thread::spawn(move || {
                    let res = child
                        .wait()
                        .map(|st| st.code().unwrap_or(-1))
                        .map_err(|e| e.to_string());
                    let _ = tx.send(BgEvent::GameExited(res));
                    ctx.request_repaint();
                });
            }
            Err(e) => {
                self.push_toast(false, format!("{e:#}"));
            }
        }
    }
}

fn cfg_path(opt: &Option<PathBuf>) -> Option<&std::path::Path> {
    opt.as_deref()
}

impl eframe::App for LauncherApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.active_palette.bg_canvas.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let pal = theme::resolve_palette(ctx, self.cfg.theme);
        self.active_palette = pal;
        self.sync_native_theme(ctx, pal);
        self.drain_events(ctx);

        egui::TopBottomPanel::top("accent_strip")
            .exact_height(3.0)
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                ui_kit::top_gradient_bar(ui, pal);
            });

        egui::SidePanel::left("sidebar")
            .exact_width(224.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(pal.bg_sidebar)
                    .stroke(Stroke::new(1.0_f32, pal.divider))
                    .inner_margin(egui::Margin::symmetric(14, 16)),
            )
            .show(ctx, |ui| {
                self.draw_sidebar(ui, ctx, pal);
            });

        if self.page == NavPage::Overview {
            egui::TopBottomPanel::bottom("launch_dock")
                .frame(
                    egui::Frame::new()
                        .fill(pal.bg_sidebar)
                        .stroke(Stroke::new(1.0_f32, pal.divider))
                        .inner_margin(egui::Margin::symmetric(20, 12)),
                )
                .show(ctx, |ui| {
                    self.draw_launch_dock(ui, ctx, pal);
                });
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pal.bg_canvas).inner_margin(egui::Margin::same(20)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("page_scroll", self.page))
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.page {
                        NavPage::Overview => self.draw_overview_page(ui, ctx, pal),
                        NavPage::Performance => self.draw_performance_page(ui, pal),
                        NavPage::DisplayInput => self.draw_display_input_page(ui, pal),
                        NavPage::Components => self.draw_components_page(ui, ctx, pal),
                        NavPage::Advanced => self.draw_advanced_page(ui, pal),
                        NavPage::Diagnostics => self.draw_diagnostics_page(ui, ctx, pal),
                    });
            });

        self.handle_drag_and_drop(ctx, pal);

        if self.show_clear_cache_modal {
            self.draw_clear_cache_modal(ctx, pal);
        }

        ui_kit::toast_overlay(ctx, pal, &mut self.toasts);

        if self.reveal_countdown > 0 {
            self.reveal_countdown -= 1;
            if self.reveal_countdown == 0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            } else {
                ctx.request_repaint();
            }
        }
    }
}

impl LauncherApp {
    fn draw_sidebar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                icons::brand_widget(ui, 26.0);
                ui.add_space(4.0);
                ui.label(
                    RichText::new(i18n::text("launcher.title"))
                        .size(18.0)
                        .strong()
                        .color(pal.text_primary),
                );
            });
            ui.label(
                RichText::new(i18n::text("launcher.subtitle"))
                    .size(11.5)
                    .color(pal.text_muted),
            );
            if self.config_loc.portable {
                ui.add_space(6.0);
                ui_kit::status_pill(
                    ui,
                    pal,
                    pal.accent_cyan,
                    i18n::text("launcher.portable_badge"),
                );
            }

            ui.add_space(18.0);

            let overview_badge = self.has_health_attention().then_some(pal.state_amber);
            if ui_kit::sidebar_nav_item(
                ui,
                pal,
                "nav_overview",
                Icon::Overview,
                i18n::text("launcher.nav.overview"),
                self.page == NavPage::Overview,
                overview_badge,
            )
            .clicked()
            {
                self.page = NavPage::Overview;
                ctx.request_repaint();
            }

            ui.add_space(4.0);

            let perf_badge = (self.performance_override_count() > 0).then_some(pal.accent_cyan);
            if ui_kit::sidebar_nav_item(
                ui,
                pal,
                "nav_performance",
                Icon::Chip,
                i18n::text("launcher.nav.performance"),
                self.page == NavPage::Performance,
                perf_badge,
            )
            .clicked()
            {
                self.page = NavPage::Performance;
                ctx.request_repaint();
            }

            ui.add_space(4.0);

            let display_badge = (self.count_overrides_in_categories(OptionCategory::DISPLAY_EXPERIENCE) > 0)
                .then_some(pal.accent_cyan);
            if ui_kit::sidebar_nav_item(
                ui,
                pal,
                "nav_display_input",
                Icon::Monitor,
                i18n::text("launcher.nav.display_input"),
                self.page == NavPage::DisplayInput,
                display_badge,
            )
            .clicked()
            {
                self.page = NavPage::DisplayInput;
                ctx.request_repaint();
            }

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            let comp_badge = self.has_component_attention().then_some(pal.state_amber);
            if ui_kit::sidebar_nav_item(
                ui,
                pal,
                "nav_components",
                Icon::Folders,
                i18n::text("launcher.nav.components"),
                self.page == NavPage::Components,
                comp_badge,
            )
            .clicked()
            {
                self.page = NavPage::Components;
                ctx.request_repaint();
            }

            ui.add_space(4.0);

            let adv_count = self.count_overrides_in_categories(OptionCategory::ADVANCED_GROUPS)
                + self.custom_env_count();
            let adv_badge = (adv_count > 0).then_some(pal.accent_cyan);
            if ui_kit::sidebar_nav_item(
                ui,
                pal,
                "nav_advanced",
                Icon::Sliders,
                i18n::text("launcher.nav.advanced"),
                self.page == NavPage::Advanced,
                adv_badge,
            )
            .clicked()
            {
                self.page = NavPage::Advanced;
                ctx.request_repaint();
            }

            ui.add_space(4.0);

            let diag_badge = self
                .last_exit_code
                .is_some_and(|c| c != 0)
                .then_some(pal.state_coral);
            if ui_kit::sidebar_nav_item(
                ui,
                pal,
                "nav_diagnostics",
                Icon::Diagnostics,
                i18n::text("launcher.nav.diagnostics"),
                self.page == NavPage::Diagnostics,
                diag_badge,
            )
            .clicked()
            {
                self.page = NavPage::Diagnostics;
                ctx.request_repaint();
            }

            ui.add_space(16.0);
            ui.separator();
            ui.add_space(10.0);

            ui.horizontal(|ui| {
                if ui_kit::secondary_button(
                    ui,
                    pal,
                    Icon::Archive,
                    i18n::text("launcher.cfg.import_btn"),
                    !self.game_running,
                )
                .clicked()
                {
                    self.import_config(ctx);
                }
                if ui_kit::secondary_button(
                    ui,
                    pal,
                    Icon::ExternalLink,
                    i18n::text("launcher.cfg.export_btn"),
                    true,
                )
                .clicked()
                {
                    self.export_config();
                }
            });
        });

        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
            let current_label = if self.cfg.language.eq_ignore_ascii_case("auto") {
                i18n::text("launcher.lang.auto").to_owned()
            } else {
                i18n::language_name(&self.cfg.language)
                    .unwrap_or(&self.cfg.language)
                    .to_owned()
            };

            let prev = self.cfg.language.clone();
            egui::ComboBox::from_id_salt("sidebar_language")
                .selected_text(current_label)
                .width(194.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.cfg.language,
                        "auto".to_owned(),
                        i18n::text("launcher.lang.auto"),
                    );
                    for (tag, name) in i18n::languages() {
                        ui.selectable_value(
                            &mut self.cfg.language,
                            tag.to_owned(),
                            format!("{name} ({tag})"),
                        );
                    }
                });
            if self.cfg.language != prev {
                i18n::set_language(Some(&self.cfg.language));
                self.save_config();
                self.sync_to_title_settings();
            }

            ui.horizontal(|ui| {
                icons::widget(ui, Icon::Globe, 13.5, pal.text_muted);
                ui.label(
                    RichText::new(i18n::text("launcher.lang.label"))
                        .size(12.0)
                        .color(pal.text_muted),
                );
            });

            ui.add_space(SPACE_SM);

            let theme_items = [
                (ThemeMode::System, i18n::text("launcher.theme.system")),
                (ThemeMode::Dark, i18n::text("launcher.theme.dark")),
                (ThemeMode::Light, i18n::text("launcher.theme.light")),
            ];
            if ui_kit::compact_segmented_control(
                ui,
                pal,
                "theme_seg",
                &mut self.cfg.theme,
                &theme_items,
            ) {
                theme::set_egui_theme_mode(ctx, self.cfg.theme);
                let next_pal = theme::resolve_palette(ctx, self.cfg.theme);
                self.active_palette = next_pal;
                self.sync_native_theme(ctx, next_pal);
                self.save_config();
                ctx.request_repaint();
            }

            ui.horizontal(|ui| {
                let icon = match self.cfg.theme {
                    ThemeMode::System => Icon::Monitor,
                    ThemeMode::Dark => Icon::Moon,
                    ThemeMode::Light => Icon::Sun,
                };
                icons::widget(ui, icon, 13.5, pal.text_muted);
                ui.label(
                    RichText::new(i18n::text("launcher.theme.label"))
                        .size(12.0)
                        .color(pal.text_muted),
                );
            });
            ui.add_space(4.0);
        });
    }

    fn draw_overview_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        self.draw_title_hero_card(ui, ctx, pal);
        ui.add_space(SPACE_MD);
        self.draw_health_overview_card(ui, ctx, pal);
        ui.add_space(SPACE_MD);
        self.draw_console_presets_card(ui, pal);
    }

    fn draw_title_hero_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        let ready = matches!(
            self.game_status,
            GameDirStatus::ReadyManifest { .. } | GameDirStatus::ReadyFallback { .. }
        );
        let border = if ready {
            pal.border_subtle
        } else {
            alpha(pal.state_amber, 130)
        };

        ui_kit::full_card(ui, pal, border, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(i18n::text("launcher.card.title_hero"))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui_kit::secondary_button(
                        ui,
                        pal,
                        Icon::Folders,
                        i18n::text("launcher.title_change"),
                        !self.game_running,
                    )
                    .clicked()
                        && let Some(picked) = actions::pick_folder(self.cfg.game_dir.as_deref())
                    {
                        self.set_game_dir(picked, ctx);
                    }
                });
            });

            ui.add_space(6.0);

            match &self.game_status {
                GameDirStatus::ReadyManifest {
                    title_name,
                    title_id,
                    ..
                } => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(title_name)
                                .size(20.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.add_space(6.0);
                        ui_kit::status_pill(ui, pal, pal.state_mint, &format!("ID {title_id}"));
                    });
                    if let Some(dir) = &self.cfg.game_dir {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(dir.display().to_string())
                                .size(12.0)
                                .color(pal.text_muted),
                        );
                    }
                }
                GameDirStatus::ReadyFallback { exe } => {
                    let name = exe.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(name).size(18.0).strong().color(pal.text_primary));
                        ui.add_space(6.0);
                        ui_kit::status_pill(
                            ui,
                            pal,
                            pal.state_mint,
                            i18n::text("launcher.status.ready"),
                        );
                    });
                }
                GameDirStatus::Unset | GameDirStatus::NoExecutable => {
                    let msg = if matches!(self.game_status, GameDirStatus::NoExecutable) {
                        i18n::text("launcher.game.no_exe")
                    } else {
                        i18n::text("launcher.drop.idle_cta")
                    };
                    let color = if matches!(self.game_status, GameDirStatus::NoExecutable) {
                        pal.state_coral
                    } else {
                        pal.text_secondary
                    };
                    if ui_kit::clickable_drop_zone(
                        ui,
                        pal,
                        "game_dir_drop_zone",
                        Icon::DropFolder,
                        msg,
                        color,
                        !self.game_running,
                    )
                    .clicked()
                        && let Some(picked) = actions::pick_folder(self.cfg.game_dir.as_deref())
                    {
                        self.set_game_dir(picked, ctx);
                    }
                }
            }
        });
    }

    fn draw_health_overview_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        ui_kit::full_card(ui, pal, pal.border_subtle, |ui| {
            ui.horizontal(|ui| {
                icons::widget(ui, Icon::Chip, 16.0, pal.accent_cyan);
                ui.label(
                    RichText::new(i18n::text("launcher.health.title"))
                        .size(14.5)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui_kit::secondary_button(
                        ui,
                        pal,
                        Icon::ShieldCheck,
                        i18n::text("launcher.fixer.run_btn"),
                        !self.fixer_busy && !self.game_running,
                    )
                    .clicked()
                    {
                        self.trigger_gpu_fixer(ctx, true);
                        self.page = NavPage::Diagnostics;
                    }
                });
            });
            ui.add_space(8.0);

            match &self.gpu {
                Some(gpu) => {
                    ui.label(
                        RichText::new(i18n::format("launcher.gpu.line", &[&gpu.name, &gpu.vram_mb]))
                            .size(13.0)
                            .color(pal.text_secondary),
                    );
                    if gpu.has_multiple_gpus {
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(i18n::text("launcher.gpu.dual_hint"))
                                .size(12.0)
                                .color(pal.state_amber),
                        );
                    }
                }
                None => {
                    ui.label(
                        RichText::new(i18n::text("launcher.gpu.unknown"))
                            .size(13.0)
                            .color(pal.text_muted),
                    );
                }
            }

            ui.add_space(10.0);

            ui.horizontal_wrapped(|ui| {
                if self.runtime.larp_exe.is_none() {
                    ui_kit::status_pill(
                        ui,
                        pal,
                        pal.state_coral,
                        i18n::text("launcher.larp_exe.missing"),
                    );
                } else {
                    match self.runtime.shader_replace_dir.is_some() {
                        true => ui_kit::status_pill(
                            ui,
                            pal,
                            pal.state_mint,
                            &i18n::format(
                                "launcher.shader_replace.ready",
                                &[&self.runtime.shader_replace_count],
                            ),
                        ),
                        false => ui_kit::status_pill(
                            ui,
                            pal,
                            pal.state_coral,
                            i18n::text("launcher.status.attention"),
                        ),
                    }

                    if self.runtime.d3d12_core_dll.is_some() {
                        ui_kit::status_pill(
                            ui,
                            pal,
                            pal.state_mint,
                            i18n::text("launcher.d3d12.ready"),
                        );
                    } else {
                        ui_kit::status_pill(ui, pal, pal.state_amber, "D3D12 1.620.2");
                    }

                    if self.runtime.sdl3_dll.is_some() {
                        ui_kit::status_pill(ui, pal, pal.state_mint, "SDL 3.4.0");
                    } else {
                        ui_kit::status_pill(ui, pal, pal.state_amber, "SDL3 Missing");
                    }
                }

                let show_nv = self
                    .gpu
                    .as_ref()
                    .is_none_or(|g| g.vendor == GpuVendor::Nvidia);
                if show_nv {
                    match &self.nv_heap {
                        NvHeapStatus::Checking => ui_kit::status_pill(
                            ui,
                            pal,
                            pal.text_muted,
                            i18n::text("launcher.nv.checking"),
                        ),
                        NvHeapStatus::Configured(mb) => ui_kit::status_pill(
                            ui,
                            pal,
                            pal.state_mint,
                            &i18n::format("launcher.nv.ok", &[mb]),
                        ),
                        NvHeapStatus::Default512 => ui_kit::status_pill(
                            ui,
                            pal,
                            pal.state_amber,
                            i18n::text("launcher.nv.status_default"),
                        ),
                        NvHeapStatus::NotNvidia => ui_kit::status_pill(
                            ui,
                            pal,
                            pal.text_muted,
                            i18n::text("launcher.nv.not_nvidia"),
                        ),
                        NvHeapStatus::Unknown(_) => {}
                    }
                }

                if self.dlss_status.resolved_path().is_some() {
                    ui_kit::status_pill(ui, pal, pal.accent_cyan, "DLSS");
                }
                if self.streamline_status.resolved_path().is_some() {
                    ui_kit::status_pill(ui, pal, pal.accent_cyan, "Streamline");
                }
                if self.fsr_status.resolved_path().is_some() {
                    ui_kit::status_pill(ui, pal, pal.accent_cyan, "FSR");
                }
                if self.dlss_nr_status.resolved_path().is_some() {
                    ui_kit::status_pill(ui, pal, pal.accent_pink, "DLSS 5");
                }
            });

            if self.runtime.larp_exe.is_some() && self.runtime.d3d12_core_dll.is_none() {
                ui.add_space(10.0);
                self.draw_inline_d3d12_fix(ui, ctx, pal);
            }
            if self.runtime.larp_exe.is_some() && self.runtime.sdl3_dll.is_none() {
                ui.add_space(8.0);
                self.draw_inline_sdl3_fix(ui, ctx, pal);
            }

            let show_nv_controls = self.runtime.larp_exe.is_some()
                && !matches!(self.nv_heap, NvHeapStatus::NotNvidia)
                && self
                    .gpu
                    .as_ref()
                    .is_none_or(|g| g.vendor == GpuVendor::Nvidia);
            if show_nv_controls {
                ui.add_space(10.0);
                self.draw_nv_heap_panel(ui, ctx, pal);
            }
        });
    }

    fn draw_inline_d3d12_fix(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        ui_kit::full_inset(ui, pal, |ui| {
            if let Some(prog) = self.d3d12_progress {
                let text = format_download_label("launcher.d3d12.downloading", prog);
                ui_kit::progress_bar(ui, pal, prog.downloaded_bytes, prog.total_bytes, &text);
            } else {
                ui.horizontal_wrapped(|ui| {
                    icons::widget(ui, Icon::AlertTriangle, 16.0, pal.state_amber);
                    ui.label(
                        RichText::new(i18n::text("launcher.d3d12.missing"))
                            .size(12.5)
                            .color(pal.state_amber),
                    );
                    if ui_kit::action_button(
                        ui,
                        pal,
                        Icon::Download,
                        i18n::text("launcher.d3d12.download_btn"),
                        pal.accent_cyan,
                        true,
                    )
                    .clicked()
                    {
                        self.trigger_sdk_install(ctx, SdkKind::D3d12);
                    }
                });
            }
        });
    }

    fn draw_inline_sdl3_fix(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        ui_kit::full_inset(ui, pal, |ui| {
            if let Some(prog) = self.sdl3_progress {
                let text = format_download_label("launcher.sdl3.downloading", prog);
                ui_kit::progress_bar(ui, pal, prog.downloaded_bytes, prog.total_bytes, &text);
            } else {
                ui.horizontal_wrapped(|ui| {
                    icons::widget(ui, Icon::AlertTriangle, 16.0, pal.state_amber);
                    ui.label(
                        RichText::new(i18n::text("launcher.sdl3.missing"))
                            .size(12.5)
                            .color(pal.state_amber),
                    );
                    if ui_kit::action_button(
                        ui,
                        pal,
                        Icon::Download,
                        i18n::text("launcher.sdl3.download_btn"),
                        pal.accent_cyan,
                        true,
                    )
                    .clicked()
                    {
                        self.trigger_sdk_install(ctx, SdkKind::Sdl3);
                    }
                });
            }
        });
    }

    fn draw_nv_heap_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        let rec_mb = detect::recommend_profile(self.gpu.as_ref()).nv_heap_mb;
        let is_default = matches!(self.nv_heap, NvHeapStatus::Default512);
        let active_mb = match self.nv_heap {
            NvHeapStatus::Configured(mb) => Some(mb),
            _ => None,
        };

        ui_kit::full_inset(ui, pal, |ui| {
            ui.horizontal_wrapped(|ui| {
                icons::widget(
                    ui,
                    if is_default {
                        Icon::AlertTriangle
                    } else {
                        Icon::ShieldCheck
                    },
                    16.0,
                    if is_default {
                        pal.state_amber
                    } else {
                        pal.accent_cyan
                    },
                );
                ui.label(
                    RichText::new(i18n::text("launcher.nv.section_title"))
                        .size(13.0)
                        .strong()
                        .color(pal.text_primary),
                );
                match &self.nv_heap {
                    NvHeapStatus::Configured(mb) => ui_kit::status_pill(
                        ui,
                        pal,
                        pal.state_mint,
                        &i18n::format("launcher.nv.status_set", &[mb]),
                    ),
                    NvHeapStatus::Default512 => ui_kit::status_pill(
                        ui,
                        pal,
                        pal.state_amber,
                        i18n::text("launcher.nv.status_default"),
                    ),
                    NvHeapStatus::Checking => ui_kit::status_pill(
                        ui,
                        pal,
                        pal.text_muted,
                        i18n::text("launcher.nv.checking"),
                    ),
                    NvHeapStatus::NotNvidia | NvHeapStatus::Unknown(_) => {}
                }
            });

            if is_default {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(i18n::format("launcher.nv.warn_default", &[&rec_mb]))
                        .size(12.0)
                        .color(pal.state_amber),
                );
            }

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                for mb in [1024u32, 2048u32] {
                    let text = i18n::format("launcher.nv.apply_mb", &[&mb]);
                    let is_current = active_mb == Some(mb);
                    let highlight = if is_current {
                        Some(pal.accent_cyan)
                    } else if is_default && rec_mb == mb {
                        Some(pal.state_amber)
                    } else {
                        None
                    };
                    let clicked = match highlight {
                        Some(color) => ui_kit::action_button(
                            ui,
                            pal,
                            Icon::ShieldCheck,
                            &text,
                            color,
                            !self.nv_busy && !is_current,
                        )
                        .clicked(),
                        None => ui_kit::secondary_button(
                            ui,
                            pal,
                            Icon::ShieldCheck,
                            &text,
                            !self.nv_busy,
                        )
                        .clicked(),
                    };
                    if clicked {
                        self.trigger_nv_action(ctx, NvProfileAction::SetMb(mb));
                    }
                }

                if ui_kit::secondary_button(
                    ui,
                    pal,
                    Icon::Close,
                    i18n::text("launcher.nv.remove_btn"),
                    !self.nv_busy && active_mb.is_some(),
                )
                .clicked()
                {
                    self.trigger_nv_action(ctx, NvProfileAction::Remove);
                }
            });
        });
    }

    fn draw_console_presets_card(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        ui_kit::full_card(ui, pal, pal.border_subtle, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(i18n::text("launcher.card.presets_title"))
                        .size(14.5)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let vram_mb = self.gpu.as_ref().map(|g| g.vram_mb).unwrap_or(12288);
                    let rec_preset = if vram_mb < 10_240 {
                        HardwarePreset::LowVram8Gb
                    } else if vram_mb < 15_360 {
                        HardwarePreset::Balanced12Gb
                    } else {
                        HardwarePreset::High16Gb
                    };
                    for (preset, key) in [
                        (HardwarePreset::High16Gb, "launcher.preset.high_16gb"),
                        (HardwarePreset::Balanced12Gb, "launcher.preset.balanced_12gb"),
                        (HardwarePreset::LowVram8Gb, "launcher.preset.low_8gb"),
                    ] {
                        let clicked = if preset == rec_preset {
                            ui_kit::action_button(
                                ui,
                                pal,
                                Icon::Chip,
                                i18n::text(key),
                                pal.accent_cyan,
                                !self.game_running,
                            )
                            .clicked()
                        } else {
                            ui_kit::secondary_button(
                                ui,
                                pal,
                                Icon::Chip,
                                i18n::text(key),
                                !self.game_running,
                            )
                            .clicked()
                        };
                        if clicked {
                            self.cfg.apply_hardware_preset(preset);
                            self.save_config();
                            self.push_toast(
                                true,
                                i18n::format("launcher.preset.applied", &[&i18n::text(key)]),
                            );
                        }
                    }
                });
            });

            ui.add_space(10.0);

            let rec = detect::recommend_profile(self.gpu.as_ref());
            let rec_console_name = match rec.console {
                ConsoleSelection::SeriesX | ConsoleSelection::Auto => "Xbox Series X",
                ConsoleSelection::SeriesS => "Xbox Series S",
            };
            let rec_budget_label = match rec.stream_budget {
                BudgetSelection::Mb(mb) => i18n::format("launcher.budget.mb", &[&mb]),
                BudgetSelection::Default | BudgetSelection::Auto => {
                    i18n::text("launcher.budget.default").to_owned()
                }
            };

            let prev_console = self.cfg.console_mode;
            let avail = ui.available_width();
            let card_w = ((avail - SPACE_SM * 2.0) / 3.0).max(160.0);

            ui.horizontal(|ui| {
                let auto_title = i18n::format("launcher.console.auto", &[&rec_console_name]);
                if ui_kit::console_preset_card(
                    ui,
                    pal,
                    "preset_auto",
                    card_w,
                    &auto_title,
                    i18n::text("launcher.card.preset_desc_auto"),
                    None,
                    self.cfg.console_mode == ConsoleSelection::Auto,
                ) {
                    self.cfg.console_mode = ConsoleSelection::Auto;
                }
                if ui_kit::console_preset_card(
                    ui,
                    pal,
                    "preset_x",
                    card_w,
                    "Xbox Series X",
                    i18n::text("launcher.card.preset_desc_x"),
                    (rec.console == ConsoleSelection::SeriesX).then_some(rec_console_name),
                    self.cfg.console_mode == ConsoleSelection::SeriesX,
                ) {
                    self.cfg.console_mode = ConsoleSelection::SeriesX;
                }
                if ui_kit::console_preset_card(
                    ui,
                    pal,
                    "preset_s",
                    card_w,
                    "Xbox Series S",
                    i18n::text("launcher.card.preset_desc_s"),
                    (rec.console == ConsoleSelection::SeriesS).then_some(rec_console_name),
                    self.cfg.console_mode == ConsoleSelection::SeriesS,
                ) {
                    self.cfg.console_mode = ConsoleSelection::SeriesS;
                }
            });
            if self.cfg.console_mode != prev_console {
                self.save_config();
            }

            ui.add_space(SPACE_MD);

            let mut changed = false;
            let mut sync_ini = false;
            ui.horizontal_wrapped(|ui| {
                // Resolution
                ui.label(RichText::new(i18n::text("launcher.df.resolution")).color(pal.text_secondary));
                let prev_res = self.cfg.resolution.clone();
                egui::ComboBox::from_id_salt("df_resolution")
                    .selected_text(&self.cfg.resolution)
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        for r in [
                            "default",
                            "3840x2160",
                            "3440x1440",
                            "2560x1440",
                            "1920x1080",
                            "1664x936",
                            "1280x720",
                        ] {
                            ui.selectable_value(&mut self.cfg.resolution, r.to_owned(), r);
                        }
                    });
                if self.cfg.resolution != prev_res {
                    changed = true;
                    sync_ini = true;
                }

                ui.add_space(10.0);

                // Frame rate
                ui.label(RichText::new(i18n::text("launcher.df.frame_rate")).color(pal.text_secondary));
                let prev_fps = self.cfg.frame_rate.clone();
                let prev_custom_mode = self.fps_custom_mode;
                const STD_FPS: &[&str] = &[
                    "default", "30", "40", "60", "90", "120", "144", "240", "uncapped",
                ];
                let native_hz = self.refresh_hz.filter(|hz| !STD_FPS.contains(&hz.to_string().as_str()));
                let fps_combo_label = if self.fps_custom_mode {
                    i18n::text("launcher.df.fps_manual").to_owned()
                } else if let Some(hz) = native_hz
                    && self.cfg.frame_rate == hz.to_string()
                {
                    i18n::format("launcher.df.fps_native", &[&hz])
                } else if self.cfg.frame_rate.trim().is_empty() {
                    "default".to_owned()
                } else {
                    self.cfg.frame_rate.clone()
                };
                egui::ComboBox::from_id_salt("df_frame_rate_combo")
                    .selected_text(fps_combo_label)
                    .width(142.0)
                    .show_ui(ui, |ui| {
                        for r in STD_FPS {
                            let selected = !self.fps_custom_mode && self.cfg.frame_rate == *r;
                            if ui.selectable_label(selected, *r).clicked() {
                                self.cfg.frame_rate = (*r).to_owned();
                                self.fps_custom_mode = false;
                            }
                        }
                        if let Some(hz) = native_hz {
                            let hz_str = hz.to_string();
                            let selected = !self.fps_custom_mode && self.cfg.frame_rate == hz_str;
                            let label = i18n::format("launcher.df.fps_native", &[&hz]);
                            if ui.selectable_label(selected, label).clicked() {
                                self.cfg.frame_rate = hz_str;
                                self.fps_custom_mode = false;
                            }
                        }
                        if ui
                            .selectable_label(self.fps_custom_mode, i18n::text("launcher.df.fps_manual"))
                            .clicked()
                        {
                            self.fps_custom_mode = true;
                            let trimmed = self.cfg.frame_rate.trim();
                            if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_digit()) {
                                self.cfg.frame_rate = self
                                    .refresh_hz
                                    .map(|hz| hz.to_string())
                                    .unwrap_or_else(|| "60".to_owned());
                            }
                        }
                    });
                if self.fps_custom_mode {
                    let mut buf: String = self
                        .cfg
                        .frame_rate
                        .chars()
                        .filter(|c| c.is_ascii_digit())
                        .collect();
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut buf)
                            .id(Id::new("df_frame_rate_custom_edit"))
                            .hint_text("1-1000")
                            .desired_width(58.0),
                    );
                    if resp.changed() {
                        if let Ok(n) = buf.parse::<u32>() {
                            self.cfg.frame_rate = n.clamp(1, 1000).to_string();
                        } else if buf.is_empty() {
                            self.cfg.frame_rate.clear();
                        }
                    }
                    if resp.lost_focus() && self.cfg.frame_rate.trim().is_empty() {
                        self.cfg.frame_rate = "60".to_owned();
                    }
                }
                if self.cfg.frame_rate != prev_fps || self.fps_custom_mode != prev_custom_mode {
                    changed = true;
                    sync_ini = true;
                }

                ui.add_space(10.0);

                // Frame generator backend (only backend on Overview; low-level FG knobs live in Advanced)
                ui.label(RichText::new(i18n::text("launcher.df.frame_gen")).color(pal.text_secondary));
                let prev_fg = self.cfg.frame_generator;
                egui::ComboBox::from_id_salt("df_fg_backend")
                    .selected_text(self.cfg.frame_generator.as_str())
                    .width(96.0)
                    .show_ui(ui, |ui| {
                        for b in FrameGenBackend::ALL {
                            ui.selectable_value(&mut self.cfg.frame_generator, *b, b.as_str());
                        }
                    });
                if self.cfg.frame_generator != prev_fg {
                    changed = true;
                    sync_ini = true;
                }

                ui.add_space(10.0);

                // Warm mode
                ui.label(RichText::new(i18n::text("launcher.df.warm")).color(pal.text_secondary));
                let prev_warm = self.cfg.warm;
                egui::ComboBox::from_id_salt("df_warm")
                    .selected_text(self.cfg.warm.as_str())
                    .width(86.0)
                    .show_ui(ui, |ui| {
                        for w in [WarmMode::All, WarmMode::Used, WarmMode::Off] {
                            ui.selectable_value(&mut self.cfg.warm, w, w.as_str());
                        }
                    });
                changed |= self.cfg.warm != prev_warm;

                ui.add_space(10.0);

                // Licenses
                ui.label(RichText::new(i18n::text("launcher.df.licenses")).color(pal.text_secondary));
                let prev_lic = self.cfg.licenses.clone();
                egui::ComboBox::from_id_salt("df_licenses")
                    .selected_text(&self.cfg.licenses)
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        for l in ["none", "vcp", "ultimate", "vcp, ultimate", "all"] {
                            ui.selectable_value(&mut self.cfg.licenses, l.to_owned(), l);
                        }
                    });
                changed |= self.cfg.licenses != prev_lic;
            });

            if !settings_sync::is_standard_f10_frame_rate(&self.cfg.frame_rate)
                && !self.cfg.frame_rate.trim().is_empty()
            {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(i18n::format(
                        "launcher.df.fps_custom_note",
                        &[&self.cfg.frame_rate],
                    ))
                    .size(11.5)
                    .color(pal.state_amber),
                );
            }

            ui.add_space(SPACE_SM);
            ui.label(
                RichText::new(i18n::text("launcher.budget.label"))
                    .size(12.5)
                    .color(pal.text_muted),
            );
            ui.add_space(6.0);

            let auto_budget_text = i18n::format("launcher.budget.auto", &[&rec_budget_label]);
            let mb3000 = i18n::format("launcher.budget.mb", &[&3000u64]);
            let mb2500 = i18n::format("launcher.budget.mb", &[&2500u64]);
            let mb1500 = i18n::format("launcher.budget.mb", &[&1500u64]);
            let budget_items = [
                (BudgetSelection::Auto, auto_budget_text.as_str()),
                (BudgetSelection::Default, i18n::text("launcher.budget.default")),
                (BudgetSelection::Mb(3000), mb3000.as_str()),
                (BudgetSelection::Mb(2500), mb2500.as_str()),
                (BudgetSelection::Mb(1500), mb1500.as_str()),
            ];
            if ui_kit::segmented_control(
                ui,
                pal,
                "budget_seg",
                &mut self.cfg.stream_budget,
                &budget_items,
            ) {
                changed = true;
            }
            if changed {
                self.save_config();
                if sync_ini {
                    self.sync_to_title_settings();
                }
            }
        });
    }

    fn draw_launch_dock(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        let blocker = self.launch_blocker();
        ui.vertical(|ui| {
            if let Some(reason) = &blocker {
                ui.horizontal_wrapped(|ui| {
                    icons::widget(ui, Icon::AlertTriangle, 14.0, pal.state_amber);
                    ui.label(
                        RichText::new(i18n::format("launcher.launch.blocked", &[reason]))
                            .size(12.0)
                            .color(pal.state_amber),
                    );
                });
                ui.add_space(6.0);
            }

            ui.horizontal(|ui| {
                let prev_close = self.cfg.close_on_launch;
                if ui_kit::toggle_switch(
                    ui,
                    pal,
                    "close_on_launch",
                    &mut self.cfg.close_on_launch,
                    i18n::text("launcher.close_on_launch"),
                ) && self.cfg.close_on_launch != prev_close
                {
                    self.save_config();
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can_launch = !self.game_running && blocker.is_none();
                    let label = if self.game_running {
                        i18n::text("launcher.launch.running")
                    } else {
                        i18n::text("launcher.launch.btn")
                    };
                    if ui_kit::gradient_cta_button(ui, pal, label, can_launch, self.game_running)
                        .clicked()
                    {
                        self.trigger_launch(ctx);
                    }
                });
            });
        });
    }

    fn draw_components_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        ui_kit::full_card(ui, pal, pal.border_subtle, |ui| {
            ui.label(
                RichText::new(i18n::text("launcher.paths.title"))
                    .size(15.0)
                    .strong()
                    .color(pal.text_primary),
            );
            ui.add_space(SPACE_MD);

            let game_display = self
                .cfg
                .game_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            if let Some(Some(dir)) = self.draw_folder_row(
                ui,
                pal,
                i18n::text("launcher.game.label"),
                &game_display,
                false,
            ) {
                self.set_game_dir(dir, ctx);
            }

            ui.add_space(SPACE_SM);

            let data_display = self
                .cfg
                .effective_data_dir(&self.config_loc)
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            if let Some(picked) = self.draw_folder_row(
                ui,
                pal,
                i18n::text("launcher.data.label"),
                &data_display,
                self.cfg.data_dir.is_some(),
            ) {
                self.cfg.data_dir = picked;
                self.save_config();
                self.refresh_paths(ctx);
            }

            ui.add_space(SPACE_SM);

            let cache_display = self
                .cfg
                .effective_cache_dir(&self.config_loc)
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            if let Some(picked) = self.draw_folder_row(
                ui,
                pal,
                i18n::text("launcher.cache.label"),
                &cache_display,
                self.cfg.cache_dir.is_some(),
            ) {
                self.cfg.cache_dir = picked;
                self.save_config();
                self.refresh_paths(ctx);
            }

            ui.add_space(SPACE_SM);
            ui.horizontal(|ui| {
                let usage_line = match self.cache_usage {
                    Some(usage) if usage.pipelines_bytes > 0 => i18n::format(
                        "launcher.cache.bytes_with_pipelines",
                        &[
                            &actions::format_bytes(usage.clearable_bytes),
                            &actions::format_bytes(usage.pipelines_bytes),
                        ],
                    ),
                    Some(usage) => i18n::format(
                        "launcher.cache.bytes",
                        &[&actions::format_bytes(usage.clearable_bytes)],
                    ),
                    None => i18n::format("launcher.cache.bytes", &[&"..."]),
                };
                ui.label(
                    RichText::new(usage_line)
                        .size(12.5)
                        .color(pal.text_muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can_clear = !self.game_running
                        && self.cfg.effective_cache_dir(&self.config_loc).is_some();
                    if ui_kit::action_button(
                        ui,
                        pal,
                        Icon::Trash,
                        i18n::text("launcher.cache.clear_btn"),
                        pal.danger_fill,
                        can_clear,
                    )
                    .clicked()
                    {
                        self.show_clear_cache_modal = true;
                    }
                });
            });
        });

        ui.add_space(SPACE_LG);

        ui_kit::full_card(ui, pal, pal.border_subtle, |ui| {
            ui.label(
                RichText::new(i18n::text("launcher.sdk.title"))
                    .size(15.0)
                    .strong()
                    .color(pal.text_primary),
            );
            ui.label(
                RichText::new(i18n::text("launcher.sdk.subtitle"))
                    .size(12.0)
                    .color(pal.text_muted),
            );
            ui.add_space(SPACE_MD);

            self.draw_required_sdk_row(
                ui,
                ctx,
                pal,
                SdkKind::D3d12,
                i18n::text("launcher.d3d12.title"),
                i18n::text("launcher.d3d12.source_tag"),
                self.runtime.d3d12_core_dll.is_some(),
                self.d3d12_progress,
            );
            ui.add_space(SPACE_SM);

            self.draw_required_sdk_row(
                ui,
                ctx,
                pal,
                SdkKind::Sdl3,
                i18n::text("launcher.sdl3.title"),
                i18n::text("launcher.sdl3.source_tag"),
                self.runtime.sdl3_dll.is_some(),
                self.sdl3_progress,
            );
            ui.add_space(SPACE_SM);

            let dlss_status = self.dlss_status.clone();
            self.draw_optional_sdk_row(
                ui,
                ctx,
                pal,
                Some(SdkKind::Dlss),
                "launcher.dlss",
                i18n::text("launcher.dlss.title"),
                i18n::text("launcher.dlss.source_tag"),
                &dlss_status,
                self.cfg.dlss_dir.is_some(),
                self.dlss_progress,
                |cfg, val| cfg.dlss_dir = val,
            );
            ui.add_space(SPACE_SM);

            let sl_status = self.streamline_status.clone();
            self.draw_optional_sdk_row(
                ui,
                ctx,
                pal,
                Some(SdkKind::Streamline),
                "launcher.streamline",
                i18n::text("launcher.streamline.title"),
                i18n::text("launcher.streamline.source_tag"),
                &sl_status,
                self.cfg.streamline_dir.is_some(),
                self.streamline_progress,
                |cfg, val| cfg.streamline_dir = val,
            );
            ui.add_space(SPACE_SM);

            let fsr_status = self.fsr_status.clone();
            self.draw_optional_sdk_row(
                ui,
                ctx,
                pal,
                Some(SdkKind::Fsr),
                "launcher.fsr",
                i18n::text("launcher.fsr.title"),
                i18n::text("launcher.fsr.source_tag"),
                &fsr_status,
                self.cfg.fsr_dir.is_some(),
                self.fsr_progress,
                |cfg, val| cfg.fsr_dir = val,
            );
            ui.add_space(SPACE_SM);

            let nr_status = self.dlss_nr_status.clone();
            self.draw_optional_sdk_row(
                ui,
                ctx,
                pal,
                None,
                "launcher.dlssnr",
                i18n::text("launcher.dlssnr.title"),
                i18n::text("launcher.dlssnr.source_tag"),
                &nr_status,
                self.cfg.dlss_nr_dir.is_some(),
                None,
                |cfg, val| cfg.dlss_nr_dir = val,
            );
        });
    }

    fn draw_folder_row(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        label: &str,
        display: &str,
        can_reset: bool,
    ) -> Option<Option<PathBuf>> {
        let mut changed = None;
        ui_kit::full_inset(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(label)
                        .size(13.0)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if can_reset
                        && ui_kit::secondary_button(
                            ui,
                            pal,
                            Icon::Close,
                            i18n::text("launcher.clear_field"),
                            true,
                        )
                        .clicked()
                    {
                        changed = Some(None);
                    }
                    if ui_kit::secondary_button(
                        ui,
                        pal,
                        Icon::Folders,
                        i18n::text("launcher.browse"),
                        true,
                    )
                    .clicked()
                    {
                        let initial = (!display.is_empty()).then(|| PathBuf::from(display));
                        if let Some(picked) = actions::pick_folder(initial.as_deref()) {
                            changed = Some(Some(picked));
                        }
                    }
                    if !display.is_empty()
                        && ui_kit::secondary_button(
                            ui,
                            pal,
                            Icon::ExternalLink,
                            i18n::text("launcher.action.open_folder"),
                            true,
                        )
                        .clicked()
                        && let Err(e) = actions::open_folder(&PathBuf::from(display))
                    {
                        self.push_toast(false, format!("{e:#}"));
                    }
                });
            });
            ui.add_space(6.0);
            if display.is_empty() {
                ui_kit::readonly_path_box(ui, pal, i18n::text("launcher.path.unset"), true);
            } else {
                ui_kit::readonly_path_box(ui, pal, display, false);
            }
        });
        changed
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_required_sdk_row(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &Palette,
        kind: SdkKind,
        title: &str,
        source_tag: &str,
        ready: bool,
        progress: Option<DownloadProgress>,
    ) {
        let prefix = match kind {
            SdkKind::D3d12 => "launcher.d3d12",
            SdkKind::Sdl3 => "launcher.sdl3",
            _ => return,
        };
        ui_kit::full_inset(ui, pal, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(title).size(13.5).strong().color(pal.text_primary));
                if ready {
                    ui_kit::status_pill(ui, pal, pal.state_mint, i18n::text("launcher.status.ready"));
                } else {
                    ui_kit::status_pill(
                        ui,
                        pal,
                        pal.state_amber,
                        i18n::text("launcher.status.not_installed"),
                    );
                }
            });
            ui.add_space(2.0);
            ui.label(RichText::new(source_tag).size(11.5).color(pal.text_muted));
            ui.add_space(8.0);
            if let Some(prog) = progress {
                let text = format_download_label(&format!("{prefix}.downloading"), prog);
                ui_kit::progress_bar(ui, pal, prog.downloaded_bytes, prog.total_bytes, &text);
            } else if ui_kit::action_button(
                ui,
                pal,
                Icon::Download,
                i18n::text(&format!("{prefix}.download_btn")),
                pal.accent_cyan,
                self.runtime.larp_exe.is_some(),
            )
            .clicked()
            {
                self.trigger_sdk_install(ctx, kind);
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_optional_sdk_row(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &Palette,
        download_kind: Option<SdkKind>,
        prefix: &str,
        title: &str,
        source_tag: &str,
        status: &OptionalSdkStatus,
        has_explicit: bool,
        progress: Option<DownloadProgress>,
        setter: impl FnOnce(&mut LauncherConfig, Option<PathBuf>),
    ) {
        let (pill_color, pill_text, detail_text) = match status {
            OptionalSdkStatus::Ready(p) | OptionalSdkStatus::AutoDetected(p) => (
                pal.state_mint,
                i18n::text("launcher.status.ready"),
                Some(p.display().to_string()),
            ),
            OptionalSdkStatus::Invalid => (
                pal.state_coral,
                i18n::text("launcher.status.attention"),
                Some(i18n::text(&format!("{prefix}.status_invalid")).to_owned()),
            ),
            OptionalSdkStatus::Unconfigured => (
                pal.text_muted,
                i18n::text("launcher.status.not_installed"),
                None,
            ),
        };

        let mut setter = Some(setter);
        ui_kit::full_inset(ui, pal, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(title).size(13.5).strong().color(pal.text_primary));
                ui_kit::status_pill(ui, pal, pill_color, pill_text);
            });
            ui.add_space(2.0);
            ui.label(RichText::new(source_tag).size(11.5).color(pal.text_muted));
            if let Some(detail) = &detail_text {
                ui.add_space(2.0);
                ui.label(
                    RichText::new(detail).size(11.5).color(
                        if matches!(status, OptionalSdkStatus::Invalid) {
                            pal.state_coral
                        } else {
                            pal.text_secondary
                        },
                    ),
                );
            }
            ui.add_space(8.0);
            if let Some(prog) = progress {
                let label = format_download_label(&format!("{prefix}.downloading"), prog);
                ui_kit::progress_bar(ui, pal, prog.downloaded_bytes, prog.total_bytes, &label);
            } else {
                ui.horizontal_wrapped(|ui| {
                    if let Some(kind) = download_kind
                        && ui_kit::action_button(
                            ui,
                            pal,
                            Icon::Download,
                            i18n::text(&format!("{prefix}.download_btn")),
                            pal.accent_cyan,
                            true,
                        )
                        .clicked()
                    {
                        self.trigger_sdk_install(ctx, kind);
                    }

                    if ui_kit::secondary_button(
                        ui,
                        pal,
                        Icon::Folders,
                        i18n::text(&format!("{prefix}.manual_btn")),
                        true,
                    )
                    .clicked()
                    {
                        let initial = status.resolved_path();
                        if let Some(picked) = actions::pick_folder(initial)
                            && let Some(f) = setter.take()
                        {
                            f(&mut self.cfg, Some(picked));
                            self.save_config();
                            self.refresh_paths(ctx);
                        }
                    }

                    if has_explicit
                        && ui_kit::secondary_button(
                            ui,
                            pal,
                            Icon::Close,
                            i18n::text("launcher.clear_field"),
                            true,
                        )
                        .clicked()
                        && let Some(f) = setter.take()
                    {
                        f(&mut self.cfg, None);
                        self.save_config();
                        self.refresh_paths(ctx);
                    }
                });
            }
        });
    }

    fn performance_override_count(&self) -> usize {
        let mut count = 0usize;
        for v in [
            self.cfg.low_vram,
            self.cfg.record_side,
            self.cfg.even_pacing,
            self.cfg.reflex_limit,
            self.cfg.audio_lock,
        ] {
            if v != TriState::Auto {
                count += 1;
            }
        }
        if !self.cfg.preload_threads.trim().is_empty() {
            count += 1;
        }
        if !self.cfg.pipeline_wait_ms.trim().is_empty() {
            count += 1;
        }
        if !self.cfg.d3d12_adapter.trim().is_empty() {
            count += 1;
        }
        if self.cfg.env_overrides.contains_key("LARP_PIPELINE_DROP_GRACE_MS") {
            count += 1;
        }
        count
    }

    fn count_overrides_in_categories(&self, cats: &[OptionCategory]) -> usize {
        options::OPTIONS
            .iter()
            .filter(|opt| cats.contains(&opt.category) && self.cfg.env_overrides.contains_key(opt.env_key))
            .count()
    }

    fn custom_env_count(&self) -> usize {
        self.cfg
            .env_overrides
            .keys()
            .filter(|k| !options::is_known_option(k))
            .count()
    }

    fn clear_categories(&mut self, cats: &[OptionCategory], include_custom: bool) {
        self.cfg.env_overrides.retain(|key, _| {
            if let Some(spec) = options::find_option(key) {
                !cats.contains(&spec.category)
            } else {
                !include_custom
            }
        });
        self.save_config();
        self.push_toast(true, i18n::text("launcher.opt.reset_done").to_owned());
    }

    fn reset_performance_page(&mut self) {
        self.cfg.low_vram = TriState::Auto;
        self.cfg.record_side = TriState::Auto;
        self.cfg.even_pacing = TriState::Auto;
        self.cfg.reflex_limit = TriState::Auto;
        self.cfg.audio_lock = TriState::Auto;
        self.cfg.preload_threads.clear();
        self.cfg.pipeline_wait_ms.clear();
        self.cfg.d3d12_adapter.clear();
        self.cfg.env_overrides.remove("LARP_PIPELINE_DROP_GRACE_MS");
        self.save_config();
        self.push_toast(true, i18n::text("launcher.opt.reset_done").to_owned());
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_page_header_card(
        &self,
        ui: &mut egui::Ui,
        pal: &Palette,
        icon: Icon,
        accent: Color32,
        title: &str,
        subtitle: &str,
        active_count: usize,
    ) -> bool {
        let mut reset_clicked = false;
        ui_kit::full_card(ui, pal, pal.border_subtle, |ui| {
            egui::Sides::new().spacing(12.0).show(
                ui,
                |ui| {
                    icons::widget(ui, icon, 16.0, accent);
                    ui.label(
                        RichText::new(title)
                            .size(15.0)
                            .strong()
                            .color(pal.text_primary),
                    );
                    if active_count > 0 {
                        let count_text = i18n::format("launcher.opt.active_count", &[&active_count]);
                        ui_kit::status_pill(ui, pal, accent, &count_text);
                    } else {
                        ui_kit::status_pill(
                            ui,
                            pal,
                            pal.text_muted,
                            i18n::text("launcher.opt.all_default"),
                        );
                    }
                },
                |ui| {
                    if ui_kit::secondary_button(
                        ui,
                        pal,
                        Icon::Close,
                        i18n::text("launcher.opt.reset_all"),
                        active_count > 0,
                    )
                    .clicked()
                    {
                        reset_clicked = true;
                    }
                },
            );
            if self.game_running {
                ui.add_space(6.0);
                ui_kit::full_inset(ui, pal, |ui| {
                    ui.horizontal(|ui| {
                        icons::widget(ui, Icon::AlertTriangle, 14.0, pal.state_amber);
                        ui.label(
                            RichText::new(i18n::text("launcher.opt.running_notice"))
                                .size(12.0)
                                .color(pal.state_amber),
                        );
                    });
                });
            }
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(subtitle)
                        .size(12.5)
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
        });
        reset_clicked
    }

    fn draw_performance_page(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let active_count = self.performance_override_count();
        if self.draw_page_header_card(
            ui,
            pal,
            Icon::Chip,
            pal.accent_pink,
            i18n::text("launcher.perf.title"),
            i18n::text("launcher.perf.subtitle"),
            active_count,
        ) {
            self.reset_performance_page();
        }

        ui.add_space(SPACE_MD);

        let tri_label = |v: TriState| -> &'static str {
            match v {
                TriState::Auto => i18n::text("launcher.df.tri_auto"),
                TriState::On => i18n::text("launcher.opt.val.on"),
                TriState::Off => i18n::text("launcher.opt.val.off"),
            }
        };
        let adapter_names: Vec<String> = self
            .gpu
            .as_ref()
            .map(|g| g.all_names.clone())
            .unwrap_or_default();
        let mut changed = false;

        ui_kit::full_card(ui, pal, pal.border_subtle, |ui| {
            // 1. LARP_LOW_VRAM
            draw_setting_row_frame(
                ui,
                pal,
                i18n::text("launcher.df.low_vram"),
                "LARP_LOW_VRAM",
                self.cfg.low_vram != TriState::Auto,
                i18n::text("launcher.df.low_vram.desc"),
                |ui| {
                    let prev = self.cfg.low_vram;
                    egui::ComboBox::from_id_salt("df_low_vram")
                        .selected_text(tri_label(self.cfg.low_vram))
                        .width(196.0)
                        .show_ui(ui, |ui| {
                            for v in [TriState::Auto, TriState::On, TriState::Off] {
                                ui.selectable_value(&mut self.cfg.low_vram, v, tri_label(v));
                            }
                        });
                    changed |= self.cfg.low_vram != prev;
                },
            );

            draw_row_divider(ui);

            // 2. LARP_RECORD_SIDE
            draw_setting_row_frame(
                ui,
                pal,
                i18n::text("launcher.df.record_side"),
                "LARP_RECORD_SIDE",
                self.cfg.record_side != TriState::Auto,
                i18n::text("launcher.df.record_side.desc"),
                |ui| {
                    let prev = self.cfg.record_side;
                    egui::ComboBox::from_id_salt("df_record_side")
                        .selected_text(tri_label(self.cfg.record_side))
                        .width(196.0)
                        .show_ui(ui, |ui| {
                            for v in [TriState::Auto, TriState::On, TriState::Off] {
                                ui.selectable_value(&mut self.cfg.record_side, v, tri_label(v));
                            }
                        });
                    changed |= self.cfg.record_side != prev;
                },
            );

            draw_row_divider(ui);

            // 3. LARP_EVEN_PACING
            draw_setting_row_frame(
                ui,
                pal,
                i18n::text("launcher.df.even_pacing"),
                "LARP_EVEN_PACING",
                self.cfg.even_pacing != TriState::Auto,
                i18n::text("launcher.df.even_pacing.desc"),
                |ui| {
                    let prev = self.cfg.even_pacing;
                    egui::ComboBox::from_id_salt("df_even_pacing")
                        .selected_text(tri_label(self.cfg.even_pacing))
                        .width(196.0)
                        .show_ui(ui, |ui| {
                            for v in [TriState::Auto, TriState::On, TriState::Off] {
                                ui.selectable_value(&mut self.cfg.even_pacing, v, tri_label(v));
                            }
                        });
                    changed |= self.cfg.even_pacing != prev;
                },
            );

            draw_row_divider(ui);

            // 4. LARP_REFLEX_LIMIT
            draw_setting_row_frame(
                ui,
                pal,
                i18n::text("launcher.df.reflex_limit"),
                "LARP_REFLEX_LIMIT",
                self.cfg.reflex_limit != TriState::Auto,
                i18n::text("launcher.df.reflex_limit.desc"),
                |ui| {
                    let prev = self.cfg.reflex_limit;
                    egui::ComboBox::from_id_salt("df_reflex_limit")
                        .selected_text(tri_label(self.cfg.reflex_limit))
                        .width(196.0)
                        .show_ui(ui, |ui| {
                            for v in [TriState::Auto, TriState::On, TriState::Off] {
                                ui.selectable_value(&mut self.cfg.reflex_limit, v, tri_label(v));
                            }
                        });
                    changed |= self.cfg.reflex_limit != prev;
                },
            );

            draw_row_divider(ui);

            // 5. LARP_AUDIO_LOCK
            draw_setting_row_frame(
                ui,
                pal,
                i18n::text("launcher.df.audio_lock"),
                "LARP_AUDIO_LOCK",
                self.cfg.audio_lock != TriState::Auto,
                i18n::text("launcher.df.audio_lock.desc"),
                |ui| {
                    let prev = self.cfg.audio_lock;
                    egui::ComboBox::from_id_salt("df_audio_lock")
                        .selected_text(tri_label(self.cfg.audio_lock))
                        .width(196.0)
                        .show_ui(ui, |ui| {
                            for v in [TriState::Auto, TriState::On, TriState::Off] {
                                ui.selectable_value(&mut self.cfg.audio_lock, v, tri_label(v));
                            }
                        });
                    changed |= self.cfg.audio_lock != prev;
                },
            );

            draw_row_divider(ui);

            // 6. LARP_PRELOAD_THREADS
            draw_setting_row_frame(
                ui,
                pal,
                i18n::text("launcher.df.preload_threads"),
                "LARP_PRELOAD_THREADS",
                !self.cfg.preload_threads.trim().is_empty(),
                i18n::text("launcher.df.preload_threads.desc"),
                |ui| {
                    let prev = self.cfg.preload_threads.clone();
                    egui::ComboBox::from_id_salt("df_preload_threads")
                        .selected_text(if self.cfg.preload_threads.is_empty() {
                            "auto"
                        } else {
                            &self.cfg.preload_threads
                        })
                        .width(196.0)
                        .show_ui(ui, |ui| {
                            for v in ["", "low", "medium", "high", "max", "4", "8", "12", "16"] {
                                ui.selectable_value(
                                    &mut self.cfg.preload_threads,
                                    v.to_owned(),
                                    if v.is_empty() { "auto" } else { v },
                                );
                            }
                        });
                    changed |= self.cfg.preload_threads != prev;
                },
            );

            draw_row_divider(ui);

            // 7. LARP_PIPELINE_WAIT_MS
            draw_setting_row_frame(
                ui,
                pal,
                i18n::text("launcher.df.pipeline_wait"),
                "LARP_PIPELINE_WAIT_MS",
                !self.cfg.pipeline_wait_ms.trim().is_empty(),
                i18n::text("launcher.df.pipeline_wait.desc"),
                |ui| {
                    let prev = self.cfg.pipeline_wait_ms.clone();
                    egui::ComboBox::from_id_salt("df_pipeline_wait")
                        .selected_text(if self.cfg.pipeline_wait_ms.is_empty() {
                            "default"
                        } else {
                            &self.cfg.pipeline_wait_ms
                        })
                        .width(196.0)
                        .show_ui(ui, |ui| {
                            for v in ["", "4", "8", "16"] {
                                ui.selectable_value(
                                    &mut self.cfg.pipeline_wait_ms,
                                    v.to_owned(),
                                    if v.is_empty() { "default" } else { v },
                                );
                            }
                        });
                    changed |= self.cfg.pipeline_wait_ms != prev;
                },
            );

            // 8. LARP_PIPELINE_DROP_GRACE_MS
            if let Some(grace_opt) = options::find_option("LARP_PIPELINE_DROP_GRACE_MS") {
                draw_row_divider(ui);
                self.draw_option_row(ui, pal, grace_opt);
            }

            draw_row_divider(ui);

            // 9. LARP_D3D12_ADAPTER
            draw_setting_row_frame(
                ui,
                pal,
                i18n::text("launcher.df.adapter"),
                "LARP_D3D12_ADAPTER",
                !self.cfg.d3d12_adapter.trim().is_empty(),
                i18n::text("launcher.df.adapter.desc"),
                |ui| {
                    let prev = self.cfg.d3d12_adapter.clone();
                    egui::ComboBox::from_id_salt("df_adapter")
                        .selected_text(if self.cfg.d3d12_adapter.is_empty() {
                            "auto"
                        } else {
                            &self.cfg.d3d12_adapter
                        })
                        .width(210.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.cfg.d3d12_adapter,
                                String::new(),
                                "auto",
                            );
                            for name in &adapter_names {
                                ui.selectable_value(
                                    &mut self.cfg.d3d12_adapter,
                                    name.clone(),
                                    name,
                                );
                            }
                        });
                    changed |= self.cfg.d3d12_adapter != prev;
                },
            );
        });

        if changed {
            self.save_config();
        }
    }

    fn draw_display_input_page(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let active_count = self.count_overrides_in_categories(OptionCategory::DISPLAY_EXPERIENCE);
        if self.draw_page_header_card(
            ui,
            pal,
            Icon::Monitor,
            pal.accent_cyan,
            i18n::text("launcher.display.title"),
            i18n::text("launcher.display.subtitle"),
            active_count,
        ) {
            self.clear_categories(OptionCategory::DISPLAY_EXPERIENCE, false);
        }

        for &cat in OptionCategory::DISPLAY_EXPERIENCE {
            let items: Vec<&OptionSpec> = options::OPTIONS
                .iter()
                .filter(|opt| opt.category == cat)
                .collect();
            if items.is_empty() {
                continue;
            }
            ui.add_space(SPACE_MD);
            ui_kit::full_card(ui, pal, pal.border_subtle, |ui| {
                ui.label(
                    RichText::new(i18n::text(cat.i18n_key()))
                        .size(14.5)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.add_space(SPACE_SM);

                for (idx, opt) in items.iter().enumerate() {
                    if idx > 0 {
                        draw_row_divider(ui);
                    }
                    self.draw_option_row(ui, pal, opt);
                }
            });
        }
    }

    fn draw_advanced_page(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let active_count =
            self.count_overrides_in_categories(OptionCategory::ADVANCED_GROUPS) + self.custom_env_count();
        if self.draw_page_header_card(
            ui,
            pal,
            Icon::Sliders,
            pal.accent_cyan,
            i18n::text("launcher.adv.title"),
            i18n::text("launcher.adv.subtitle"),
            active_count,
        ) {
            self.clear_categories(OptionCategory::ADVANCED_GROUPS, true);
        }

        ui.add_space(SPACE_SM);
        ui_kit::full_card(ui, pal, pal.border_subtle, |ui| {
            ui.horizontal(|ui| {
                let edit = egui::TextEdit::singleline(&mut self.opt_search)
                    .hint_text(i18n::text("launcher.opt.search_hint"))
                    .desired_width((ui.available_width() - 96.0).max(180.0));
                ui.add(edit);
                if !self.opt_search.is_empty()
                    && ui_kit::secondary_button(
                        ui,
                        pal,
                        Icon::Close,
                        i18n::text("launcher.clear_field"),
                        true,
                    )
                    .clicked()
                {
                    self.opt_search.clear();
                }
            });
        });

        let query = self.opt_search.trim().to_ascii_lowercase();
        let force_open = !query.is_empty();
        let mut any_rendered = false;

        for &cat in OptionCategory::ADVANCED_GROUPS {
            let matching: Vec<&OptionSpec> = options::OPTIONS
                .iter()
                .filter(|opt| opt.category == cat && option_matches(opt, &query))
                .collect();
            if matching.is_empty() {
                continue;
            }
            any_rendered = true;
            let cat_active = options::OPTIONS
                .iter()
                .filter(|opt| {
                    opt.category == cat && self.cfg.env_overrides.contains_key(opt.env_key)
                })
                .count();
            let desc_key = advanced_group_desc_key(cat);

            ui.add_space(SPACE_MD);
            draw_collapsible_section_card(
                ui,
                pal,
                ("adv_group", cat.i18n_key()),
                i18n::text(cat.i18n_key()),
                i18n::text(desc_key),
                cat_active,
                force_open,
                |ui| {
                    for (idx, opt) in matching.iter().enumerate() {
                        if idx > 0 {
                            draw_row_divider(ui);
                        }
                        self.draw_option_row(ui, pal, opt);
                    }
                },
            );
        }

        let custom_entries: Vec<(String, String)> = self
            .cfg
            .env_overrides
            .iter()
            .filter(|(k, _)| !options::is_known_option(k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let show_custom = query.is_empty()
            || i18n::text("launcher.adv.custom.title")
                .to_ascii_lowercase()
                .contains(&query)
            || custom_entries.iter().any(|(k, v)| {
                k.to_ascii_lowercase().contains(&query) || v.to_ascii_lowercase().contains(&query)
            });

        if show_custom {
            any_rendered = true;
            ui.add_space(SPACE_MD);
            draw_collapsible_section_card(
                ui,
                pal,
                "adv_group_custom",
                i18n::text("launcher.adv.custom.title"),
                i18n::text("launcher.opt.custom.desc"),
                custom_entries.len(),
                force_open,
                |ui| self.draw_custom_env_body(ui, pal, &custom_entries),
            );
        }

        if !any_rendered {
            ui.add_space(SPACE_MD);
            ui_kit::full_card(ui, pal, pal.border_subtle, |ui| {
                ui.label(
                    RichText::new(i18n::text("launcher.opt.no_matches"))
                        .size(13.0)
                        .color(pal.text_muted),
                );
            });
        }
    }

    fn draw_option_row(&mut self, ui: &mut egui::Ui, pal: &Palette, opt: &OptionSpec) {
        let current = self
            .cfg
            .env_overrides
            .get(opt.env_key)
            .cloned()
            .unwrap_or_default();
        let is_overridden = !current.is_empty();
        let mut next_override: Option<String> = None;
        let mut picked_folder: Option<String> = None;

        draw_setting_row_frame(
            ui,
            pal,
            i18n::text(opt.label_key),
            opt.env_key,
            is_overridden,
            i18n::text(opt.desc_key),
            |ui| match opt.control {
                OptionControl::Choice(items) => {
                    let selected_label = items
                        .iter()
                        .find(|item| item.value == current)
                        .map(|item| item.label.resolve().to_owned())
                        .unwrap_or_else(|| current.clone());
                    let mut next_value = current.clone();
                    egui::ComboBox::from_id_salt(("opt_combo", opt.env_key))
                        .selected_text(selected_label)
                        .width(196.0)
                        .show_ui(ui, |ui| {
                            for item in items {
                                ui.selectable_value(
                                    &mut next_value,
                                    item.value.to_owned(),
                                    item.label.resolve(),
                                );
                            }
                        });
                    if next_value != current {
                        next_override = Some(next_value);
                    }
                }
                OptionControl::Text { placeholder } => {
                    if is_overridden
                        && ui_kit::secondary_button(
                            ui,
                            pal,
                            Icon::Close,
                            i18n::text("launcher.clear_field"),
                            true,
                        )
                        .clicked()
                    {
                        next_override = Some(String::new());
                    }
                    let mut buf = current.clone();
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut buf)
                            .id(Id::new(("opt_text", opt.env_key)))
                            .hint_text(placeholder)
                            .desired_width(148.0),
                    );
                    if resp.changed() {
                        next_override = Some(buf);
                    }
                }
                OptionControl::Folder => {
                    if is_overridden
                        && ui_kit::secondary_button(
                            ui,
                            pal,
                            Icon::Close,
                            i18n::text("launcher.clear_field"),
                            true,
                        )
                        .clicked()
                    {
                        next_override = Some(String::new());
                    }
                    if ui_kit::secondary_button(
                        ui,
                        pal,
                        Icon::Folders,
                        i18n::text("launcher.browse"),
                        true,
                    )
                    .clicked()
                    {
                        let initial = is_overridden.then(|| PathBuf::from(&current));
                        if let Some(picked) = actions::pick_folder(initial.as_deref()) {
                            picked_folder = Some(picked.display().to_string());
                        }
                    }
                    let mut buf = current.clone();
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut buf)
                            .id(Id::new(("opt_folder", opt.env_key)))
                            .hint_text(i18n::text("launcher.path.unset"))
                            .desired_width(175.0),
                    );
                    if resp.changed() {
                        next_override = Some(buf);
                    }
                }
            },
        );

        if let Some(val) = picked_folder.or(next_override) {
            self.set_env_override(opt.env_key, &val);
        }
    }

    fn draw_custom_env_body(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        custom_entries: &[(String, String)],
    ) {
        for (k, v) in custom_entries {
            ui_kit::full_inset(ui, pal, |ui| {
                egui::Sides::new().spacing(12.0).show(
                    ui,
                    |ui| {
                        ui.label(
                            RichText::new(format!("{k} = {v}"))
                                .monospace()
                                .size(12.5)
                                .color(pal.text_primary),
                        );
                    },
                    |ui| {
                        if ui_kit::secondary_button(
                            ui,
                            pal,
                            Icon::Close,
                            i18n::text("launcher.clear_field"),
                            true,
                        )
                        .clicked()
                        {
                            self.set_env_override(k, "");
                        }
                    },
                );
            });
            ui.add_space(4.0);
        }

        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.custom_env_key)
                    .hint_text(i18n::text("launcher.opt.custom.key_hint"))
                    .desired_width(180.0),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.custom_env_val)
                    .hint_text(i18n::text("launcher.opt.custom.val_hint"))
                    .desired_width(180.0),
            );
            if ui_kit::action_button(
                ui,
                pal,
                Icon::Sliders,
                i18n::text("launcher.opt.custom.add_btn"),
                pal.accent_cyan,
                true,
            )
            .clicked()
            {
                let key = self.custom_env_key.trim().to_ascii_uppercase();
                let val = self.custom_env_val.trim().to_owned();
                match (options::validate_env_key(&key), val.is_empty()) {
                    (Ok(()), false) => {
                        self.cfg.env_overrides.insert(key.clone(), val.clone());
                        self.custom_env_key.clear();
                        self.custom_env_val.clear();
                        self.save_config();
                        self.push_toast(
                            true,
                            i18n::format("launcher.opt.custom.added", &[&key, &val]),
                        );
                    }
                    (Err(EnvKeyReject::F10Managed), _) => self.push_toast(
                        false,
                        i18n::format("launcher.opt.custom.f10_managed", &[&key]),
                    ),
                    (Err(EnvKeyReject::LauncherManaged), _) => self.push_toast(
                        false,
                        i18n::format("launcher.opt.custom.launcher_managed", &[&key]),
                    ),
                    (Ok(()), true) | (Err(EnvKeyReject::InvalidFormat), _) => self.push_toast(
                        false,
                        i18n::text("launcher.opt.custom.invalid_key").to_owned(),
                    ),
                }
            }
        });
    }

    fn set_env_override(&mut self, key: &str, value: &str) {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            self.cfg.env_overrides.remove(key);
        } else {
            self.cfg
                .env_overrides
                .insert(key.to_owned(), trimmed.to_owned());
        }
        self.save_config();
    }

    fn draw_diagnostics_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        ui_kit::full_card(ui, pal, pal.border_subtle, |ui| {
            ui.horizontal(|ui| {
                icons::widget(ui, Icon::ShieldCheck, 16.0, pal.accent_cyan);
                ui.label(
                    RichText::new(i18n::text("launcher.fixer.title"))
                        .size(15.0)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui_kit::action_button(
                        ui,
                        pal,
                        Icon::ShieldCheck,
                        i18n::text("launcher.fixer.run_btn"),
                        pal.accent_cyan,
                        !self.fixer_busy && !self.game_running,
                    )
                    .clicked()
                    {
                        self.trigger_gpu_fixer(ctx, true);
                    }
                });
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(i18n::text("launcher.fixer.desc"))
                    .size(12.0)
                    .color(pal.text_secondary),
            );

            if let Some(report) = &self.fixer_report {
                ui.add_space(SPACE_SM);
                ui_kit::full_inset(ui, pal, |ui| {
                    ui.label(
                        RichText::new(i18n::format(
                            "launcher.fixer.unblocked",
                            &[&report.unblocked_files],
                        ))
                        .size(12.5)
                        .color(pal.text_primary),
                    );
                    if report.missing_files.is_empty() {
                        ui.label(
                            RichText::new(i18n::text("launcher.fixer.files_ok"))
                                .size(12.5)
                                .color(pal.state_mint),
                        );
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "{}: {}",
                                i18n::text("launcher.fixer.files_missing"),
                                report.missing_files.join(", ")
                            ))
                            .size(12.5)
                            .color(pal.state_coral),
                        );
                    }
                    for a in &report.adapters {
                        let tag = if a.software { "SW" } else { "HW" };
                        let line = format!(
                            "[{}] {} ({}, {} MiB) — D3D12={}, EnhancedBarriers={}, Device10={}",
                            a.index,
                            a.name,
                            tag,
                            a.vram_mb,
                            a.device_ok,
                            a.enhanced_barriers,
                            a.device10
                        );
                        ui.label(RichText::new(line).monospace().size(11.5).color(pal.text_secondary));
                    }
                    if !report.gpu_pref_applied.is_empty() {
                        ui.label(
                            RichText::new(i18n::format(
                                "launcher.fixer.pref_ok",
                                &[&report.gpu_pref_applied.len()],
                            ))
                            .size(12.0)
                            .color(pal.state_mint),
                        );
                    }
                    if let Some(note) = &report.nv_action_note {
                        ui.label(RichText::new(note).size(12.0).color(pal.accent_cyan));
                    }
                });
            }
        });

        ui.add_space(SPACE_LG);

        ui_kit::full_card(ui, pal, pal.border_subtle, |ui| {
            ui.label(
                RichText::new(i18n::text("launcher.diag.last_status"))
                    .size(15.0)
                    .strong()
                    .color(pal.text_primary),
            );
            ui.add_space(SPACE_MD);

            match self.last_exit_code {
                None => {
                    ui_kit::full_inset(ui, pal, |ui| {
                        ui.label(
                            RichText::new(i18n::text("launcher.diag.no_run")).color(pal.text_muted),
                        );
                    });
                }
                Some(code) => {
                    let diag = actions::classify_exit_code(code);
                    let accent = if diag == ExitDiagnosis::Clean {
                        pal.state_mint
                    } else {
                        pal.state_coral
                    };
                    let msg = match diag {
                        ExitDiagnosis::Clean => i18n::text("launcher.diag.exit_ok").to_owned(),
                        ExitDiagnosis::DeviceRemoved => {
                            i18n::format("launcher.diag.exit_device_removed", &[&code])
                        }
                        ExitDiagnosis::AccessViolation => {
                            i18n::format("launcher.diag.exit_access_violation", &[&code])
                        }
                        ExitDiagnosis::WaterTarget => {
                            i18n::format("launcher.diag.exit_water_target", &[&code])
                        }
                        ExitDiagnosis::Breakpoint => {
                            i18n::format("launcher.diag.exit_breakpoint", &[&code])
                        }
                        ExitDiagnosis::Other => {
                            let hex = actions::format_exit_hex(code);
                            i18n::format("launcher.diag.exit_other", &[&code, &hex])
                        }
                    };
                    ui_kit::full_inset(ui, pal, |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(msg).size(13.0).color(accent))
                                .selectable(true)
                                .wrap(),
                        );
                    });
                }
            }
        });

        ui.add_space(SPACE_LG);

        ui_kit::full_card(ui, pal, pal.border_subtle, |ui| {
            ui.label(
                RichText::new(i18n::text("launcher.diag.tools_title"))
                    .size(15.0)
                    .strong()
                    .color(pal.text_primary),
            );
            ui.add_space(SPACE_MD);

            ui.horizontal_wrapped(|ui| {
                let can_zip = !self.zip_busy && self.runtime.larp_exe.is_some();
                if ui_kit::action_button(
                    ui,
                    pal,
                    Icon::Archive,
                    i18n::text("launcher.diag.zip_btn"),
                    pal.accent_cyan,
                    can_zip,
                )
                .clicked()
                {
                    self.trigger_zip_logs(ctx);
                }

                if ui_kit::secondary_button(
                    ui,
                    pal,
                    Icon::ExternalLink,
                    i18n::text("launcher.diag.open_logs"),
                    true,
                )
                .clicked()
                {
                    let dir = actions::logs_folder_for(
                        self.runtime.larp_exe.as_deref(),
                        &self.launcher_dir,
                    );
                    if let Err(e) = actions::open_folder(&dir) {
                        self.push_toast(false, format!("{e:#}"));
                    }
                }

                if let Some(data_dir) = self.cfg.effective_data_dir(&self.config_loc)
                    && ui_kit::secondary_button(
                        ui,
                        pal,
                        Icon::ExternalLink,
                        i18n::text("launcher.diag.open_data"),
                        true,
                    )
                    .clicked()
                    && let Err(e) = actions::open_folder(&data_dir)
                {
                    self.push_toast(false, format!("{e:#}"));
                }
            });

            if let Some((ok, msg)) = &self.zip_result {
                ui.add_space(SPACE_MD);
                ui_kit::full_inset(ui, pal, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(msg)
                                .size(12.5)
                                .color(if *ok { pal.state_mint } else { pal.state_coral }),
                        )
                        .selectable(true)
                        .wrap(),
                    );
                });
            }

            if let Some(tail) = &self.log_tail {
                ui.add_space(SPACE_MD);
                ui.label(
                    RichText::new("play.log")
                        .size(12.5)
                        .strong()
                        .color(pal.text_secondary),
                );
                ui_kit::full_inset(ui, pal, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(180.0)
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(tail)
                                        .monospace()
                                        .size(11.0)
                                        .color(pal.text_muted),
                                )
                                .selectable(true),
                            );
                        });
                });
            }
        });
    }

    fn draw_clear_cache_modal(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(cache_dir) = self.cfg.effective_cache_dir(&self.config_loc) else {
            self.show_clear_cache_modal = false;
            return;
        };

        let screen = ctx.content_rect();
        let scrim_alpha = if pal.is_dark { 165 } else { 110 };
        egui::Area::new(Id::new("modal_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                let resp = ui.allocate_rect(screen, egui::Sense::click());
                ui.painter()
                    .rect_filled(screen, CornerRadius::ZERO, alpha(Color32::BLACK, scrim_alpha));
                if resp.clicked() {
                    self.show_clear_cache_modal = false;
                }
            });

        let dialog_fill = if pal.is_dark {
            pal.bg_card_elevated
        } else {
            pal.bg_card
        };
        egui::Area::new(Id::new("clear_cache_dialog"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_max_width(460.0);
                egui::Frame::new()
                    .fill(dialog_fill)
                    .stroke(Stroke::new(1.0_f32, pal.border_active))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(20))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            icons::widget(ui, Icon::Trash, 18.0, pal.state_coral);
                            ui.label(
                                RichText::new(i18n::text("launcher.cache.confirm_title"))
                                    .size(16.0)
                                    .strong()
                                    .color(pal.text_primary),
                            );
                        });
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(i18n::format(
                                "launcher.cache.confirm_body",
                                &[&cache_dir.display().to_string()],
                            ))
                            .size(13.0)
                            .color(pal.text_secondary),
                        );
                        ui.add_space(16.0);
                        ui.horizontal(|ui| {
                            if ui_kit::secondary_button(
                                ui,
                                pal,
                                Icon::Close,
                                i18n::text("launcher.cancel"),
                                true,
                            )
                            .clicked()
                            {
                                self.show_clear_cache_modal = false;
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui_kit::action_button(
                                    ui,
                                    pal,
                                    Icon::Trash,
                                    i18n::text("launcher.cache.confirm_btn"),
                                    pal.danger_fill,
                                    true,
                                )
                                .clicked()
                                {
                                    self.show_clear_cache_modal = false;
                                    self.trigger_clear_cache(ctx);
                                }
                            });
                        });
                    });
            });
    }
}

fn draw_row_divider(ui: &mut egui::Ui) {
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(6.0);
}

fn draw_setting_row_frame(
    ui: &mut egui::Ui,
    pal: &Palette,
    title: &str,
    env_key: &str,
    is_overridden: bool,
    desc: &str,
    add_control: impl FnOnce(&mut egui::Ui),
) {
    egui::Sides::new().spacing(12.0).show(
        ui,
        |ui| {
            ui.label(
                RichText::new(title)
                    .size(13.5)
                    .strong()
                    .color(pal.text_primary),
            );
            let pill_color = if is_overridden {
                pal.accent_cyan
            } else {
                pal.text_muted
            };
            egui::Frame::new()
                .fill(alpha(pill_color, if pal.is_dark { 24 } else { 16 }))
                .stroke(Stroke::new(1.0_f32, alpha(pill_color, 95)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(6, 2))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(env_key)
                            .monospace()
                            .size(11.0)
                            .color(pill_color),
                    );
                });
        },
        |ui| add_control(ui),
    );
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(
            RichText::new(desc)
                .size(12.0)
                .color(pal.text_secondary),
        )
        .wrap(),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_collapsible_section_card(
    ui: &mut egui::Ui,
    pal: &Palette,
    id_salt: impl std::hash::Hash,
    title: &str,
    desc: &str,
    active_count: usize,
    force_open: bool,
    add_body: impl FnOnce(&mut egui::Ui),
) {
    ui_kit::full_card(ui, pal, pal.border_subtle, |ui| {
        let base_id = ui.make_persistent_id(id_salt);
        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(),
            base_id,
            false,
        );
        let is_open = force_open || state.is_open();
        let header_scope = ui.scope(|ui| {
            egui::Sides::new().spacing(12.0).show(
                ui,
                |ui| {
                    let (chev_rect, _) =
                        ui.allocate_exact_size(Vec2::new(14.0, 14.0), egui::Sense::hover());
                    if ui.is_rect_visible(chev_rect) {
                        let p = ui.painter();
                        let c = chev_rect.center();
                        let stroke = Stroke::new(1.7_f32, pal.text_secondary);
                        if is_open {
                            p.line_segment(
                                [egui::pos2(c.x - 4.0, c.y - 2.0), egui::pos2(c.x, c.y + 2.5)],
                                stroke,
                            );
                            p.line_segment(
                                [egui::pos2(c.x, c.y + 2.5), egui::pos2(c.x + 4.0, c.y - 2.0)],
                                stroke,
                            );
                        } else {
                            p.line_segment(
                                [egui::pos2(c.x - 2.0, c.y - 4.0), egui::pos2(c.x + 2.5, c.y)],
                                stroke,
                            );
                            p.line_segment(
                                [egui::pos2(c.x + 2.5, c.y), egui::pos2(c.x - 2.0, c.y + 4.0)],
                                stroke,
                            );
                        }
                    }
                    ui.label(
                        RichText::new(title)
                            .size(14.5)
                            .strong()
                            .color(pal.text_primary),
                    );
                },
                |ui| {
                    if active_count > 0 {
                        let count_text =
                            i18n::format("launcher.opt.active_count", &[&active_count]);
                        ui_kit::status_pill(ui, pal, pal.accent_cyan, &count_text);
                    } else {
                        ui_kit::status_pill(
                            ui,
                            pal,
                            pal.text_muted,
                            i18n::text("launcher.opt.all_default"),
                        );
                    }
                },
            );
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    RichText::new(desc)
                        .size(12.0)
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
        });
        let header_resp = ui.interact(
            header_scope.response.rect,
            base_id.with("hdr"),
            egui::Sense::click(),
        );
        if !force_open {
            if header_resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if header_resp.clicked() {
                state.toggle(ui);
            }
        }
        state.store(ui.ctx());
        if is_open {
            draw_row_divider(ui);
            add_body(ui);
        }
    });
}

fn advanced_group_desc_key(cat: OptionCategory) -> &'static str {
    match cat {
        OptionCategory::PerfMemoryPool => "launcher.adv.group.perf_pool.desc",
        OptionCategory::PerfExperimental => "launcher.adv.group.perf_exp.desc",
        OptionCategory::FrameGenCompat => "launcher.adv.group.fg_compat.desc",
        OptionCategory::Diagnostics => "launcher.adv.group.diag.desc",
        OptionCategory::PerfCore
        | OptionCategory::DisplayHdr
        | OptionCategory::Cutscenes
        | OptionCategory::InputController
        | OptionCategory::Mods => "launcher.adv.subtitle",
    }
}

fn is_preset_fps(raw: &str, refresh_hz: Option<u32>) -> bool {
    settings_sync::is_standard_f10_frame_rate(raw)
        || refresh_hz.is_some_and(|hz| raw.trim() == hz.to_string())
}

fn option_matches(opt: &OptionSpec, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    opt.env_key.to_ascii_lowercase().contains(query)
        || i18n::text(opt.label_key).to_ascii_lowercase().contains(query)
        || i18n::text(opt.desc_key).to_ascii_lowercase().contains(query)
}

fn format_download_label(msg_key: &str, prog: DownloadProgress) -> String {
    let dl = actions::format_bytes(prog.downloaded_bytes);
    let detail = match prog.total_bytes {
        Some(total) if total > 0 => {
            let pct = ((prog.downloaded_bytes.saturating_mul(100)) / total).min(100);
            i18n::format(
                "launcher.progress.detail",
                &[&dl, &actions::format_bytes(total), &pct],
            )
        }
        _ => i18n::format("launcher.progress.indeterminate", &[&dl]),
    };
    i18n::format(msg_key, &[&detail])
}
