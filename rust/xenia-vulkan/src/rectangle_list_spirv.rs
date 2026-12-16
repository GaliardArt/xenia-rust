//! Diagnostic SPIR-V interface for RECTANGLE_LIST vertex streams.
//!
//! The vertex stage forwards the 16 guest interpolator slots as smooth
//! varyings. The fragment stage writes interpolator 0 unchanged. This is an
//! interface/rasterization probe, not a Xenos pixel-shader translator.

fn emit(words: &mut Vec<u32>, opcode: u16, operands: &[u32]) {
    words.push(((operands.len() as u32 + 1) << 16) | u32::from(opcode));
    words.extend_from_slice(operands);
}

fn name_words(name: &str) -> Vec<u32> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().div_ceil(4) * 4, 0);
    bytes
        .chunks_exact(4)
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

/// Location 0 is clip position; locations 1..=16 are guest interpolators.
pub fn rectangle_list_vertex_spirv() -> Vec<u32> {
    const POSITION_INPUT: u32 = 11;
    const PER_VERTEX_OUTPUT: u32 = 12;
    const MAIN: u32 = 13;
    const LABEL: u32 = 14;
    const POSITION_PTR: u32 = 15;
    const POSITION_VALUE: u32 = 16;
    const FIRST_INTERPOLATOR_INPUT: u32 = 20;
    const FIRST_INTERPOLATOR_OUTPUT: u32 = 40;
    const FIRST_INTERPOLATOR_VALUE: u32 = 60;
    let bound = FIRST_INTERPOLATOR_VALUE + 16;
    let mut w = vec![0x0723_0203, 0x0001_0000, 0, bound, 0];
    emit(&mut w, 17, &[1]); // Shader
    emit(&mut w, 14, &[0, 1]); // Logical GLSL450
    let mut entry = vec![0, MAIN];
    entry.extend(name_words("main"));
    entry.push(POSITION_INPUT);
    entry.push(PER_VERTEX_OUTPUT);
    for slot in 0..16 {
        entry.push(FIRST_INTERPOLATOR_INPUT + slot);
        entry.push(FIRST_INTERPOLATOR_OUTPUT + slot);
    }
    emit(&mut w, 15, &entry);
    emit(&mut w, 71, &[POSITION_INPUT, 30, 0]);
    emit(&mut w, 71, &[7, 2]); // Block
    emit(&mut w, 72, &[7, 0, 11, 0]); // BuiltIn Position
    for slot in 0..16 {
        emit(&mut w, 71, &[FIRST_INTERPOLATOR_INPUT + slot, 30, slot + 1]);
        emit(&mut w, 71, &[FIRST_INTERPOLATOR_OUTPUT + slot, 30, slot]);
    }
    emit(&mut w, 19, &[1]); // void
    emit(&mut w, 33, &[2, 1]); // function type
    emit(&mut w, 22, &[3, 32]); // float
    emit(&mut w, 23, &[4, 3, 4]); // vec4
    emit(&mut w, 21, &[5, 32, 0]); // uint
    emit(&mut w, 43, &[5, 6, 0]); // zero
    emit(&mut w, 30, &[7, 4]); // gl_PerVertex
    emit(&mut w, 32, &[8, 1, 4]); // ptr Input vec4
    emit(&mut w, 32, &[9, 3, 7]); // ptr Output gl_PerVertex
    emit(&mut w, 32, &[10, 3, 4]); // ptr Output vec4
    emit(&mut w, 59, &[8, POSITION_INPUT, 1]);
    emit(&mut w, 59, &[9, PER_VERTEX_OUTPUT, 3]);
    for slot in 0..16 {
        emit(&mut w, 59, &[8, FIRST_INTERPOLATOR_INPUT + slot, 1]);
        emit(&mut w, 59, &[10, FIRST_INTERPOLATOR_OUTPUT + slot, 3]);
    }
    emit(&mut w, 54, &[1, MAIN, 0, 2]);
    emit(&mut w, 248, &[LABEL]);
    emit(&mut w, 65, &[10, POSITION_PTR, PER_VERTEX_OUTPUT, 6]);
    emit(&mut w, 61, &[4, POSITION_VALUE, POSITION_INPUT]);
    emit(&mut w, 62, &[POSITION_PTR, POSITION_VALUE]);
    for slot in 0..16 {
        let value = FIRST_INTERPOLATOR_VALUE + slot;
        emit(&mut w, 61, &[4, value, FIRST_INTERPOLATOR_INPUT + slot]);
        emit(&mut w, 62, &[FIRST_INTERPOLATOR_OUTPUT + slot, value]);
    }
    emit(&mut w, 253, &[]);
    emit(&mut w, 56, &[]);
    w
}

/// Writes interpolator 0 to RT0. Remaining inputs are declared to validate
/// the complete 16-slot stage interface even though this probe consumes slot 0.
pub fn rectangle_list_fragment_spirv() -> Vec<u32> {
    const MAIN: u32 = 40;
    const LABEL: u32 = 41;
    const FIRST_INPUT: u32 = 20;
    const COLOR_OUTPUT: u32 = 60;
    const VALUE: u32 = 61;
    const BOUND: u32 = 62;
    let mut w = vec![0x0723_0203, 0x0001_0000, 0, BOUND, 0];
    emit(&mut w, 17, &[1]);
    emit(&mut w, 14, &[0, 1]);
    let mut entry = vec![4, MAIN];
    entry.extend(name_words("main"));
    entry.push(COLOR_OUTPUT);
    for slot in 0..16 {
        entry.push(FIRST_INPUT + slot);
    }
    emit(&mut w, 15, &entry);
    emit(&mut w, 16, &[MAIN, 7]); // OriginUpperLeft
    emit(&mut w, 71, &[COLOR_OUTPUT, 30, 0]);
    for slot in 0..16 {
        emit(&mut w, 71, &[FIRST_INPUT + slot, 30, slot]);
    }
    emit(&mut w, 19, &[1]);
    emit(&mut w, 33, &[2, 1]);
    emit(&mut w, 22, &[3, 32]);
    emit(&mut w, 23, &[4, 3, 4]);
    emit(&mut w, 32, &[5, 1, 4]); // ptr Input vec4
    emit(&mut w, 32, &[6, 3, 4]); // ptr Output vec4
    for slot in 0..16 {
        emit(&mut w, 59, &[5, FIRST_INPUT + slot, 1]);
    }
    emit(&mut w, 59, &[6, COLOR_OUTPUT, 3]);
    emit(&mut w, 54, &[1, MAIN, 0, 2]);
    emit(&mut w, 248, &[LABEL]);
    emit(&mut w, 61, &[4, VALUE, FIRST_INPUT]);
    emit(&mut w, 62, &[COLOR_OUTPUT, VALUE]);
    emit(&mut w, 253, &[]);
    emit(&mut w, 56, &[]);
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_complete_sixteen_slot_vertex_fragment_interface() {
        let vertex = rectangle_list_vertex_spirv();
        let fragment = rectangle_list_fragment_spirv();
        assert_eq!(vertex[3], 76);
        assert_eq!(fragment[3], 62);
        assert!(vertex.windows(4).any(|w| w == [0x0004_0047, 20, 30, 1]));
        assert!(vertex.windows(4).any(|w| w == [0x0004_0047, 35, 30, 16]));
        assert!(vertex.windows(4).any(|w| w == [0x0004_0047, 40, 30, 0]));
        assert!(vertex.windows(4).any(|w| w == [0x0004_0047, 55, 30, 15]));
        assert!(fragment.windows(4).any(|w| w == [0x0004_0047, 20, 30, 0]));
        assert!(fragment.windows(4).any(|w| w == [0x0004_0047, 35, 30, 15]));
        assert_eq!(
            crate::spirv_validation::validate_spirv_structure(&vertex),
            Ok(())
        );
        assert_eq!(
            crate::spirv_validation::validate_spirv_structure(&fragment),
            Ok(())
        );
    }
}
