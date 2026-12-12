//! Driver detection for keyboard driving on the supported retail image.
//! The component layout is documented by Vodka's vehicle input work.

use std::sync::atomic::{AtomicUsize, Ordering::*};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

static BASE: AtomicUsize = AtomicUsize::new(0);
const ENTITY_INDEX: u32 = 0x1ffff;

pub(crate) fn set_title(base: usize) {
    BASE.store(base, Release);
}

fn read<const N: usize>(at: usize) -> Option<[u8; N]> {
    if !(0x1_0000..1usize << 47).contains(&at) {
        return None;
    }
    let mut value = [0; N];
    let mut copied = 0;
    // SAFETY: the OS validates the source range before copying into our buffer.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as *const _, value.as_mut_ptr().cast(), N, &mut copied) };
    (ok != 0 && copied == N).then_some(value)
}

fn pointer(at: usize) -> Option<usize> {
    let value = usize::from_le_bytes(read(at)?);
    ((0x1_0000..1usize << 47).contains(&value)).then_some(value)
}
fn word(at: usize) -> Option<u32> { read(at).map(u32::from_le_bytes) }
fn byte(at: usize) -> Option<u8> { read::<1>(at).map(|v| v[0]) }

fn component(entity: u32, stride: u32, map: usize, pools: usize, kind: u8) -> Option<(usize, usize)> {
    let index = entity & ENTITY_INDEX;
    if index >= 0x10000 || !(u32::from(kind) + 1..=0x400).contains(&stride) {
        return None;
    }
    let slot = u16::from_le_bytes(read(map + 2 * (index * stride + u32::from(kind)) as usize)?);
    if slot == 0xffff {
        return None;
    }
    let lane = pools + 16 * usize::from(kind);
    let storage = pointer(lane)?;
    let size = usize::from_le_bytes(read(lane + 8)?);
    (1..=0x4_0000).contains(&size).then_some((storage + size * usize::from(slot), size))
}

fn occupied_vehicle(base: usize) -> Option<(usize, usize)> {
    let player = pointer(base + 0x0ab5_6e38)?;
    let ped = word(player + 0x9c)?;
    if byte(player + 0x30)? != 3 || ped & 0x003e_0000 != 0x0006_0000 {
        return None;
    }
    let stride = word(base + 0x0abb_eecc)?;
    let map = pointer(base + 0x0abb_eed8)?;
    let pools = pointer(base + 0x0abb_eee8)?;
    let veh = [(0x47, 0x10, 0x20, 0x898), (0x46, 0xdb2, 1, 0xda0)].into_iter().find_map(|(kind, flag, mask, ptr)| {
        let (c, size) = component(ped, stride, map, pools, kind)?;
        if size < ptr.max(flag) + 8 || byte(c + flag)? & mask == 0 {
            return None;
        }
        let veh = pointer(c + ptr)?;
        (byte(veh + 0x30)? == 2).then_some(veh)
    })?;
    Some((player, veh))
}

fn player_drives(base: usize) -> Option<bool> {
    let (player, veh) = occupied_vehicle(base)?;
    let model = pointer(veh + 0x20)?;
    // This pass covers land vehicles only; leave the other control modes alone.
    if byte(model + 0x99)? & 7 != 5 || !matches!(word(model + 0x1dc)?, 0 | 2 | 7 | 8) {
        return Some(false);
    }
    let vehicle = word(veh + 0x9c)?;
    if vehicle & 0x003e_0000 != 0x0004_0000 {
        return Some(false);
    }
    let registry = base + 0x0abb_f3b0 + ((vehicle >> 17) & 31) as usize * 0x238;
    let seat_kind = byte(registry + 0x77)?;
    let (seats, size) = component(vehicle, word(registry + 0x14)?, pointer(registry + 0x20)?, pointer(registry + 0x30)?, seat_kind)?;
    if size < 0x48 {
        return Some(false);
    }
    let driver = usize::from(byte(seats + 0x40)?);
    if driver > 15 || 0x48 + driver * 4 > size {
        return Some(false);
    }
    let reference = word(seats + 0x44 + driver * 4)?;
    let index = reference & ENTITY_INDEX;
    if index == ENTITY_INDEX {
        return Some(false);
    }
    let pool = pointer(base + 0x0abb_6918).or_else(|| pointer(base + 0x0abb_e7d8))?;
    let storage = pointer(pool)?;
    let size = word(pool + 8)? as usize;
    let flags = pointer(pool + 0x28)?;
    let occupied = word(pool + 0x30)?;
    let flag = word(flags + index as usize * 4)?;
    Some(
        occupied != 0 && flag & occupied == occupied
            && flag & 0x07fe_0000 == reference & 0xfffe_0000
            && (1..=0x4_0000).contains(&size) && storage + index as usize * size == player,
    )
}

pub(crate) fn is_driver() -> bool {
    let base = BASE.load(Acquire);
    base != 0 && player_drives(base).unwrap_or(false)
}

pub(crate) fn in_vehicle() -> bool {
    let base = BASE.load(Acquire);
    base != 0 && occupied_vehicle(base).is_some()
}
