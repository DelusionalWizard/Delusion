use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub struct LaunchControl(PathBuf);

impl LaunchControl {
    pub fn new() -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let scratch = std::env::temp_dir();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = scratch.join(format!(
                "delusion-launch-{}-{stamp}-{id}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => {
                    return Ok(Self(path));
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn started(&self) -> bool {
        self.0.join("started").is_file()
    }

    pub fn cancelled(&self) -> bool {
        self.0.join("cancelled").is_file()
    }

    /// Both sides claim the same ticket with CREATE_NEW. Only one can
    /// succeed, even if both reach this point at the same time.
    pub fn cancel(&self) -> io::Result<bool> {
        match fs::File::create_new(self.0.join("decision")) {
            Ok(_) => {
                fs::File::create_new(self.0.join("cancelled"))?;
                Ok(true)
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(self.cancelled()),
            Err(error) => Err(error),
        }
    }
}

impl Drop for LaunchControl {
    fn drop(&mut self) {
        for name in ["decision", "cancelled", "started", "prepare.log", "prepare.log.err"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

#[cfg(test)]
#[test]
fn launch_and_cancel_cannot_both_claim_the_ticket() {
    for _ in 0..32 {
        let control = LaunchControl::new().unwrap();
        std::thread::scope(|scope| {
            let launch = scope.spawn(|| {
                if fs::File::create_new(control.path().join("decision")).is_ok() {
                    fs::File::create_new(control.path().join("started")).unwrap();
                    true
                } else {
                    false
                }
            });
            let cancelled = control.cancel().unwrap();
            assert_ne!(launch.join().unwrap(), cancelled);
            assert_eq!(control.cancelled(), cancelled);
            assert_eq!(control.started(), !cancelled);
        });
    }
}
