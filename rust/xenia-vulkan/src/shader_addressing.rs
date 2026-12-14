//! Bounded ALU register addressing for the Xenos CPU reference executor.
//! The address register a0 indexes constants; aL indexes temporary registers
//! and constants when the microcode selects loop-relative addressing.
//! The actual loop control-flow interpreter is not implemented here.

use crate::shader::AluOperands;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderAddressRegisters {
    pub a0: Option<i32>,
    pub a_l: Option<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderAddressError {
    MissingAddressRegister,
    MissingLoopRegister,
    TemporaryOutOfRange(i32),
    ConstantOutOfRange(i32),
    ExportDestinationCannotBeRelative,
}

/// Resolve every relative operand against a snapshot of a0 and aL. Reject
/// unavailable addresses and out-of-range references rather than silently
/// wrapping into another guest register.
pub fn resolve_alu_addressing(
    alu: &AluOperands,
    address: ShaderAddressRegisters,
) -> Result<AluOperands, ShaderAddressError> {
    let mut result = *alu;
    for source in &mut result.sources {
        let base = i32::from(source.register);
        let offset = if source.is_temporary && source.temporary_relative {
            address.a_l.ok_or(ShaderAddressError::MissingLoopRegister)?
        } else if !source.is_temporary && source.constant_relative {
            if alu.const_address_register_relative {
                address
                    .a0
                    .ok_or(ShaderAddressError::MissingAddressRegister)?
            } else {
                address.a_l.ok_or(ShaderAddressError::MissingLoopRegister)?
            }
        } else {
            continue;
        };
        let resolved = base + offset;
        if source.is_temporary {
            if !(0..64).contains(&resolved) {
                return Err(ShaderAddressError::TemporaryOutOfRange(resolved));
            }
            source.temporary_relative = false;
        } else {
            if !(0..256).contains(&resolved) {
                return Err(ShaderAddressError::ConstantOutOfRange(resolved));
            }
            source.constant_relative = false;
        }
        source.register = resolved as u8;
    }
    if (42..=47).contains(&alu.scalar_opcode) && alu.scalar_special_const_relative {
        let offset = if alu.const_address_register_relative {
            address
                .a0
                .ok_or(ShaderAddressError::MissingAddressRegister)?
        } else {
            address.a_l.ok_or(ShaderAddressError::MissingLoopRegister)?
        };
        let index = i32::from(alu.scalar_special_const_register) + offset;
        if !(0..256).contains(&index) {
            return Err(ShaderAddressError::ConstantOutOfRange(index));
        }
        result.scalar_special_const_register = index as u8;
        result.scalar_special_const_relative = false;
    }
    if result.vector_destination_relative {
        if result.export {
            return Err(ShaderAddressError::ExportDestinationCannotBeRelative);
        }
        let index = i32::from(result.vector_destination)
            + address.a_l.ok_or(ShaderAddressError::MissingLoopRegister)?;
        if !(0..64).contains(&index) {
            return Err(ShaderAddressError::TemporaryOutOfRange(index));
        }
        result.vector_destination = index as u8;
        result.vector_destination_relative = false;
    }
    // When exporting, scalar_dest_rel is a zero-fill flag, not addressing.
    if result.scalar_destination_relative && !result.export {
        let index = i32::from(result.scalar_destination)
            + address.a_l.ok_or(ShaderAddressError::MissingLoopRegister)?;
        if !(0..64).contains(&index) {
            return Err(ShaderAddressError::TemporaryOutOfRange(index));
        }
        result.scalar_destination = index as u8;
        result.scalar_destination_relative = false;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader::decode_alu_operands;

    #[test]
    fn resolves_a0_relative_constants_and_al_relative_temporaries() {
        let mut alu = decode_alu_operands([0, 1 << 29, 0]);
        alu.sources[0].is_temporary = false;
        alu.sources[0].register = 10;
        alu.sources[0].constant_relative = true;
        alu.sources[1].is_temporary = true;
        alu.sources[1].register = 5;
        alu.sources[1].temporary_relative = true;
        alu.vector_destination_relative = true;
        alu.vector_destination = 3;
        let resolved = resolve_alu_addressing(
            &alu,
            ShaderAddressRegisters {
                a0: Some(7),
                a_l: Some(2),
            },
        )
        .unwrap();
        assert_eq!(resolved.sources[0].register, 17);
        assert_eq!(resolved.sources[1].register, 7);
        assert_eq!(resolved.vector_destination, 5);
        assert!(!resolved.sources[0].constant_relative);
        assert!(!resolved.sources[1].temporary_relative);
    }

    #[test]
    fn missing_or_invalid_relative_addresses_fail_closed() {
        let mut alu = decode_alu_operands([0, 1 << 29, 0]);
        alu.sources[0].is_temporary = false;
        alu.sources[0].register = 0;
        alu.sources[0].constant_relative = true;
        assert_eq!(
            resolve_alu_addressing(&alu, ShaderAddressRegisters::default()),
            Err(ShaderAddressError::MissingAddressRegister)
        );
        assert_eq!(
            resolve_alu_addressing(
                &alu,
                ShaderAddressRegisters {
                    a0: Some(-1),
                    a_l: None,
                }
            ),
            Err(ShaderAddressError::ConstantOutOfRange(-1))
        );
    }

    #[test]
    fn export_zero_fill_flag_is_not_relative_scalar_destination() {
        let mut alu = decode_alu_operands([1 << 15, 0, 0]);
        alu.scalar_destination_relative = true;
        assert!(resolve_alu_addressing(&alu, ShaderAddressRegisters::default()).is_ok());
    }
}
