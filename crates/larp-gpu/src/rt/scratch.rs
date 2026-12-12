use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_STATE_UNORDERED_ACCESS, ID3D12Resource};

const TOTAL: u64 = 16 << 20;
const LARGEST: u64 = 8 << 20;

#[derive(Default)]
struct Spares {
    buffers: Vec<(u64, ID3D12Resource)>,
    bytes: u64,
}

static SPARES: Mutex<Spares> = Mutex::new(Spares {
    buffers: Vec::new(),
    bytes: 0,
});

pub(super) struct Scratch {
    buffer: Option<ID3D12Resource>,
    capacity: u64,
    pooled: bool,
}

fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("LARP_RT_TRANSIENT_POOL").map_or(true, |value| {
            !matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "0" | "off" | "false" | "no"
            )
        })
    })
}

impl Scratch {
    pub(super) fn take(bytes: u64) -> Option<Self> {
        let pooled = enabled() && bytes <= LARGEST;
        let capacity = if pooled {
            bytes.max(64 << 10).next_power_of_two()
        } else {
            bytes
        };
        let spare = if pooled {
            let mut spares = SPARES.lock().unwrap_or_else(|e| e.into_inner());
            spares
                .buffers
                .iter()
                .position(|(size, _)| *size == capacity)
                .map(|index| {
                    let (size, resource) = spares.buffers.swap_remove(index);
                    spares.bytes -= size;
                    resource
                })
        } else {
            None
        };
        let buffer = spare.or_else(|| {
            super::buffer(
                capacity,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                "ray tracing scratch",
            )
        })?;
        Some(Self {
            buffer: Some(buffer),
            capacity,
            pooled,
        })
    }

    pub(super) fn address(&self) -> u64 {
        // The command list takes ownership of this scratch until it is done.
        unsafe {
            self.buffer
                .as_ref()
                .expect("leased scratch buffer")
                .GetGPUVirtualAddress()
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.pooled {
            return;
        }
        let mut spares = SPARES.lock().unwrap_or_else(|e| e.into_inner());
        if spares.bytes + self.capacity <= TOTAL
            && let Some(buffer) = self.buffer.take()
        {
            spares.buffers.push((self.capacity, buffer));
            spares.bytes += self.capacity;
        }
    }
}
