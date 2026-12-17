//! The game's own settings (`settings.ini`, the file the in-game F10 menu edits), read and
//! written through `larp settings` so the launcher and the menu check values one way
//! (`larp_hle::settings::shared`). Every change names the value it was made from: a value the
//! game changed since is kept, never overwritten.

use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use crate::model::{LaunchSetting, LaunchSettings};
use crate::recommend::Hardware;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// One option, as `larp settings list` prints it.
#[derive(Clone, Debug, PartialEq)]
pub struct GameOption {
    pub key: String,
    pub section: String,
    pub label: String,
    /// `now`, `reset` or `start`.
    pub when: String,
    pub value: String,
    pub values: Vec<String>,
    pub default_is: String,
    pub env: Option<String>,
    pub needs: Option<(String, Vec<String>)>,
    pub invalid: Option<String>,
    pub when_text: String,
    pub about: String,
}

fn dash(t: &str) -> Option<String> {
    (t != "-").then(|| t.to_owned())
}

pub fn parse(text: &str) -> Vec<GameOption> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.trim_end_matches('\r').split('\t').collect();
            if f.len() < 13 {
                return None;
            }
            Some(GameOption {
                key: f[0].into(),
                section: f[1].into(),
                label: f[2].into(),
                when: f[3].into(),
                value: f[4].into(),
                values: f[5].split('|').map(str::to_owned).collect(),
                default_is: f[6].into(),
                env: dash(f[7]),
                needs: dash(f[8]).map(|on| (on, f[9].split('|').map(str::to_owned).collect())),
                invalid: dash(f[10]),
                when_text: f[11].into(),
                about: f[12].into(),
            })
        })
        .collect()
}

fn larp(bin: &Path) -> Command {
    let mut c = Command::new(bin.join("larp.exe"));
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

fn older(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr).contains("unrecognized subcommand")
}

/// Every option and the file's values.
pub fn list(bin: &Path, file: &Path) -> Result<Vec<GameOption>, String> {
    let out = larp(bin)
        .args(["settings", "list", "--file"])
        .arg(file)
        .output()
        .map_err(|e| format!("couldn't run larp.exe: {e}"))?;
    if older(&out.stderr) {
        return Err("This larp.exe is older than the launcher (it has no settings command). Extract the whole Delusion download again.".into());
    }
    if !out.status.success() {
        return Err(format!("larp couldn't read {}: {}", file.display(), String::from_utf8_lossy(&out.stderr).trim()));
    }
    let l = parse(&String::from_utf8_lossy(&out.stdout));
    if l.is_empty() { Err("larp listed no settings.".into()) } else { Ok(l) }
}

/// What became of the changes: the keys set, and the keys whose newer value in the file was
/// kept (with that value), and the keys refused (with why).
#[derive(Debug, Default, PartialEq)]
pub struct Saved {
    pub set: Vec<String>,
    pub kept: Vec<(String, String)>,
    pub refused: Vec<(String, String)>,
}

pub fn parse_saved(text: &str) -> Saved {
    let mut s = Saved::default();
    for l in text.lines() {
        let f: Vec<&str> = l.trim_end_matches('\r').split('\t').collect();
        match f.as_slice() {
            [k, "set"] | [k, "unchanged"] => s.set.push((*k).into()),
            [k, "newer", v] => s.kept.push(((*k).into(), (*v).into())),
            [k, why, rest @ ..] => s.refused.push(((*k).into(), format!("{why} {}", rest.join(" ")).trim().to_owned())),
            _ => {}
        }
    }
    s
}

/// Sets `(key, value, seen)` changes.
pub fn set(bin: &Path, file: &Path, changes: &[(String, String, String)]) -> Result<Saved, String> {
    if changes.is_empty() {
        return Ok(Saved::default());
    }
    let mut c = larp(bin);
    c.args(["settings", "set", "--file"]).arg(file);
    for (k, _, seen) in changes {
        c.arg("--seen").arg(format!("{k}={seen}"));
    }
    for (k, v, _) in changes {
        c.arg(format!("{k}={v}"));
    }
    let out = c.output().map_err(|e| format!("couldn't run larp.exe: {e}"))?;
    if older(&out.stderr) {
        return Err("This larp.exe is older than the launcher (it has no settings command). Extract the whole Delusion download again.".into());
    }
    if !out.status.success() {
        return Err(format!("larp couldn't write {}: {}", file.display(), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(parse_saved(&String::from_utf8_lossy(&out.stdout)))
}

/// What this PC can run, for the values that depend on it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Can {
    pub nvidia_rtx: bool,
    /// RTX 40 or 50: DLSS frame generation.
    pub dlss_fg: bool,
    /// RTX 50: DLSS multi frame generation (3x, 4x).
    pub dlss_mfg: bool,
    /// Can request 5x or 6x. Streamline determines the actual maximum.
    pub extended_mfg: bool,
}

impl Can {
    /// `unlocker`: MFG Unlocker on with its `winmm.dll` in place (DLSS frame generation on older RTX).
    pub fn of(h: Option<&Hardware>, unlocker: bool, native_streamline: bool) -> Can {
        let Some(h) = h else { return Can { nvidia_rtx: true, dlss_fg: true, dlss_mfg: true, extended_mfg: false } };
        let g = h.gpu.to_ascii_uppercase();
        let rtx = h.vendor == crate::recommend::NVIDIA && g.contains("RTX");
        let rtx50 = rtx && g.contains("RTX 50");
        let rtx40 = rtx && g.contains("RTX 40");
        // "RTX 5000 Ada" and "Quadro RTX 5000" also start with "RTX 50".
        // Use the actual model number for the new choices, never the unlocker.
        let model = g.split_once("RTX ").and_then(|(_, name)| {
            name.split(|ch: char| !ch.is_ascii_digit()).next()?.parse::<u32>().ok()
        });
        Can {
            nvidia_rtx: rtx,
            dlss_fg: rtx40 || rtx50 || (rtx && unlocker),
            dlss_mfg: rtx50 || (rtx && unlocker),
            extended_mfg: rtx50 && matches!(model, Some(5001..=5099)) && !unlocker && native_streamline,
        }
    }

    /// Why `value` of `key` is not for this PC, given the other values (`value_of`).
    pub fn not_here(self, key: &str, value: &str, value_of: &dyn Fn(&str) -> String) -> Option<&'static str> {
        match (key, value) {
            ("upscaler", "dlss" | "dlss-rr") if !self.nvidia_rtx => Some("DLSS needs an NVIDIA RTX card"),
            ("frame_generator", "dlss") if !self.dlss_fg => {
                Some(if self.nvidia_rtx { "DLSS frame generation needs RTX 40/50, or MFG Unlocker" } else { "needs an NVIDIA RTX card" })
            }
            ("frame_generation", "3x" | "4x" | "5x" | "6x") => {
                let generator = value_of("frame_generator");
                if generator == "mvfg" { None } else if generator == "fsr" || generator=="ditto" || !self.dlss_fg {
                    Some("FSR frame generation makes one picture (2x)")
                } else if !matches!(generator.as_str(), "dlss" | "default" | "skodar") {
                    Some("Unavailable")
                } else if matches!(value, "5x" | "6x") && !self.extended_mfg {
                    Some("5x and 6x need RTX 50 and NVIDIA Streamline, with MFG Unlocker off")
                } else if !self.dlss_mfg {
                    Some("3x and 4x need RTX 50, or MFG Unlocker")
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

/// The game settings page's state: the file's options as read, and the edits not yet saved
/// (key to new value; the value it was made from is the option's `value`).
#[derive(Default)]
pub struct Page {
    pub options: Vec<GameOption>,
    pub edits: HashMap<String, String>,
    pub section: usize,
    pub top: usize,
    pub error: Option<String>,
}

pub const SECTIONS: [(&str, &str); 2] = [("picture", "Picture"), ("untested", "More (untested)")];

impl Page {
    pub fn shown(&self) -> Vec<usize> {
        let s = SECTIONS[self.section].0;
        (0..self.options.len()).filter(|&i| self.options[i].section == s).collect()
    }

    /// The value an option has on the page (an edit, else the file's).
    pub fn value(&self, key: &str) -> String {
        self.edits
            .get(key)
            .cloned()
            .or_else(|| self.options.iter().find(|o| o.key == key).map(|o| o.value.clone()))
            .unwrap_or_default()
    }

    /// The note for an option whose other option leaves it nothing to do.
    pub fn idle(&self, o: &GameOption) -> Option<String> {
        let (on, values) = o.needs.as_ref()?;
        let now = self.value(on);
        (!values.iter().any(|v| v.eq_ignore_ascii_case(&now))).then(|| {
            let label = self.options.iter().find(|x| &x.key == on).map_or(on.as_str(), |x| x.label.as_str());
            format!("no effect while {label} is {now}")
        })
    }

    /// The XeSS and Off overrides belong to the next launch. The game's
    /// saved DLSS/FSR choice is carried separately by settings.ini.
    pub fn frame_generator(&self, launch: &LaunchSettings) -> String {
        match launch.value(LaunchSetting::FrameGeneration) {
            "xess" => "xess".into(),
            "off" => "off".into(),
            _ => self.value("frame_generator"),
        }
    }

    /// Switching to FSR caps the displayed request at 2x. Keep the original
    /// request while cycling through FSR to a temporary XeSS/Off override.
    fn fsr_limit(&self) -> bool {
        matches!(self.value("frame_generator").as_str(),"fsr"|"ditto")
            && matches!(self.value("frame_generation").as_str(), "3x" | "4x" | "5x" | "6x")
    }

    pub fn multiplier(&self) -> String {
        if self.fsr_limit() { "2x".into() } else { self.value("frame_generation") }
    }

    pub fn pending_edits(&self) -> HashMap<String, String> {
        let mut edits = self.edits.clone();
        // Only normalise a deliberate change. Preserve pre-existing
        // preferences when the player edits an unrelated setting.
        if (edits.contains_key("frame_generator") || edits.contains_key("frame_generation")) && self.fsr_limit()
            && let Some(option) = self.options.iter().find(|o| o.key == "frame_generation")
        {
            Self::set_edit_value(&mut edits, option, "2x");
        }
        edits
    }

    pub fn step(&mut self, i: usize, d: i32, can: Can, launch: &mut LaunchSettings) {
        match self.options.get(i).map(|o| o.key.as_str()) {
            Some("frame_generator") => self.cycle_frame_generator(launch, d, can),
            Some("frame_generation") if launch.value(LaunchSetting::FrameGeneration) != "game" => {}
            _ => self.cycle(i, d, can),
        }
    }

    pub fn cycle_frame_generator(&mut self, launch: &mut LaunchSettings, d: i32, can: Can) {
        let Some(option) = self.options.iter().find(|option| option.key == "frame_generator") else {
            return;
        };
        let choices: Vec<&str> = option.values.iter().map(String::as_str).chain(["xess", "off"]).collect();
        let current = self.frame_generator(launch);
        let at = choices.iter().position(|&choice| choice == current).unwrap_or(0) as i32;
        let count = choices.len() as i32;
        for step in 1..=count {
            let value = choices[(at + d * step).rem_euclid(count) as usize];
            if can.not_here("frame_generator", value, &|key| self.value(key)).is_some() {
                continue;
            }
            let backend = match value {
                "off" | "xess" => {
                    // Steps through native choices are only previews when
                    // the final generator is a launch override.
                    self.edits.remove(&option.key);
                    value
                }
                native => {
                    Self::set_edit_value(&mut self.edits, option, native);
                    "game"
                }
            };
            launch.select(LaunchSetting::FrameGeneration, backend);
            return;
        }
    }

    fn set_edit_value(edits: &mut HashMap<String, String>, option: &GameOption, value: &str) {
        if value == option.value {
            edits.remove(&option.key);
        } else {
            edits.insert(option.key.clone(), value.to_owned());
        }
    }

    /// Steps option `i`'s value by `d`, past values this PC can't run.
    pub fn cycle(&mut self, i: usize, d: i32, can: Can) {
        let Some(o) = self.options.get(i).cloned() else { return };
        let now = if o.key == "frame_generation" { self.multiplier() } else { self.value(&o.key) };
        let at = o.values.iter().position(|v| *v == now).unwrap_or(0) as i32;
        let n = o.values.len() as i32;
        for k in 1..=n {
            let v = &o.values[(at + d * k).rem_euclid(n) as usize];
            if can.not_here(&o.key, v, &|key| self.value(key)).is_none() {
                Self::set_edit_value(&mut self.edits, &o, v);
                return;
            }
        }
    }

    /// The edits as `(key, value, seen)` changes.
    #[cfg(test)]
    pub fn changes(&self) -> Vec<(String, String, String)> {
        let mut v: Vec<_> = self
            .pending_edits()
            .iter()
            .filter_map(|(k, new)| self.options.iter().find(|o| &o.key == k).map(|o| (k.clone(), new.clone(), o.value.clone())))
            .collect();
        v.sort();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTED: &str = "frame_generation\tpicture\tFrame generation\tnow\tdefault\tdefault|off|2x|3x|4x|5x|6x\toff\tLARP_FRAME_GENERATION\t-\t-\t-\tTakes effect at once.\tPictures.\n\
frame_generator\tpicture\tFrame generator\tnow\tdefault\tdefault|dlss|fsr\tDLSS where the card has it, else FSR\tLARP_FRAME_GENERATOR\tframe_generation\t2x|3x|4x|5x|6x\t-\tTakes effect at once.\tWhat.\n\
lod_scale\tuntested\tObject detail distance\tnow\t1.5\tdefault|0.25|1|1.5\tthe game's own value\t-\t-\t-\t-\tTakes effect at once.\tDistance.\n";

    #[test]
    fn xess_and_off_leave_the_saved_game_multiplier_and_generator_alone() {
        let mut page = Page { options: parse(LISTED), ..Page::default() };
        page.cycle(0, 2, Can::default());
        let mut launch = LaunchSettings::default();
        // Auto -> FSR (DLSS is unavailable) -> XeSS -> Off -> Auto.
        page.cycle_frame_generator(&mut launch, 1, Can::default());
        assert_eq!(page.frame_generator(&launch), "fsr");
        page.cycle_frame_generator(&mut launch, 1, Can::default());
        assert_eq!(page.frame_generator(&launch), "xess");
        assert_eq!(launch.value(LaunchSetting::FrameGeneration), "xess");
        assert_eq!(page.value("frame_generator"), "default");
        assert_eq!(page.value("frame_generation"), "2x");
        page.cycle_frame_generator(&mut launch, 1, Can::default());
        assert_eq!(page.frame_generator(&launch), "off");
        page.cycle_frame_generator(&mut launch, 1, Can::default());
        assert_eq!(launch.value(LaunchSetting::FrameGeneration), "game");
        assert_eq!(page.frame_generator(&launch), "default");
        assert_eq!(page.value("frame_generation"), "2x");
    }

    #[test]
    fn the_list_parses() {
        let l = parse(LISTED);
        assert_eq!(l.len(), 3);
        assert_eq!(l[1].needs, Some(("frame_generation".into(), l[0].values[2..].to_vec())));
        assert_eq!((l[2].value.as_str(), l[2].env.as_deref()), ("1.5", None));
    }

    #[test]
    fn cycling_skips_what_this_pc_cannot_run_and_tracks_edits() {
        let mut p = Page { options: parse(LISTED), ..Page::default() };
        let rtx40 = Can { nvidia_rtx: true, dlss_fg: true, ..Can::default() };
        p.cycle(0, 1, rtx40); // default -> off
        p.cycle(0, 1, rtx40); // off -> 2x
        assert_eq!(p.value("frame_generation"), "2x");
        p.cycle(0, 1, rtx40); // skip all MFG modes
        assert_eq!(p.value("frame_generation"), "default");
        assert!(p.edits.is_empty(), "back to the file's value: no edit");
        let rtx50 = Can { dlss_mfg: true, ..rtx40 };
        p.cycle(0, -1, rtx50); // without Streamline, no new modes
        assert_eq!(p.changes(), [("frame_generation".into(), "4x".into(), "default".into())]);
        assert_eq!(p.idle(&p.options[1].clone()), None);
    }

    #[test]
    fn a_dependent_option_says_when_it_does_nothing() {
        let p = Page { options: parse(LISTED), ..Page::default() };
        assert_eq!(p.idle(&p.options[1]).unwrap(), "no effect while Frame generation is default");
    }

    #[test]
    fn saving_reports_kept_newer_values() {
        let s = parse_saved("upscaler\tset\nframe_rate\tnewer\t40\nbad\tinvalid\tdefault, off, on\n");
        assert_eq!(s.set, ["upscaler"]);
        assert_eq!(s.kept, [("frame_rate".to_owned(), "40".to_owned())]);
        assert_eq!(s.refused[0].0, "bad");
    }

    #[test]
    fn mfg_unlocker_opens_dlss_frame_generation_on_older_rtx() {
        let h = Hardware { gpu: "NVIDIA GeForce RTX 3070".into(), vendor: crate::recommend::NVIDIA, ..Hardware::default() };
        let without = Can::of(Some(&h), false, true);
        assert!(without.nvidia_rtx && !without.dlss_fg);
        let with = Can::of(Some(&h), true, true);
        assert!(with.dlss_fg && with.dlss_mfg && !with.extended_mfg);
    }

    fn hardware(model: &str) -> Hardware {
        Hardware { gpu: model.into(), vendor: crate::recommend::NVIDIA, ..Hardware::default() }
    }

    #[test]
    fn extended_generation_requires_native_hardware_and_runtime() {
        let rtx50 = hardware("NVIDIA GeForce RTX 5060 Laptop GPU");
        let rtx40 = hardware("NVIDIA GeForce RTX 4090");
        let workstation = hardware("NVIDIA RTX 5000 Ada Generation");
        for can in [
            Can::of(None, false, true),
            Can::of(Some(&rtx40), false, true),
            Can::of(Some(&rtx40), true, true),
            Can::of(Some(&rtx50), true, true),
            Can::of(Some(&rtx50), false, false),
            Can::of(Some(&workstation), false, true),
        ] {
            for value in ["5x", "6x"] {
                assert!(can.not_here("frame_generation", value, &|_| "dlss".into()).is_some());
            }
        }

        let can = Can::of(Some(&rtx50), false, true);
        for value in ["5x", "6x"] {
            for generator in ["fsr", "xess", "off"] {
                assert!(can.not_here("frame_generation", value, &|_| generator.into()).is_some());
            }
            assert!(can.not_here("frame_generation", value, &|_| "dlss".into()).is_none());
        }
    }

    #[test]
    fn changing_from_saved_six_to_fsr_only_caps_the_native_save() {
        let can = Can::of(Some(&hardware("NVIDIA GeForce RTX 5070 Ti")), false, true);
        let mut page = Page { options: parse(LISTED), ..Page::default() };
        page.options[0].value = "6x".into();
        page.options[1].value = "dlss".into();
        let mut launch = LaunchSettings::default();
        page.step(1, 1, can, &mut launch);
        assert_eq!(page.changes(), [
            ("frame_generation".into(), "2x".into(), "6x".into()),
            ("frame_generator".into(), "fsr".into(), "dlss".into()),
        ]);
        page.step(1, 1, can, &mut launch);
        assert_eq!(page.frame_generator(&launch), "xess");
        assert!(page.changes().is_empty());
        assert_eq!(page.value("frame_generation"), "6x");
        page.options[1].value = "fsr".into();
        page.step(2, 1, can, &mut launch);
        assert_eq!(page.changes(), [("lod_scale".into(), "default".into(), "1.5".into())]);
    }

    #[test]
    fn multipliers_follow_the_runtime_list_and_preserve_overrides() {
        let can = Can::of(Some(&hardware("GeForce RTX 5090")), false, true);
        let mut page = Page { options: parse(LISTED), ..Page::default() };
        let mut launch = LaunchSettings::default();
        for expected in ["6x", "5x", "4x"] {
            page.step(0, -1, can, &mut launch);
            assert_eq!(page.multiplier(), expected);
            assert!(page.idle(&page.options[1]).is_none());
        }
        page.step(0, 1, can, &mut launch);
        page.step(0, 1, can, &mut launch);
        page.step(1, 1, can, &mut launch); // DLSS
        assert_eq!(page.multiplier(), "6x");
        page.step(1, 1, can, &mut launch); // FSR
        assert_eq!(page.multiplier(), "2x");
        assert_eq!(page.pending_edits()["frame_generation"], "2x");
        for backend in ["xess", "off"] {
            page.step(1, 1, can, &mut launch);
            assert_eq!(page.frame_generator(&launch), backend);
            page.step(0, -1, can, &mut launch);
            assert_eq!(page.value("frame_generation"), "6x");
        }
        page.step(1, 1, can, &mut launch);
        assert_eq!(page.frame_generator(&launch), "default");
        assert_eq!(page.changes(), [("frame_generation".into(), "6x".into(), "default".into())]);

        let mut legacy = Page { options: parse(&LISTED.replace("|5x|6x", "")), ..Page::default() };
        legacy.step(0, -1, can, &mut launch);
        assert_eq!(legacy.multiplier(), "4x");
    }
}
