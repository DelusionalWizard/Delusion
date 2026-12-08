//! The output mode and the sizes of the display planes composited into it
//! are independent. In particular a 1080p scene can carry a 4K UI plane.
use std::sync::atomic::{AtomicU64, Ordering};

type Size = (u32, u32);
static SELECTED: AtomicU64 = AtomicU64::new(0);
static ASPECT: AtomicU64 = AtomicU64::new(0);

fn pack((w, h): Size) -> u64 { (u64::from(w) << 32) | u64::from(h) }
fn unpack(value: u64) -> Option<Size> {
    (value != 0).then_some(((value >> 32) as u32, value as u32))
}

/// Baseline output size. A live aspect override never destroys this value.
pub fn set_present_size(width: u32, height: u32) {
    if width != 0 && height != 0 {
        SELECTED.store(pack((width, height)), Ordering::Release);
    }
}

/// Presentation-only change: title render targets and native FOV stay untouched.
/// The presenter consumes the pair atomically and resizes at its safe frame boundary.
pub fn set_live_aspect(value: u32) {
    ASPECT.store(aspect_size(value).map_or(0, pack), Ordering::Release);
}

fn aspect_size(value: u32) -> Option<Size> {
    match value {
        1 => Some((2560, 1440)), 2 => Some((2304, 1440)),
        3 => Some((3440, 1440)), 4 => Some((5120, 1440)),
        5 => Some((1920, 1440)), _ => None,
    }
}

pub(crate) fn selected() -> Option<Size> {
    unpack(ASPECT.load(Ordering::Acquire)).or_else(|| unpack(SELECTED.load(Ordering::Acquire)))
}

pub(crate) fn for_planes(scene: Size, overlays: impl Iterator<Item = Size>) -> Size {
    resolve(selected(), scene, overlays)
}

fn resolve(selected: Option<Size>, scene: Size, overlays: impl Iterator<Item = Size>) -> Size {
    selected.unwrap_or_else(|| overlays.fold(scene, |(w, h), (x, y)| (w.max(x), h.max(y))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_live_aspect_is_resolved_on_the_next_present_and_auto_keeps_baseline() {
        let baseline = Some((3840, 2160));
        for (value, expected) in [(1, (2560, 1440)), (2, (2304, 1440)),
            (3, (3440, 1440)), (4, (5120, 1440)), (5, (1920, 1440))] {
            assert_eq!(resolve(aspect_size(value).or(baseline), (1920, 1080), [].into_iter()), expected);
        }
        for value in [0, 6, u32::MAX] {
            assert_eq!(resolve(aspect_size(value).or(baseline), (1920, 1080), [].into_iter()), (3840, 2160));
        }
    }

    #[test]
    fn menus_gameplay_and_hud_toggles_do_not_resize_an_explicit_output() {
        let hd = (1920, 1080);
        let uhd = (3840, 2160);
        for output in [hd, (2560, 1440), uhd] {
            for (scene, planes) in [(uhd, &[][..]), (hd, &[uhd][..]), (hd, &[][..])] {
                assert_eq!(resolve(Some(output), scene, planes.iter().copied()), output);
            }
        }
    }

    #[test]
    fn without_a_mode_the_title_still_sizes_the_display_with_all_its_planes() {
        assert_eq!(resolve(None, (1280, 720), [].into_iter()), (1280, 720));
        assert_eq!(resolve(None, (1920, 1080), [(3840, 2160)].into_iter()), (3840, 2160));
        assert_eq!(resolve(None, (1920, 1200), [(2560, 1080)].into_iter()), (2560, 1200));
    }
}
