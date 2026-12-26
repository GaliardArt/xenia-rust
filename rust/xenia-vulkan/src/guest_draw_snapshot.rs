//! Typed, reproducible snapshot of the first authentic guest draw (M3.5.5).
//!
//! The snapshot is the only input the bridge consumes for the authentic
//! triangle. Every field carries where it came from (an INDIRECT_BUFFER dword,
//! the captured register file, live guest memory, the shader store, or a named
//! derivation), so a value that is not traceable to guest state cannot be
//! smuggled in. It performs no GPU work and never touches RPTR, fences or
//! guest memory writes.
//!
//! Comparison with the Canary reference is recorded in [`CANARY_DIVERGENCES`].

use std::collections::BTreeMap;

use xenia_core::gpu::{GpuDrawCommand, GpuPendingDrawDiagnostic, GuestGpuSnapshot};

use crate::edram_persistence::RB_COPY_DEST_BASE;
use crate::edram_tiled::{RB_COLOR_INFO, RB_SURFACE_INFO};
use crate::guest_rt_evidence::{
    GuestRegion, GuestRtEvidence, RtEvidenceError, RtEvidenceInput, derive_guest_rt_evidence,
};
use crate::pm4_color_clear::RB_MODECONTROL;
use crate::pm4_raster_state::{PA_CL_VTE_CNTL, PA_SC_WINDOW_SCISSOR_BR, PA_SC_WINDOW_SCISSOR_TL};

const RB_DEPTH_INFO: usize = 0x2002;

/// Largest vertex buffer the snapshot will copy, in dwords.
const MAX_VERTEX_DWORDS: u32 = 4096;
const FETCH_CONSTANT_BASE: usize = 0x4800;

/// Where the value of a snapshot field came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldSource {
    /// Written by the guest's INDIRECT_BUFFER at this dword.
    IbRegisterWrite { ib_dword: usize },
    /// Held in the captured register file; no IB write before the draw set it.
    CapturedRegister { register: usize },
    /// A header or operand of the draw packet at this IB dword.
    IbDrawPacket { ib_dword: usize },
    /// Read from live guest physical memory.
    GuestMemory { physical: u32 },
    /// Uploaded by the guest to the shader store.
    ShaderUpload,
    /// Computed from other fields by a named rule.
    Derived(&'static str),
}

/// How one compared field differs from Canary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DivergenceClass {
    /// Same behaviour as Canary for the authentic trace.
    Equivalent,
    /// Intentionally stricter than Canary; rejects inputs Canary accepts.
    StricterThanCanary,
    /// Canary handles this and the Rust code does not yet; blocks later items.
    MissingInRust,
    /// Behaviour chosen without a Canary or hardware reference; the
    /// differential item must confirm or replace it.
    Unverified,
    /// Canary models it, Rust does not, and it has no observable effect on the
    /// authentic trace (proven in the named field, not assumed).
    NotModelledNoEffect,
}

#[derive(Clone, Copy, Debug)]
pub struct CanaryDivergence {
    pub field: &'static str,
    pub canary: &'static str,
    pub rust: &'static str,
    pub class: DivergenceClass,
    /// Checklist item that closes a `MissingInRust` entry.
    pub resolved_by: &'static str,
}

/// Fields compared against `xenia-canary` (`draw_util.cc` `GetResolveInfo` and
/// `GetScissor`, `registers.h`, `xenos.h`) for the authentic triangle.
pub const CANARY_DIVERGENCES: &[CanaryDivergence] = &[
    CanaryDivergence {
        field: "resolve extent",
        canary: "3 vertices from vertex fetch constant 0 (6 dwords), 16.8 fixed point, window offset, scissor, 8-pixel alignment, pitch clamp",
        rust: "canary_resolve_rect reproduces the same steps from guest memory",
        class: DivergenceClass::Equivalent,
        resolved_by: "",
    },
    CanaryDivergence {
        field: "RB_COPY_CONTROL",
        canary: "copy_command kRaw/kConvert/kConvertTo1111 with color/depth clear",
        rust: "decode_resolve_plan accepts exactly RT0, sample 0, kConvert + color clear (+ optional depth clear); every other combination is rejected",
        class: DivergenceClass::Equivalent,
        resolved_by: "",
    },
    CanaryDivergence {
        field: "EDRAM addressing",
        canary: "base and extent wrap modulo the tile count",
        rust: "a range that wraps is rejected (EdramRangeWraps)",
        class: DivergenceClass::StricterThanCanary,
        resolved_by: "",
    },
    CanaryDivergence {
        field: "RB_COPY_DEST_BASE",
        canary: "unaligned bases are folded into a macro-tile phase",
        rust: "requires 4 KiB alignment",
        class: DivergenceClass::StricterThanCanary,
        resolved_by: "",
    },
    CanaryDivergence {
        field: "RB_COLOR_INFO base",
        canary: "13-bit tile base",
        rust: "11-bit tile base (2048 tiles)",
        class: DivergenceClass::StricterThanCanary,
        resolved_by: "",
    },
    CanaryDivergence {
        field: "MSAA and non-8888 formats",
        canary: "2x/4x and 64bpp formats resolved",
        rust: "only 1x k_8_8_8_8",
        class: DivergenceClass::StricterThanCanary,
        resolved_by: "",
    },
    CanaryDivergence {
        field: "triangle shaders",
        canary: "full ucode to SPIR-V translation",
        rust: "the closed-subset translator covers the triangle's vertex and pixel microcode and rejects the rest by name",
        class: DivergenceClass::Equivalent,
        resolved_by: "",
    },
    CanaryDivergence {
        field: "never-written EDRAM",
        canary: "d3d12_render_target_cache.cc creates the EDRAM buffer zeroed for a stable initial value (the Vulkan path does not promise it); real hardware content is undefined",
        rust: "samples the guest never wrote read as zero (RGBA 0,0,0,0); a partly written range is rejected",
        class: DivergenceClass::Equivalent,
        resolved_by: "",
    },
    CanaryDivergence {
        field: "viewport transform",
        canary: "full PA_CL_VTE_CNTL handling including Z scale/offset and W format",
        rust: "XY scale/offset only (VTE 0x43F or 0x300); the exported Y is negated for a negative Y scale",
        class: DivergenceClass::StricterThanCanary,
        resolved_by: "",
    },
    CanaryDivergence {
        field: "draw completion in an INDIRECT_BUFFER",
        canary: "draw, resolve and fence are one command stream",
        rust: "triangle draw, resolve and the guest's fence write retire together: RPTR/writeback/fence move only after the atomic physical commit",
        class: DivergenceClass::Equivalent,
        resolved_by: "",
    },
    CanaryDivergence {
        field: "resolve-time clear range",
        canary: "render_target_cache.cc clears whole EDRAM tiles covering the resolve rectangle, color and depth ranges clipped against each other",
        rust: "only a resolve whose rectangle covers the whole render target is accepted, so the cleared tiles [720,1440) are identical",
        class: DivergenceClass::StricterThanCanary,
        resolved_by: "",
    },
    CanaryDivergence {
        field: "RB_COLOR_CLEAR value",
        canary: "32bpp: RB_COLOR_CLEAR is the packed EDRAM dword written to every cleared sample (vulkan_render_target_cache.cc)",
        rust: "dword interpreted R=low byte, A=high byte; the authentic 0xFF202020 is symmetric in R/G/B, so only alpha order is exercised",
        class: DivergenceClass::Equivalent,
        resolved_by: "",
    },
    CanaryDivergence {
        field: "depth clear and depth EDRAM",
        canary: "clears the depth tiles at RB_DEPTH_INFO base (0..720) with RB_DEPTH_CLEAR",
        rust: "depth EDRAM is not modelled; the depth range does not overlap the color range and depth is never enabled by the trace",
        class: DivergenceClass::NotModelledNoEffect,
        resolved_by: "",
    },
    CanaryDivergence {
        field: "depth-only RECTANGLE_LIST (RB_MODECONTROL=5)",
        canary: "draws into the depth render target",
        rust: "retires as a no-op only when zfunc is NEVER with no depth/stencil write; any other depth state is rejected",
        class: DivergenceClass::NotModelledNoEffect,
        resolved_by: "",
    },
];

#[derive(Clone, Debug, PartialEq)]
pub enum SnapshotError {
    Evidence(RtEvidenceError),
    NotATriangleList,
    VertexMemoryUnreadable { physical: u32 },
    VertexBufferTooLarge { slot: u32, dwords: u32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuestDrawSnapshot {
    pub draw: GpuDrawCommand,
    /// Sparse register file at the draw: register -> value.
    pub registers: BTreeMap<usize, u32>,
    pub vertex_microcode: Vec<u32>,
    pub pixel_microcode: Vec<u32>,
    pub indirect_base: u32,
    pub indirect_words: Vec<u32>,
    /// Guest physical words read for the draw and the resolve: address -> word.
    pub memory: BTreeMap<u32, u32>,
    pub ring_physical_base: Option<u32>,
    pub ring_size_bytes: Option<u32>,
    pub evidence: GuestRtEvidence,
}

/// One named, sourced value of the snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotField {
    pub name: String,
    pub value: String,
    pub source: FieldSource,
}

impl GuestDrawSnapshot {
    /// Builds the snapshot from the pending draw and live guest memory.
    pub fn capture(
        pending: &GpuPendingDrawDiagnostic,
        indirect_base: u32,
        indirect_words: &[u32],
        gpu: &GuestGpuSnapshot,
        region_of: &mut dyn FnMut(u32) -> Option<GuestRegion>,
        read_word: &mut dyn FnMut(u32) -> Option<u32>,
    ) -> Result<Self, SnapshotError> {
        if pending.draw.primitive_type != 4 || pending.draw.index_count != 3 {
            return Err(SnapshotError::NotATriangleList);
        }
        // The slots the vertex shader itself fetches from; if the shader does
        // not translate, every non-empty fetch constant stays in scope.
        let fetched_slots: Option<Vec<u32>> =
            crate::xenos_translator::translate_vertex_shader_with(&pending.vertex_microcode, false)
                .ok()
                .map(|vertex| {
                    vertex
                        .fetches
                        .iter()
                        .map(|fetch| fetch.fetch_constant_slot)
                        .collect()
                });
        let evidence = derive_guest_rt_evidence(
            &RtEvidenceInput {
                indirect_base,
                indirect_words,
                draw_registers: &pending.registers,
                snapshot: gpu,
                fetched_slots: fetched_slots.as_deref(),
            },
            region_of,
            read_word,
        )
        .map_err(SnapshotError::Evidence)?;

        let mut memory = BTreeMap::new();
        let mut copy = |address: u32, dwords: u32| -> Result<(), SnapshotError> {
            for index in 0..dwords {
                let physical = address
                    .checked_add(index * 4)
                    .ok_or(SnapshotError::VertexMemoryUnreadable { physical: address })?;
                let word = read_word(physical)
                    .ok_or(SnapshotError::VertexMemoryUnreadable { physical })?;
                memory.insert(physical, word);
            }
            Ok(())
        };
        for vertex in &evidence.vertex_buffers {
            let dwords = vertex.bytes / 4;
            if dwords > MAX_VERTEX_DWORDS {
                return Err(SnapshotError::VertexBufferTooLarge {
                    slot: vertex.slot,
                    dwords,
                });
            }
            copy(vertex.address, dwords)?;
        }
        copy(evidence.resolve_vertex_address, 6)?;

        let registers = pending
            .registers
            .iter()
            .enumerate()
            .filter(|(_, value)| **value != 0)
            .map(|(register, value)| (register, *value))
            .collect();
        Ok(Self {
            draw: pending.draw,
            registers,
            vertex_microcode: pending.vertex_microcode.to_vec(),
            pixel_microcode: pending.pixel_microcode.to_vec(),
            indirect_base,
            indirect_words: indirect_words.to_vec(),
            memory,
            ring_physical_base: gpu.ring.map(|ring| ring.physical_base),
            ring_size_bytes: gpu.ring.map(|ring| ring.size_bytes),
            evidence,
        })
    }

    /// Register file as a dense vector for APIs that index it by number.
    pub fn dense_registers(&self) -> Vec<u32> {
        let len = self
            .registers
            .keys()
            .next_back()
            .map_or(0, |last| last + 1)
            .max(FETCH_CONSTANT_BASE + 32 * 6);
        let mut dense = vec![0; len];
        for (register, value) in &self.registers {
            dense[*register] = *value;
        }
        dense
    }

    /// The register file as the full-size vector the raster/EDRAM decoders index.
    pub fn full_registers(&self) -> Vec<u32> {
        let mut full = vec![0; xenia_core::gpu::XENON_GPU_REGISTER_COUNT];
        for (register, value) in &self.registers {
            full[*register] = *value;
        }
        full
    }

    fn register_source(&self, register: usize) -> FieldSource {
        match self.evidence.draw_register_writers.get(&register) {
            Some(&ib_dword) => FieldSource::IbRegisterWrite { ib_dword },
            None => FieldSource::CapturedRegister { register },
        }
    }

    /// Every field with its source, in a fixed order.
    pub fn fields(&self) -> Vec<SnapshotField> {
        let e = &self.evidence;
        let mut out = Vec::new();
        let mut push = |name: &str, value: String, source: FieldSource| {
            out.push(SnapshotField {
                name: name.to_owned(),
                value,
                source,
            })
        };
        let draw_packet = FieldSource::IbDrawPacket {
            ib_dword: e.draw_packet_dword,
        };
        push(
            "draw.primitive_type",
            self.draw.primitive_type.to_string(),
            draw_packet.clone(),
        );
        push(
            "draw.index_count",
            self.draw.index_count.to_string(),
            draw_packet,
        );
        for (name, register) in [
            ("rb_surface_info", RB_SURFACE_INFO),
            ("rb_color_info", RB_COLOR_INFO),
            ("rb_depth_info", RB_DEPTH_INFO),
            ("rb_modecontrol", RB_MODECONTROL),
            ("pa_cl_vte_cntl", PA_CL_VTE_CNTL),
            ("pa_sc_window_scissor_tl", PA_SC_WINDOW_SCISSOR_TL),
            ("pa_sc_window_scissor_br", PA_SC_WINDOW_SCISSOR_BR),
        ] {
            let value = self.registers.get(&register).copied().unwrap_or(0);
            push(
                name,
                format!("0x{value:08X}"),
                self.register_source(register),
            );
        }
        push(
            "render_target.extent",
            format!("{}x{}", e.width, e.height),
            FieldSource::Derived("decode_guest_render_target_extent"),
        );
        push(
            "edram.range",
            format!("[{}, {})", e.edram_base_tile, e.edram_end_tile),
            FieldSource::Derived("decode_edram_color_target"),
        );
        push(
            "resolve.dest_base",
            format!("0x{:08X}", e.dest_base),
            self.evidence
                .resolve_register_writers
                .get(&RB_COPY_DEST_BASE)
                .map_or(
                    FieldSource::CapturedRegister {
                        register: RB_COPY_DEST_BASE,
                    },
                    |&ib_dword| FieldSource::IbRegisterWrite { ib_dword },
                ),
        );
        push(
            "resolve.rect",
            format!("{:?}", e.resolve_rect),
            FieldSource::Derived("canary_resolve_rect"),
        );
        for (&address, &word) in &self.memory {
            push(
                &format!("memory[0x{address:08X}]"),
                format!("0x{word:08X}"),
                FieldSource::GuestMemory { physical: address },
            );
        }
        push(
            "vertex_microcode.dwords",
            self.vertex_microcode.len().to_string(),
            FieldSource::ShaderUpload,
        );
        push(
            "pixel_microcode.dwords",
            self.pixel_microcode.len().to_string(),
            FieldSource::ShaderUpload,
        );
        out
    }

    /// FNV-1a 64 over a canonical encoding of everything the bridge consumes.
    /// Identical on any host that read the same guest state.
    pub fn fingerprint(&self) -> u64 {
        let mut hash = 0xCBF2_9CE4_8422_2325_u64;
        let mut feed = |word: u32| {
            for byte in word.to_le_bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
            }
        };
        feed(u32::from(self.draw.primitive_type));
        feed(u32::from(self.draw.index_count));
        feed(self.draw.raw_initiator);
        for (register, value) in &self.registers {
            feed(*register as u32);
            feed(*value);
        }
        for words in [&self.vertex_microcode, &self.pixel_microcode] {
            feed(words.len() as u32);
            words.iter().for_each(|word| feed(*word));
        }
        feed(self.indirect_base);
        self.indirect_words.iter().for_each(|word| feed(*word));
        for (address, word) in &self.memory {
            feed(*address);
            feed(*word);
        }
        let e = &self.evidence;
        for word in [
            e.width,
            e.height,
            e.edram_base_tile,
            e.edram_end_tile,
            e.dest_base,
            e.resolve_rect.x0 as u32,
            e.resolve_rect.y0 as u32,
            e.resolve_rect.x1 as u32,
            e.resolve_rect.y1 as u32,
        ] {
            feed(word);
        }
        hash
    }

    /// Translates the snapshot's shaders and decodes its vertex stream from the
    /// words it captured; nothing is read from live memory. Validation only:
    /// no rasterization, no guest writes, no RPTR or fence change.
    pub fn preflight(&self) -> Result<(), crate::guest_translated_draw::TranslationFailure> {
        self.translate().map(|_| ())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::guest_rt_evidence::tests::{
        AUTHENTIC_IB, AUTHENTIC_RESOLVE_WORDS, authentic_regions, draw_registers, lookup, snapshot,
    };
    use xenia_core::gpu::GpuDrawIndexSource;

    // Shader microcode of the authentic triangle, captured from the guest's
    // shader store by the M3.5.5 probe run (RX 580, 2026-12-17).
    pub(crate) const VS: [u32; 24] = [
        0x30052003, 0x00001200, 0xC2000000, 0x00022005, 0x00001200, 0xC4000000, 0x00001007,
        0x00002200, 0x00000000, 0x05F81000, 0x00392A88, 0x00000205, 0x05F80000, 0x00252B08,
        0x00000005, 0xC888C03E, 0x00000000, 0xE2000000, 0xC803803E, 0x00000000, 0xE2000000,
        0xC80F8000, 0x00000000, 0xE2010100,
    ];
    pub(crate) const PS: [u32; 9] = [
        0x00000000, 0x2001C400, 0x22000000, 0xC8888000, 0x00000000, 0xE2000000, 0xC8078000,
        0x00000000, 0xE2000000,
    ];

    // The triangle's vertex buffer at physical 0x430000, as read from the guest.
    pub(crate) const VERTEX_WORDS: [u32; 15] = [
        0x0000_0000,
        0x3F40_0000,
        0x3F80_0000,
        0x0000_0000,
        0x0000_0000,
        0xBF40_0000,
        0xBF40_0000,
        0x0000_0000,
        0x3F80_0000,
        0x0000_0000,
        0x3F40_0000,
        0xBF40_0000,
        0x0000_0000,
        0x0000_0000,
        0x3F80_0000,
    ];

    pub(crate) fn pending(patches: &[(usize, u32)]) -> GpuPendingDrawDiagnostic {
        // Draw packet at IB dword 83: [header, initiator, ...].
        let initiator = AUTHENTIC_IB[84];
        GpuPendingDrawDiagnostic {
            draw: GpuDrawCommand {
                header_opcode: 0x36,
                raw_initiator: initiator,
                primitive_type: (initiator & 0x3F) as u8,
                index_count: (initiator >> 16) as u16,
                index_size_bytes: 2,
                major_mode_explicit: false,
                not_end_of_packet: false,
                viz_query_condition: None,
                index_source: GpuDrawIndexSource::AutoIndex,
            },
            registers: draw_registers(patches).into(),
            vertex_microcode: VS.to_vec().into(),
            pixel_microcode: PS.to_vec().into(),
        }
    }

    fn memory_reader() -> impl FnMut(u32) -> Option<u32> {
        |address| {
            if let Some(offset) = address
                .checked_sub(0x10400)
                .filter(|o| o % 4 == 0 && o / 4 < 6)
            {
                return Some(AUTHENTIC_RESOLVE_WORDS[(offset / 4) as usize]);
            }
            let offset = address.checked_sub(0x43_0000)?;
            (offset % 4 == 0 && offset / 4 < 15).then(|| VERTEX_WORDS[(offset / 4) as usize])
        }
    }

    /// The authentic snapshot, optionally with captured-register patches.
    pub(crate) fn authentic_snapshot(patches: &[(usize, u32)]) -> GuestDrawSnapshot {
        capture(&pending(patches), authentic_regions()).unwrap()
    }

    fn capture(
        pending: &GpuPendingDrawDiagnostic,
        regions: Vec<GuestRegion>,
    ) -> Result<GuestDrawSnapshot, SnapshotError> {
        GuestDrawSnapshot::capture(
            pending,
            0x20000,
            &AUTHENTIC_IB,
            &snapshot(),
            &mut lookup(regions),
            &mut memory_reader(),
        )
    }

    #[test]
    fn authentic_snapshot_is_typed_sourced_and_reproducible() {
        let pending = pending(&[]);
        let first = capture(&pending, authentic_regions()).unwrap();
        let second = capture(&pending, authentic_regions()).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.fingerprint(), second.fingerprint());
        assert_eq!((first.draw.primitive_type, first.draw.index_count), (4, 3));
        assert_eq!(first.memory.len(), 15 + 6);
        let fields = first.fields();
        let source_of = |name: &str| {
            fields
                .iter()
                .find(|field| field.name == name)
                .unwrap_or_else(|| panic!("missing field {name}"))
                .source
                .clone()
        };
        // Values the guest wrote are attributed to the IB dword that wrote them.
        assert_eq!(
            source_of("rb_surface_info"),
            FieldSource::IbRegisterWrite { ib_dword: 35 }
        );
        assert_eq!(
            source_of("resolve.dest_base"),
            FieldSource::IbRegisterWrite { ib_dword: 119 }
        );
        assert_eq!(
            source_of("draw.index_count"),
            FieldSource::IbDrawPacket { ib_dword: 83 }
        );
        assert_eq!(
            source_of("memory[0x00430004]"),
            FieldSource::GuestMemory {
                physical: 0x43_0004
            }
        );
        assert_eq!(
            source_of("resolve.rect"),
            FieldSource::Derived("canary_resolve_rect")
        );
    }

    #[test]
    fn fingerprint_changes_with_any_consumed_input() {
        let base = capture(&pending(&[]), authentic_regions()).unwrap();
        let mut other_shader = base.clone();
        other_shader.pixel_microcode[0] ^= 1;
        assert_ne!(base.fingerprint(), other_shader.fingerprint());
        let mut other_vertex = base.clone();
        *other_vertex.memory.get_mut(&0x43_0004).unwrap() ^= 1;
        assert_ne!(base.fingerprint(), other_vertex.fingerprint());
        let mut other_register = base.clone();
        other_register.registers.insert(0x2001, 0x2D1);
        assert_ne!(base.fingerprint(), other_register.fingerprint());
    }

    #[test]
    fn snapshot_preflight_translates_the_guest_shaders_and_is_validation_only() {
        let snapshot = capture(&pending(&[]), authentic_regions()).unwrap();
        // The triangle's shaders translate and its vertex stream decodes from
        // the words captured in the snapshot alone.
        assert_eq!(snapshot.preflight(), Ok(()));
        assert_eq!(
            crate::gpu_draw_bridge::preflight_guest_draw_snapshot(&snapshot),
            Ok(())
        );
        // A shader outside the translated subset is named and rejected.
        let mut other = snapshot.clone();
        other.pixel_microcode[3] = (other.pixel_microcode[3] & !(0x1F << 24)) | (4 << 24);
        assert_eq!(
            crate::gpu_draw_bridge::preflight_guest_draw_snapshot(&other),
            Err(xenia_core::gpu::GpuDrawBackendError::UnsupportedStateAt(
                "preflight-pixel-translation"
            ))
        );
    }

    #[test]
    fn snapshot_rejects_values_not_derived_from_the_guest() {
        // Wrong primitive.
        let mut rectangle = pending(&[]);
        rectangle.draw.primitive_type = 8;
        assert_eq!(
            capture(&rectangle, authentic_regions()),
            Err(SnapshotError::NotATriangleList)
        );
        // A register that disagrees with what the IB wrote.
        assert!(matches!(
            capture(&pending(&[(0x2001, 0x2D1)]), authentic_regions()),
            Err(SnapshotError::Evidence(
                RtEvidenceError::DrawStateMismatch { .. }
            ))
        ));
        // Vertex memory the guest cannot read.
        let unreadable = GuestDrawSnapshot::capture(
            &pending(&[]),
            0x20000,
            &AUTHENTIC_IB,
            &snapshot(),
            &mut lookup(authentic_regions()),
            &mut |address| {
                (address != 0x43_0008)
                    .then(|| memory_reader()(address))
                    .flatten()
            },
        );
        assert_eq!(
            unreadable,
            Err(SnapshotError::VertexMemoryUnreadable {
                physical: 0x43_0008
            })
        );
    }

    #[test]
    fn canary_divergence_table_names_the_item_that_closes_each_gap() {
        for entry in CANARY_DIVERGENCES {
            assert_eq!(
                matches!(
                    entry.class,
                    DivergenceClass::MissingInRust | DivergenceClass::Unverified
                ),
                !entry.resolved_by.is_empty(),
                "{}",
                entry.field
            );
        }
        // M3.6.8: every blocking gap is closed and nothing rests on an unverified
        // choice; the remaining differences are stricter-than-Canary or have no effect.
        assert!(CANARY_DIVERGENCES.iter().all(|entry| !matches!(
            entry.class,
            DivergenceClass::MissingInRust | DivergenceClass::Unverified
        )));
    }
}
