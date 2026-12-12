//! One-shot compatibility test for the reported safehouse TV script fault.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};
use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
use windows_sys::Win32::System::Diagnostics::Debug::{AddVectoredExceptionHandler, CONTEXT, EXCEPTION_POINTERS};

const TITLE: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const READ_RVA: usize = 0x3de5030;
const READ_AND_JUMP: [u8; 7] = [0x8b, 0x12, 0xe9, 0xab, 0x2d, 0, 0];
const NULL_FIELD: u64 = 0x2c;
const CONTINUE_SEARCH: i32 = 0;
const CONTINUE_EXECUTION: i32 = -1;

static READ: AtomicUsize = AtomicUsize::new(0);
static RECOVERED: AtomicBool = AtomicBool::new(false);

/// Arms the test on the supported title image. Install before the title runs.
///
/// # Safety
/// If the hash matches, `base` must be the live mapped title image.
pub unsafe fn install(hash: &str, base: usize) {
    if !std::env::var_os("LARP_TV_MINIGAME_TEST").is_some_and(|v| v == "1") {
        return;
    }
    if hash != TITLE {
        tracing::warn!("TV minigame test: unsupported title image");
        return;
    }
    let read = base + READ_RVA;
    // SAFETY: the supported image contains the read and its successor.
    if unsafe { std::slice::from_raw_parts(read as *const u8, READ_AND_JUMP.len()) } != READ_AND_JUMP {
        tracing::warn!("TV minigame test: script instruction signature did not match");
        return;
    }
    READ.store(read, Release);
    // SAFETY: the handler and the matching title code live for the process.
    if unsafe { AddVectoredExceptionHandler(1, Some(handle)) }.is_null() {
        READ.store(0, Release);
        tracing::warn!("TV minigame test: could not install the fault handler");
        return;
    }
    tracing::info!("TV minigame test: armed one recovery for the matching script read");
    // Keep log I/O out of the exception handler.
    if let Err(error) = std::thread::Builder::new().name("larp-tv-minigame".into()).spawn(|| {
        while !RECOVERED.load(Acquire) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        tracing::warn!("TV minigame test: substituted zero for the missing script field at +0x3de5030");
    }) {
        tracing::warn!(%error, "TV minigame test: recovery reporting thread could not start");
    }
}

fn matches_read(context: &CONTEXT, read: usize) -> bool {
    read != 0
        && context.Rip == read as u64
        && context.Rdx == NULL_FIELD
        && context.Rax == 0x190700f1
        && context.Rbx == 0xf1
        && context.Rdi == u64::MAX - 15
        && context.R13.checked_sub(context.Rbp) == Some(0x90)
}

fn recover_read(context: &mut CONTEXT) {
    // The next instruction jumps to a store of EDX into the same script
    // stack slot. Let that instruction run, using zero for the missing field.
    context.Rdx = 0;
    context.Rip += 2;
}

unsafe extern "system" fn handle(pointers: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: Windows supplies the exception record and writable context.
    let pointers = unsafe { &mut *pointers };
    let record = unsafe { &*pointers.ExceptionRecord };
    if record.ExceptionCode != EXCEPTION_ACCESS_VIOLATION as i32
        || record.NumberParameters < 2
        || record.ExceptionInformation[0] != 0
        || record.ExceptionInformation[1] != NULL_FIELD as usize
    {
        return CONTINUE_SEARCH;
    }
    let context = unsafe { &mut *pointers.ContextRecord };
    if !matches_read(context, READ.load(Acquire)) || RECOVERED.swap(true, AcqRel) {
        return CONTINUE_SEARCH;
    }
    recover_read(context);
    CONTINUE_EXECUTION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_reported_script_read_matches_and_resumes_at_its_jump() {
        let read = 0x143de5030;
        let mut context = CONTEXT {
            Rip: read as u64, Rdx: 0x2c, Rax: 0x190700f1, Rbx: 0xf1,
            Rdi: u64::MAX - 15, Rbp: 0x1000, R13: 0x1090, Rcx: 0x2000,
            ..Default::default()
        };
        assert!(!matches_read(&context, read + 2));
        assert!(matches_read(&context, read));
        recover_read(&mut context);
        assert_eq!((context.Rip, context.Rdx, context.Rcx), (read as u64 + 2, 0, 0x2000));
        assert!(!matches_read(&context, read));
    }
}
