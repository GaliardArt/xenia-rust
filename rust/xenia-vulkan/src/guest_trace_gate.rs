//! Automated gate for the authentic XSDK triangle trace (M3.5.6).
//!
//! The gate accepts a [`GuestDrawSnapshot`] only when it is the first draw of
//! the authentic `triangle.xex`, its render target is proven, its shaders and
//! geometry are present, and every consumed value traces back to guest state.
//! It is validation only: passing it is not rasterization, completion or boot.

use crate::guest_draw_snapshot::{FieldSource, GuestDrawSnapshot};
use crate::guest_rt_evidence::DepthEvidence;

/// SHA-256 of the authentic XSDK `triangle.xex` (upstream `xenosworks/xsdk`
/// commit `9e6de98f6b5d737bce0fecd2864edae94bdd2637`).
pub const AUTHENTIC_TRIANGLE_XEX_SHA256: &str =
    "5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90";

const EDRAM_TILES: u32 = 2048;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateError {
    WrongXexHash { actual: String },
    NoDraw,
    NotATriangleList,
    InvalidRenderTarget(&'static str),
    MissingShader(&'static str),
    MissingGeometry(&'static str),
    NotDerivedFromGuest(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GateReport {
    pub fingerprint: u64,
    pub fields: usize,
    pub render_target: (u32, u32),
    pub ib_derived_registers: usize,
}

/// Verifies the snapshot of the first draw against the authentic trace
/// requirements. `xex_sha256` is the hash of the XEX that produced it.
pub fn verify_authentic_triangle_trace(
    xex_sha256: &str,
    snapshot: Option<&GuestDrawSnapshot>,
) -> Result<GateReport, GateError> {
    if !xex_sha256.eq_ignore_ascii_case(AUTHENTIC_TRIANGLE_XEX_SHA256) {
        return Err(GateError::WrongXexHash {
            actual: xex_sha256.to_owned(),
        });
    }
    let snapshot = snapshot.ok_or(GateError::NoDraw)?;
    if snapshot.draw.primitive_type != 4 || snapshot.draw.index_count != 3 {
        return Err(GateError::NotATriangleList);
    }
    let e = &snapshot.evidence;

    // Render target.
    if e.width == 0 || e.height == 0 {
        return Err(GateError::InvalidRenderTarget("empty-extent"));
    }
    if e.edram_end_tile <= e.edram_base_tile || e.edram_end_tile > EDRAM_TILES {
        return Err(GateError::InvalidRenderTarget("edram-range"));
    }
    if (e.edram_cols * e.edram_rows) != e.edram_end_tile - e.edram_base_tile {
        return Err(GateError::InvalidRenderTarget("edram-tile-count"));
    }
    if let DepthEvidence::Enabled {
        base_tile,
        end_tile,
    } = e.depth
        && base_tile < e.edram_end_tile
        && e.edram_base_tile < end_tile
    {
        return Err(GateError::InvalidRenderTarget("depth-overlaps-color"));
    }
    if !e.covers_render_target {
        return Err(GateError::InvalidRenderTarget(
            "resolve-does-not-cover-target",
        ));
    }
    if e.dest_region.size == 0 || !e.dest_region.writable {
        return Err(GateError::InvalidRenderTarget("destination-region"));
    }

    // Shaders.
    if snapshot.vertex_microcode.is_empty() {
        return Err(GateError::MissingShader("vertex"));
    }
    if snapshot.pixel_microcode.is_empty() {
        return Err(GateError::MissingShader("pixel"));
    }

    // Geometry: every vertex buffer the draw fetches must be captured in full.
    if e.vertex_buffers.is_empty() {
        return Err(GateError::MissingGeometry("no-vertex-fetch"));
    }
    for vertex in &e.vertex_buffers {
        let dwords = vertex.bytes / 4;
        if dwords == 0 {
            return Err(GateError::MissingGeometry("empty-vertex-buffer"));
        }
        for index in 0..dwords {
            if !snapshot.memory.contains_key(&(vertex.address + index * 4)) {
                return Err(GateError::MissingGeometry("vertex-words-not-captured"));
            }
        }
    }

    // Provenance: nothing the bridge consumes may be synthetic.
    let fields = snapshot.fields();
    for field in &fields {
        let required = matches!(
            field.name.as_str(),
            "rb_surface_info"
                | "rb_color_info"
                | "rb_modecontrol"
                | "pa_sc_window_scissor_br"
                | "resolve.dest_base"
        );
        let ok = match (&field.source, required) {
            (FieldSource::IbRegisterWrite { .. }, _) => true,
            (_, true) => false,
            (FieldSource::Derived(_), false)
            | (FieldSource::ShaderUpload, false)
            | (FieldSource::IbDrawPacket { .. }, false)
            | (FieldSource::GuestMemory { .. }, false)
            | (FieldSource::CapturedRegister { .. }, false) => true,
        };
        if !ok {
            return Err(GateError::NotDerivedFromGuest(field.name.clone()));
        }
    }
    // Every IB-attributed register must equal the IB word that supposedly wrote
    // it, and the snapshot must hold exactly that value.
    let mut ib_derived = 0;
    for (&register, &dword) in e
        .draw_register_writers
        .iter()
        .chain(e.resolve_register_writers.iter())
    {
        let Some(&word) = snapshot.indirect_words.get(dword) else {
            return Err(GateError::NotDerivedFromGuest(format!(
                "register 0x{register:04X}: ib dword {dword} out of range"
            )));
        };
        // Registers rewritten between the draw and the resolve (or coherency
        // handshakes) legitimately differ from the draw-time value.
        if e.draw_register_writers.get(&register) == Some(&dword)
            && !(0x0A29..=0x0A31).contains(&register)
            && snapshot.registers.get(&register).copied().unwrap_or(0) != word
        {
            return Err(GateError::NotDerivedFromGuest(format!(
                "register 0x{register:04X} differs from ib dword {dword}"
            )));
        }
        ib_derived += 1;
    }
    // Vertex words must be exactly what the memory map holds, and the memory
    // map may only contain regions the evidence proved live.
    for &address in snapshot.memory.keys() {
        let in_vertex = e
            .vertex_buffers
            .iter()
            .any(|v| address >= v.address && address < v.address + v.bytes);
        let in_resolve =
            (e.resolve_vertex_address..e.resolve_vertex_address + 24).contains(&address);
        if !in_vertex && !in_resolve {
            return Err(GateError::NotDerivedFromGuest(format!(
                "memory word 0x{address:08X} is outside the proven regions"
            )));
        }
    }

    Ok(GateReport {
        fingerprint: snapshot.fingerprint(),
        fields: fields.len(),
        render_target: (e.width, e.height),
        ib_derived_registers: ib_derived,
    })
}

/// SHA-256 (FIPS 180-4), lowercase hex. Used to identify the XEX without an
/// external dependency.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in message.chunks_exact(64) {
        let mut w = [0_u32; 64];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for (k, word) in K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(*k)
                .wrapping_add(*word);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(value);
        }
    }
    state.iter().map(|word| format!("{word:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest_draw_snapshot::tests::authentic_snapshot;
    use crate::guest_rt_evidence::RtEvidenceError;
    use xenia_core::gpu::GpuDrawCommand;

    fn pass() -> GuestDrawSnapshot {
        authentic_snapshot(&[])
    }

    fn verify(snapshot: &GuestDrawSnapshot) -> Result<GateReport, GateError> {
        verify_authentic_triangle_trace(AUTHENTIC_TRIANGLE_XEX_SHA256, Some(snapshot))
    }

    #[test]
    fn sha256_matches_fips_vectors() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(&[b'a'; 1000]),
            "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
        );
    }

    #[test]
    fn gate_accepts_the_authentic_valid_trace() {
        let report = verify(&pass()).unwrap();
        assert_eq!(report.render_target, (1280, 720));
        assert!(report.ib_derived_registers > 40);
        assert_eq!(report.fingerprint, pass().fingerprint());
    }

    #[test]
    fn gate_rejects_wrong_hash_and_absent_draw() {
        assert_eq!(
            verify_authentic_triangle_trace(&"0".repeat(64), Some(&pass())),
            Err(GateError::WrongXexHash {
                actual: "0".repeat(64)
            })
        );
        assert_eq!(
            verify_authentic_triangle_trace(AUTHENTIC_TRIANGLE_XEX_SHA256, None),
            Err(GateError::NoDraw)
        );
        let mut rectangle = pass();
        rectangle.draw = GpuDrawCommand {
            primitive_type: 8,
            ..rectangle.draw
        };
        assert_eq!(verify(&rectangle), Err(GateError::NotATriangleList));
    }

    #[test]
    fn gate_rejects_an_invalid_render_target() {
        let mut empty = pass();
        empty.evidence.width = 0;
        assert_eq!(
            verify(&empty),
            Err(GateError::InvalidRenderTarget("empty-extent"))
        );
        let mut beyond = pass();
        beyond.evidence.edram_end_tile = 2049;
        assert_eq!(
            verify(&beyond),
            Err(GateError::InvalidRenderTarget("edram-range"))
        );
        let mut miscounted = pass();
        miscounted.evidence.edram_rows += 1;
        assert_eq!(
            verify(&miscounted),
            Err(GateError::InvalidRenderTarget("edram-tile-count"))
        );
        let mut overlap = pass();
        overlap.evidence.depth = DepthEvidence::Enabled {
            base_tile: 1000,
            end_tile: 1100,
        };
        assert_eq!(
            verify(&overlap),
            Err(GateError::InvalidRenderTarget("depth-overlaps-color"))
        );
        let mut partial = pass();
        partial.evidence.covers_render_target = false;
        assert_eq!(
            verify(&partial),
            Err(GateError::InvalidRenderTarget(
                "resolve-does-not-cover-target"
            ))
        );
        // The evidence layer itself refuses to build a snapshot for a bad RT.
        let _ = RtEvidenceError::DepthAliasesColor;
    }

    #[test]
    fn gate_rejects_missing_shaders_and_geometry() {
        let mut no_vs = pass();
        no_vs.vertex_microcode.clear();
        assert_eq!(verify(&no_vs), Err(GateError::MissingShader("vertex")));
        let mut no_ps = pass();
        no_ps.pixel_microcode.clear();
        assert_eq!(verify(&no_ps), Err(GateError::MissingShader("pixel")));
        let mut no_fetch = pass();
        no_fetch.evidence.vertex_buffers.clear();
        assert_eq!(
            verify(&no_fetch),
            Err(GateError::MissingGeometry("no-vertex-fetch"))
        );
        let mut truncated = pass();
        truncated.memory.remove(&0x43_0010);
        assert_eq!(
            verify(&truncated),
            Err(GateError::MissingGeometry("vertex-words-not-captured"))
        );
    }

    #[test]
    fn gate_rejects_values_not_derived_from_the_guest() {
        // A register edited after capture no longer matches the IB word.
        let mut edited = pass();
        edited.registers.insert(0x2001, 0x2D1);
        assert!(matches!(
            verify(&edited),
            Err(GateError::NotDerivedFromGuest(_))
        ));
        // A register the guest never wrote cannot stand in for a required one.
        let mut invented = pass();
        invented.evidence.draw_register_writers.remove(&0x2001);
        assert_eq!(
            verify(&invented),
            Err(GateError::NotDerivedFromGuest("rb_color_info".into()))
        );
        // A writer pointing outside the IB.
        let mut dangling = pass();
        dangling.evidence.draw_register_writers.insert(0x2001, 9999);
        assert!(matches!(
            verify(&dangling),
            Err(GateError::NotDerivedFromGuest(_))
        ));
        // Memory outside the proven regions.
        let mut stray = pass();
        stray.memory.insert(0x50_0000, 0x1234);
        assert!(matches!(
            verify(&stray),
            Err(GateError::NotDerivedFromGuest(_))
        ));
    }
}
