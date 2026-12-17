use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::HSTRING;

use crate::{i18n::Locale, model::timeline_frame};

const FRAME: u16 = 100;
const TURN_OFF: u16 = 101;
const CLASS_BUTTON: u16 = 0x80;
const CLASS_EDIT: u16 = 0x81;
const CLASS_STATIC: u16 = 0x82;

fn word_string(words: &mut Vec<u16>, text: &str) {
    words.extend(text.encode_utf16().chain([0]));
}

fn dword(words: &mut Vec<u16>, value: u32) {
    words.extend([value as u16, (value >> 16) as u16]);
}

fn item(words: &mut Vec<u16>, style: u32, kind: u16, id: u16, rect: [u16; 4], caption: &str) {
    if !words.len().is_multiple_of(2) {
        words.push(0);
    }
    dword(words, style | (WS_VISIBLE | WS_CHILD).0);
    dword(words, 0);
    words.extend(rect);
    words.extend([id, u16::MAX, kind]);
    word_string(words, caption);
    words.push(0); // No creation data.
}

fn template(language: Locale) -> Vec<u32> {
    let mut words = Vec::new();
    dword(
        &mut words,
        (WS_POPUP | WS_CAPTION | WS_SYSMENU).0 | (DS_CENTER | DS_MODALFRAME | DS_SETFONT) as u32,
    );
    dword(&mut words, 0);
    words.extend([5, 0, 0, 242, 87, 0, 0]); // Items, position, size, no menu or class override.
    word_string(&mut words, language.text("Worker timeline capture"));
    words.push(9);
    word_string(&mut words, "Segoe UI");
    item(
        &mut words,
        0,
        CLASS_STATIC,
        u16::MAX,
        [12, 12, 218, 22],
        language.text("Enter the frame number to capture on the next launch."),
    );
    item(
        &mut words,
        WS_TABSTOP.0 | WS_BORDER.0 | (ES_NUMBER | ES_AUTOHSCROLL) as u32,
        CLASS_EDIT,
        FRAME,
        [12, 37, 218, 14],
        "",
    );
    item(
        &mut words,
        WS_TABSTOP.0,
        CLASS_BUTTON,
        TURN_OFF,
        [12, 63, 59, 15],
        language.text("Off"),
    );
    item(
        &mut words,
        WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32,
        CLASS_BUTTON,
        IDOK.0 as u16,
        [106, 63, 59, 15],
        language.text("Save"),
    );
    item(
        &mut words,
        WS_TABSTOP.0,
        CLASS_BUTTON,
        IDCANCEL.0 as u16,
        [171, 63, 59, 15],
        language.text("Cancel"),
    );
    if !words.len().is_multiple_of(2) {
        words.push(0);
    }
    // The template and each control need DWORD alignment.
    words
        .chunks_exact(2)
        .map(|word| u32::from(word[0]) | (u32::from(word[1]) << 16))
        .collect()
}

struct Prompt<'a> {
    previous: &'a str,
    language: Locale,
    value: Option<String>,
}

pub fn show(parent: HWND, previous: &str, language: Locale) -> Option<String> {
    let template = template(language);
    let mut state = Prompt {
        previous,
        language,
        value: None,
    };
    // The synchronous modal call keeps both buffers alive for its procedure.
    unsafe {
        DialogBoxIndirectParamW(
            None,
            template.as_ptr().cast(),
            Some(parent),
            Some(dialog),
            LPARAM((&raw mut state) as isize),
        );
    }
    state.value
}

unsafe extern "system" fn dialog(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    unsafe {
        if message == WM_INITDIALOG {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, lparam.0);
            let state = &*(lparam.0 as *const Prompt<'_>);
            if state.previous != "off" {
                let _ = SetDlgItemTextW(hwnd, i32::from(FRAME), &HSTRING::from(state.previous));
                // Select all so the next number can be typed over the old one.
                SendDlgItemMessageW(hwnd, i32::from(FRAME), 0xb1, WPARAM(0), LPARAM(-1));
            }
            return 1;
        }
        if message == WM_COMMAND {
            let id = (wparam.0 & 0xffff) as u16;
            if id == IDCANCEL.0 as u16 {
                let _ = EndDialog(hwnd, 0);
                return 1;
            }
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Prompt<'_>;
            let Some(state) = state.as_mut() else {
                return 0;
            };
            if id == TURN_OFF {
                state.value = Some("off".into());
            } else if id == IDOK.0 as u16 {
                let mut input = [0u16; 21];
                let Some(edit) = GetDlgItem(Some(hwnd), i32::from(FRAME)).ok() else {
                    return 0;
                };
                let length = GetWindowTextLengthW(edit) as usize;
                let value = if length < input.len() {
                    let n = GetDlgItemTextW(hwnd, i32::from(FRAME), &mut input) as usize;
                    timeline_frame(&String::from_utf16_lossy(&input[..n]))
                } else {
                    None
                };
                let Some(value) = value else {
                    MessageBoxW(
                        Some(hwnd),
                        &HSTRING::from(
                            state
                                .language
                                .text("Enter a whole frame number, or select Off."),
                        ),
                        &HSTRING::from(state.language.text("Worker timeline capture")),
                        MB_OK | MB_ICONWARNING,
                    );
                    return 1;
                };
                state.value = Some(value);
            } else {
                return 0;
            }
            let _ = EndDialog(hwnd, 1);
            return 1;
        }
        if message == WM_CLOSE {
            let _ = EndDialog(hwnd, 0);
            return 1;
        }
    }
    0
}

#[cfg(test)]
#[test]
fn windows_creates_the_frame_field_and_buttons() {
    let template = template(Locale::default());
    // Create the same dialog without running the modal UI. The template
    // lacks WS_VISIBLE, so this only checks the controls and their IDs.
    unsafe {
        let hwnd =
            CreateDialogIndirectParamW(None, template.as_ptr().cast(), None, None, LPARAM(0))
                .unwrap();
        assert!(GetDlgItem(Some(hwnd), i32::from(FRAME)).is_ok());
        assert!(GetDlgItem(Some(hwnd), IDOK.0).is_ok());
        assert!(GetDlgItem(Some(hwnd), i32::from(TURN_OFF)).is_ok());
        DestroyWindow(hwnd).unwrap();
    }
}
