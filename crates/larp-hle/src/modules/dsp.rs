//! The console's audio DSP (`chad.dll`): streams that convolve blocks of
//! float samples with an impulse response (reverb), or run other block
//! transforms, on a coprocessor.
//!
//! A title connects once with a memory block for the DSP, activates
//! streams, and submits one command per block (gains, an input and an
//! output buffer). Activation hands back a status block whose second word is
//! the ticket of the last completed command and whose fourth is its result;
//! the title checks it one block later and treats a late command as an
//! overrun. Commands complete when submitted here.
//!
//! Mono convolutions of 1024-frame blocks are computed on the CPU ([`conv`]):
//! the only streams the title activates (one wet-only convolution on each
//! channel of its two reverb submixes; four 256-frame mixer blocks make one
//! command, gains 1 and 1, input and output apart). The impulse response is
//! the title's wave asset as stored, in the coprocessor's own layout:
//! 2048-float partitions of interleaved complex bins (a last partition
//! starting with the word 0xFFFFACE1 is a marker, not response), convolved
//! with a ring of the input blocks' spectra. The title's code computes no
//! transform, so the layout is read off the assets, not off the code.
// shortcut: stereo and 512-frame convolutions, and the other block
// transforms, are not computed (the title activates none); their outputs
// are zeros. A command is computed where it is submitted, on the title's
// mixer thread.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::sync::Mutex;

use super::xasync::E_INVALIDARG;
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;

const CONVOLUTION: u32 = 1;
/// Option bits that need a stereo stream, and one convolution refuses.
const STEREO_OPTIONS: u32 = 2 | 8;
const NOT_FOR_CONVOLUTION: u32 = 4;

pub struct Dsp {
    max_streams: u32,
    active: Mutex<u32>,
}

/// What activation describes.
#[repr(C, packed)]
pub struct StreamDesc {
    kind: u32,
    options: u32,
    frames: u32,
    channels: u32,
    ir_floats: u32,
    ir: *const f32,
}

/// The status block a stream's owner polls.
#[repr(C)]
pub struct Status {
    submitted: u32,
    completed: u32,
    reserved: u32,
    result: HRESULT,
}

pub struct Stream {
    dsp: *mut Dsp,
    frames: u32,
    channels: u32,
    status: Box<Status>,
    /// A mono convolution of 1024-frame blocks, computed here ([`conv`]);
    /// `None` for every other stream, whose output is silence.
    conv: Option<conv::Convolver>,
}

/// CPU convolution of mono 1024-frame blocks with a partitioned
/// frequency-domain impulse response.
pub mod conv {
    use std::sync::OnceLock;

    /// Supported transform block sizes (`512` and `1024`).
    pub const BLOCK_512: usize = 512;
    pub const BLOCK: usize = 1024;
    /// The first word of a trailing partition that is not response.
    const MARKER: u32 = 0xFFFF_ACE1;

    type C = (f32, f32);

    struct Fft {
        n: usize,
        /// `(cos, sin)` of 2πk/N for k in 0..N/2.
        twiddles: Vec<C>,
        reversed: Vec<u32>,
    }

    fn build_fft(n: usize) -> Fft {
        let bits = n.trailing_zeros();
        Fft {
            n,
            twiddles: (0..n / 2)
                .map(|k| {
                    let a = 2.0 * std::f64::consts::PI * k as f64 / n as f64;
                    (a.cos() as f32, a.sin() as f32)
                })
                .collect(),
            reversed: (0..n as u32).map(|i| i.reverse_bits() >> (32 - bits)).collect(),
        }
    }

    fn fft(block: usize) -> Option<&'static Fft> {
        static FFT_512: OnceLock<Fft> = OnceLock::new();
        static FFT_1024: OnceLock<Fft> = OnceLock::new();
        match block {
            BLOCK_512 => Some(FFT_512.get_or_init(|| build_fft(2 * BLOCK_512))),
            BLOCK => Some(FFT_1024.get_or_init(|| build_fft(2 * BLOCK))),
            _ => None,
        }
    }

    impl Fft {
        /// In place, unnormalized: forward with e^(-2πi kn/N), inverse
        /// with e^(+2πi kn/N).
        fn run(&self, buf: &mut [C], inverse: bool) {
            let n = self.n;
            for i in 0..n {
                let j = self.reversed[i] as usize;
                if i < j {
                    buf.swap(i, j);
                }
            }
            let mut len = 2;
            while len <= n {
                let half = len / 2;
                let step = n / len;
                for start in (0..n).step_by(len) {
                    for j in 0..half {
                        let (c, s) = self.twiddles[j * step];
                        let (wr, wi) = if inverse { (c, s) } else { (c, -s) };
                        let (br, bi) = buf[start + j + half];
                        let t = (br * wr - bi * wi, br * wi + bi * wr);
                        let a = buf[start + j];
                        buf[start + j] = (a.0 + t.0, a.1 + t.1);
                        buf[start + j + half] = (a.0 - t.0, a.1 - t.1);
                    }
                }
                len *= 2;
            }
        }
    }

    /// Partitioned FFT convolver for one mono channel of `block` frames (`N = 2 * block`).
    pub struct Convolver {
        block: usize,
        /// The response's partitions, `2 * block` floats each.
        ir: Vec<f32>,
        /// The last `partitions` input spectra (bins 0..block, interleaved),
        /// the newest at `pos`.
        ring: Vec<f32>,
        pos: usize,
        partitions: usize,
        work: Vec<C>,
        acc: Vec<C>,
    }

    impl Convolver {
        /// From the title's impulse response for `block` frames (512 or 1024);
        /// `None` if `block` is unsupported or `ir` holds no whole partition.
        pub fn new(block: usize, ir: &[f32]) -> Option<Self> {
            fft(block)?;
            let n = 2 * block;
            let mut partitions = ir.len() / n;
            if partitions > 0 && ir[(partitions - 1) * n].to_bits() == MARKER {
                partitions -= 1;
            }
            (partitions > 0).then(|| Self {
                block,
                ir: ir[..partitions * n].to_vec(),
                ring: vec![0.0; partitions * n],
                pos: 0,
                partitions,
                work: vec![(0.0, 0.0); n],
                acc: vec![(0.0, 0.0); block],
            })
        }

        pub fn block(&self) -> usize {
            self.block
        }

        /// One block: `output` is the convolution's newest `block` samples,
        /// scaled by the gain ramping from `gains[0]` to `gains[1]`.
        pub fn process(&mut self, input: &[f32], gains: [f32; 2], output: &mut [f32]) {
            let block = self.block;
            let n = 2 * block;
            let fft = fft(block).expect("validated in Convolver::new");
            let work = &mut self.work;
            for (w, &x) in work[..block].iter_mut().zip(&input[..block]) {
                *w = (x, 0.0);
            }
            work[block..].fill((0.0, 0.0));
            fft.run(work, false);
            let slot = &mut self.ring[self.pos * n..][..n];
            for (b, &(re, im)) in work[..block].iter().enumerate() {
                slot[2 * b] = re;
                slot[2 * b + 1] = im;
            }

            self.acc.fill((0.0, 0.0));
            for k in 0..self.partitions {
                let t = (self.pos + self.partitions - k) % self.partitions;
                let x = &self.ring[t * n..][..n];
                let h = &self.ir[k * n..][..n];
                for (b, acc) in self.acc.iter_mut().enumerate() {
                    let (xr, xi) = (x[2 * b], x[2 * b + 1]);
                    let (hr, hi) = (h[2 * b], h[2 * b + 1]);
                    acc.0 += xr * hr - xi * hi;
                    acc.1 += xr * hi + xi * hr;
                }
            }

            work[..block].copy_from_slice(&self.acc);
            work[block] = (0.0, 0.0);
            for b in 1..block {
                let (re, im) = self.acc[b];
                work[n - b] = (re, -im);
            }
            fft.run(work, true);

            let scale = 2.0 / n as f32;
            let [g0, g1] = gains;
            for (i, out) in output[..block].iter_mut().enumerate() {
                let g = g0 + (g1 - g0) * i as f32 / block as f32;
                *out = work[block + i].0 * scale * g;
            }
            self.pos = (self.pos + 1) % self.partitions;
        }
    }
}

/// One block of work.
#[repr(C)]
pub struct Command {
    gains: [f32; 2],
    input: *const f32,
    output: *mut f32,
    reserved: u64,
}

pub extern "system" fn XDspConnectWithMaximumStreamLimit(
    base: *mut c_void,
    base_length: u32,
    ir_seconds: u32,
    max_streams: u32,
    max_channels: u32,
    out: *mut *mut Dsp,
) -> HRESULT {
    if base.is_null()
        || !(0x1_0000..=0x1F40_0000).contains(&base_length)
        || ir_seconds > 0x80
        || max_streams > 0x100
        || max_channels > 2
    {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return E_POINTER;
    }
    tracing::debug!(
        base_length,
        ir_seconds,
        max_streams,
        max_channels,
        "audio DSP: connected"
    );
    let dsp = Box::new(Dsp {
        max_streams,
        active: Mutex::new(0),
    });
    // SAFETY: checked non-null.
    unsafe { out.write(Box::into_raw(dsp)) };
    S_OK
}

pub extern "system" fn XDspDisconnect(dsp: *mut Dsp) -> HRESULT {
    if dsp.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspConnectWithMaximumStreamLimit`; disconnected
    // once, after its streams.
    drop(unsafe { Box::from_raw(dsp) });
    S_OK
}

fn valid(desc: &StreamDesc) -> bool {
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    let shape = if kind == CONVOLUTION {
        (1..=2).contains(&channels)
            && matches!(frames, 0x200 | 0x400)
            && options & NOT_FOR_CONVOLUTION == 0
    } else {
        channels == 1 && matches!(frames, 0x200 | 0x400 | 0x800)
    };
    shape && (options & STEREO_OPTIONS == 0 || channels == 2)
}

pub extern "system" fn XDspActivate(
    dsp: *mut Dsp,
    desc: *const StreamDesc,
    status: *mut *const Status,
    stream: *mut *mut Stream,
) -> HRESULT {
    if status.is_null() || stream.is_null() {
        return E_POINTER;
    }
    if dsp.is_null() || desc.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the title passes its description.
    let desc = unsafe { &*desc };
    if !valid(desc) {
        return E_INVALIDARG;
    }
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    tracing::trace!(
        kind,
        options,
        frames,
        channels,
        "audio DSP stream: activated"
    );
    {
        // SAFETY: a connection from `XDspConnectWithMaximumStreamLimit`.
        let dsp = unsafe { &*dsp };
        let mut active = dsp.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active >= dsp.max_streams {
            return E_OUTOFMEMORY;
        }
        *active += 1;
    }
    let conv = if kind == CONVOLUTION && channels == 1 {
        let (ir, ir_floats) = (desc.ir, desc.ir_floats);
        // SAFETY: the title's impulse response, `ir_floats` floats, read
        // (copied) here at activation as the hardware takes it.
        let ir = (!ir.is_null() && ir_floats != 0)
            .then(|| unsafe { std::slice::from_raw_parts(ir, ir_floats as usize) });
        ir.and_then(|s| conv::Convolver::new(frames as usize, s))
    } else {
        None
    };
    let new = Box::new(Stream {
        dsp,
        conv,
        frames: desc.frames,
        channels: desc.channels,
        status: Box::new(Status {
            submitted: 0,
            completed: 0,
            reserved: 0,
            result: S_OK,
        }),
    });
    // SAFETY: checked non-null.
    unsafe {
        status.write(&*new.status);
        stream.write(Box::into_raw(new));
    }
    S_OK
}

pub extern "system" fn XDspDeactivate(stream: *mut Stream) -> HRESULT {
    if stream.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspActivate`; deactivated once.
    let stream = unsafe { Box::from_raw(stream) };
    // SAFETY: the connection outlives its streams.
    let dsp = unsafe { &*stream.dsp };
    *dsp.active.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    S_OK
}

/// Completes the command at once: a mono 1024-frame convolution's output is
/// computed ([`conv`]); any other stream's is silence.
pub extern "system" fn XDspSubmitCommand(
    stream: *mut Stream,
    command: *const Command,
    ticket: *mut u32,
) -> HRESULT {
    if stream.is_null() || command.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a stream from `XDspActivate`, the title's command.
    let (stream, command) = unsafe { (&mut *stream, &*command) };
    if !command.output.is_null() {
        if let (Some(c), false) = (stream.conv.as_mut(), command.input.is_null()) {
            let block = c.block();
            // SAFETY: the title's input and output buffers each hold one
            // block of the stream (`block` mono frames) and are apart.
            let (input, output) = unsafe {
                (
                    std::slice::from_raw_parts(command.input, block),
                    std::slice::from_raw_parts_mut(command.output, block),
                )
            };
            c.process(input, command.gains, output);
        } else if !command.input.is_null() {
            // Dry pass-through scaled by the gain ramp when no convolver applies
            // (e.g. non-convolution or multi-channel streams) instead of silencing audio.
            let frames = stream.frames as usize;
            let channels = stream.channels as usize;
            let samples = frames * channels;
            let [g0, g1] = command.gains;
            // SAFETY: the title's input and output buffers each hold one block of the stream.
            unsafe {
                if command.input == command.output.cast_const() {
                    let output = std::slice::from_raw_parts_mut(command.output, samples);
                    for f in 0..frames {
                        let g = g0 + (g1 - g0) * f as f32 / frames.max(1) as f32;
                        for ch in 0..channels {
                            output[f * channels + ch] *= g;
                        }
                    }
                } else {
                    let input = std::slice::from_raw_parts(command.input, samples);
                    let output = std::slice::from_raw_parts_mut(command.output, samples);
                    for f in 0..frames {
                        let g = g0 + (g1 - g0) * f as f32 / frames.max(1) as f32;
                        for ch in 0..channels {
                            output[f * channels + ch] = input[f * channels + ch] * g;
                        }
                    }
                }
            }
        } else {
            let samples = (stream.frames * stream.channels) as usize;
            // SAFETY: the title's output buffer holds one block of the stream.
            unsafe { std::ptr::write_bytes(command.output, 0, samples) };
        }
    }
    // The output is written before the status says the command completed.
    std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
    let status = &mut *stream.status;
    let next = status.submitted.wrapping_add(1);
    // SAFETY: the status block is read by title code on other threads.
    unsafe {
        std::ptr::write_volatile(&mut status.submitted, next);
        std::ptr::write_volatile(&mut status.result, S_OK);
        std::ptr::write_volatile(&mut status.completed, next);
    }
    if !ticket.is_null() {
        // SAFETY: optional out parameter.
        unsafe { ticket.write(next) };
    }
    S_OK
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dsp",
        dlls: &["chad.dll"],
        exports: vec![
            hle_export!(XDspConnectWithMaximumStreamLimit),
            hle_export!(XDspDisconnect),
            hle_export!(XDspActivate),
            hle_export!(XDspDeactivate),
            hle_export!(XDspSubmitCommand),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convolver_supports_512_and_1024_blocks() {
        for block in [conv::BLOCK_512, conv::BLOCK] {
            let mut ir = vec![0.0f32; 2 * block];
            // Shift by `block` samples with 0.5 amplitude (matching the pre-scaled asset format).
            for b in 0..block {
                ir[2 * b] = if b % 2 == 0 { 0.5 } else { -0.5 };
            }
            let mut c = conv::Convolver::new(block, &ir).expect("supported block size");
            assert_eq!(c.block(), block);
            let mut input = vec![0.0f32; block];
            input[0] = 1.0;
            input[7] = -0.5;
            let mut output = vec![0.0f32; block];
            c.process(&input, [1.0, 1.0], &mut output);
            assert!((output[0] - 1.0).abs() < 2e-3, "block {block} impulse[0]={}", output[0]);
            assert!((output[7] + 0.5).abs() < 2e-3, "block {block} impulse[7]={}", output[7]);
        }
        assert!(conv::Convolver::new(256, &vec![0.0; 512]).is_none());
    }

    #[test]
    fn submit_command_non_convolution_passes_gain_scaled_audio() {
        let mut dsp = Dsp {
            max_streams: 4,
            active: Mutex::new(1),
        };
        let mut stream = Stream {
            dsp: &mut dsp,
            frames: 4,
            channels: 2,
            status: Box::new(Status {
                submitted: 0,
                completed: 0,
                reserved: 0,
                result: S_OK,
            }),
            conv: None,
        };
        let input = [1.0f32, -1.0, 0.5, 0.25, -0.5, 0.5, 0.0, 1.0];
        let mut output = [0.0f32; 8];
        let cmd = Command {
            gains: [0.5, 0.5],
            input: input.as_ptr(),
            output: output.as_mut_ptr(),
            reserved: 0,
        };
        let mut ticket = 0;
        let hr = XDspSubmitCommand(&mut stream, &cmd, &mut ticket);
        assert_eq!(hr, S_OK);
        assert_eq!(ticket, 1);
        assert_eq!(output, [0.5, -0.5, 0.25, 0.125, -0.25, 0.25, 0.0, 0.5]);
    }
}
