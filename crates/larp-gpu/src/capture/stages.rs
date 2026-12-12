//! F7 in a capture session selects one DLSS evaluation. Its two copies stay on the
//! evaluating list. Match the list's recording ID at submission, since the title can
//! record lists ahead of the next present. The selected present waits for the copies.
use std::ffi::c_void;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::host::HostList;

type Readback = (ID3D12Resource, D3D12_PLACED_SUBRESOURCE_FOOTPRINT);
static DIRECTORY: OnceLock<Option<PathBuf>> = OnceLock::new();
static ARMED: AtomicBool = AtomicBool::new(false);
static RECORDED: AtomicU64 = AtomicU64::new(0);
static SUBMITTED: AtomicBool = AtomicBool::new(false);
static PAIR: Mutex<Option<Pair>> = Mutex::new(None);

fn directory() -> Option<&'static Path> {
    DIRECTORY
        .get_or_init(|| std::env::var_os("LARP_STAGE_CAPTURE").map(PathBuf::from))
        .as_deref()
}

pub fn enabled() -> bool {
    directory().is_some()
}

pub fn arm() {
    ARMED.store(true, Ordering::Release);
    tracing::info!("stage capture: waiting for a DLSS evaluation");
}

pub(crate) struct Pair {
    input: Readback,
    output: Readback,
}

pub(crate) fn input(list: &HostList, color: *mut c_void) -> Option<Readback> {
    if !ARMED.load(Ordering::Relaxed) || !ARMED.swap(false, Ordering::AcqRel) {
        return None;
    }
    let host = crate::host::host()?;
    // SAFETY: the resource supplied to this evaluation is live on the open list.
    let texture = unsafe { ID3D12Resource::from_raw_borrowed(&color) }?;
    // The layer gives shader-read inputs a generic-read layout including copy source.
    let read = super::read_back(&host.device, &list.list, texture)?;
    list.hold(Box::new(read.0.clone()));
    Some(read)
}

pub(crate) fn output(list: &HostList, input: Readback, out: *mut c_void) {
    let Some(host) = crate::host::host() else {
        return;
    };
    // SAFETY: the evaluation just wrote this live UAV.
    let Some(texture) = (unsafe { ID3D12Resource::from_raw_borrowed(&out) }) else {
        return;
    };
    use crate::barriers::{ACCESS_COPY_SOURCE, around, record_textures, state_layout};
    let [there, back] = around(texture, [0; 6], state_layout(0x8), ACCESS_COPY_SOURCE);
    record_textures(&list.list, &[there]);
    let read = super::read_back(&host.device, &list.list, texture);
    record_textures(&list.list, &[back]);
    let Some(output) = read else {
        tracing::warn!("stage capture: could not allocate the output readback");
        return;
    };
    list.hold(Box::new(output.0.clone()));
    let mut pair = PAIR.lock().unwrap_or_else(|e| e.into_inner());
    if SUBMITTED.load(Ordering::Acquire) {
        return;
    }
    *pair = Some(Pair { input, output });
    RECORDED.store(list.id(), Ordering::Release);
}

pub(crate) fn submitted(lists: &[&HostList]) {
    let id = RECORDED.load(Ordering::Acquire);
    if id != 0 && lists.iter().any(|list| list.id() == id) {
        let _guard = PAIR.lock().unwrap_or_else(|e| e.into_inner());
        if RECORDED
            .compare_exchange(id, 0, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            SUBMITTED.store(true, Ordering::Release);
        }
    }
}

pub(crate) fn for_present() -> Option<Pair> {
    if !SUBMITTED.load(Ordering::Acquire) {
        return None;
    }
    let mut pair = PAIR.lock().unwrap_or_else(|e| e.into_inner());
    SUBMITTED.store(false, Ordering::Release);
    pair.take()
}

impl Pair {
    pub(crate) fn save(self, frame: u64, presented: Readback) {
        let Some(folder) = directory() else { return };
        let result = (|| -> io::Result<()> {
            std::fs::create_dir_all(folder)?;
            for (stage, read) in [
                ("1-input", self.input),
                ("2-output", self.output),
                ("3-presented", presented),
            ] {
                write_dds(&folder.join(format!("frame-{frame}-{stage}.dds")), read)?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => tracing::info!(
                frame,
                "stage capture: three full-resolution DDS images saved"
            ),
            Err(e) => tracing::warn!(frame, error = %e, "stage capture: incomplete"),
        }
    }
}

// Preserve the original channel precision and omit only D3D12's row padding.
fn write_dds(path: &Path, (buffer, footprint): Readback) -> io::Result<()> {
    let f = footprint.Footprint;
    let format = f.Format.0 as u32;
    let bytes = match format {
        1..=4 => 16,
        9..=14 => 8,
        23..=32 | 67 | 87..=93 => 4,
        _ => {
            return Err(io::Error::other(format!(
                "unsupported colour format {format}"
            )));
        }
    };
    let row = f.Width as usize * bytes;
    let stride = f.RowPitch as usize;
    let height = f.Height as usize;
    let offset = footprint.Offset as usize;
    // SAFETY: buffer is a live committed readback resource. Host::execute waited
    // for the present's copy and all preceding submissions before save was called.
    let size = unsafe { buffer.GetDesc() }.Width as usize;
    if height == 0 || row > stride || offset + (height - 1) * stride + row > size {
        return Err(io::Error::other("invalid colour readback footprint"));
    }
    let mut file = BufWriter::new(File::create(path)?);
    file.write_all(b"DDS ")?;
    let mut header = [0u32; 36];
    header[0..5].copy_from_slice(&[124, 0x100f, f.Height, f.Width, row as u32]);
    header[18..21].copy_from_slice(&[32, 4, u32::from_le_bytes(*b"DX10")]);
    header[26] = 0x1000;
    header[31..36].copy_from_slice(&[format, 3, 0, 1, 0]);
    for value in header {
        file.write_all(&value.to_le_bytes())?;
    }
    let mut data = std::ptr::null_mut();
    unsafe { buffer.Map(0, None, Some(&mut data)) }.map_err(io::Error::other)?;
    let result = (0..height).try_for_each(|y| {
        // SAFETY: the range above was checked against the mapped allocation.
        let pixels =
            unsafe { std::slice::from_raw_parts(data.cast::<u8>().add(offset + y * stride), row) };
        file.write_all(pixels)
    });
    unsafe { buffer.Unmap(0, None) };
    result.and_then(|()| file.flush())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};

    #[test]
    #[ignore = "requires a D3D12 device"]
    fn dds_preserves_pixels_but_omits_row_padding() {
        let mut device: Option<ID3D12Device> = None;
        unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.unwrap();
        let device = device.unwrap();
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_READBACK,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: 264,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut buffer,
            )
        }
        .unwrap();
        let buffer = buffer.unwrap();
        let mut data = std::ptr::null_mut();
        unsafe {
            buffer.Map(0, None, Some(&mut data)).unwrap();
            std::ptr::write_bytes(data.cast::<u8>(), 1, 8);
            std::ptr::write_bytes(data.cast::<u8>().add(256), 2, 8);
            buffer.Unmap(0, None);
        }
        let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                Width: 2,
                Height: 2,
                Depth: 1,
                RowPitch: 256,
            },
        };
        let path = std::env::temp_dir().join(format!("larp-stage-test-{}.dds", std::process::id()));
        write_dds(&path, (buffer, footprint)).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(&bytes[..4], b"DDS ");
        assert_eq!(&bytes[128..132], &28u32.to_le_bytes());
        assert_eq!(&bytes[148..], &[[1; 8], [2; 8]].concat());
    }
}
