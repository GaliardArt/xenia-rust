// SPDX-License-Identifier: LGPL-2.1-or-later

//! The inverse transform of a block: a DCT-IV read backwards, through a complex FFT.

use std::f64::consts::PI;

pub struct Transform {
    /// exp(-i pi (8n + 1) / 8N), scaled on the way in and out by the root of the total scale.
    twiddles: Vec<(f32, f32)>,
    /// exp(-2 pi i k / (N / 2)).
    roots: Vec<(f32, f32)>,
}

fn multiply(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

impl Transform {
    pub fn new(length: usize) -> Self {
        let scale = (2.0 / length as f64 / 32768.0).sqrt();
        let point = |angle: f64, scale: f64| {
            let (sine, cosine) = angle.sin_cos();
            ((cosine * scale) as f32, (sine * scale) as f32)
        };
        let points = length / 2;
        Self {
            twiddles: (0..points)
                .map(|n| point(-PI * (8 * n + 1) as f64 / (8 * length) as f64, scale))
                .collect(),
            roots: (0..points / 2)
                .map(|k| point(-2.0 * PI * k as f64 / points as f64, 1.0))
                .collect(),
        }
    }

    pub fn apply(&self, block: &mut [f32]) {
        let length = block.len();
        let points = length / 2;
        let shift = usize::BITS - points.ilog2();
        let mut work = [(0.0_f32, 0.0_f32); super::SAMPLES_PER_FRAME / 2];
        let work = &mut work[..points];
        for (n, twiddle) in self.twiddles.iter().enumerate() {
            let input = (block[2 * n], block[length - 1 - 2 * n]);
            work[n.reverse_bits() >> shift] = multiply(input, *twiddle);
        }
        let mut half = 1;
        while half < points {
            let stride = points / (2 * half);
            for group in work.chunks_exact_mut(2 * half) {
                let (low, high) = group.split_at_mut(half);
                for (k, (a, b)) in low.iter_mut().zip(high).enumerate() {
                    let turned = multiply(*b, self.roots[k * stride]);
                    *b = (a.0 - turned.0, a.1 - turned.1);
                    *a = (a.0 + turned.0, a.1 + turned.1);
                }
            }
            half *= 2;
        }
        for (k, (value, twiddle)) in work.iter().zip(&self.twiddles).enumerate() {
            let value = multiply(*value, *twiddle);
            // Output k of the DCT-IV belongs at N - 1 - k.
            block[length - 1 - 2 * k] = value.0;
            block[2 * k] = -value.1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_definition() {
        for length in [128_usize, 256, 512] {
            let input: Vec<f32> = (0..length)
                .map(|n| ((n * n * 7 + 3 * n) % 101) as f32 - 50.0)
                .collect();
            let mut output = input.clone();
            Transform::new(length).apply(&mut output);
            for (at, value) in output.iter().enumerate() {
                let k = length - 1 - at;
                let sum: f64 = input
                    .iter()
                    .enumerate()
                    .map(|(n, value)| {
                        let angle = PI * ((2 * n + 1) * (2 * k + 1)) as f64 / (4 * length) as f64;
                        f64::from(*value) * angle.cos()
                    })
                    .sum();
                let expected = sum * 2.0 / length as f64 / 32768.0;
                assert!((f64::from(*value) - expected).abs() < 1e-6, "{length} {at}");
            }
        }
    }
}
