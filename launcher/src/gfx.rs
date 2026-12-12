//! Drawing: Direct2D shapes and DirectWrite text, in device-independent
//! pixels (the render target takes the window's DPI).

use std::collections::HashMap;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{HSTRING, Result};
use windows_numerics::Vector2;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, p: (f32, f32)) -> bool {
        p.0 >= self.x && p.0 < self.x + self.w && p.1 >= self.y && p.1 < self.y + self.h
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color(pub u32, pub f32);

impl Color {
    fn d2d(self) -> D2D1_COLOR_F {
        let c = self.0;
        D2D1_COLOR_F { r: ((c >> 16) & 0xff) as f32 / 255.0, g: ((c >> 8) & 0xff) as f32 / 255.0, b: (c & 0xff) as f32 / 255.0, a: self.1 }
    }
    pub const fn a(self, alpha: f32) -> Color {
        Color(self.0, alpha)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[allow(dead_code)]
pub enum Weight {
    Light,
    Regular,
    Semi,
    Bold,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[allow(dead_code)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Gfx {
    factory: ID2D1Factory,
    dw: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    formats: HashMap<(u32, Weight, Align), IDWriteTextFormat>,
    family: HSTRING,
    locale: crate::i18n::Locale,
}

impl Gfx {
    pub fn new() -> Result<Gfx> {
        // SAFETY: plain factory creation.
        let factory = unsafe { D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        // SAFETY: as above.
        let dw: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        // Windows 11's UI font; DirectWrite falls back to Segoe UI where it is absent.
        let family = if font_present(&dw, "Segoe UI Variable Text") { "Segoe UI Variable Text" } else { "Segoe UI" };
        Ok(Gfx { factory, dw, rt: None, brush: None, formats: HashMap::new(), family: HSTRING::from(family), locale: crate::i18n::Locale::default() })
    }

    pub fn set_locale(&mut self, locale: crate::i18n::Locale) {
        if self.locale.tag() != locale.tag() {
            self.locale = locale;
            self.formats.clear();
        }
    }

    /// Starts a frame at `dpi`, making the target if needed.
    pub fn begin(&mut self, hwnd: HWND, dpi: f32, bg: Color) -> Result<()> {
        let mut rc = Default::default();
        // SAFETY: our window.
        unsafe { GetClientRect(hwnd, &mut rc)? };
        let size = D2D_SIZE_U { width: (rc.right - rc.left).max(1) as u32, height: (rc.bottom - rc.top).max(1) as u32 };
        if self.rt.is_none() {
            let props = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd, pixelSize: size, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
            // SAFETY: valid properties for our window.
            let rt = unsafe { self.factory.CreateHwndRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES::default(), &props)? };
            // SAFETY: a live target.
            self.brush = Some(unsafe { rt.CreateSolidColorBrush(&bg.d2d(), None)? });
            self.rt = Some(rt);
        }
        let rt = self.rt.as_ref().unwrap();
        // SAFETY: a live target, drawn on this thread only.
        unsafe {
            let _ = rt.Resize(&size);
            rt.SetDpi(dpi, dpi);
            rt.BeginDraw();
            rt.Clear(Some(&bg.d2d()));
        }
        Ok(())
    }

    pub fn end(&mut self) {
        if let Some(rt) = &self.rt {
            // SAFETY: closes the frame begun in `begin`.
            if unsafe { rt.EndDraw(None, None) }.is_err() {
                // the device was lost: made again at the next frame
                self.rt = None;
                self.brush = None;
            }
        }
    }

    fn rt(&self) -> &ID2D1HwndRenderTarget {
        self.rt.as_ref().expect("drawing outside begin/end")
    }

    fn brush(&self, c: Color) -> &ID2D1SolidColorBrush {
        let b = self.brush.as_ref().expect("drawing outside begin/end");
        // SAFETY: our brush.
        unsafe { b.SetColor(&c.d2d()) };
        b
    }

    pub fn fill(&self, r: Rect, radius: f32, c: Color) {
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        // SAFETY: drawing on a target in a frame.
        unsafe { self.rt().FillRoundedRectangle(&rr, self.brush(c)) };
    }

    pub fn stroke(&self, r: Rect, radius: f32, c: Color, width: f32) {
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        // SAFETY: as above.
        unsafe { self.rt().DrawRoundedRectangle(&rr, self.brush(c), width, None) };
    }

    pub fn circle(&self, cx: f32, cy: f32, r: f32, c: Color) {
        let e = D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: r, radiusY: r };
        // SAFETY: as above.
        unsafe { self.rt().FillEllipse(&e, self.brush(c)) };
    }

    /// A left-to-right gradient fill (the primary button).
    pub fn gradient(&self, r: Rect, radius: f32, from: Color, to: Color) {
        let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: from.d2d() }, D2D1_GRADIENT_STOP { position: 1.0, color: to.d2d() }];
        let rt = self.rt();
        // SAFETY: plain brush creation and drawing in a frame.
        unsafe {
            let Ok(stops) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: r.x, Y: r.y },
                endPoint: Vector2 { X: r.x + r.w, Y: r.y + r.h },
            };
            let Ok(brush) = rt.CreateLinearGradientBrush(&props, None, &stops) else { return };
            let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            rt.FillRoundedRectangle(&rr, &brush);
        }
    }

    /// A soft glow fading out from its centre.
    pub fn glow(&self, cx: f32, cy: f32, rx: f32, ry: f32, c: Color) {
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: c.d2d() },
            D2D1_GRADIENT_STOP { position: 1.0, color: c.a(0.0).d2d() },
        ];
        let rt = self.rt();
        // SAFETY: as above.
        unsafe {
            let Ok(stops) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { X: cx, Y: cy },
                gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                radiusX: rx,
                radiusY: ry,
            };
            let Ok(brush) = rt.CreateRadialGradientBrush(&props, None, &stops) else { return };
            let e = D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: rx, radiusY: ry };
            rt.FillEllipse(&e, &brush);
        }
    }

    fn format(&mut self, size: f32, weight: Weight, align: Align) -> IDWriteTextFormat {
        let key = ((size * 10.0) as u32, weight, align);
        if let Some(f) = self.formats.get(&key) {
            return f.clone();
        }
        let w = match weight {
            Weight::Light => DWRITE_FONT_WEIGHT_LIGHT,
            Weight::Regular => DWRITE_FONT_WEIGHT_NORMAL,
            Weight::Semi => DWRITE_FONT_WEIGHT_SEMI_BOLD,
            Weight::Bold => DWRITE_FONT_WEIGHT_BOLD,
        };
        // SAFETY: plain format creation.
        let f = unsafe {
            let f = self
                .dw
                .CreateTextFormat(&self.family, None, w, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, &HSTRING::from(self.locale.tag()))
                .expect("a text format");
            let _ = f.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            f
        };
        self.formats.insert(key, f.clone());
        f
    }

    fn layout(&mut self, s: &str, w: f32, size: f32, weight: Weight, align: Align) -> Option<IDWriteTextLayout> {
        let f = self.format(size, weight, align);
        let text: Vec<u16> = self.locale.message(s).encode_utf16().collect();
        // SAFETY: plain layout creation.
        unsafe { self.dw.CreateTextLayout(&text, &f, w.max(1.0), 10_000.0) }.ok()
    }

    /// Draws `s` wrapped to width `w` from `(x, y)`; its height.
    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, s: &str, x: f32, y: f32, w: f32, size: f32, weight: Weight, align: Align, c: Color) -> f32 {
        let Some(l) = self.layout(s, w, size, weight, align) else { return 0.0 };
        // SAFETY: drawing a layout of ours in a frame.
        unsafe { self.rt().DrawTextLayout(Vector2 { X: x, Y: y }, &l, self.brush(c), D2D1_DRAW_TEXT_OPTIONS_NONE) };
        height(&l)
    }

    /// `s` centred vertically in `r`.
    pub fn label(&mut self, s: &str, r: Rect, size: f32, weight: Weight, align: Align, c: Color) {
        let h = self.measure(s, r.w, size, weight);
        self.text(s, r.x, r.y + (r.h - h) / 2.0 - 1.0, r.w, size, weight, align, c);
    }

    pub fn measure(&mut self, s: &str, w: f32, size: f32, weight: Weight) -> f32 {
        self.layout(s, w, size, weight, Align::Left).map_or(0.0, |l| height(&l))
    }

    /// The width `s` takes on one line.
    pub fn width(&mut self, s: &str, size: f32, weight: Weight) -> f32 {
        let Some(l) = self.layout(s, 10_000.0, size, weight, Align::Left) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: our layout.
        let _ = unsafe { l.GetMetrics(&mut m) };
        m.widthIncludingTrailingWhitespace
    }
}

fn height(l: &IDWriteTextLayout) -> f32 {
    let mut m = DWRITE_TEXT_METRICS::default();
    // SAFETY: our layout.
    let _ = unsafe { l.GetMetrics(&mut m) };
    m.height
}

fn font_present(dw: &IDWriteFactory, family: &str) -> bool {
    // SAFETY: plain queries of the system font collection.
    unsafe {
        let mut fonts = None;
        if dw.GetSystemFontCollection(&mut fonts, false).is_err() {
            return false;
        }
        let Some(fonts) = fonts else { return false };
        let (mut index, mut exists) = (0u32, windows::core::BOOL(0));
        fonts.FindFamilyName(&HSTRING::from(family), &mut index, &mut exists).is_ok() && exists.as_bool()
    }
}
