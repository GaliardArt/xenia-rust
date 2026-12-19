//! Independent proof of a textured triangle-strip draw: which pixels the strip covers and what
//! color each one must show, computed from the guest's own vertex outputs and texture, never from
//! the host readback.
//!
//! The reference is closed-form for the one accepted pixel shader (a plain nearest `tfetch2D` of
//! interpolator 0 written to color 0): affine UV interpolation (every vertex has `w = 1`), the
//! texel at `floor(uv * size)`. Any pixel or texel the geometry leaves undecided is an error, so a
//! proof can never silently pass on a rounding coin toss.

use crate::sampled_texture::SampledTexture;

/// How close to an edge (in barycentric units) a pixel center may be before it is undecided.
const EDGE_EPSILON: f64 = 1e-6;
/// How close a scaled texture coordinate may be to a texel boundary before it is undecided.
const TEXEL_EPSILON: f64 = 1e-4;

#[derive(Clone, Copy, Debug)]
pub struct TexturedStrip<'a> {
    /// Window-space XY of the four strip vertices (pixels).
    pub screen: [[f64; 2]; 4],
    pub uv: [[f64; 2]; 4],
    pub texture: &'a SampledTexture<'a>,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexturedStripProofError {
    InvalidSize,
    /// A pixel center sits on an outer edge of the strip (covered or not is a fill-rule call).
    UndecidedCoverage {
        x: u32,
        y: u32,
    },
    /// A texture coordinate lands on a texel boundary.
    UndecidedTexel {
        x: u32,
        y: u32,
    },
    DegenerateTriangle,
    PixelMismatch {
        x: u32,
        y: u32,
    },
    NothingCovered,
}

fn barycentric(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<[f64; 3]> {
    let det = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let l0 = ((b[1] - c[1]) * (p[0] - c[0]) + (c[0] - b[0]) * (p[1] - c[1])) / det;
    let l1 = ((c[1] - a[1]) * (p[0] - c[0]) + (a[0] - c[0]) * (p[1] - c[1])) / det;
    Some([l0, l1, 1.0 - l0 - l1])
}

/// Expected color of every pixel (`None` where the strip does not reach it), row-major.
pub fn reference_textured_strip(
    strip: &TexturedStrip<'_>,
) -> Result<Vec<Option<[u8; 4]>>, TexturedStripProofError> {
    let (width, height) = (strip.width, strip.height);
    let texture = strip.texture;
    if width == 0
        || height == 0
        || texture.width == 0
        || texture.height == 0
        || texture.rgba8.len() as u64 != u64::from(texture.width) * u64::from(texture.height) * 4
    {
        return Err(TexturedStripProofError::InvalidSize);
    }
    // A strip of four vertices is the triangles (0, 1, 2) and (1, 3, 2).
    let triangles = [[0_usize, 1, 2], [1, 3, 2]];
    let mut out = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height {
        for x in 0..width {
            let p = [f64::from(x) + 0.5, f64::from(y) + 0.5];
            let mut strictly = None;
            let mut touching = 0;
            for (index, triangle) in triangles.iter().enumerate() {
                let [a, b, c] = triangle.map(|v| strip.screen[v]);
                let bary =
                    barycentric(p, a, b, c).ok_or(TexturedStripProofError::DegenerateTriangle)?;
                let min = bary.iter().copied().fold(f64::INFINITY, f64::min);
                if min > EDGE_EPSILON {
                    strictly = Some((index, bary));
                }
                if min >= -EDGE_EPSILON {
                    touching += 1;
                }
            }
            let chosen = match (strictly, touching) {
                (Some(found), _) => Some(found),
                // On the diagonal both triangles touch the point and they agree on its UV.
                (None, 2) => {
                    let [a, b, c] = triangles[0].map(|v| strip.screen[v]);
                    barycentric(p, a, b, c).map(|bary| (0, bary))
                }
                (None, 0) => None,
                (None, _) => return Err(TexturedStripProofError::UndecidedCoverage { x, y }),
            };
            let Some((index, bary)) = chosen else {
                out.push(None);
                continue;
            };
            let [va, vb, vc] = triangles[index];
            let mut uv = [0.0_f64; 2];
            for (lane, value) in uv.iter_mut().enumerate() {
                *value = bary[0] * strip.uv[va][lane]
                    + bary[1] * strip.uv[vb][lane]
                    + bary[2] * strip.uv[vc][lane];
            }
            let mut texel = [0_usize; 2];
            for (lane, size) in [texture.width, texture.height].into_iter().enumerate() {
                let scaled = uv[lane] * f64::from(size);
                let fraction = scaled - scaled.floor();
                if fraction < TEXEL_EPSILON || fraction > 1.0 - TEXEL_EPSILON {
                    return Err(TexturedStripProofError::UndecidedTexel { x, y });
                }
                texel[lane] = (scaled.floor().max(0.0) as usize).min(size as usize - 1);
            }
            let at = (texel[1] * texture.width as usize + texel[0]) * 4;
            out.push(Some(
                texture.rgba8[at..at + 4].try_into().expect("RGBA8 texel"),
            ));
        }
    }
    Ok(out)
}

/// Prove a readback of the strip drawn over a target that held `sentinel` everywhere: covered
/// pixels show the reference texel exactly, every other pixel still shows the sentinel. Returns
/// the covered flags (row-major), derived from geometry only.
pub fn verify_textured_strip_readback(
    strip: &TexturedStrip<'_>,
    sentinel: [u8; 4],
    pixels: &[u8],
) -> Result<Vec<bool>, TexturedStripProofError> {
    let expected = reference_textured_strip(strip)?;
    if pixels.len() != expected.len() * 4 {
        return Err(TexturedStripProofError::InvalidSize);
    }
    let width = strip.width as usize;
    let mut covered = Vec::with_capacity(expected.len());
    for (index, want) in expected.iter().enumerate() {
        let actual = &pixels[index * 4..index * 4 + 4];
        let (x, y) = ((index % width) as u32, (index / width) as u32);
        match want {
            Some(color) if actual == color.as_slice() => covered.push(true),
            None if actual == sentinel.as_slice() => covered.push(false),
            _ => return Err(TexturedStripProofError::PixelMismatch { x, y }),
        }
    }
    if !covered.iter().any(|written| *written) {
        return Err(TexturedStripProofError::NothingCovered);
    }
    Ok(covered)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture() -> (Vec<u8>, SampledTexture<'static>) {
        // 2x2 texels: red, green / blue, yellow.
        let data: Vec<u8> = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
        ];
        let leaked: &'static [u8] = Box::leak(data.clone().into_boxed_slice());
        (
            data,
            SampledTexture {
                width: 2,
                height: 2,
                rgba8: leaked,
            },
        )
    }

    fn quad<'a>(texture: &'a SampledTexture<'a>, w: f64, h: f64) -> TexturedStrip<'a> {
        TexturedStrip {
            screen: [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]],
            uv: [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]],
            texture,
            width: w as u32,
            height: h as u32,
        }
    }

    #[test]
    fn a_full_target_quad_shows_each_texel_over_its_quarter() {
        let (_, texture) = texture();
        let strip = quad(&texture, 4.0, 4.0);
        let reference = reference_textured_strip(&strip).unwrap();
        let at = |x: usize, y: usize| reference[y * 4 + x].unwrap();
        assert_eq!(at(0, 0), [255, 0, 0, 255]);
        assert_eq!(at(3, 0), [0, 255, 0, 255]);
        assert_eq!(at(0, 3), [0, 0, 255, 255]);
        assert_eq!(at(3, 3), [255, 255, 0, 255]);
    }

    #[test]
    fn the_diagonal_is_covered_once_and_the_pixels_beyond_the_strip_are_not() {
        // 4x4 target, quad over the left 2x2 block only: the diagonal pixel centers (0.5, 0.5)
        // and (1.5, 1.5) sit exactly on the shared edge.
        let (_, texture) = texture();
        let mut strip = quad(&texture, 2.0, 2.0);
        strip.width = 4;
        strip.height = 4;
        let reference = reference_textured_strip(&strip).unwrap();
        let covered = reference.iter().filter(|p| p.is_some()).count();
        assert_eq!(covered, 4);
        assert!(reference[2].is_none() && reference[3 * 4 + 3].is_none());
    }

    #[test]
    fn a_pixel_center_on_an_outer_edge_or_a_texel_boundary_is_undecided() {
        let (_, texture) = texture();
        // The quad's right edge passes through the pixel centers of column 2.
        let edge = TexturedStrip {
            screen: [[0.0, 0.0], [2.5, 0.0], [0.0, 4.0], [2.5, 4.0]],
            width: 4,
            height: 4,
            ..quad(&texture, 4.0, 4.0)
        };
        assert!(matches!(
            reference_textured_strip(&edge),
            Err(TexturedStripProofError::UndecidedCoverage { x: 2, .. })
        ));
        // A 1x1-target pixel center at u = 0.5 lands exactly between the two texel columns.
        let boundary = TexturedStrip {
            width: 1,
            height: 1,
            ..quad(&texture, 1.0, 1.0)
        };
        assert!(matches!(
            reference_textured_strip(&boundary),
            Err(TexturedStripProofError::UndecidedTexel { .. })
        ));
    }

    #[test]
    fn a_readback_must_match_covered_texels_and_leave_the_rest_alone() {
        let (_, texture) = texture();
        let mut strip = quad(&texture, 2.0, 2.0);
        strip.width = 4;
        strip.height = 4;
        strip.uv = [[0.25, 0.25], [0.75, 0.25], [0.25, 0.75], [0.75, 0.75]];
        let sentinel = [32, 64, 96, 128];
        let expected = reference_textured_strip(&strip).unwrap();
        let mut pixels = Vec::new();
        for want in &expected {
            pixels.extend_from_slice(&want.unwrap_or(sentinel));
        }
        let covered = verify_textured_strip_readback(&strip, sentinel, &pixels).unwrap();
        assert_eq!(covered.iter().filter(|c| **c).count(), 4);
        let mut wrong = pixels.clone();
        wrong[0] ^= 1;
        assert_eq!(
            verify_textured_strip_readback(&strip, sentinel, &wrong),
            Err(TexturedStripProofError::PixelMismatch { x: 0, y: 0 })
        );
        let mut stray = pixels.clone();
        stray[3 * 4..3 * 4 + 4].copy_from_slice(&[1, 2, 3, 4]);
        assert_eq!(
            verify_textured_strip_readback(&strip, sentinel, &stray),
            Err(TexturedStripProofError::PixelMismatch { x: 3, y: 0 })
        );
    }
}
