//! SPIR-V binary validation boundaries. These checks supplement, not replace,
//! the official spirv-val Vulkan target-environment checks in the Linux CI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpirvStructureError {
    InvalidHeader,
    InvalidInstruction,
    InvalidIdBound,
    MissingShaderCapability,
    MissingMemoryModel,
    MissingEntryPoint,
    MissingFunctionEnd,
}

/// Check basic binary integrity and key module declarations. Fail closed on
/// truncated streams and unknown zero-sized instructions.
pub fn validate_spirv_structure(words: &[u32]) -> Result<(), SpirvStructureError> {
    if words.len() < 6
        || words[0] != 0x0723_0203
        || words[1] != 0x0001_0000
        || words[2] != 0
        || words[3] <= 1
        || words[4] != 0
    {
        return Err(SpirvStructureError::InvalidHeader);
    }
    let bound = words[3];
    let mut i = 5_usize;
    let mut capability = false;
    let mut memory = false;
    let mut entry = false;
    let mut end = false;
    while i < words.len() {
        let len = (words[i] >> 16) as usize;
        let opcode = (words[i] & 0xffff) as u16;
        if len == 0 || len > words.len() - i {
            return Err(SpirvStructureError::InvalidInstruction);
        }
        if opcode == 17 && len >= 2 && words[i + 1] == 1 {
            capability = true;
        }
        if opcode == 14 && len == 3 {
            memory = true;
        }
        if opcode == 15 && len >= 4 {
            if words[i + 2] >= bound {
                return Err(SpirvStructureError::InvalidIdBound);
            }
            entry = true;
        }
        if opcode == 56 && len == 1 {
            end = true;
        }
        i += len;
    }
    if !capability {
        return Err(SpirvStructureError::MissingShaderCapability);
    }
    if !memory {
        return Err(SpirvStructureError::MissingMemoryModel);
    }
    if !entry {
        return Err(SpirvStructureError::MissingEntryPoint);
    }
    if !end {
        return Err(SpirvStructureError::MissingFunctionEnd);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_pixel_and_vertex_spirv_are_well_formed() {
        let c = [[0.0_f32; 4]; 256];
        let cf = (2_u64 << 44) | 1 | (1 << 12);
        let header = [cf as u32, (cf >> 32) as u32, 0];
        let mut vs = header.to_vec();
        vs.extend_from_slice(&[62 | (1 << 15) | (15 << 16), 0, 0]);
        let mut ps = header.to_vec();
        ps.extend_from_slice(&[(1 << 15) | (15 << 16), 0, 0]);
        for words in [
            crate::vertex_spirv::translate_vertex_add_export(&vs, &c).unwrap(),
            crate::pixel_spirv::translate_pixel_add_export(&ps, &c).unwrap(),
        ] {
            assert_eq!(validate_spirv_structure(&words), Ok(()));
            let mut corrupted = words.clone();
            corrupted[5] = 0;
            assert_eq!(
                validate_spirv_structure(&corrupted),
                Err(SpirvStructureError::InvalidInstruction)
            );
            let mut corrupted = words.clone();
            corrupted[3] = 1;
            assert_eq!(
                validate_spirv_structure(&corrupted),
                Err(SpirvStructureError::InvalidHeader)
            );
        }
    }

    #[test]
    fn spirv_val_vulkan_1_0_on_generated_shader_subsets() {
        if std::env::var_os("XENIA_REQUIRE_SPIRV_VAL").is_none() {
            return;
        }
        let c = [[0.0_f32; 4]; 256];
        let cf = (2_u64 << 44) | 1 | (1 << 12);
        let header = [cf as u32, (cf >> 32) as u32, 0];
        let mut vs = header.to_vec();
        vs.extend_from_slice(&[62 | (1 << 15) | (15 << 16), 0, 0]);
        let mut ps = header.to_vec();
        ps.extend_from_slice(&[(1 << 15) | (15 << 16), 0, 0]);
        let shaders = [
            crate::vertex_spirv::translate_vertex_add_export(&vs, &c).unwrap(),
            crate::pixel_spirv::translate_pixel_add_export(&ps, &c).unwrap(),
        ];
        for (index, shader) in shaders.iter().enumerate() {
            let file = std::env::temp_dir().join(format!(
                "xenia-rust-p24-{}-{index}.spv",
                std::process::id()
            ));
            let bytes: Vec<u8> = shader.iter().flat_map(|word| word.to_le_bytes()).collect();
            std::fs::write(&file, bytes).expect("save generated SPIR-V");
            let output = std::process::Command::new("spirv-val")
                .args(["--target-env", "vulkan1.0"])
                .arg(&file)
                .output()
                .expect("spirv-val required by CI");
            let _ = std::fs::remove_file(&file);
            assert!(
                output.status.success(),
                "spirv-val rejected generated shader {index}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}
