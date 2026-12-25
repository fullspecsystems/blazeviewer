//! FFmpeg's Fourier transform of real numbers, for the spectrogram (audio plan §7). It's in every
//! build of FFmpeg we ship, but `ffmpeg-sys-next` doesn't declare it.

use std::ffi::{c_int, c_void};

type Run = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, isize);

/// `AV_TX_FLOAT_RDFT` and `AV_TX_UNALIGNED` in libavutil/tx.h.
const FLOAT_RDFT: c_int = 6;
const UNALIGNED: u64 = 1 << 1;

extern "C" {
    fn av_tx_init(
        ctx: *mut *mut c_void,
        run: *mut Option<Run>,
        kind: c_int,
        inverse: c_int,
        len: c_int,
        scale: *const c_void,
        flags: u64,
    ) -> c_int;
    fn av_tx_uninit(ctx: *mut *mut c_void);
}

/// How strong each frequency is in a stretch of samples.
pub struct Spectrum {
    ctx: *mut c_void,
    run: Run,
    window: Vec<f32>,
    input: Vec<f32>,
    /// Real and imaginary parts, one pair more than half of the samples.
    output: Vec<[f32; 2]>,
    powers: Vec<f32>,
}

// SAFETY: used through `&mut self` only, and the context has no ties to a thread.
unsafe impl Send for Spectrum {}

impl Spectrum {
    /// For `len` samples at a time, a power of two.
    pub fn new(len: usize) -> Option<Spectrum> {
        let len = len.next_power_of_two().clamp(16, 1 << 16);
        let (mut ctx, mut run) = (std::ptr::null_mut(), None);
        // A Hann window lets half of a tone through.
        let scale = 4.0_f32 / len as f32;
        let around = |i: usize| (i as f32 * std::f32::consts::TAU / len as f32).cos();
        // SAFETY: `scale` is a float, which is what this type reads from there, and lives long enough.
        let result = unsafe {
            let scale = (&raw const scale).cast();
            av_tx_init(
                &mut ctx,
                &mut run,
                FLOAT_RDFT,
                0,
                len as c_int,
                scale,
                UNALIGNED,
            )
        };
        Some(Spectrum {
            ctx,
            run: run.filter(|_| result >= 0)?,
            window: (0..len).map(|i| 0.5 - 0.5 * around(i)).collect(),
            input: vec![0.0; len],
            output: vec![[0.0; 2]; len / 2 + 1],
            powers: vec![0.0; len / 2 + 1],
        })
    }

    pub fn len(&self) -> usize {
        self.input.len()
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// The square of each frequency's amplitude: 1 for a full-scale tone. The first is 0 Hz, and the
    /// last half of the sample rate. `samples` has to be `len()` long.
    pub fn powers(&mut self, samples: &[f32]) -> &[f32] {
        let given = samples.len().min(self.input.len());
        self.input[given..].fill(0.0);
        let windowed = self.window.iter().zip(&samples[..given]);
        for (to, (w, s)) in self.input.iter_mut().zip(windowed) {
            *to = w * s;
        }
        // SAFETY: the transform reads `len` floats and writes `len / 2 + 1` pairs, as large as the two
        // buffers are. Neither has to be aligned.
        unsafe {
            let input = self.input.as_mut_ptr().cast();
            let output = self.output.as_mut_ptr().cast();
            (self.run)(self.ctx, output, input, size_of::<f32>() as isize);
        }
        for (to, [re, im]) in self.powers.iter_mut().zip(&self.output) {
            *to = re * re + im * im;
        }
        &self.powers
    }
}

impl Drop for Spectrum {
    fn drop(&mut self) {
        // SAFETY: made in `new`, freed once.
        unsafe { av_tx_uninit(&mut self.ctx) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_is_where_it_belongs() {
        let mut spectrum = Spectrum::new(2048).unwrap();
        assert_eq!(spectrum.len(), 2048);
        for bin in [8, 100, 1000] {
            let turn = std::f32::consts::TAU * bin as f32 / 2048.0;
            let tone: Vec<f32> = (0..2048).map(|i| (i as f32 * turn).sin() * 0.5).collect();
            let powers = spectrum.powers(&tone);
            assert_eq!(powers.len(), 1025);
            let most = (0..1025).max_by(|&a, &b| powers[a].total_cmp(&powers[b]));
            assert_eq!(most, Some(bin));
            assert!((powers[bin].sqrt() - 0.5).abs() < 0.001, "{}", powers[bin]);
            let far = powers.iter().enumerate();
            let far = far.filter(|(i, _)| i.abs_diff(bin) > 2).map(|(_, &p)| p);
            assert!(far.fold(0.0, f32::max) < 1e-9);
        }
        assert!(spectrum.powers(&[]).iter().all(|&p| p == 0.0));
    }

    /// `cargo test -p blaze-decode --release --features ffprobe -- --ignored fft_speed --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn fft_speed() {
        let mut spectrum = Spectrum::new(2048).unwrap();
        let noise: Vec<f32> = (0..2048_u32)
            .map(|i| (i * 7919 % 1000) as f32 / 1000.0)
            .collect();
        let hour = 44_100 * 3600 / 1024;
        let began = std::time::Instant::now();
        let sum: f32 = (0..hour).map(|_| spectrum.powers(&noise)[7]).sum();
        println!("an hour of 44.1 kHz: {:?} ({sum})", began.elapsed());
    }
}
