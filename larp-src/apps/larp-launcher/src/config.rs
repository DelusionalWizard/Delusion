//! Unified DelusionFix launcher configuration persistence (`delusionfix.ini`),
//! Import/Export helpers, legacy `options.ini` migration, and SDK path resolvers.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConsoleSelection {
    #[default]
    Auto,
    SeriesX,
    SeriesS,
}

impl ConsoleSelection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::SeriesX => "series-x",
            Self::SeriesS => "series-s",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "series-x" | "seriesx" | "x" => Self::SeriesX,
            "series-s" | "seriess" | "s" => Self::SeriesS,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BudgetSelection {
    #[default]
    Auto,
    Default,
    Mb(u64),
}

impl BudgetSelection {
    pub fn as_str(self) -> String {
        match self {
            Self::Auto => "auto".to_owned(),
            Self::Default => "default".to_owned(),
            Self::Mb(mb) => mb.to_string(),
        }
    }

    pub fn parse(s: &str) -> Self {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("default") {
            Self::Default
        } else if let Ok(mb) = trimmed.parse::<u64>() {
            Self::Mb(mb)
        } else {
            Self::Auto
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "dark" | "night" => Self::Dark,
            "light" | "day" => Self::Light,
            _ => Self::System,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WarmMode {
    #[default]
    All,
    Used,
    Off,
}

impl WarmMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Used => "used",
            Self::Off => "off",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "used" => Self::Used,
            "off" | "0" | "none" => Self::Off,
            _ => Self::All,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FrameGenBackend {
    #[default]
    Default,
    Dlss,
    Skodar,
    Fsr,
    Mvfg,
    Ditto,
}

impl FrameGenBackend {
    pub const ALL: &[Self] = &[
        Self::Default,
        Self::Dlss,
        Self::Skodar,
        Self::Fsr,
        Self::Mvfg,
        Self::Ditto,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Dlss => "dlss",
            Self::Skodar => "skodar",
            Self::Fsr => "fsr",
            Self::Mvfg => "mvfg",
            Self::Ditto => "ditto",
        }
    }

    pub fn env_value(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Dlss => Some("dlss"),
            Self::Skodar => Some("skodar"),
            Self::Fsr => Some("fsr"),
            Self::Mvfg => Some("mvfg"),
            Self::Ditto => Some("ditto"),
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "dlss" => Self::Dlss,
            "skodar" => Self::Skodar,
            "fsr" => Self::Fsr,
            "mvfg" => Self::Mvfg,
            "ditto" | "dittosr" => Self::Ditto,
            _ => Self::Default,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TriState {
    #[default]
    Auto,
    On,
    Off,
}

impl TriState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::On => "1",
            Self::Off => "0",
        }
    }

    pub fn env_value(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::On => Some("1"),
            Self::Off => Some("0"),
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "1" | "on" | "true" | "yes" => Self::On,
            "0" | "off" | "false" | "no" => Self::Off,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwarePreset {
    LowVram8Gb,
    Balanced12Gb,
    High16Gb,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LauncherConfig {
    // [launcher]
    pub language: String,
    pub theme: ThemeMode,
    pub close_on_launch: bool,

    // [options]
    pub console_mode: ConsoleSelection,
    pub resolution: String,
    pub frame_rate: String,
    pub stream_budget: BudgetSelection,
    pub warm: WarmMode,
    pub licenses: String,

    // [tuning]
    pub frame_generator: FrameGenBackend,
    pub low_vram: TriState,
    pub record_side: TriState,
    pub even_pacing: TriState,
    pub reflex_limit: TriState,
    pub audio_lock: TriState,
    pub preload_threads: String,
    pub pipeline_wait_ms: String,
    pub d3d12_adapter: String,

    // [paths]
    pub game_dir: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    pub dlss_dir: Option<PathBuf>,
    pub streamline_dir: Option<PathBuf>,
    pub fsr_dir: Option<PathBuf>,
    pub dlss_nr_dir: Option<PathBuf>,

    // [env]
    pub env_overrides: BTreeMap<String, String>,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        Self {
            language: "auto".to_owned(),
            theme: ThemeMode::System,
            close_on_launch: false,
            console_mode: ConsoleSelection::Auto,
            resolution: "default".to_owned(),
            frame_rate: "60".to_owned(),
            stream_budget: BudgetSelection::Auto,
            warm: WarmMode::All,
            licenses: "none".to_owned(),
            frame_generator: FrameGenBackend::Default,
            low_vram: TriState::Auto,
            record_side: TriState::Auto,
            even_pacing: TriState::Auto,
            reflex_limit: TriState::Auto,
            audio_lock: TriState::On,
            preload_threads: String::new(),
            pipeline_wait_ms: String::new(),
            d3d12_adapter: String::new(),
            game_dir: None,
            data_dir: None,
            cache_dir: None,
            dlss_dir: None,
            streamline_dir: None,
            fsr_dir: None,
            dlss_nr_dir: None,
            env_overrides: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigLocation {
    pub path: PathBuf,
    pub portable: bool,
    pub base_dir: PathBuf,
}

impl LauncherConfig {
    /// Locates the unified configuration file.
    /// Prefers `<exe_dir>\config\delusionfix.ini` or `<exe_dir>\delusionfix.ini` (portable),
    /// and falls back to `%LOCALAPPDATA%\larp\delusionfix.ini` if not a portable layout.
    pub fn locate(exe_dir: &Path) -> ConfigLocation {
        let config_subdir_ini = exe_dir.join("config").join("delusionfix.ini");
        if config_subdir_ini.is_file() {
            return ConfigLocation {
                path: config_subdir_ini,
                portable: true,
                base_dir: exe_dir.to_path_buf(),
            };
        }
        let root_ini = exe_dir.join("delusionfix.ini");
        if root_ini.is_file() {
            return ConfigLocation {
                path: root_ini,
                portable: true,
                base_dir: exe_dir.to_path_buf(),
            };
        }
        let is_portable_pkg = exe_dir.join("bin").join("larp.exe").is_file()
            || exe_dir.join("larp.exe").is_file()
            || exe_dir.join("options.ini").is_file()
            || exe_dir.join("launcher.ini").is_file();
        if is_portable_pkg && is_dir_writable(exe_dir) {
            return ConfigLocation {
                path: root_ini,
                portable: true,
                base_dir: exe_dir.to_path_buf(),
            };
        }
        let standard = default_app_root()
            .map(|r| r.join("delusionfix.ini"))
            .unwrap_or(root_ini);
        ConfigLocation {
            path: standard,
            portable: false,
            base_dir: exe_dir.to_path_buf(),
        }
    }

    pub fn load_or_default(location: &ConfigLocation) -> Self {
        let ini_text = std::fs::read_to_string(&location.path).ok();
        let mut cfg = match ini_text.as_deref() {
            Some(text) => Self::from_ini(text),
            None => {
                // Migrate legacy `launcher.ini` or `options.ini` if present beside launcher.
                let mut migrated = if let Ok(text) =
                    std::fs::read_to_string(location.base_dir.join("launcher.ini"))
                {
                    Self::from_ini(&text)
                } else {
                    Self::default()
                };
                if let Ok(opt_text) =
                    std::fs::read_to_string(location.base_dir.join("options.ini"))
                {
                    migrated.merge_legacy_options_ini(&opt_text);
                }
                if migrated.game_dir.is_none()
                    && let Ok(gdir) =
                        std::fs::read_to_string(location.base_dir.join("game-dir.txt"))
                {
                    migrated.game_dir = non_empty_path(gdir.trim().trim_matches('"'));
                }
                migrated
            }
        };

        if cfg.game_dir.is_none() {
            cfg.game_dir = non_empty_env_path("LARP_GAME_DIR");
        }
        if cfg.data_dir.is_none() {
            cfg.data_dir = non_empty_env_path("LARP_DATA_DIR");
        }
        if cfg.cache_dir.is_none() {
            cfg.cache_dir = non_empty_env_path("LARP_CACHE_DIR");
        }
        if cfg.dlss_dir.is_none() {
            cfg.dlss_dir = non_empty_env_path("LARP_DLSS_PATH");
        }
        if cfg.streamline_dir.is_none() {
            cfg.streamline_dir = non_empty_env_path("LARP_STREAMLINE_DIR")
                .or_else(|| non_empty_env_path("LARP_SKODAR_PATH"));
        }
        if cfg.fsr_dir.is_none() {
            cfg.fsr_dir = non_empty_env_path("LARP_FSR_PATH");
        }
        if cfg.dlss_nr_dir.is_none() {
            cfg.dlss_nr_dir = non_empty_env_path("LARP_DLSS_NR_PATH");
        }
        cfg
    }

    pub fn merge_legacy_options_ini(&mut self, text: &str) {
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with([';', '#']) {
                continue;
            }
            let Some((k, v)) = trimmed.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            match key {
                "game_dir" if !val.is_empty() => self.game_dir = non_empty_path(val),
                "frame_rate" if !val.is_empty() => self.frame_rate = val.to_owned(),
                "resolution" if !val.is_empty() => self.resolution = val.to_owned(),
                "stream_budget" if !val.is_empty() => self.stream_budget = BudgetSelection::parse(val),
                "licenses" if !val.is_empty() => self.licenses = val.to_owned(),
                "warm" if !val.is_empty() => self.warm = WarmMode::parse(val),
                _ => {}
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::write(path, self.to_ini())
            .with_context(|| format!("writing {}", path.display()))
    }

    pub fn apply_hardware_preset(&mut self, preset: HardwarePreset) {
        match preset {
            HardwarePreset::LowVram8Gb => {
                self.console_mode = ConsoleSelection::SeriesS;
                self.resolution = "1920x1080".to_owned();
                self.frame_rate = "60".to_owned();
                self.stream_budget = BudgetSelection::Mb(2500);
                self.warm = WarmMode::All;
                self.frame_generator = FrameGenBackend::Default;
                self.low_vram = TriState::On;
                self.record_side = TriState::Auto;
                self.audio_lock = TriState::On;
                self.pipeline_wait_ms = "4".to_owned();
            }
            HardwarePreset::Balanced12Gb => {
                self.console_mode = ConsoleSelection::SeriesX;
                self.resolution = "2560x1440".to_owned();
                self.frame_rate = "60".to_owned();
                self.stream_budget = BudgetSelection::Default;
                self.warm = WarmMode::All;
                self.frame_generator = FrameGenBackend::Skodar;
                self.low_vram = TriState::Auto;
                self.record_side = TriState::On;
                self.audio_lock = TriState::On;
                self.pipeline_wait_ms = "4".to_owned();
            }
            HardwarePreset::High16Gb => {
                self.console_mode = ConsoleSelection::SeriesX;
                self.resolution = "2560x1440".to_owned();
                self.frame_rate = "60".to_owned();
                self.stream_budget = BudgetSelection::Default;
                self.warm = WarmMode::All;
                self.frame_generator = FrameGenBackend::Skodar;
                self.low_vram = TriState::Off;
                self.record_side = TriState::On;
                self.audio_lock = TriState::On;
                self.pipeline_wait_ms = "4".to_owned();
            }
        }
    }

    pub fn effective_data_dir(&self, location: &ConfigLocation) -> Option<PathBuf> {
        self.data_dir.clone().or_else(|| {
            if location.portable {
                Some(location.base_dir.join("data"))
            } else {
                default_app_root().map(|r| r.join("data"))
            }
        })
    }

    pub fn effective_cache_dir(&self, location: &ConfigLocation) -> Option<PathBuf> {
        self.cache_dir.clone().or_else(|| {
            if location.portable {
                Some(location.base_dir.join("cache"))
            } else {
                default_app_root().map(|r| r.join("cache"))
            }
        })
    }

    pub fn from_ini(text: &str) -> Self {
        let mut cfg = Self::default();
        let mut section = String::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with([';', '#']) {
                continue;
            }
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                section = trimmed[1..trimmed.len() - 1].trim().to_ascii_lowercase();
                continue;
            }
            let Some((key, value)) = trimmed.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            if section == "env" {
                let normalized = key.to_ascii_uppercase();
                if !value.is_empty() && crate::options::is_allowed_env_key(&normalized) {
                    cfg.env_overrides.insert(normalized, value.to_owned());
                }
                continue;
            }
            match key {
                "language" if !value.is_empty() => cfg.language = value.to_owned(),
                "theme" => cfg.theme = ThemeMode::parse(value),
                "close_on_launch" => {
                    cfg.close_on_launch =
                        matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "yes")
                }
                "console_mode" => cfg.console_mode = ConsoleSelection::parse(value),
                "resolution" if !value.is_empty() => cfg.resolution = value.to_owned(),
                "frame_rate" if !value.is_empty() => cfg.frame_rate = value.to_owned(),
                "stream_budget" => cfg.stream_budget = BudgetSelection::parse(value),
                "warm" => cfg.warm = WarmMode::parse(value),
                "licenses" if !value.is_empty() => cfg.licenses = value.to_owned(),
                "frame_generator" => cfg.frame_generator = FrameGenBackend::parse(value),
                "low_vram" => cfg.low_vram = TriState::parse(value),
                "record_side" => cfg.record_side = TriState::parse(value),
                "even_pacing" => cfg.even_pacing = TriState::parse(value),
                "reflex_limit" => cfg.reflex_limit = TriState::parse(value),
                "audio_lock" => cfg.audio_lock = TriState::parse(value),
                "preload_threads" => cfg.preload_threads = value.to_owned(),
                "pipeline_wait_ms" => cfg.pipeline_wait_ms = value.to_owned(),
                "d3d12_adapter" => cfg.d3d12_adapter = value.to_owned(),
                "game_dir" => cfg.game_dir = non_empty_path(value),
                "data_dir" => cfg.data_dir = non_empty_path(value),
                "cache_dir" => cfg.cache_dir = non_empty_path(value),
                "dlss_dir" => cfg.dlss_dir = non_empty_path(value),
                "streamline_dir" => cfg.streamline_dir = non_empty_path(value),
                "fsr_dir" => cfg.fsr_dir = non_empty_path(value),
                "dlss_nr_dir" => cfg.dlss_nr_dir = non_empty_path(value),
                _ => {}
            }
        }
        cfg
    }

    pub fn to_ini(&self) -> String {
        let fmt_path = |p: &Option<PathBuf>| -> String {
            p.as_ref().map(|v| v.display().to_string()).unwrap_or_default()
        };
        let mut out = format!(
            "; DelusionFix unified configuration (importable / exportable)\n\
             [launcher]\n\
             language = {}\n\
             theme = {}\n\
             close_on_launch = {}\n\
             \n\
             [options]\n\
             console_mode = {}\n\
             resolution = {}\n\
             frame_rate = {}\n\
             stream_budget = {}\n\
             warm = {}\n\
             licenses = {}\n\
             \n\
             [tuning]\n\
             frame_generator = {}\n\
             low_vram = {}\n\
             record_side = {}\n\
             even_pacing = {}\n\
             reflex_limit = {}\n\
             audio_lock = {}\n\
             preload_threads = {}\n\
             pipeline_wait_ms = {}\n\
             d3d12_adapter = {}\n\
             \n\
             [paths]\n\
             game_dir = {}\n\
             data_dir = {}\n\
             cache_dir = {}\n\
             dlss_dir = {}\n\
             streamline_dir = {}\n\
             fsr_dir = {}\n\
             dlss_nr_dir = {}\n",
            self.language,
            self.theme.as_str(),
            if self.close_on_launch { "true" } else { "false" },
            self.console_mode.as_str(),
            self.resolution,
            self.frame_rate,
            self.stream_budget.as_str(),
            self.warm.as_str(),
            self.licenses,
            self.frame_generator.as_str(),
            self.low_vram.as_str(),
            self.record_side.as_str(),
            self.even_pacing.as_str(),
            self.reflex_limit.as_str(),
            self.audio_lock.as_str(),
            self.preload_threads,
            self.pipeline_wait_ms,
            self.d3d12_adapter,
            fmt_path(&self.game_dir),
            fmt_path(&self.data_dir),
            fmt_path(&self.cache_dir),
            fmt_path(&self.dlss_dir),
            fmt_path(&self.streamline_dir),
            fmt_path(&self.fsr_dir),
            fmt_path(&self.dlss_nr_dir),
        );
        if !self.env_overrides.is_empty() {
            out.push_str("\n[env]\n");
            for (k, v) in &self.env_overrides {
                let trimmed = v.trim();
                if !trimmed.is_empty() && crate::options::is_allowed_env_key(k) {
                    out.push_str(&format!("{k} = {trimmed}\n"));
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptionalSdkStatus {
    Unconfigured,
    AutoDetected(PathBuf),
    Ready(PathBuf),
    Invalid,
}

impl OptionalSdkStatus {
    pub fn resolved_path(&self) -> Option<&Path> {
        match self {
            Self::AutoDetected(p) | Self::Ready(p) => Some(p.as_path()),
            Self::Unconfigured | Self::Invalid => None,
        }
    }
}

pub fn resolve_dlss_dir(configured: Option<&Path>, runtime_dir: Option<&Path>) -> OptionalSdkStatus {
    const DLL: &str = "nvngx_dlss.dll";
    if let Some(dir) = configured {
        return find_dll_folder(dir, &[".", r"bin\x64"], DLL)
            .map(OptionalSdkStatus::Ready)
            .unwrap_or(OptionalSdkStatus::Invalid);
    }
    if let Some(rt) = runtime_dir {
        for sub in ["dlss", "streamline", r"streamline\bin\x64"] {
            if let Some(found) = find_dll_folder(&rt.join(sub), &[".", r"bin\x64"], DLL) {
                return OptionalSdkStatus::AutoDetected(found);
            }
        }
    }
    OptionalSdkStatus::Unconfigured
}

pub fn resolve_streamline_dir(
    configured: Option<&Path>,
    runtime_dir: Option<&Path>,
) -> OptionalSdkStatus {
    const DLL: &str = "sl.interposer.dll";
    if let Some(dir) = configured {
        return find_dll_folder(dir, &[".", r"bin\x64"], DLL)
            .map(OptionalSdkStatus::Ready)
            .unwrap_or(OptionalSdkStatus::Invalid);
    }
    if let Some(rt) = runtime_dir {
        for sub in ["streamline", r"streamline\bin\x64", "dlss"] {
            if let Some(found) = find_dll_folder(&rt.join(sub), &[".", r"bin\x64"], DLL) {
                return OptionalSdkStatus::AutoDetected(found);
            }
        }
    }
    OptionalSdkStatus::Unconfigured
}

pub fn resolve_fsr_dir(configured: Option<&Path>, runtime_dir: Option<&Path>) -> OptionalSdkStatus {
    const DLL: &str = "amd_fidelityfx_loader_dx12.dll";
    if let Some(dir) = configured {
        return find_dll_folder(dir, &[".", r"bin\x64", "bin"], DLL)
            .map(OptionalSdkStatus::Ready)
            .unwrap_or(OptionalSdkStatus::Invalid);
    }
    if let Some(rt) = runtime_dir {
        for sub in ["fsr", "fidelityfx"] {
            if let Some(found) = find_dll_folder(&rt.join(sub), &[".", r"bin\x64", "bin"], DLL) {
                return OptionalSdkStatus::AutoDetected(found);
            }
        }
    }
    OptionalSdkStatus::Unconfigured
}

pub fn resolve_dlss_nr_dir(
    configured: Option<&Path>,
    runtime_dir: Option<&Path>,
    fallback_dlss_or_sl: Option<&Path>,
) -> OptionalSdkStatus {
    const DLL: &str = "nvngx_dlssnr.dll";
    if let Some(dir) = configured {
        return find_dll_folder(dir, &[".", r"bin\x64"], DLL)
            .map(OptionalSdkStatus::Ready)
            .unwrap_or(OptionalSdkStatus::Invalid);
    }
    if let Some(fb) = fallback_dlss_or_sl
        && let Some(found) = find_dll_folder(fb, &[".", r"bin\x64"], DLL)
    {
        return OptionalSdkStatus::AutoDetected(found);
    }
    if let Some(rt) = runtime_dir {
        for sub in ["dlssnr", "dlss", "streamline"] {
            if let Some(found) = find_dll_folder(&rt.join(sub), &[".", r"bin\x64"], DLL) {
                return OptionalSdkStatus::AutoDetected(found);
            }
        }
    }
    OptionalSdkStatus::Unconfigured
}

fn find_dll_folder(base: &Path, subdirs: &[&str], dll: &str) -> Option<PathBuf> {
    for sub in subdirs {
        let candidate = if *sub == "." {
            base.to_path_buf()
        } else {
            base.join(sub)
        };
        if candidate.join(dll).is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn default_app_root() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_CACHE_HOME"))
        .map(|base| PathBuf::from(base).join("larp"))
}

fn is_dir_writable(dir: &Path) -> bool {
    std::fs::metadata(dir)
        .map(|m| !m.permissions().readonly())
        .unwrap_or(false)
}

fn non_empty_path(s: &str) -> Option<PathBuf> {
    let t = s.trim();
    (!t.is_empty()).then(|| PathBuf::from(t))
}

fn non_empty_env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("larp_launcher_test_{name}_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn ini_roundtrip_preserves_all_df_fields() {
        let cfg = LauncherConfig {
            language: "zh-CN".to_owned(),
            theme: ThemeMode::Light,
            close_on_launch: true,
            console_mode: ConsoleSelection::SeriesX,
            resolution: "2560x1440".to_owned(),
            frame_rate: "60".to_owned(),
            stream_budget: BudgetSelection::Mb(3000),
            warm: WarmMode::Used,
            licenses: "vcp, ultimate".to_owned(),
            frame_generator: FrameGenBackend::Skodar,
            low_vram: TriState::Off,
            record_side: TriState::On,
            even_pacing: TriState::On,
            reflex_limit: TriState::Off,
            audio_lock: TriState::On,
            preload_threads: "16".to_owned(),
            pipeline_wait_ms: "4".to_owned(),
            d3d12_adapter: "RTX 5070".to_owned(),
            game_dir: Some(PathBuf::from(r"D:\Titles\SampleGDK")),
            data_dir: Some(PathBuf::from(r"D:\Saves")),
            cache_dir: Some(PathBuf::from(r"D:\Cache")),
            dlss_dir: Some(PathBuf::from(r"D:\SDK\Streamline")),
            streamline_dir: Some(PathBuf::from(r"D:\SDK\Streamline")),
            fsr_dir: None,
            dlss_nr_dir: Some(PathBuf::from(r"D:\SDK\DLSS5")),
            env_overrides: BTreeMap::from([
                ("LARP_KEPT_MIPS_MB".to_owned(), "512".to_owned()),
                ("LARP_SKIP_INTRO".to_owned(), "1".to_owned()),
            ]),
        };
        let ini = cfg.to_ini();
        let parsed = LauncherConfig::from_ini(&ini);
        assert_eq!(parsed, cfg);
    }

    #[test]
    fn legacy_options_ini_migrates_cleanly() {
        let dir = temp_dir("legacy_options");
        std::fs::write(
            dir.join("options.ini"),
            "game_dir = D:\\Games\\Title\nframe_rate = 120\nresolution = 1920x1080\nstream_budget = 2500\nlicenses = vcp\nwarm = used\n",
        )
        .unwrap();
        let loc = LauncherConfig::locate(&dir);
        assert!(loc.portable);
        let cfg = LauncherConfig::load_or_default(&loc);
        assert_eq!(cfg.game_dir, Some(PathBuf::from(r"D:\Games\Title")));
        assert_eq!(cfg.frame_rate, "120");
        assert_eq!(cfg.resolution, "1920x1080");
        assert_eq!(cfg.stream_budget, BudgetSelection::Mb(2500));
        assert_eq!(cfg.licenses, "vcp");
        assert_eq!(cfg.warm, WarmMode::Used);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dlss_and_streamline_resolvers_find_bin_x64() {
        let dir = temp_dir("streamline");
        let bin = dir.join("bin").join("x64");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("nvngx_dlss.dll"), b"MZ").unwrap();
        std::fs::write(bin.join("sl.interposer.dll"), b"MZ").unwrap();
        std::fs::write(bin.join("nvngx_dlssnr.dll"), b"MZ").unwrap();

        assert_eq!(resolve_dlss_dir(Some(&dir), None), OptionalSdkStatus::Ready(bin.clone()));
        assert_eq!(resolve_streamline_dir(Some(&dir), None), OptionalSdkStatus::Ready(bin.clone()));
        assert_eq!(resolve_dlss_nr_dir(Some(&dir), None, None), OptionalSdkStatus::Ready(bin));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
