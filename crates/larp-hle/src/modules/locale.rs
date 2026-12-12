use std::sync::OnceLock;

use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER, SetLastError},
    Globalization::GetUserDefaultLocaleName as host_locale_name,
};

use crate::{HleModule, hle_export};

fn configured() -> Option<&'static str> {
    static REQUESTED: OnceLock<Option<&'static str>> = OnceLock::new();
    *REQUESTED.get_or_init(|| {
        let input = std::env::var("LARP_GAME_LANGUAGE").ok()?;
        let tag = larp_core::languages::game_tag(&input);
        if let Some(tag) = tag {
            tracing::info!(tag, "game language requested");
        } else if !input.trim().eq_ignore_ascii_case("auto") {
            tracing::warn!(locale = %input, "game language unavailable in this build");
        }
        tag
    })
}

fn host_locale() -> Option<String> {
    // Windows documents 85 UTF-16 units including the terminator.
    let mut buffer = [0; 85];
    let length = unsafe { host_locale_name(buffer.as_mut_ptr(), buffer.len() as i32) };
    (length > 0).then(|| String::from_utf16_lossy(&buffer[..length as usize - 1]))
}

pub(super) fn package_locale() -> String {
    if let Some(tag) = configured() {
        return tag.to_owned();
    }
    let host = host_locale().unwrap_or_default();
    if host.eq_ignore_ascii_case("zh-SG") || host.eq_ignore_ascii_case("zh-Hans") {
        return "zh-CN".into();
    }
    if let Some(tag) = larp_core::languages::game_tag(&host) {
        return tag.into();
    }
    let family = host.split('-').next().unwrap_or_default();
    // Respect regional variants the package explicitly declares.
    if matches!(
        host.to_ascii_lowercase().as_str(),
        "es-mx" | "zh-tw" | "zh-hk" | "ko-kr"
    ) {
        return host;
    }
    larp_core::languages::LANGUAGES
        .iter()
        .find(|language| language.game && language.tag.split('-').next() == Some(family))
        .map_or("en-US", |language| language.tag)
        .into()
}

fn copy_locale(tag: &str, output: &mut [u16]) -> Option<i32> {
    let length = tag.encode_utf16().count() + 1;
    if output.len() < length {
        return None;
    }
    for (dst, char) in output.iter_mut().zip(tag.encode_utf16().chain([0])) {
        *dst = char;
    }
    Some(length as i32)
}

#[allow(non_snake_case)]
extern "system" fn GetUserDefaultLocaleName(output: *mut u16, capacity: i32) -> i32 {
    let Some(tag) = configured() else {
        return unsafe { host_locale_name(output, capacity) };
    };
    if output.is_null() || capacity <= 0 {
        unsafe { SetLastError(ERROR_INVALID_PARAMETER) };
        return 0;
    }
    // The caller supplies room for capacity units.
    let output = unsafe { std::slice::from_raw_parts_mut(output, capacity as usize) };
    copy_locale(tag, output).unwrap_or_else(|| {
        unsafe { SetLastError(ERROR_INSUFFICIENT_BUFFER) };
        0
    })
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "locale",
        dlls: &[
            "kernel32.dll",
            "kernelbase.dll",
            "api-ms-win-core-localization-*",
        ],
        exports: vec![hle_export!(GetUserDefaultLocaleName)],
    }
}

#[cfg(test)]
#[test]
fn locale_buffer_includes_nul_and_rejects_short_buffers() {
    let mut output = [0xffff; 6];
    assert_eq!(copy_locale("zh-CN", &mut output[..5]), None);
    assert_eq!(output, [0xffff; 6]);
    assert_eq!(copy_locale("zh-CN", &mut output), Some(6));
    assert_eq!(output, [122, 104, 45, 67, 78, 0]);
}
