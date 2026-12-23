//! A guest draw turned into host-executable pieces (M3.6.2): the translated
//! vertex and pixel shaders and the vertex stream decoded from guest memory.
//! Every input is read from the typed snapshot; nothing is defaulted.

use crate::guest_draw_snapshot::GuestDrawSnapshot;
use crate::xenos_translator::{
    TranslateError, TranslatedPixelShader, TranslatedVertexShader, VertexFetchBinding,
    translate_pixel_shader, translate_vertex_shader_with,
};
use xenia_core::gpu::GpuDrawIndexSource;

const FETCH_CONSTANT_BASE: usize = 0x4800;
/// Vertex data in guest memory is read as big-endian words; Xenos endian mode 2
/// (`8in32`) then yields the float bit pattern directly.
const ENDIAN_8IN32: u32 = 2;
pub const TRIANGLE_VERTICES: u32 = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamError {
    NotAVertexFetchConstant { slot: u32 },
    UnsupportedEndian { slot: u32, endian: u32 },
    OutOfBounds { slot: u32, vertex: u32 },
    UnreadableMemory { address: u32 },
    UnsupportedIndexSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranslationFailure {
    Vertex(TranslateError),
    Pixel(TranslateError),
    Stream(StreamError),
    /// The pixel shader reads an interpolator the vertex shader never exports.
    InterpolatorNotExported {
        interpolator: u32,
    },
}

impl TranslationFailure {
    /// Stable label used as the bridge's `UnsupportedStateAt` reason.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Vertex(_) => "preflight-vertex-translation",
            Self::Pixel(_) => "preflight-pixel-translation",
            Self::Stream(_) => "preflight-vertex-stream",
            Self::InterpolatorNotExported { .. } => "preflight-interpolator-mismatch",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslatedDraw {
    pub vertex: TranslatedVertexShader,
    pub pixel: TranslatedPixelShader,
    /// Interleaved `vec4` per fetch location, little-endian f32.
    pub stream: Vec<u8>,
    pub stride_bytes: usize,
    pub vertex_count: u32,
}

/// Decodes the vertex fetches into one interleaved `vec4` stream, reading only
/// the words captured from guest memory.
pub fn build_vertex_stream(
    fetches: &[VertexFetchBinding],
    registers: &dyn Fn(usize) -> u32,
    vertex_count: u32,
    read_word: &dyn Fn(u32) -> Option<u32>,
) -> Result<Vec<u8>, StreamError> {
    let indices: Vec<u32> = (0..vertex_count).collect();
    build_vertex_stream_indexed(fetches, registers, &indices, read_word)
}

/// Like [`build_vertex_stream`], but the vertices are the given hardware vertex indices, in
/// order (an index buffer's values, or the expansion of a primitive type into triangles).
pub fn build_vertex_stream_indexed(
    fetches: &[VertexFetchBinding],
    registers: &dyn Fn(usize) -> u32,
    vertex_indices: &[u32],
    read_word: &dyn Fn(u32) -> Option<u32>,
) -> Result<Vec<u8>, StreamError> {
    let mut stream = Vec::with_capacity(vertex_indices.len() * fetches.len() * 16);
    for &vertex in vertex_indices {
        for fetch in fetches {
            let at = FETCH_CONSTANT_BASE
                + (fetch.fetch_constant_slot / 3) as usize * 6
                + (fetch.fetch_constant_slot % 3) as usize * 2;
            let (d0, d1) = (registers(at), registers(at + 1));
            let slot = fetch.fetch_constant_slot;
            if d0 & 3 != 3 {
                return Err(StreamError::NotAVertexFetchConstant { slot });
            }
            let endian = d1 & 3;
            if endian != ENDIAN_8IN32 {
                return Err(StreamError::UnsupportedEndian { slot, endian });
            }
            let size_dwords = (d1 >> 2) & 0x03FF_FFFF;
            let first = vertex * fetch.stride_dwords + fetch.offset_dwords;
            let packed = fetch.format == 6;
            let dwords = if packed { 1 } else { fetch.components };
            if first + dwords > size_dwords {
                return Err(StreamError::OutOfBounds { slot, vertex });
            }
            let mut lanes = [0.0_f32; 4];
            if packed {
                // k_8_8_8_8 UNORM: after the 8-in-32 swap the first lane is the low byte.
                let address = (d0 & !3) + first * 4;
                let word = read_word(address).ok_or(StreamError::UnreadableMemory { address })?;
                for (component, lane) in lanes.iter_mut().enumerate() {
                    *lane = ((word >> (8 * component)) & 0xFF) as f32 / 255.0;
                }
            }
            for (component, lane) in lanes.iter_mut().enumerate().take(if packed {
                0
            } else {
                fetch.components as usize
            }) {
                let address = (d0 & !3) + (first + component as u32) * 4;
                let word = read_word(address).ok_or(StreamError::UnreadableMemory { address })?;
                *lane = f32::from_bits(word);
            }
            for lane in lanes {
                stream.extend_from_slice(&lane.to_le_bytes());
            }
        }
    }
    Ok(stream)
}

impl GuestDrawSnapshot {
    /// Translates the snapshot's shaders and decodes its vertex stream.
    /// Validation only: no GPU work, no guest writes, no RPTR or fence change.
    pub fn translate(&self) -> Result<TranslatedDraw, TranslationFailure> {
        self.translate_with(false)
    }

    /// Like [`Self::translate`], optionally flipping the exported Y for a guest
    /// viewport with a negative Y scale.
    pub fn translate_with(&self, flip_y: bool) -> Result<TranslatedDraw, TranslationFailure> {
        if self.draw.index_source != GpuDrawIndexSource::AutoIndex
            || self.draw.index_count as u32 != TRIANGLE_VERTICES
        {
            return Err(TranslationFailure::Stream(
                StreamError::UnsupportedIndexSource,
            ));
        }
        let vertex = translate_vertex_shader_with(&self.vertex_microcode, flip_y)
            .map_err(TranslationFailure::Vertex)?;
        let pixel =
            translate_pixel_shader(&self.pixel_microcode).map_err(TranslationFailure::Pixel)?;
        for interpolator in &pixel.interpolators {
            if !vertex.interpolators.contains(interpolator) {
                return Err(TranslationFailure::InterpolatorNotExported {
                    interpolator: *interpolator,
                });
            }
        }
        let stream = build_vertex_stream(
            &vertex.fetches,
            &|register| self.registers.get(&register).copied().unwrap_or(0),
            TRIANGLE_VERTICES,
            &|address| self.memory.get(&address).copied(),
        )
        .map_err(TranslationFailure::Stream)?;
        Ok(TranslatedDraw {
            stride_bytes: vertex.fetches.len() * 16,
            vertex,
            pixel,
            stream,
            vertex_count: TRIANGLE_VERTICES,
        })
    }
}

/// Result of running a translated draw on a real Vulkan device.
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderExecutionReport {
    pub device: String,
    pub extent: u32,
    pub inside_samples: u32,
    pub outside_samples: u32,
    /// Largest per-channel difference, in 8-bit levels, from the reference.
    pub max_channel_error: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShaderExecutionError {
    NoDevice,
    Vulkan(String),
    InsideMismatch {
        x: u32,
        y: u32,
        expected: [u8; 3],
        actual: [u8; 4],
    },
    OutsideMismatch {
        x: u32,
        y: u32,
        actual: [u8; 4],
    },
    NoSamples,
}

const EXEC_EXTENT: u32 = 64;
/// Margin, in barycentric units, kept from edges so rounding of coverage rules
/// cannot decide a sample.
const EDGE_MARGIN: f32 = 0.06;
const CHANNEL_TOLERANCE: u8 = 3;

/// Runs the translated draw on the real GPU and compares the pixels with an
/// independent CPU reference built from the raw guest vertex words: position
/// is dwords 0..2 of each vertex, color dwords 2..5, five dwords per vertex.
/// The reference is plain geometry (Vulkan clip space, linear interpolation of
/// `r g b`, alpha 1, cleared background black) and does not use the translator.
pub fn verify_translated_draw_on_device(
    draw: &TranslatedDraw,
    snapshot: &GuestDrawSnapshot,
) -> Result<ShaderExecutionReport, ShaderExecutionError> {
    let mut backend = crate::VulkanBackend::new().map_err(|_| ShaderExecutionError::NoDevice)?;
    let device = backend.device_info().name.clone();
    backend
        .create_offscreen_target(EXEC_EXTENT, EXEC_EXTENT)
        .map_err(|error| ShaderExecutionError::Vulkan(format!("{error:?}")))?;
    backend
        .draw_translated_guest_triangle_diagnostic(
            &draw.vertex.spirv,
            &draw.pixel.spirv,
            &draw.stream,
            draw.stride_bytes,
            false,
            None,
        )
        .map_err(|error| ShaderExecutionError::Vulkan(format!("{error:?}")))?;
    let pixels = backend
        .read_offscreen_rgba8()
        .map_err(|error| ShaderExecutionError::Vulkan(format!("{error:?}")))?;

    // Reference geometry from the raw guest words of the (only) vertex buffer.
    let base = snapshot
        .evidence
        .vertex_buffers
        .first()
        .map(|buffer| buffer.address)
        .ok_or(ShaderExecutionError::NoSamples)?;
    let word = |index: u32| {
        snapshot
            .memory
            .get(&(base + index * 4))
            .map(|bits| f32::from_bits(*bits))
            .ok_or(ShaderExecutionError::NoSamples)
    };
    let mut vertices = [[0.0_f32; 5]; 3];
    for (v, vertex) in vertices.iter_mut().enumerate() {
        for (c, value) in vertex.iter_mut().enumerate() {
            *value = word(v as u32 * 5 + c as u32)?;
        }
    }
    let to_pixel = |ndc: f32| (ndc + 1.0) * 0.5 * EXEC_EXTENT as f32;
    let p: Vec<(f32, f32)> = vertices
        .iter()
        .map(|vertex| (to_pixel(vertex[0]), to_pixel(vertex[1])))
        .collect();
    let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
    let mut report = ShaderExecutionReport {
        device,
        extent: EXEC_EXTENT,
        inside_samples: 0,
        outside_samples: 0,
        max_channel_error: 0,
    };
    for y in 0..EXEC_EXTENT {
        for x in 0..EXEC_EXTENT {
            let (sx, sy) = (x as f32 + 0.5, y as f32 + 0.5);
            let w1 = ((sx - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (sy - p[0].1)) / area;
            let w2 = ((p[1].0 - p[0].0) * (sy - p[0].1) - (sx - p[0].0) * (p[1].1 - p[0].1)) / area;
            let w0 = 1.0 - w1 - w2;
            let weights = [w0, w1, w2];
            let actual: [u8; 4] = pixels[((y * EXEC_EXTENT + x) * 4) as usize..][..4]
                .try_into()
                .expect("RGBA pixel");
            if weights.iter().all(|w| *w > EDGE_MARGIN) {
                let mut expected = [0_u8; 3];
                for (channel, slot) in expected.iter_mut().enumerate() {
                    let value: f32 = weights
                        .iter()
                        .zip(&vertices)
                        .map(|(w, vertex)| w * vertex[2 + channel])
                        .sum();
                    *slot = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
                    report.max_channel_error =
                        report.max_channel_error.max(slot.abs_diff(actual[channel]));
                }
                if report.max_channel_error > CHANNEL_TOLERANCE || actual[3] != 255 {
                    return Err(ShaderExecutionError::InsideMismatch {
                        x,
                        y,
                        expected,
                        actual,
                    });
                }
                report.inside_samples += 1;
            } else if weights.iter().any(|w| *w < -EDGE_MARGIN) {
                if actual != [0, 0, 0, 255] {
                    return Err(ShaderExecutionError::OutsideMismatch { x, y, actual });
                }
                report.outside_samples += 1;
            }
        }
    }
    if report.inside_samples == 0 || report.outside_samples == 0 {
        return Err(ShaderExecutionError::NoSamples);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest_draw_snapshot::tests::{VERTEX_WORDS, authentic_snapshot};

    fn floats(stream: &[u8]) -> Vec<f32> {
        stream
            .chunks_exact(4)
            .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect()
    }

    #[test]
    fn authentic_snapshot_translates_and_decodes_its_vertex_stream() {
        let translated = authentic_snapshot(&[]).translate().unwrap();
        assert_eq!(translated.stride_bytes, 32);
        assert_eq!(translated.vertex_count, 3);
        let values = floats(&translated.stream);
        assert_eq!(values.len(), 3 * 2 * 4);
        // Vertex 0: location 0 = color (1,0,0,0) -> shader swizzle adds w, and
        // location 1 = position (0, 0.75); fetch order is color then position.
        assert_eq!(&values[0..4], &[1.0, 0.0, 0.0, 0.0]);
        assert_eq!(&values[4..8], &[0.0, 0.75, 0.0, 0.0]);
        // Vertex 1 and 2 positions come from the guest's own words.
        assert_eq!(&values[12..16], &[-0.75, -0.75, 0.0, 0.0]);
        assert_eq!(&values[20..24], &[0.75, -0.75, 0.0, 0.0]);
        assert_eq!(VERTEX_WORDS.len(), 15);
    }

    #[test]
    fn translated_authentic_triangle_matches_the_cpu_reference_on_a_real_gpu() {
        let snapshot = authentic_snapshot(&[]);
        let translated = snapshot.translate().unwrap();
        match verify_translated_draw_on_device(&translated, &snapshot) {
            Ok(report) => {
                println!("shader execution report: {report:?}");
                assert!(report.inside_samples > 500, "{report:?}");
                assert!(report.outside_samples > 500, "{report:?}");
                assert!(report.max_channel_error <= CHANNEL_TOLERANCE);
            }
            // No Vulkan device on this machine (the CI probe job provides one).
            Err(ShaderExecutionError::NoDevice) => {}
            Err(other) => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_wrong_translation_is_caught_by_the_reference() {
        let snapshot = authentic_snapshot(&[]);
        let mut translated = snapshot.translate().unwrap();
        // Swap two vertices' colors in the stream: geometry stays, colors move.
        let stride = translated.stride_bytes;
        let (a, b) = (0..16, stride..stride + 16);
        let first: Vec<u8> = translated.stream[a.clone()].to_vec();
        let second: Vec<u8> = translated.stream[b.clone()].to_vec();
        translated.stream[a].copy_from_slice(&second);
        translated.stream[b].copy_from_slice(&first);
        match verify_translated_draw_on_device(&translated, &snapshot) {
            Err(ShaderExecutionError::InsideMismatch { .. }) => {}
            Err(ShaderExecutionError::NoDevice) => {}
            other => panic!("expected a mismatch, got {other:?}"),
        }
    }

    #[test]
    fn stream_decoding_fails_closed() {
        let snapshot = authentic_snapshot(&[]);
        let vertex =
            crate::xenos_translator::translate_vertex_shader(&snapshot.vertex_microcode).unwrap();
        let registers = |register: usize| snapshot.registers.get(&register).copied().unwrap_or(0);
        let memory = |address: u32| snapshot.memory.get(&address).copied();
        // Fetch constant that is not a vertex constant.
        let not_vertex = |register: usize| {
            if register == 0x48BE {
                0x0043_0000
            } else {
                registers(register)
            }
        };
        assert_eq!(
            build_vertex_stream(&vertex.fetches, &not_vertex, 3, &memory),
            Err(StreamError::NotAVertexFetchConstant { slot: 95 })
        );
        // Unsupported endianness.
        let wrong_endian = |register: usize| {
            if register == 0x48BF {
                registers(register) & !3
            } else {
                registers(register)
            }
        };
        assert_eq!(
            build_vertex_stream(&vertex.fetches, &wrong_endian, 3, &memory),
            Err(StreamError::UnsupportedEndian {
                slot: 95,
                endian: 0
            })
        );
        // A fetch constant smaller than the vertices it feeds.
        let small = |register: usize| {
            if register == 0x48BF {
                (registers(register) & 3) | (9 << 2)
            } else {
                registers(register)
            }
        };
        assert!(matches!(
            build_vertex_stream(&vertex.fetches, &small, 3, &memory),
            Err(StreamError::OutOfBounds { slot: 95, .. })
        ));
        // Memory the guest did not provide.
        assert!(matches!(
            build_vertex_stream(&vertex.fetches, &registers, 3, &|_| None),
            Err(StreamError::UnreadableMemory { .. })
        ));
        // Index buffers are not supported here.
        let mut dma = authentic_snapshot(&[]);
        dma.draw.index_source = GpuDrawIndexSource::Immediate;
        assert_eq!(
            dma.translate(),
            Err(TranslationFailure::Stream(
                StreamError::UnsupportedIndexSource
            ))
        );
    }

    #[test]
    fn pixel_interpolators_must_be_exported_by_the_vertex_shader() {
        let mut snapshot = authentic_snapshot(&[]);
        // Pixel shader reads r0; make the vertex shader export interpolator 1.
        snapshot.vertex_microcode[21] = (snapshot.vertex_microcode[21] & !0x3F) | 1;
        assert_eq!(
            snapshot.translate(),
            Err(TranslationFailure::InterpolatorNotExported { interpolator: 0 })
        );
    }
}
