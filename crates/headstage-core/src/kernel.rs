//! The two inner loops. Each is written once and compiled twice on x86: for the
//! baseline instruction set and for AVX2, picked at run time. Both builds do the
//! same floating-point operations in the same order (no fused multiply-add).

use crate::filter::HEAD;

#[derive(Clone, Copy)]
pub(crate) struct Simd {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    avx2: bool,
}

impl Simd {
    pub(crate) fn detect() -> Self {
        Self {
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            avx2: std::arch::is_x86_feature_detected!("avx2"),
        }
    }

    /// `acc += x * h` over complex spectra stored as all real parts, then all imaginary parts.
    pub(crate) fn complex_mac(self, acc: &mut [f32], x: &[f32], h: &[f32]) {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if self.avx2 {
            // SAFETY: `avx2` is only true when the running CPU reports AVX2.
            return unsafe { complex_mac_avx2(acc, x, h) };
        }
        complex_mac_body(acc, x, h);
    }

    /// Direct FIR: `out[i]` gains the dot product of `taps` (newest last) with
    /// `history[i..i + HEAD]`.
    pub(crate) fn fir(self, out: &mut [f32], taps: &[f32; HEAD], history: &[f32]) {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if self.avx2 {
            // SAFETY: `avx2` is only true when the running CPU reports AVX2.
            return unsafe { fir_avx2(out, taps, history) };
        }
        fir_body(out, taps, history);
    }
}

#[inline(always)]
fn complex_mac_body(acc: &mut [f32], x: &[f32], h: &[f32]) {
    let n = acc.len() / 2;
    let (ar, ai) = acc.split_at_mut(n);
    let (xr, xi) = x.split_at(n);
    let (hr, hi) = h.split_at(n);
    let (ai, xr, xi) = (&mut ai[..n], &xr[..n], &xi[..n]);
    let (hr, hi) = (&hr[..n], &hi[..n]);
    for i in 0..n {
        ar[i] += xr[i] * hr[i] - xi[i] * hi[i];
        ai[i] += xr[i] * hi[i] + xi[i] * hr[i];
    }
}

#[inline(always)]
fn fir_body(out: &mut [f32], taps: &[f32; HEAD], history: &[f32]) {
    const LANES: usize = 16;
    for (i, o) in out.iter_mut().enumerate() {
        let window: &[f32; HEAD] = history[i..i + HEAD].try_into().expect("window length");
        let mut sum = [0.0f32; LANES];
        for (t, w) in taps.chunks_exact(LANES).zip(window.chunks_exact(LANES)) {
            for j in 0..LANES {
                sum[j] += t[j] * w[j];
            }
        }
        *o += sum.iter().sum::<f32>();
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
fn complex_mac_avx2(acc: &mut [f32], x: &[f32], h: &[f32]) {
    complex_mac_body(acc, x, h);
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
fn fir_avx2(out: &mut [f32], taps: &[f32; HEAD], history: &[f32]) {
    fir_body(out, taps, history);
}
