//! Curated catalog of optional upstream `LARP_*` launch environment variables
//! that are not covered by the Home page controls or the in-game F10 menu.

use larp_core::i18n;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionCategory {
    PerfCore,
    PerfMemoryPool,
    PerfExperimental,
    DisplayHdr,
    Cutscenes,
    InputController,
    Mods,
    FrameGenCompat,
    Diagnostics,
}

impl OptionCategory {
    #[cfg(test)]
    pub const ALL: &[Self] = &[
        Self::PerfCore,
        Self::PerfMemoryPool,
        Self::PerfExperimental,
        Self::DisplayHdr,
        Self::Cutscenes,
        Self::InputController,
        Self::Mods,
        Self::FrameGenCompat,
        Self::Diagnostics,
    ];

    pub const DISPLAY_EXPERIENCE: &[Self] = &[
        Self::DisplayHdr,
        Self::Cutscenes,
        Self::InputController,
        Self::Mods,
    ];

    pub const ADVANCED_GROUPS: &[Self] = &[
        Self::PerfMemoryPool,
        Self::PerfExperimental,
        Self::FrameGenCompat,
        Self::Diagnostics,
    ];

    pub const fn i18n_key(self) -> &'static str {
        match self {
            Self::PerfCore => "launcher.opt.cat.perf_core",
            Self::PerfMemoryPool => "launcher.opt.cat.perf_pool",
            Self::PerfExperimental => "launcher.opt.cat.perf_exp",
            Self::DisplayHdr => "launcher.opt.cat.display_hdr",
            Self::Cutscenes => "launcher.opt.cat.cutscenes",
            Self::InputController => "launcher.opt.cat.input_ctrl",
            Self::Mods => "launcher.opt.cat.mods",
            Self::FrameGenCompat => "launcher.opt.cat.fg_compat",
            Self::Diagnostics => "launcher.opt.cat.diag",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum ChoiceLabel {
    Literal(&'static str),
    I18n(&'static str),
}

impl ChoiceLabel {
    pub fn resolve(self) -> &'static str {
        match self {
            Self::Literal(s) => s,
            Self::I18n(key) => i18n::text(key),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ChoiceItem {
    pub value: &'static str,
    pub label: ChoiceLabel,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub enum OptionControl {
    Choice(&'static [ChoiceItem]),
    Text { placeholder: &'static str },
    Folder,
}

#[derive(Debug, Clone, Copy)]
pub struct OptionSpec {
    pub env_key: &'static str,
    pub category: OptionCategory,
    pub label_key: &'static str,
    pub desc_key: &'static str,
    pub control: OptionControl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvKeyReject {
    InvalidFormat,
    LauncherManaged,
    F10Managed,
}

const fn c_i18n(value: &'static str, key: &'static str) -> ChoiceItem {
    ChoiceItem {
        value,
        label: ChoiceLabel::I18n(key),
    }
}

const fn c_lit(value: &'static str, label: &'static str) -> ChoiceItem {
    ChoiceItem {
        value,
        label: ChoiceLabel::Literal(label),
    }
}

const CHOICE_DEFAULT_ON: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_off"),
    c_i18n("1", "launcher.opt.val.on"),
];

const CHOICE_DEFAULT_OFF: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_on"),
    c_i18n("0", "launcher.opt.val.off"),
];

const CHOICE_KEPT_MIPS: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default"),
    c_lit("256", "256 MiB"),
    c_lit("512", "512 MiB"),
    c_lit("768", "768 MiB"),
    c_lit("1024", "1024 MiB"),
];

const CHOICE_KEEP_DRAWN: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_no_bake"),
    c_i18n("1", "launcher.opt.val.keep_drawn_all"),
    c_i18n("0", "launcher.opt.val.off"),
];

const CHOICE_STAGED_MEM_DIR: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_auto"),
    c_i18n("auto", "launcher.opt.val.auto"),
    c_i18n("1", "launcher.opt.val.staged_1"),
    c_i18n("0", "launcher.opt.val.legacy_0"),
];

const CHOICE_COPY_SLABS: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_on"),
    c_i18n("1", "launcher.opt.val.on"),
    c_i18n("0", "launcher.opt.val.off"),
    c_i18n("report", "launcher.opt.val.report"),
    c_i18n("verify", "launcher.opt.val.verify"),
];

const CHOICE_AHEAD_DEFAULT_ON: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_on"),
    c_i18n("1", "launcher.opt.val.on"),
    c_i18n("0", "launcher.opt.val.off"),
    c_i18n("report", "launcher.opt.val.report"),
];

const CHOICE_AHEAD_DEFAULT_OFF: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_off"),
    c_i18n("1", "launcher.opt.val.on"),
    c_i18n("0", "launcher.opt.val.off"),
    c_i18n("report", "launcher.opt.val.report"),
];

const CHOICE_VIEW_SHAPES: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_off"),
    c_i18n("1", "launcher.opt.val.on"),
    c_i18n("report", "launcher.opt.val.report"),
];

const CHOICE_DEFAULT_OFF_TOGGLE: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_off"),
    c_i18n("1", "launcher.opt.val.on"),
    c_i18n("0", "launcher.opt.val.off"),
];

const CHOICE_DROP_GRACE_MS: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_2500ms"),
    c_lit("0", "0 ms"),
    c_lit("1000", "1000 ms"),
    c_lit("2500", "2500 ms"),
    c_lit("5000", "5000 ms"),
];

const CHOICE_DSTORAGE_WORKERS: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_auto"),
    c_lit("4", "4"),
    c_lit("8", "8"),
    c_lit("12", "12"),
    c_lit("16", "16"),
];

const CHOICE_DSTORAGE_STAGING: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default"),
    c_lit("64", "64 MiB"),
    c_lit("128", "128 MiB"),
    c_lit("256", "256 MiB"),
];

const CHOICE_OWNERLESS_VIEWS: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_1048576"),
    c_lit("524288", "524,288"),
    c_lit("262144", "262,144"),
    c_i18n("0", "launcher.opt.val.unlimited_0"),
];

const CHOICE_HDR: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_off"),
    c_i18n("1", "launcher.opt.val.hdr_on"),
];

const CHOICE_HDR_MAX_NITS: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_edid"),
    c_lit("400", "400 nits"),
    c_lit("600", "600 nits"),
    c_lit("1000", "1000 nits"),
    c_lit("1400", "1400 nits"),
];

const CHOICE_HDR_PAPER_WHITE: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default"),
    c_lit("100", "100 nits"),
    c_lit("150", "150 nits"),
    c_lit("200", "200 nits"),
    c_lit("250", "250 nits"),
    c_lit("300", "300 nits"),
];

const CHOICE_DARK_TITLE: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_auto"),
    c_i18n("1", "launcher.opt.val.dark_1"),
    c_i18n("0", "launcher.opt.val.light_0"),
];

const CHOICE_SKIP_BINK: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_off"),
    c_i18n("1", "launcher.opt.val.once_1"),
    c_i18n("all", "launcher.opt.val.all_loops"),
];

const CHOICE_SL_BUFFERS: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default"),
    c_lit("2", "2"),
    c_lit("3", "3"),
    c_lit("4", "4"),
    c_lit("6", "6"),
    c_lit("8", "8"),
];

const CHOICE_MOUSE_CAMERA: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_direct"),
    c_i18n("stick", "launcher.opt.val.stick"),
];

const CHOICE_NO_MODS: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_off"),
    c_i18n("1", "launcher.opt.val.skip_mods"),
];

const CHOICE_PRELOAD: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_off"),
    c_i18n("1", "launcher.opt.val.preload"),
];

const CHOICE_DISABLE_0: &[ChoiceItem] = &[
    c_i18n("", "launcher.opt.val.default_on"),
    c_i18n("0", "launcher.opt.val.disable_0"),
];

/// Variables managed directly by dedicated launcher controls.
pub const RESERVED_ENV_KEYS: &[&str] = &[
    "LARP_GAME_DIR",
    "LARP_DATA_DIR",
    "LARP_CACHE_DIR",
    "LARP_SHADER_REPLACE",
    "LARP_DLSS_PATH",
    "LARP_STREAMLINE_DIR",
    "LARP_SKODAR_PATH",
    "LARP_FSR_PATH",
    "LARP_DLSS_NR_PATH",
    "LARP_LANGUAGE",
    "LARP_WARM",
    "LARP_OWNED",
    "LARP_MNK_BINDINGS",
    "LARP_LOW_VRAM",
    "LARP_RECORD_SIDE",
    "LARP_EVEN_PACING",
    "LARP_REFLEX_LIMIT",
    "LARP_AUDIO_LOCK",
    "LARP_PRELOAD_THREADS",
    "LARP_PIPELINE_WAIT_MS",
    "LARP_D3D12_ADAPTER",
];

/// Variables adjustable in the in-game F10 menu.
pub const F10_CONTROLLED_ENV_KEYS: &[&str] = &[
    "LARP_RESOLUTION",
    "LARP_NATIVE_OUTPUT",
    "LARP_NATIVE_SIZE",
    "LARP_FRAME_RATE",
    "LARP_UPSCALER",
    "LARP_UPSCALER_SCALE",
    "LARP_SHARPENING",
    "LARP_HUD_PLACEMENT",
    "LARP_HUD_SCALE",
    "LARP_EXPOSURE",
    "LARP_FRAME_GENERATION",
    "LARP_FRAME_GENERATOR",
    "LARP_REFLEX",
    "LARP_TEXTURE_DETAIL",
    "LARP_CVV",
    "LARP_FIRST_PERSON",
    "LARP_DISPLAY_MODE",
    "LARP_STRETCH",
    "LARP_MFG_UNLOCKER",
    "LARP_PERF_OVERLAY",
    "LARP_NO_ADVISOR",
    "LARP_PROMPTS",
    "LARP_DS_TRIGGERS",
    "LARP_CONTROLS",
    "LARP_MOUSE_SENS",
    "LARP_MOUSE_INVERT_Y",
    "LARP_WHEEL_SCROLL_INVERT",
    "LARP_VEHICLE_AUTO_CENTER",
    "LARP_KEYBOARD_DRIVING",
    "LARP_FG_BACKEND",
    "LARP_PANEL_CORNER",
    "LARP_PANEL_OPACITY",
    "LARP_PANEL_SMALL_DETAIL",
    "LARP_PANEL_SCALE",
    "LARP_PANEL_COLOR",
];

pub fn is_reserved_env_key(key: &str) -> bool {
    RESERVED_ENV_KEYS
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(key))
}

pub fn is_f10_controlled_env_key(key: &str) -> bool {
    F10_CONTROLLED_ENV_KEYS
        .iter()
        .any(|f10| f10.eq_ignore_ascii_case(key))
}

pub fn validate_env_key(key: &str) -> Result<(), EnvKeyReject> {
    if !(key.starts_with("LARP_")
        && key.len() > 5
        && key
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
    {
        return Err(EnvKeyReject::InvalidFormat);
    }
    if is_reserved_env_key(key) {
        return Err(EnvKeyReject::LauncherManaged);
    }
    if is_f10_controlled_env_key(key) {
        return Err(EnvKeyReject::F10Managed);
    }
    Ok(())
}

pub fn is_allowed_env_key(key: &str) -> bool {
    validate_env_key(key).is_ok()
}

pub fn is_known_option(key: &str) -> bool {
    OPTIONS.iter().any(|opt| opt.env_key == key)
}

pub fn find_option(key: &str) -> Option<&'static OptionSpec> {
    OPTIONS.iter().find(|opt| opt.env_key == key)
}

pub const OPTIONS: &[OptionSpec] = &[
    OptionSpec {
        env_key: "LARP_KEPT_MIPS_MB",
        category: OptionCategory::PerfMemoryPool,
        label_key: "launcher.opt.item.kept_mips_mb.label",
        desc_key: "launcher.opt.item.kept_mips_mb.desc",
        control: OptionControl::Choice(CHOICE_KEPT_MIPS),
    },
    OptionSpec {
        env_key: "LARP_REFLEX_SLEEP",
        category: OptionCategory::PerfExperimental,
        label_key: "launcher.opt.item.reflex_sleep.label",
        desc_key: "launcher.opt.item.reflex_sleep.desc",
        control: OptionControl::Choice(CHOICE_DEFAULT_OFF),
    },
    OptionSpec {
        env_key: "LARP_DSTORAGE_WORKERS",
        category: OptionCategory::PerfMemoryPool,
        label_key: "launcher.opt.item.dstorage_workers.label",
        desc_key: "launcher.opt.item.dstorage_workers.desc",
        control: OptionControl::Choice(CHOICE_DSTORAGE_WORKERS),
    },
    OptionSpec {
        env_key: "LARP_DSTORAGE_STAGING_MB",
        category: OptionCategory::PerfMemoryPool,
        label_key: "launcher.opt.item.dstorage_staging_mb.label",
        desc_key: "launcher.opt.item.dstorage_staging_mb.desc",
        control: OptionControl::Choice(CHOICE_DSTORAGE_STAGING),
    },
    OptionSpec {
        env_key: "LARP_OWNERLESS_VIEWS",
        category: OptionCategory::PerfExperimental,
        label_key: "launcher.opt.item.ownerless_views.label",
        desc_key: "launcher.opt.item.ownerless_views.desc",
        control: OptionControl::Choice(CHOICE_OWNERLESS_VIEWS),
    },
    OptionSpec {
        env_key: "LARP_KEEP_DRAWN",
        category: OptionCategory::PerfMemoryPool,
        label_key: "launcher.opt.item.keep_drawn.label",
        desc_key: "launcher.opt.item.keep_drawn.desc",
        control: OptionControl::Choice(CHOICE_KEEP_DRAWN),
    },
    OptionSpec {
        env_key: "LARP_STAGED_MEMORY_DIRECTORY",
        category: OptionCategory::PerfMemoryPool,
        label_key: "launcher.opt.item.staged_memory_directory.label",
        desc_key: "launcher.opt.item.staged_memory_directory.desc",
        control: OptionControl::Choice(CHOICE_STAGED_MEM_DIR),
    },
    OptionSpec {
        env_key: "LARP_COPY_SLABS",
        category: OptionCategory::PerfMemoryPool,
        label_key: "launcher.opt.item.copy_slabs.label",
        desc_key: "launcher.opt.item.copy_slabs.desc",
        control: OptionControl::Choice(CHOICE_COPY_SLABS),
    },
    OptionSpec {
        env_key: "LARP_HEAP_AHEAD",
        category: OptionCategory::PerfMemoryPool,
        label_key: "launcher.opt.item.heap_ahead.label",
        desc_key: "launcher.opt.item.heap_ahead.desc",
        control: OptionControl::Choice(CHOICE_AHEAD_DEFAULT_ON),
    },
    OptionSpec {
        env_key: "LARP_BUFFER_AHEAD",
        category: OptionCategory::PerfMemoryPool,
        label_key: "launcher.opt.item.buffer_ahead.label",
        desc_key: "launcher.opt.item.buffer_ahead.desc",
        control: OptionControl::Choice(CHOICE_AHEAD_DEFAULT_ON),
    },
    OptionSpec {
        env_key: "LARP_VIEW_SHAPES",
        category: OptionCategory::PerfExperimental,
        label_key: "launcher.opt.item.view_shapes.label",
        desc_key: "launcher.opt.item.view_shapes.desc",
        control: OptionControl::Choice(CHOICE_VIEW_SHAPES),
    },
    OptionSpec {
        env_key: "LARP_SCOPED_COPY_BARRIER",
        category: OptionCategory::PerfExperimental,
        label_key: "launcher.opt.item.scoped_copy_barrier.label",
        desc_key: "launcher.opt.item.scoped_copy_barrier.desc",
        control: OptionControl::Choice(CHOICE_DEFAULT_OFF_TOGGLE),
    },
    OptionSpec {
        env_key: "LARP_SEND_AS_PREPARED",
        category: OptionCategory::PerfExperimental,
        label_key: "launcher.opt.item.send_as_prepared.label",
        desc_key: "launcher.opt.item.send_as_prepared.desc",
        control: OptionControl::Choice(CHOICE_AHEAD_DEFAULT_OFF),
    },
    OptionSpec {
        env_key: "LARP_PIPELINE_DROP_GRACE_MS",
        category: OptionCategory::PerfCore,
        label_key: "launcher.opt.item.pipeline_drop_grace_ms.label",
        desc_key: "launcher.opt.item.pipeline_drop_grace_ms.desc",
        control: OptionControl::Choice(CHOICE_DROP_GRACE_MS),
    },
    OptionSpec {
        env_key: "LARP_DRIVER_CACHE_TRIM",
        category: OptionCategory::PerfExperimental,
        label_key: "launcher.opt.item.driver_cache_trim.label",
        desc_key: "launcher.opt.item.driver_cache_trim.desc",
        control: OptionControl::Choice(CHOICE_DISABLE_0),
    },
    OptionSpec {
        env_key: "LARP_HDR",
        category: OptionCategory::DisplayHdr,
        label_key: "launcher.opt.item.hdr.label",
        desc_key: "launcher.opt.item.hdr.desc",
        control: OptionControl::Choice(CHOICE_HDR),
    },
    OptionSpec {
        env_key: "LARP_HDR_MAX_NITS",
        category: OptionCategory::DisplayHdr,
        label_key: "launcher.opt.item.hdr_max_nits.label",
        desc_key: "launcher.opt.item.hdr_max_nits.desc",
        control: OptionControl::Choice(CHOICE_HDR_MAX_NITS),
    },
    OptionSpec {
        env_key: "LARP_HDR_PAPER_WHITE",
        category: OptionCategory::DisplayHdr,
        label_key: "launcher.opt.item.hdr_paper_white.label",
        desc_key: "launcher.opt.item.hdr_paper_white.desc",
        control: OptionControl::Choice(CHOICE_HDR_PAPER_WHITE),
    },
    OptionSpec {
        env_key: "LARP_DARK_TITLE",
        category: OptionCategory::DisplayHdr,
        label_key: "launcher.opt.item.dark_title.label",
        desc_key: "launcher.opt.item.dark_title.desc",
        control: OptionControl::Choice(CHOICE_DARK_TITLE),
    },
    OptionSpec {
        env_key: "LARP_SKIP_INTRO",
        category: OptionCategory::Cutscenes,
        label_key: "launcher.opt.item.skip_intro.label",
        desc_key: "launcher.opt.item.skip_intro.desc",
        control: OptionControl::Choice(CHOICE_DEFAULT_ON),
    },
    OptionSpec {
        env_key: "LARP_SKIP_BINK",
        category: OptionCategory::Cutscenes,
        label_key: "launcher.opt.item.skip_bink.label",
        desc_key: "launcher.opt.item.skip_bink.desc",
        control: OptionControl::Choice(CHOICE_SKIP_BINK),
    },
    OptionSpec {
        env_key: "LARP_FG_HUDLESS",
        category: OptionCategory::FrameGenCompat,
        label_key: "launcher.opt.item.fg_hudless.label",
        desc_key: "launcher.opt.item.fg_hudless.desc",
        control: OptionControl::Choice(CHOICE_DEFAULT_OFF),
    },
    OptionSpec {
        env_key: "LARP_FG_PACE_MADE",
        category: OptionCategory::FrameGenCompat,
        label_key: "launcher.opt.item.fg_pace_made.label",
        desc_key: "launcher.opt.item.fg_pace_made.desc",
        control: OptionControl::Choice(CHOICE_DEFAULT_OFF),
    },
    OptionSpec {
        env_key: "LARP_SL_BUFFERS",
        category: OptionCategory::FrameGenCompat,
        label_key: "launcher.opt.item.sl_buffers.label",
        desc_key: "launcher.opt.item.sl_buffers.desc",
        control: OptionControl::Choice(CHOICE_SL_BUFFERS),
    },
    OptionSpec {
        env_key: "LARP_MOUSE_CAMERA",
        category: OptionCategory::InputController,
        label_key: "launcher.opt.item.mouse_camera.label",
        desc_key: "launcher.opt.item.mouse_camera.desc",
        control: OptionControl::Choice(CHOICE_MOUSE_CAMERA),
    },
    OptionSpec {
        env_key: "LARP_MOUSE_CAMERA_SENS",
        category: OptionCategory::InputController,
        label_key: "launcher.opt.item.mouse_camera_sens.label",
        desc_key: "launcher.opt.item.mouse_camera_sens.desc",
        control: OptionControl::Text {
            placeholder: "0.0015",
        },
    },
    OptionSpec {
        env_key: "LARP_MAP_MOUSE",
        category: OptionCategory::InputController,
        label_key: "launcher.opt.item.map_mouse.label",
        desc_key: "launcher.opt.item.map_mouse.desc",
        control: OptionControl::Choice(CHOICE_DEFAULT_OFF),
    },
    OptionSpec {
        env_key: "LARP_DS_LIGHTBAR",
        category: OptionCategory::InputController,
        label_key: "launcher.opt.item.ds_lightbar.label",
        desc_key: "launcher.opt.item.ds_lightbar.desc",
        control: OptionControl::Text {
            placeholder: "RRGGBB / off",
        },
    },
    OptionSpec {
        env_key: "LARP_NO_MODS",
        category: OptionCategory::Mods,
        label_key: "launcher.opt.item.no_mods.label",
        desc_key: "launcher.opt.item.no_mods.desc",
        control: OptionControl::Choice(CHOICE_NO_MODS),
    },
    OptionSpec {
        env_key: "LARP_TRAINER",
        category: OptionCategory::Mods,
        label_key: "launcher.opt.item.trainer.label",
        desc_key: "launcher.opt.item.trainer.desc",
        control: OptionControl::Choice(CHOICE_DEFAULT_ON),
    },
    OptionSpec {
        env_key: "LARP_HOST_NAME",
        category: OptionCategory::FrameGenCompat,
        label_key: "launcher.opt.item.host_name.label",
        desc_key: "launcher.opt.item.host_name.desc",
        control: OptionControl::Text {
            placeholder: "host.exe",
        },
    },
    OptionSpec {
        env_key: "LARP_PRELOAD",
        category: OptionCategory::PerfExperimental,
        label_key: "launcher.opt.item.preload.label",
        desc_key: "launcher.opt.item.preload.desc",
        control: OptionControl::Choice(CHOICE_PRELOAD),
    },
    OptionSpec {
        env_key: "LARP_D3D12_DRED",
        category: OptionCategory::Diagnostics,
        label_key: "launcher.opt.item.d3d12_dred.label",
        desc_key: "launcher.opt.item.d3d12_dred.desc",
        control: OptionControl::Choice(CHOICE_DEFAULT_ON),
    },
    OptionSpec {
        env_key: "LARP_STACKS_AT_KILL",
        category: OptionCategory::Diagnostics,
        label_key: "launcher.opt.item.stacks_at_kill.label",
        desc_key: "launcher.opt.item.stacks_at_kill.desc",
        control: OptionControl::Choice(CHOICE_DEFAULT_ON),
    },
    OptionSpec {
        env_key: "LARP_TITLE_WATCHDOG",
        category: OptionCategory::Diagnostics,
        label_key: "launcher.opt.item.title_watchdog.label",
        desc_key: "launcher.opt.item.title_watchdog.desc",
        control: OptionControl::Choice(CHOICE_DISABLE_0),
    },
    OptionSpec {
        env_key: "LARP_DLSS_LOG",
        category: OptionCategory::Diagnostics,
        label_key: "launcher.opt.item.dlss_log.label",
        desc_key: "launcher.opt.item.dlss_log.desc",
        control: OptionControl::Choice(CHOICE_DEFAULT_ON),
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_options_have_unique_valid_keys_and_translations() {
        let mut seen = HashSet::new();
        for cat in OptionCategory::ALL {
            let k = cat.i18n_key();
            assert_ne!(i18n::text(k), k, "missing category translation for {k}");
        }
        for opt in OPTIONS {
            assert_eq!(validate_env_key(opt.env_key), Ok(()));
            assert!(seen.insert(opt.env_key));
            assert_ne!(i18n::text(opt.label_key), opt.label_key);
            assert_ne!(i18n::text(opt.desc_key), opt.desc_key);
            if let OptionControl::Choice(items) = opt.control {
                assert!(!items.is_empty());
                for item in items {
                    if let ChoiceLabel::I18n(k) = item.label {
                        assert_ne!(i18n::text(k), k, "missing choice translation for {k}");
                    }
                }
            }
        }
    }
}
