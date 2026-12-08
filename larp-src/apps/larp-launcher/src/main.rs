//! `larp-launcher`: graphical and CLI launcher for DelusionFix (`larp`).
//!
//! Copyright (C) 2026 Larp contributors (GPL-3.0-or-later).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod app;
mod config;
mod detect;
mod gpu_fixer;
mod icons;
mod options;
mod settings_sync;
mod theme;
mod ui_kit;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::Result;
use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::w;

use crate::actions::LaunchParams;
use crate::app::LauncherApp;
use crate::config::{ConfigLocation, ConsoleSelection, LauncherConfig};

struct InstanceGuard(HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn acquire_single_instance() -> Option<InstanceGuard> {
    let handle =
        unsafe { CreateMutexW(None, false, w!("Local\\LarpLauncherSingleInstance")) }.ok()?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            let _ = CloseHandle(handle);
        }
        return None;
    }
    Some(InstanceGuard(handle))
}

fn install_system_fonts(ctx: &egui::Context, active_lang: &str) {
    let windir = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    let fonts_dir = PathBuf::from(windir).join("Fonts");

    let mut defs = FontDefinitions::default();
    let cjk_order = if active_lang.eq_ignore_ascii_case("zh-TW") {
        ["msjh.ttc", "msyh.ttc", "simhei.ttf"]
    } else {
        ["msyh.ttc", "msjh.ttc", "simhei.ttf"]
    };

    let mut register_font = |key: &str, file: &str| -> bool {
        let path = fonts_dir.join(file);
        let Ok(bytes) = std::fs::read(&path) else {
            return false;
        };
        defs.font_data
            .insert(key.to_owned(), Arc::new(FontData::from_owned(bytes)));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            if let Some(list) = defs.families.get_mut(&family) {
                list.push(key.to_owned());
            }
        }
        true
    };

    for file in cjk_order {
        if register_font("win_cjk", file) {
            break;
        }
    }
    let _ = register_font("win_segoe", "segoeui.ttf");
    let _ = register_font("win_sym", "seguisym.ttf");

    ctx.set_fonts(defs);
}

#[derive(Default)]
struct CliArgs {
    help: bool,
    launch: bool,
    fix_gpu: bool,
    intro: bool,
    series_override: Option<ConsoleSelection>,
    config_path: Option<PathBuf>,
}

fn parse_cli(args: &[String]) -> std::result::Result<CliArgs, String> {
    let mut out = CliArgs::default();
    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => out.help = true,
            "--launch" => out.launch = true,
            "--fix-gpu" => out.fix_gpu = true,
            "--intro" => out.intro = true,
            "--series-s" => out.series_override = Some(ConsoleSelection::SeriesS),
            "--series-x" => out.series_override = Some(ConsoleSelection::SeriesX),
            "--config" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    return Err("--config requires a file path".to_owned());
                };
                out.config_path = Some(PathBuf::from(val));
            }
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }
    Ok(out)
}

fn print_help() {
    println!(
        "larp-launcher - DelusionFix GUI & CLI Launcher\n\n\
         USAGE:\n\
           larp-launcher.exe                  Open graphical launcher\n\
           larp-launcher.exe --launch         Launch directly with saved config\n\
           larp-launcher.exe --fix-gpu        Run built-in GPU & runtime diagnostics/fixer\n\
           larp-launcher.exe --help           Show this help message\n\n\
         OPTIONS:\n\
           --series-x                         Override console mode to Xbox Series X\n\
           --series-s                         Override console mode to Xbox Series S\n\
           --intro                            Keep title intro video (skip -skipToIIS)\n\
           --config <path>                    Use a specific INI configuration file"
    );
}

fn run_cli(cli: CliArgs, launcher_dir: &Path, loc: &ConfigLocation, mut cfg: LauncherConfig) -> i32 {
    if cli.help {
        print_help();
        return 0;
    }
    if let Some(c) = cli.series_override {
        cfg.console_mode = c;
    }
    let runtime = detect::inspect_runtime(launcher_dir);
    let game_status = detect::inspect_game_dir(cfg.game_dir.as_deref());

    if cli.fix_gpu {
        println!("=== DelusionFix Built-in GPU & Launch Fixer ===");
        let report = gpu_fixer::run_full_fix(
            launcher_dir,
            &runtime,
            game_status.executable(),
            true,
        );
        println!("Unblocked Zone.Identifier files: {}", report.unblocked_files);
        if report.missing_files.is_empty() {
            println!("Runtime files: OK");
        } else {
            println!("Missing runtime files: {}", report.missing_files.join(", "));
        }
        for a in &report.adapters {
            let kind = if a.software { "Software" } else { "Hardware" };
            println!(
                "Adapter [{}] {} ({kind}, {} MiB VRAM): d3d12={}, enhanced_barriers={}, device10={}",
                a.index, a.name, a.vram_mb, a.device_ok, a.enhanced_barriers, a.device10
            );
        }
        for p in &report.gpu_pref_applied {
            println!("High-Performance GPU set: {}", p.display());
        }
        for e in &report.gpu_pref_errors {
            eprintln!("GPU preference warning: {e}");
        }
        println!("NVIDIA shader heap status: {:?}", report.nv_heap);
        if let Some(note) = &report.nv_action_note {
            println!("{note}");
        }
        return if report.missing_files.is_empty() && report.has_hardware_d3d12 {
            0
        } else {
            1
        };
    }

    if cli.launch {
        if let Some((proc_name, pid)) = detect::find_active_session_process() {
            eprintln!(
                "Another session is already running ({proc_name}, PID {pid}). Close it first to protect shared saves."
            );
            return 1;
        }
        let Some(larp_exe) = runtime.larp_exe.as_ref() else {
            eprintln!("larp.exe not found beside launcher or in bin\\.");
            return 1;
        };
        let Some(shader_replace) = runtime.shader_replace_dir.as_ref() else {
            eprintln!("shader-replace folder not found.");
            return 1;
        };
        let Some(game_dir) = cfg.game_dir.as_ref() else {
            eprintln!("game_dir is not configured in {}.", loc.path.display());
            return 1;
        };
        let Some(game_exe) = game_status.executable() else {
            eprintln!("No valid title executable found in {}.", game_dir.display());
            return 1;
        };
        let Some(data_dir) = cfg.effective_data_dir(loc) else {
            eprintln!("Could not resolve data_dir.");
            return 1;
        };
        let Some(cache_dir) = cfg.effective_cache_dir(loc) else {
            eprintln!("Could not resolve cache_dir.");
            return 1;
        };

        let gpu = detect::detect_gpu();
        let rt_root = runtime.runtime_root();
        let dlss_status = config::resolve_dlss_dir(cfg.dlss_dir.as_deref(), rt_root);
        let sl_status = config::resolve_streamline_dir(cfg.streamline_dir.as_deref(), rt_root);
        let fsr_status = config::resolve_fsr_dir(cfg.fsr_dir.as_deref(), rt_root);
        let nr_fallback = sl_status.resolved_path().or_else(|| dlss_status.resolved_path());
        let nr_status = config::resolve_dlss_nr_dir(cfg.dlss_nr_dir.as_deref(), rt_root, nr_fallback);

        let params = LaunchParams {
            larp_exe,
            game_dir,
            game_exe,
            data_dir: &data_dir,
            cache_dir: &cache_dir,
            shader_replace_dir: shader_replace,
            dlss_dir: dlss_status.resolved_path(),
            streamline_dir: sl_status.resolved_path(),
            fsr_dir: fsr_status.resolved_path(),
            dlss_nr_dir: nr_status.resolved_path(),
            bindings_ini: runtime.bindings_ini.as_deref(),
            console: actions::effective_console(cfg.console_mode, gpu.as_ref()),
            resolution: &cfg.resolution,
            frame_rate: &cfg.frame_rate,
            stream_budget_mb: actions::effective_stream_budget(cfg.stream_budget, gpu.as_ref()),
            warm: cfg.warm,
            licenses: &cfg.licenses,
            frame_generator: cfg.frame_generator,
            low_vram: cfg.low_vram,
            record_side: cfg.record_side,
            even_pacing: cfg.even_pacing,
            reflex_limit: cfg.reflex_limit,
            audio_lock: cfg.audio_lock,
            preload_threads: &cfg.preload_threads,
            pipeline_wait_ms: &cfg.pipeline_wait_ms,
            d3d12_adapter: &cfg.d3d12_adapter,
            language: &cfg.language,
            skip_intro: !cli.intro,
            env_overrides: &cfg.env_overrides,
        };
        match actions::spawn_larp(&params) {
            Ok(mut child) => match child.wait() {
                Ok(status) => return status.code().unwrap_or(1),
                Err(e) => {
                    eprintln!("failed waiting for larp.exe: {e}");
                    return 1;
                }
            },
            Err(e) => {
                eprintln!("{e:#}");
                return 1;
            }
        }
    }

    0
}

fn run_gui(launcher_dir: PathBuf, config_loc: ConfigLocation, cfg: LauncherConfig) -> Result<()> {
    let Some(_instance_guard) = acquire_single_instance() else {
        return Ok(());
    };

    larp_core::i18n::initialize(Some(&cfg.language));
    let active_lang = larp_core::i18n::language().to_owned();

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        vsync: true,
        persist_window: false,
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            present_mode: wgpu::PresentMode::Fifo,
            ..Default::default()
        },
        viewport: egui::ViewportBuilder::default()
            .with_title("DelusionFix Launcher")
            .with_inner_size([1000.0, 700.0])
            .with_min_inner_size([860.0, 600.0])
            .with_icon(egui::IconData {
                rgba: icons::APP_ICON_WINDOW_RGBA.to_vec(),
                width: icons::WINDOW_ICON_DIM,
                height: icons::WINDOW_ICON_DIM,
            })
            .with_visible(false),
        ..Default::default()
    };

    eframe::run_native(
        "DelusionFix Launcher",
        options,
        Box::new(move |cc| {
            install_system_fonts(&cc.egui_ctx, &active_lang);
            Ok(Box::new(LauncherApp::new(cc, launcher_dir, config_loc, cfg)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {e}"))?;

    Ok(())
}

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().collect();
    let launcher_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));

    if raw_args.len() > 1 {
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
        let cli = match parse_cli(&raw_args) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("Error: {e}\nRun `larp-launcher.exe --help` for usage.");
                return ExitCode::from(2);
            }
        };
        let mut loc = LauncherConfig::locate(&launcher_dir);
        if let Some(custom) = &cli.config_path {
            loc.path = custom.clone();
        }
        let cfg = LauncherConfig::load_or_default(&loc);
        if cli.help || cli.launch || cli.fix_gpu {
            let code = run_cli(cli, &launcher_dir, &loc, cfg);
            return ExitCode::from(code.clamp(0, 255) as u8);
        }
        // e.g. only `--config <path>` was passed: open GUI with that config.
        return match run_gui(launcher_dir, loc, cfg) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e:#}");
                ExitCode::from(1)
            }
        };
    }

    let config_loc = LauncherConfig::locate(&launcher_dir);
    let cfg = LauncherConfig::load_or_default(&config_loc);
    match run_gui(launcher_dir, config_loc, cfg) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:#}");
            ExitCode::from(1)
        }
    }
}
