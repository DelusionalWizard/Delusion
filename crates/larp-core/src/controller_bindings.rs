//! Positional controller mappings shared by the runtime and launcher.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Family {
    Xbox,
    PlayStation,
    SwitchPro,
}

impl Family {
    pub const ALL: [Self; 3] = [Self::Xbox, Self::PlayStation, Self::SwitchPro];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Xbox => "Xbox",
            Self::PlayStation => "PlayStation",
            Self::SwitchPro => "SwitchPro",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Xbox => "Xbox",
            Self::PlayStation => "DualShock / DualSense",
            Self::SwitchPro => "Switch 2 / Pro",
        }
    }

    /// Match native Nintendo devices and bridges exposing a product name.
    /// Keep the previous SwitchPro profile key for existing bindings.
    pub fn nintendo_layout(vendor:u16, name:&str) -> bool {
        if vendor==0x057e { return true; }
        let name=name.to_ascii_lowercase();
        name.contains("switch 2 pro") || name.contains("switch pro controller")
            || name.contains("nintendo switch") || name.contains("switch2 pro")
    }

    /// SDL_GetRealGamepadType. Other SDL layouts retain their positional Xbox mapping.
    pub const fn sdl(kind: i32) -> Self {
        match kind {
            5 | 6 => Self::PlayStation,
            7 => Self::SwitchPro,
            _ => Self::Xbox,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Button {
    South,
    East,
    West,
    North,
    LeftShoulder,
    RightShoulder,
    LeftTrigger,
    RightTrigger,
    LeftStick,
    RightStick,
    Up,
    Down,
    Left,
    Right,
    View,
    Menu,
}

impl Button {
    pub const ALL: [Self; 16] = [
        Self::South,
        Self::East,
        Self::West,
        Self::North,
        Self::LeftShoulder,
        Self::RightShoulder,
        Self::LeftTrigger,
        Self::RightTrigger,
        Self::LeftStick,
        Self::RightStick,
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
        Self::View,
        Self::Menu,
    ];

    pub const fn id(self) -> &'static str {
        [
            "South",
            "East",
            "West",
            "North",
            "LeftShoulder",
            "RightShoulder",
            "LeftTrigger",
            "RightTrigger",
            "LeftStick",
            "RightStick",
            "Up",
            "Down",
            "Left",
            "Right",
            "View",
            "Menu",
        ][self as usize]
    }

    pub const fn label(self, family: Family) -> &'static str {
        let controls = match family {
            Family::Xbox => [
                "A",
                "B",
                "X",
                "Y",
                "LB",
                "RB",
                "LT",
                "RT",
                "LS click",
                "RS click",
                "D-pad Up",
                "D-pad Down",
                "D-pad Left",
                "D-pad Right",
                "View",
                "Menu",
            ],
            Family::PlayStation => [
                "Cross",
                "Circle",
                "Square",
                "Triangle",
                "L1",
                "R1",
                "L2",
                "R2",
                "L3",
                "R3",
                "D-pad Up",
                "D-pad Down",
                "D-pad Left",
                "D-pad Right",
                "Share / Create",
                "Options",
            ],
            Family::SwitchPro => [
                "B",
                "A",
                "Y",
                "X",
                "L",
                "R",
                "ZL",
                "ZR",
                "Left stick click",
                "Right stick click",
                "D-pad Up",
                "D-pad Down",
                "D-pad Left",
                "D-pad Right",
                "−",
                "+",
            ],
        };
        controls[self as usize]
    }

    /// SDL gamepad button number. Triggers use SDL axes 4 and 5 instead.
    pub const fn sdl_button(self) -> Option<i32> {
        [
            Some(0),
            Some(1),
            Some(2),
            Some(3),
            Some(9),
            Some(10),
            None,
            None,
            Some(7),
            Some(8),
            Some(11),
            Some(12),
            Some(13),
            Some(14),
            Some(4),
            Some(6),
        ][self as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapping([Button; Button::ALL.len()]);

impl Default for Mapping {
    fn default() -> Self {
        Self(Button::ALL)
    }
}

impl Mapping {
    pub fn source(&self, target: Button) -> Button {
        self.0[target as usize]
    }

    /// Swaps destinations so a physical button remains bound to exactly one action.
    pub fn bind(&mut self, target: Button, source: Button) {
        let previous = self
            .0
            .iter()
            .position(|&button| button == source)
            .expect("mapping is a permutation");
        self.0.swap(target as usize, previous);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profiles([Mapping; Family::ALL.len()]);

impl Profiles {
    pub fn mapping(&self, family: Family) -> &Mapping {
        &self.0[family as usize]
    }
    pub fn mapping_mut(&mut self, family: Family) -> &mut Mapping {
        &mut self.0[family as usize]
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut profiles = Self::default();
        let mut seen = [[false; Button::ALL.len()]; Family::ALL.len()];
        for raw in text.lines() {
            let line = raw
                .trim_start_matches('\u{feff}')
                .split(['#', ';'])
                .next()
                .unwrap_or_default()
                .trim();
            if line.is_empty() {
                continue;
            }
            let err = || format!("Invalid controller binding: {line}");
            let (target, source) = line.split_once('=').ok_or_else(err)?;
            let (family, target) = target.trim().split_once('.').ok_or_else(err)?;
            let family = Family::ALL
                .into_iter()
                .find(|f| f.id().eq_ignore_ascii_case(family))
                .ok_or_else(err)?;
            let button = |name: &str| {
                Button::ALL
                    .into_iter()
                    .find(|b| b.id().eq_ignore_ascii_case(name.trim()))
                    .ok_or_else(err)
            };
            let target = button(target)?;
            let source = button(source)?;
            if seen[family as usize][target as usize] {
                return Err(err());
            }
            seen[family as usize][target as usize] = true;
            profiles.mapping_mut(family).0[target as usize] = source;
        }
        for family in Family::ALL {
            let mapping = profiles.mapping(family);
            let mut used = 0u32;
            for source in mapping.0 {
                let bit = 1 << source as usize;
                if used & bit != 0 {
                    return Err(format!(
                        "{} uses {} more than once.",
                        family.label(),
                        source.label(family)
                    ));
                }
                used |= bit;
            }
        }
        Ok(profiles)
    }

    pub fn text(&self) -> String {
        let mut text = String::from("# Controller output = physical input\n");
        for family in Family::ALL {
            for target in Button::ALL {
                let source = self.mapping(family).source(target);
                if source != target {
                    use std::fmt::Write;
                    writeln!(text, "{}.{} = {}", family.id(), target.id(), source.id()).unwrap();
                }
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_do_not_change_other_controller_families() {
        let mut profiles = Profiles::default();
        profiles
            .mapping_mut(Family::SwitchPro)
            .bind(Button::South, Button::LeftTrigger);
        assert_eq!(Profiles::parse(&profiles.text()).unwrap(), profiles);
        assert_eq!(
            profiles
                .mapping(Family::SwitchPro)
                .source(Button::LeftTrigger),
            Button::South
        );
        assert_eq!(
            profiles.mapping(Family::Xbox).source(Button::South),
            Button::South
        );
    }
}

#[test]
fn switch2_and_switch_pro_share_the_existing_profile() {
    assert!(Family::nintendo_layout(0x057e, "Pro Controller"));
    assert!(Family::nintendo_layout(0, "Nintendo Switch 2 Pro Controller"));
    assert!(Family::nintendo_layout(0, "Switch Pro Controller"));
    assert!(!Family::nintendo_layout(0x045e, "Xbox Wireless Controller"));
    assert!(!Family::nintendo_layout(0x054c, "DualSense Wireless Controller"));
    assert_eq!(Family::sdl(7),Family::SwitchPro);
    // Default bindings intentionally serialize no entries.
    let mut custom=Profiles::default();
    custom.mapping_mut(Family::SwitchPro).bind(Button::South,Button::East);
    let saved=custom.text();
    assert!(saved.contains("SwitchPro"));
    assert_eq!(Profiles::parse(&saved).unwrap(),custom);
}
