//! Lossless bidirectional synchronization for shared `Saves\<hash>\settings.ini`.
//!
//! Reads and updates the four fields exposed on the Launcher home page
//! (`resolution`, `frame_rate`, `frame_generator`, `language`) while leaving
//! every comment, blank line, and remaining F10 option untouched.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

const DEFAULT_TITLE_FOLDER: &str = "7952987A";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TitleSettings {
    pub resolution: Option<String>,
    pub frame_rate: Option<String>,
    pub frame_generator: Option<String>,
    pub language: Option<String>,
}

/// Finds `<data_dir>\7952987A\settings.ini` or the first `<data_dir>\*\settings.ini`.
/// Returns `None` if `data_dir` has no existing `settings.ini`.
pub fn find_existing_settings_ini(data_dir: &Path) -> Option<PathBuf> {
    let preferred = data_dir.join(DEFAULT_TITLE_FOLDER).join("settings.ini");
    if preferred.is_file() {
        return Some(preferred);
    }
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(data_dir)
        .ok()?
        .flatten()
        .map(|e| e.path().join("settings.ini"))
        .filter(|p| p.is_file())
        .collect();
    candidates.sort();
    candidates.into_iter().next()
}

/// Resolves the target `settings.ini` path for writing (existing path, or
/// `<data_dir>\7952987A\settings.ini`).
pub fn resolve_settings_ini(data_dir: &Path) -> PathBuf {
    find_existing_settings_ini(data_dir)
        .unwrap_or_else(|| data_dir.join(DEFAULT_TITLE_FOLDER).join("settings.ini"))
}

pub fn read_title_settings(data_dir: &Path) -> Option<TitleSettings> {
    let path = find_existing_settings_ini(data_dir)?;
    let text = std::fs::read_to_string(path).ok()?;
    Some(parse_title_settings(&text))
}

pub fn launcher_lang_to_ini(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") || trimmed.eq_ignore_ascii_case("default") {
        "default".to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub fn ini_lang_to_launcher(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") || trimmed.eq_ignore_ascii_case("auto") {
        "auto".to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub fn parse_title_settings(text: &str) -> TitleSettings {
    let mut out = TitleSettings::default();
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
        if !section.is_empty() && section != "picture" {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if val.is_empty() {
            continue;
        }
        match key {
            "resolution" => out.resolution = Some(val.to_owned()),
            "frame_rate" => out.frame_rate = Some(val.to_owned()),
            "frame_generator" => out.frame_generator = Some(val.to_owned()),
            "language" => out.language = Some(val.to_owned()),
            _ => {}
        }
    }
    out
}

pub fn write_title_settings(data_dir: &Path, patch: &TitleSettings) -> Result<PathBuf> {
    let path = resolve_settings_ini(data_dir);
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let updated = apply_title_settings_patch(&existing, patch);
    if existing != updated {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        let tmp = path.with_extension("ini.new");
        std::fs::write(&tmp, &updated)
            .with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, &path)
            .with_context(|| format!("updating {}", path.display()))?;
    }
    Ok(path)
}

pub fn apply_title_settings_patch(existing: &str, patch: &TitleSettings) -> String {
    let mut updates: [(&str, Option<&str>, bool); 4] = [
        ("resolution", patch.resolution.as_deref(), false),
        ("frame_rate", patch.frame_rate.as_deref(), false),
        ("frame_generator", patch.frame_generator.as_deref(), false),
        ("language", patch.language.as_deref(), false),
    ];

    let newline = if existing.contains("\r\n") { "\r\n" } else { "\n" };
    let mut section = String::new();
    let mut has_picture_section = false;
    let mut insert_at: Option<usize> = None;

    let mut lines: Vec<String> = if existing.is_empty() {
        Vec::new()
    } else {
        existing
            .lines()
            .enumerate()
            .map(|(idx, line)| {
                let trimmed = line.trim();
                if trimmed.starts_with('[') && trimmed.ends_with(']') {
                    let next_sec = trimmed[1..trimmed.len() - 1].trim().to_ascii_lowercase();
                    if section == "picture" && insert_at.is_none() {
                        insert_at = Some(idx);
                    }
                    if next_sec == "picture" {
                        has_picture_section = true;
                    }
                    section = next_sec;
                    return line.to_owned();
                }
                if !trimmed.is_empty()
                    && !trimmed.starts_with([';', '#'])
                    && (section.is_empty() || section == "picture")
                    && let Some((k, _)) = trimmed.split_once('=')
                {
                    let key = k.trim();
                    for (target_key, val_opt, seen) in &mut updates {
                        if key == *target_key {
                            *seen = true;
                            if let Some(val) = val_opt {
                                return format!("{target_key} = {val}");
                            }
                        }
                    }
                }
                line.to_owned()
            })
            .collect()
    };

    let missing: Vec<String> = updates
        .into_iter()
        .filter_map(|(key, val_opt, seen)| {
            if !seen && let Some(val) = val_opt {
                Some(format!("{key} = {val}"))
            } else {
                None
            }
        })
        .collect();

    if !missing.is_empty() {
        if let Some(pos) = insert_at {
            // Insert before the blank line preceding the next section header if present.
            let pos = if pos > 0 && lines[pos - 1].trim().is_empty() {
                pos - 1
            } else {
                pos
            };
            lines.splice(pos..pos, missing);
        } else if has_picture_section || !lines.is_empty() {
            lines.extend(missing);
        } else {
            lines.push("[picture]".to_owned());
            lines.extend(missing);
        }
    }

    let mut out = lines.join(newline);
    if !out.is_empty() {
        out.push_str(newline);
    }
    out
}

/// Returns true for values natively represented in the in-game F10 `frame_rate` selector.
pub fn is_standard_f10_frame_rate(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "" | "default" | "30" | "40" | "60" | "90" | "120" | "144" | "240" | "uncapped"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn patch_updates_only_target_keys_and_preserves_comments_and_other_fields() {
        let original = "; Header comment\r\nresolution = 1920x1080\r\nupscaler = dlss\r\n# Mid comment\r\nframe_rate = 30\r\nreflex = on\r\n";
        let patched = apply_title_settings_patch(
            original,
            &TitleSettings {
                resolution: Some("2560x1440".to_owned()),
                frame_rate: Some("60".to_owned()),
                frame_generator: Some("skodar".to_owned()),
                language: None,
            },
        );
        assert!(patched.contains("; Header comment\r\n"));
        assert!(patched.contains("# Mid comment\r\n"));
        assert!(patched.contains("upscaler = dlss\r\n"));
        assert!(patched.contains("reflex = on\r\n"));
        assert!(patched.contains("resolution = 2560x1440\r\n"));
        assert!(patched.contains("frame_rate = 60\r\n"));
        assert!(patched.contains("frame_generator = skodar\r\n"));
        let parsed = parse_title_settings(&patched);
        assert_eq!(parsed.resolution.as_deref(), Some("2560x1440"));
        assert_eq!(parsed.frame_rate.as_deref(), Some("60"));
        assert_eq!(parsed.frame_generator.as_deref(), Some("skodar"));
    }

    #[test]
    fn roundtrip_writes_and_reads_settings_ini_in_data_dir() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let data_dir = std::env::temp_dir().join(format!("larp_sync_test_{nanos}"));
        std::fs::create_dir_all(data_dir.join("7952987A")).unwrap();
        std::fs::write(
            data_dir.join("7952987A").join("settings.ini"),
            "dlss_nr = on\nresolution = default\n",
        )
        .unwrap();

        write_title_settings(
            &data_dir,
            &TitleSettings {
                resolution: Some("2560x1440".to_owned()),
                frame_rate: Some("120".to_owned()),
                frame_generator: Some("dlss".to_owned()),
                language: Some("zh-CN".to_owned()),
            },
        )
        .unwrap();

        let raw = std::fs::read_to_string(data_dir.join("7952987A").join("settings.ini")).unwrap();
        assert!(raw.contains("dlss_nr = on"));
        let read_back = read_title_settings(&data_dir).unwrap();
        assert_eq!(read_back.resolution.as_deref(), Some("2560x1440"));
        assert_eq!(read_back.frame_rate.as_deref(), Some("120"));
        assert_eq!(read_back.frame_generator.as_deref(), Some("dlss"));
        assert_eq!(read_back.language.as_deref(), Some("zh-CN"));

        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn standard_f10_frame_rate_distinguishes_custom_values() {
        for std_val in ["default", "30", "40", "60", "90", "120", "144", "240", "uncapped"] {
            assert!(is_standard_f10_frame_rate(std_val));
        }
        for custom in ["75", "165", "200", "1000"] {
            assert!(!is_standard_f10_frame_rate(custom));
        }
    }

    #[test]
    fn section_aware_patch_inserts_into_picture_and_maps_language() {
        assert_eq!(launcher_lang_to_ini("auto"), "default");
        assert_eq!(launcher_lang_to_ini("zh-CN"), "zh-CN");
        assert_eq!(ini_lang_to_launcher("default"), "auto");
        assert_eq!(ini_lang_to_launcher("zh-CN"), "zh-CN");

        let original = "[picture]\r\nresolution = 1920x1080\r\n\r\n[untested]\r\nframe_rate = 999\r\ndesired_fps = default\r\n";
        let patched = apply_title_settings_patch(
            original,
            &TitleSettings {
                resolution: Some("2560x1440".to_owned()),
                frame_rate: Some("120".to_owned()),
                frame_generator: Some("skodar".to_owned()),
                language: Some("default".to_owned()),
            },
        );
        let untested_pos = patched.find("[untested]").unwrap();
        let fps_pos = patched.find("frame_rate = 120").unwrap();
        assert!(fps_pos < untested_pos);
        assert!(patched.contains("frame_rate = 999"));
        let parsed = parse_title_settings(&patched);
        assert_eq!(parsed.resolution.as_deref(), Some("2560x1440"));
        assert_eq!(parsed.frame_rate.as_deref(), Some("120"));
        assert_eq!(parsed.frame_generator.as_deref(), Some("skodar"));
        assert_eq!(parsed.language.as_deref(), Some("default"));
    }
}
