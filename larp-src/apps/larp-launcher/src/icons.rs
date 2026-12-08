//! Embedded Kubai Line-Duo UI icons (24-grid rounded two-tone strokes, rasterized at 48x48)
//! and Vice City brand emblem for `larp-launcher`.
//!
//! UI icons derived from Kubai Icons (Copyright (c) 2026 Kubai087, Kubai Icons License).
//! Launcher integration Copyright (C) 2026 Larp contributors (GPL-3.0-or-later).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use eframe::egui::{self, Color32, ColorImage, Image, TextureHandle, TextureOptions, vec2};

const ICON_DIM: usize = 48;
const BRAND_DIM: usize = 96;
pub const WINDOW_ICON_DIM: u32 = 64;

pub const APP_ICON_WINDOW_RGBA: &[u8] = include_bytes!("../assets/app_icon_64.rgba");
const APP_ICON_BRAND_RGBA: &[u8] = include_bytes!("../assets/app_icon_96.rgba");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    Overview,
    Folders,
    Diagnostics,
    Play,
    Download,
    ShieldCheck,
    AlertTriangle,
    Trash,
    Globe,
    ExternalLink,
    Archive,
    Chip,
    Close,
    DropFolder,
    Sun,
    Moon,
    Monitor,
    Sliders,
}

impl Icon {
    fn rgba_bytes(self) -> &'static [u8] {
        match self {
            Self::Overview => include_bytes!("../assets/icons/overview.rgba"),
            Self::Folders => include_bytes!("../assets/icons/folders.rgba"),
            Self::Diagnostics => include_bytes!("../assets/icons/diagnostics.rgba"),
            Self::Play => include_bytes!("../assets/icons/play.rgba"),
            Self::Download => include_bytes!("../assets/icons/download.rgba"),
            Self::ShieldCheck => include_bytes!("../assets/icons/shield_check.rgba"),
            Self::AlertTriangle => include_bytes!("../assets/icons/alert_triangle.rgba"),
            Self::Trash => include_bytes!("../assets/icons/trash.rgba"),
            Self::Globe => include_bytes!("../assets/icons/globe.rgba"),
            Self::ExternalLink => include_bytes!("../assets/icons/external_link.rgba"),
            Self::Archive => include_bytes!("../assets/icons/archive.rgba"),
            Self::Chip => include_bytes!("../assets/icons/chip.rgba"),
            Self::Close => include_bytes!("../assets/icons/close.rgba"),
            Self::DropFolder => include_bytes!("../assets/icons/drop_folder.rgba"),
            Self::Sun => include_bytes!("../assets/icons/sun.rgba"),
            Self::Moon => include_bytes!("../assets/icons/moon.rgba"),
            Self::Monitor => include_bytes!("../assets/icons/monitor.rgba"),
            Self::Sliders => include_bytes!("../assets/icons/sliders.rgba"),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Overview => "kubai_overview",
            Self::Folders => "kubai_folders",
            Self::Diagnostics => "kubai_diagnostics",
            Self::Play => "kubai_play",
            Self::Download => "kubai_download",
            Self::ShieldCheck => "kubai_shield_check",
            Self::AlertTriangle => "kubai_alert_triangle",
            Self::Trash => "kubai_trash",
            Self::Globe => "kubai_globe",
            Self::ExternalLink => "kubai_external_link",
            Self::Archive => "kubai_archive",
            Self::Chip => "kubai_chip",
            Self::Close => "kubai_close",
            Self::DropFolder => "kubai_drop_folder",
            Self::Sun => "kubai_sun",
            Self::Moon => "kubai_moon",
            Self::Monitor => "kubai_monitor",
            Self::Sliders => "kubai_sliders",
        }
    }
}

static ICON_TEXTURES: OnceLock<Mutex<HashMap<Icon, TextureHandle>>> = OnceLock::new();
static BRAND_TEXTURE: OnceLock<TextureHandle> = OnceLock::new();

fn texture_for(ctx: &egui::Context, icon: Icon) -> TextureHandle {
    let cache = ICON_TEXTURES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .entry(icon)
        .or_insert_with(|| {
            let image = ColorImage::from_rgba_unmultiplied([ICON_DIM, ICON_DIM], icon.rgba_bytes());
            ctx.load_texture(icon.key(), image, TextureOptions::LINEAR)
        })
        .clone()
}

fn brand_texture(ctx: &egui::Context) -> &TextureHandle {
    BRAND_TEXTURE.get_or_init(|| {
        let image = ColorImage::from_rgba_unmultiplied([BRAND_DIM, BRAND_DIM], APP_ICON_BRAND_RGBA);
        ctx.load_texture("df_brand_emblem", image, TextureOptions::LINEAR)
    })
}

pub fn draw(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: Color32) {
    let tex = texture_for(painter.ctx(), icon);
    painter.image(
        tex.id(),
        rect,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        color,
    );
}

pub fn widget(ui: &mut egui::Ui, icon: Icon, size: f32, color: Color32) {
    let tex = texture_for(ui.ctx(), icon);
    ui.add(
        Image::from_texture(&tex)
            .fit_to_exact_size(vec2(size, size))
            .tint(color),
    );
}

pub fn brand_widget(ui: &mut egui::Ui, size: f32) {
    let tex = brand_texture(ui.ctx());
    ui.add(Image::from_texture(tex).fit_to_exact_size(vec2(size, size)));
}
