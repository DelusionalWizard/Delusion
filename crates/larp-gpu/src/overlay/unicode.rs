use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::core::w;

pub(super) struct Line<'a> {
    pub left: u32,
    pub right: u32,
    pub top: u32,
    pub bottom: u32,
    pub size: u32,
    pub text: &'a str,
    pub color: [u8; 3],
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    data: *mut c_void,
}

impl Surface {
    fn new(width: u32, height: u32) -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: i32::try_from(width).ok()?,
                biHeight: -i32::try_from(height).ok()?,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        // GDI owns the offscreen DC and top-down BGRA bitmap until drop.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut data = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
            if bitmap.is_null() || data.is_null() {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
                return None;
            }
            let previous = SelectObject(dc, bitmap);
            if previous.is_null() {
                DeleteObject(bitmap);
                DeleteDC(dc);
                return None;
            }
            Some(Self {
                dc,
                bitmap,
                previous,
                data,
            })
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

fn family(text: &str) -> u8 {
    if text.chars().any(|c| ('\u{0900}'..='\u{097f}').contains(&c)) {
        1
    } else if text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c)) {
        2
    } else {
        0
    }
}

pub(super) fn draw(width: u32, height: u32, rgb: &mut [[u8; 3]], lines: &[Line<'_>]) -> bool {
    let Some(surface) = Surface::new(width, height) else {
        return false;
    };
    let mut fonts = Vec::<((u8, u32), HFONT)>::new();
    unsafe {
        let dib = std::slice::from_raw_parts_mut(surface.data.cast::<[u8; 4]>(), rgb.len());
        for (out, &[r, g, b]) in dib.iter_mut().zip(rgb.iter()) {
            *out = [b, g, r, 0];
        }
        SetBkMode(surface.dc, TRANSPARENT as i32);
        for line in lines {
            if line.left >= line.right || line.top >= line.bottom || line.text.is_empty() {
                continue;
            }
            let kind = family(line.text);
            let key = (kind, line.size);
            let font = fonts
                .iter()
                .find_map(|&(k, f)| (k == key).then_some(f))
                .unwrap_or_else(|| {
                    let face = match kind {
                        1 => w!("Nirmala UI"),
                        2 => w!("Microsoft YaHei UI"),
                        _ => w!("Segoe UI"),
                    };
                    let font = CreateFontW(
                        -(line.size as i32),
                        0,
                        0,
                        0,
                        FW_NORMAL as i32,
                        0,
                        0,
                        0,
                        u32::from(DEFAULT_CHARSET),
                        0,
                        0,
                        u32::from(ANTIALIASED_QUALITY),
                        0,
                        face,
                    );
                    fonts.push((key, font));
                    font
                });
            let previous = if font.is_null() {
                null_mut()
            } else {
                SelectObject(surface.dc, font)
            };
            let [r, g, b] = line.color;
            SetTextColor(surface.dc, u32::from_le_bytes([r, g, b, 0]));
            let text: Vec<u16> = line.text.encode_utf16().collect();
            let mut rect = RECT {
                left: line.left as i32,
                top: line.top as i32,
                right: line.right as i32,
                bottom: line.bottom as i32,
            };
            DrawTextW(
                surface.dc,
                text.as_ptr(),
                text.len() as i32,
                &mut rect,
                DT_NOPREFIX | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
            );
            if !previous.is_null() {
                SelectObject(surface.dc, previous);
            }
        }
        // Flush the commands before reading the DIB from the CPU.
        GdiFlush();
        for (_, font) in fonts {
            if !font.is_null() {
                DeleteObject(font);
            }
        }
        for (out, &[b, g, r, _]) in rgb.iter_mut().zip(dib.iter()) {
            *out = [r, g, b];
        }
    }
    true
}

#[cfg(test)]
#[test]
fn draws_hindi_chinese_and_cyrillic_offscreen() {
    for text in ["नियंत्रण", "设置", "Настройки"] {
        let mut pixels = vec![[0, 0, 0]; 200 * 42];
        assert!(draw(
            200,
            42,
            &mut pixels,
            &[Line {
                left: 1,
                right: 190,
                top: 1,
                bottom: 41,
                size: 20,
                text,
                color: [255; 3]
            }]
        ));
        assert!(
            pixels.iter().filter(|pixel| **pixel != [0; 3]).count() > 30,
            "{text}"
        );
    }
}
