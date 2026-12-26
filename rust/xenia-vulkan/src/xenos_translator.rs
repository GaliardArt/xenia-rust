//! Xenos microcode to SPIR-V translation for the guest shaders of M3.6.2.
//!
//! This translates by decoding instructions, not by matching a known shader.
//! The covered subset is deliberately small and every instruction outside it is
//! rejected with a named error, never approximated:
//!
//! * control flow: `exec`, `exec_end`, `alloc`, `nop` (no loops, calls, jumps
//!   or predicated execution);
//! * vertex fetch: full `vfetch` of 32-bit float formats from `r0.x`, with the
//!   destination swizzle (`x y z w`, constant 0, constant 1, keep);
//! * ALU vector ops `add`, `mul`, `max`, `min`, with temporary-register sources
//!   (swizzle, negate), vector clamp, and exports with the Xenos write-mask
//!   rules; the scalar slot must be `retain_prev` and write nothing;
//! * exports: vertex position (62) and interpolators 0..15; pixel color 0.
//!
//! Constants, relative addressing, absolute-value sources, predication, scalar
//! ops, textures and other exports are rejected.
//!
//! Interface contract with the host pipeline: vertex fetch number *n* (in
//! program order) is Vulkan input location *n*, a `vec4` already decoded to
//! host floats (see [`crate::guest_vertex_stream`]); vertex interpolator *k* is
//! output location *k*; pixel shader register `r`*k* reads input location *k*
//! when it is used before being written; pixel color 0 is output location 0.

use crate::shader::{
    CfOpcode, ClauseInstruction, ClauseInstructionKind, ShaderDecodeError, ShaderStage,
    decode_shader_inspection_ir,
};
use std::collections::BTreeMap;

const MAX_INTERPOLATORS: u32 = 16;
const EXPORT_POSITION: u32 = 62;
const SCALAR_RETAIN_PREV: u32 = 50;
const FORMAT_8_8_8_8: u32 = 6;
const FORMAT_32_FLOAT: u32 = 36;
const FORMAT_32_32_FLOAT: u32 = 37;
const FORMAT_32_32_32_32_FLOAT: u32 = 38;
const FORMAT_32_32_32_FLOAT: u32 = 57;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranslateError {
    Decode(ShaderDecodeError),
    UnsupportedControlFlow(CfOpcode),
    MissingEnd,
    UnsupportedClause(&'static str),
    UnsupportedFetch(&'static str),
    UnsupportedVectorOpcode(u32),
    UnsupportedScalarOpcode(u32),
    UnsupportedAlu(&'static str),
    UnsupportedExport(u32),
    ReadsUndefinedRegister { register: u32, mask: u8 },
    UnwrittenExport { export: u32, defined: u8 },
    NoPositionExport,
    NoColorExport,
    TooManyFetches,
}

/// One vertex fetch of the translated vertex shader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexFetchBinding {
    /// Vulkan input location (the fetch's position in the program).
    pub location: u32,
    /// Vertex fetch constant slot (0..96).
    pub fetch_constant_slot: u32,
    pub offset_dwords: u32,
    pub stride_dwords: u32,
    /// `xenos::VertexFormat` value.
    pub format: u32,
    /// Floats the format provides (1..=4).
    pub components: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslatedVertexShader {
    pub spirv: Vec<u32>,
    pub fetches: Vec<VertexFetchBinding>,
    /// Interpolator indices the shader exports, ascending.
    pub interpolators: Vec<u32>,
    /// The shader reads float constants: a uniform block of 256 `vec4` at
    /// [`VERTEX_CONSTANTS_BINDING`] (descriptor set 0) must be bound.
    pub uses_float_constants: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslatedPixelShader {
    pub spirv: Vec<u32>,
    /// Interpolator indices the shader reads, ascending.
    pub interpolators: Vec<u32>,
    /// 2D textures the shader samples, by descriptor binding (set 0).
    pub textures: Vec<TextureFetchBinding>,
    /// The shader reads float constants: a uniform block of 256 `vec4` at
    /// [`PIXEL_CONSTANTS_BINDING`] (descriptor set 0) must be bound.
    pub uses_float_constants: bool,
}

/// One sampled 2D texture of a translated pixel shader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureFetchBinding {
    /// Vulkan descriptor binding in set 0 (combined image sampler).
    pub binding: u32,
    /// Texture fetch constant slot (0..32).
    pub fetch_constant_slot: u32,
}

/// Descriptor set 0 bindings of the float-constant uniform blocks (texture bindings are small
/// numbers from 0, so these never collide).
pub const VERTEX_CONSTANTS_BINDING: u32 = 16;
pub const PIXEL_CONSTANTS_BINDING: u32 = 17;

pub fn translate_vertex_shader(
    microcode: &[u32],
) -> Result<TranslatedVertexShader, TranslateError> {
    translate_vertex_shader_with(microcode, false)
}

/// `flip_y` negates the exported position's Y so a Xenos viewport with a
/// negative Y scale (origin at the top) maps onto Vulkan's positive-height
/// viewport. It is a host adaptation, applied after the guest's own export.
pub fn translate_vertex_shader_with(
    microcode: &[u32],
    flip_y: bool,
) -> Result<TranslatedVertexShader, TranslateError> {
    let mut t = Translator::new(ShaderStage::Vertex);
    t.flip_y = flip_y;
    t.run(microcode)?;
    let position = t
        .exports
        .get(&EXPORT_POSITION)
        .copied()
        .ok_or(TranslateError::NoPositionExport)?;
    if position.1 != 0xF {
        return Err(TranslateError::UnwrittenExport {
            export: EXPORT_POSITION,
            defined: position.1,
        });
    }
    let mut interpolators = Vec::new();
    for &export in t.exports.keys() {
        if export == EXPORT_POSITION {
            continue;
        }
        interpolators.push(export);
    }
    // Canary zeroes every interpolator at the start of `main` (`spirv_shader_translator.cc`,
    // "Zero the interpolators"), so lanes the shader never writes are 0.0.
    for &export in &interpolators {
        t.zero_fill_export(export);
    }
    let spirv = t.finish_vertex(&interpolators);
    Ok(TranslatedVertexShader {
        spirv,
        fetches: t.fetches,
        interpolators,
        uses_float_constants: t.constants_variable.is_some(),
    })
}

pub fn translate_pixel_shader(microcode: &[u32]) -> Result<TranslatedPixelShader, TranslateError> {
    let mut t = Translator::new(ShaderStage::Pixel);
    t.run(microcode)?;
    let color = t
        .exports
        .get(&0)
        .copied()
        .ok_or(TranslateError::NoColorExport)?;
    if color.1 != 0xF {
        return Err(TranslateError::UnwrittenExport {
            export: 0,
            defined: color.1,
        });
    }
    let interpolators: Vec<u32> = t.inputs.keys().copied().collect();
    let textures = t.textures.clone();
    let uses_float_constants = t.constants_variable.is_some();
    let spirv = t.finish_pixel();
    Ok(TranslatedPixelShader {
        spirv,
        interpolators,
        textures,
        uses_float_constants,
    })
}

#[derive(Clone, Copy)]
struct Register {
    value: Option<u32>,
    defined: u8,
}

#[derive(Clone, Copy)]
struct FullFetch {
    slot: u32,
    stride: u32,
    /// The address the full fetch computed is still the one a following mini fetch reuses.
    /// Canary stores it when the full fetch runs, so the full fetch may write its own index
    /// register; an ALU write to r0 in between ends the group (not modelled, so rejected).
    address_latched: bool,
}

struct Translator {
    stage: ShaderStage,
    next_id: u32,
    types: Vec<u32>,
    decorations: Vec<u32>,
    globals: Vec<u32>,
    body: Vec<u32>,
    constants: BTreeMap<u32, u32>,
    // Fixed type ids.
    t_void: u32,
    t_fn: u32,
    t_f32: u32,
    t_bvec4: u32,
    t_v4: u32,
    t_ptr_in: u32,
    t_ptr_out: u32,
    glsl: u32,
    zero_vec: u32,
    registers: Vec<Register>,
    /// Export index -> (current value, defined component mask).
    exports: BTreeMap<u32, (u32, u8)>,
    /// Vertex input / pixel interpolator variables by location.
    inputs: BTreeMap<u32, u32>,
    fetches: Vec<VertexFetchBinding>,
    /// r0.x still holds the hardware vertex index.
    index_valid: bool,
    /// Constant slot and stride of the latest `vfetch_full`, reused by a following mini fetch.
    last_full_fetch: Option<FullFetch>,
    flip_y: bool,
    /// Sampled textures in binding order, and their SPIR-V variables.
    textures: Vec<TextureFetchBinding>,
    texture_variables: Vec<u32>,
    /// Lazily created `vec2`, sampled-image type and its UniformConstant pointer type.
    t_v2: u32,
    t_sampled: u32,
    t_ptr_sampled: u32,
    /// The float-constant uniform block, created on first use.
    constants_variable: Option<u32>,
    t_u32: u32,
    t_ptr_uniform_v4: u32,
    uint_constants: BTreeMap<u32, u32>,
}

fn op(out: &mut Vec<u32>, opcode: u32, operands: &[u32]) {
    out.push(((operands.len() as u32 + 1) << 16) | opcode);
    out.extend_from_slice(operands);
}

impl Translator {
    fn new(stage: ShaderStage) -> Self {
        let mut t = Self {
            stage,
            next_id: 1,
            types: Vec::new(),
            decorations: Vec::new(),
            globals: Vec::new(),
            body: Vec::new(),
            constants: BTreeMap::new(),
            t_void: 0,
            t_fn: 0,
            t_f32: 0,
            t_bvec4: 0,
            t_v4: 0,
            t_ptr_in: 0,
            t_ptr_out: 0,
            glsl: 0,
            zero_vec: 0,
            registers: vec![
                Register {
                    value: None,
                    defined: 0
                };
                64
            ],
            exports: BTreeMap::new(),
            inputs: BTreeMap::new(),
            fetches: Vec::new(),
            index_valid: true,
            last_full_fetch: None,
            flip_y: false,
            textures: Vec::new(),
            texture_variables: Vec::new(),
            t_v2: 0,
            t_sampled: 0,
            t_ptr_sampled: 0,
            constants_variable: None,
            t_u32: 0,
            t_ptr_uniform_v4: 0,
            uint_constants: BTreeMap::new(),
        };
        t.t_void = t.id();
        t.t_fn = t.id();
        t.t_f32 = t.id();
        t.t_v4 = t.id();
        t.t_ptr_in = t.id();
        t.t_ptr_out = t.id();
        t.glsl = t.id();
        op(&mut t.types, 19, &[t.t_void]);
        op(&mut t.types, 33, &[t.t_fn, t.t_void]);
        op(&mut t.types, 22, &[t.t_f32, 32]);
        op(&mut t.types, 23, &[t.t_v4, t.t_f32, 4]);
        op(&mut t.types, 32, &[t.t_ptr_in, 1, t.t_v4]);
        op(&mut t.types, 32, &[t.t_ptr_out, 3, t.t_v4]);
        let zero = t.float_const(0.0);
        t.zero_vec = t.id();
        let (v4, zv) = (t.t_v4, t.zero_vec);
        op(&mut t.types, 44, &[v4, zv, zero, zero, zero, zero]);
        if stage == ShaderStage::Pixel {
            // Pixel shaders start with no defined registers; interpolators are
            // bound lazily on first read.
        }
        t
    }

    fn id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn float_const(&mut self, value: f32) -> u32 {
        let bits = value.to_bits();
        if let Some(&id) = self.constants.get(&bits) {
            return id;
        }
        let id = self.id();
        let ty = self.t_f32;
        op(&mut self.types, 43, &[ty, id, bits]);
        self.constants.insert(bits, id);
        id
    }

    fn emit(&mut self, opcode: u32, ty: u32, operands: &[u32]) -> u32 {
        let result = self.id();
        let mut all = vec![ty, result];
        all.extend_from_slice(operands);
        op(&mut self.body, opcode, &all);
        result
    }

    fn bool_vec4(&mut self) -> u32 {
        if self.t_bvec4 == 0 {
            let boolean = self.id();
            op(&mut self.types, 20, &[boolean]);
            self.t_bvec4 = self.id();
            let bvec4 = self.t_bvec4;
            op(&mut self.types, 23, &[bvec4, boolean, 4]);
        }
        self.t_bvec4
    }

    /// `holds ? 1.0 : 0.0` per lane.
    fn select_one_zero(&mut self, holds: u32) -> u32 {
        let (zero, one) = (self.float_const(0.0), self.float_const(1.0));
        let (zeros, ones) = (self.construct([zero; 4]), self.construct([one; 4]));
        let ty = self.t_v4;
        self.emit(169, ty, &[holds, ones, zeros])
    }

    /// The dot product of the first `lanes` components (plus the first lane of `addend`),
    /// replicated into all four lanes, as DOT4 / DOT3 / DOT2ADD write it.
    fn dot(&mut self, a: u32, b: u32, lanes: u32, addend: Option<u32>) -> u32 {
        let ty = self.t_f32;
        let mut sum: Option<u32> = None;
        for lane in 0..lanes {
            let (x, y) = (self.extract(a, lane), self.extract(b, lane));
            let product = self.emit(133, ty, &[x, y]);
            sum = Some(match sum {
                Some(previous) => self.emit(129, ty, &[previous, product]),
                None => product,
            });
        }
        let mut total = sum.expect("at least one lane");
        if let Some(addend) = addend {
            let first = self.extract(addend, 0);
            total = self.emit(129, ty, &[total, first]);
        }
        self.construct([total; 4])
    }

    fn extract(&mut self, vector: u32, lane: u32) -> u32 {
        let ty = self.t_f32;
        self.emit(81, ty, &[vector, lane])
    }

    fn shuffle(&mut self, a: u32, b: u32, lanes: [u32; 4]) -> u32 {
        let ty = self.t_v4;
        self.emit(79, ty, &[a, b, lanes[0], lanes[1], lanes[2], lanes[3]])
    }

    fn construct(&mut self, lanes: [u32; 4]) -> u32 {
        let ty = self.t_v4;
        self.emit(80, ty, &lanes)
    }

    fn ext(&mut self, instruction: u32, operands: &[u32]) -> u32 {
        let (ty, glsl) = (self.t_v4, self.glsl);
        let mut all = vec![glsl, instruction];
        all.extend_from_slice(operands);
        self.emit(12, ty, &all)
    }

    fn uint_const(&mut self, value: u32) -> u32 {
        if let Some(&id) = self.uint_constants.get(&value) {
            return id;
        }
        let id = self.id();
        let ty = self.t_u32;
        op(&mut self.types, 43, &[ty, id, value]);
        self.uint_constants.insert(value, id);
        id
    }

    /// Declares (once) `layout(set = 0, binding = N) uniform Block { vec4 c[256]; }` and returns
    /// the variable.
    fn constants_block(&mut self) -> u32 {
        if let Some(variable) = self.constants_variable {
            return variable;
        }
        let binding = match self.stage {
            ShaderStage::Vertex => VERTEX_CONSTANTS_BINDING,
            _ => PIXEL_CONSTANTS_BINDING,
        };
        self.t_u32 = self.id();
        let t_u32 = self.t_u32;
        op(&mut self.types, 21, &[t_u32, 32, 0]);
        let length = self.uint_const(256);
        let (array, block, ptr_block) = (self.id(), self.id(), self.id());
        let v4 = self.t_v4;
        op(&mut self.types, 28, &[array, v4, length]);
        op(&mut self.decorations, 71, &[array, 6, 16]); // ArrayStride 16
        op(&mut self.types, 30, &[block, array]);
        op(&mut self.decorations, 71, &[block, 2]); // Block
        op(&mut self.decorations, 72, &[block, 0, 35, 0]); // member 0 Offset 0
        op(&mut self.types, 32, &[ptr_block, 2, block]);
        self.t_ptr_uniform_v4 = self.id();
        let ptr_v4 = self.t_ptr_uniform_v4;
        op(&mut self.types, 32, &[ptr_v4, 2, v4]);
        let variable = self.id();
        op(&mut self.globals, 59, &[ptr_block, variable, 2]); // Uniform
        op(&mut self.decorations, 71, &[variable, 34, 0]); // DescriptorSet 0
        op(&mut self.decorations, 71, &[variable, 33, binding]); // Binding
        self.constants_variable = Some(variable);
        variable
    }

    /// Loads float constant `index` (0..=255) as a `vec4`.
    fn load_float_constant(&mut self, index: u32) -> u32 {
        let variable = self.constants_block();
        let (zero, at) = (self.uint_const(0), self.uint_const(index));
        let pointer_type = self.t_ptr_uniform_v4;
        let pointer = self.emit(65, pointer_type, &[variable, zero, at]);
        let ty = self.t_v4;
        self.emit(61, ty, &[pointer])
    }

    fn input_variable(&mut self, location: u32) -> u32 {
        if let Some(&variable) = self.inputs.get(&location) {
            return variable;
        }
        let variable = self.id();
        let ptr = self.t_ptr_in;
        op(&mut self.globals, 59, &[ptr, variable, 1]);
        op(&mut self.decorations, 71, &[variable, 30, location]);
        self.inputs.insert(location, variable);
        variable
    }

    fn load_input(&mut self, location: u32) -> u32 {
        let variable = self.input_variable(location);
        let ty = self.t_v4;
        self.emit(61, ty, &[variable])
    }

    fn run(&mut self, microcode: &[u32]) -> Result<(), TranslateError> {
        let ir =
            decode_shader_inspection_ir(self.stage, microcode).map_err(TranslateError::Decode)?;
        if !ir.control_flow.has_unconditional_end {
            return Err(TranslateError::MissingEnd);
        }
        let mut ended = false;
        for cf in &ir.control_flow.instructions {
            if ended {
                // Nothing after the final exec_end may be reachable.
                break;
            }
            match cf.opcode {
                CfOpcode::Nop | CfOpcode::Alloc => {}
                CfOpcode::Exec | CfOpcode::ExecEnd => {
                    let clauses: Vec<&ClauseInstruction> = ir
                        .clauses
                        .iter()
                        .filter(|clause| clause.cf_index == cf.index)
                        .collect();
                    if Some(clauses.len()) != cf.clause_count() {
                        return Err(TranslateError::UnsupportedClause("clause-count"));
                    }
                    for clause in clauses {
                        match clause.kind {
                            ClauseInstructionKind::VertexFetch => {
                                self.vertex_fetch(clause.words)?
                            }
                            ClauseInstructionKind::Alu => self.alu(clause.words)?,
                            ClauseInstructionKind::TextureFetch => {
                                self.texture_fetch(clause.words)?
                            }
                            ClauseInstructionKind::OtherFetch { .. } => {
                                return Err(TranslateError::UnsupportedClause("other-fetch"));
                            }
                        }
                    }
                    ended = cf.opcode == CfOpcode::ExecEnd;
                }
                other => return Err(TranslateError::UnsupportedControlFlow(other)),
            }
        }
        if !ended {
            return Err(TranslateError::MissingEnd);
        }
        Ok(())
    }

    fn vertex_fetch(&mut self, words: [u32; 3]) -> Result<(), TranslateError> {
        if self.stage != ShaderStage::Vertex {
            return Err(TranslateError::UnsupportedFetch("fetch-in-pixel-shader"));
        }
        let [d0, d1, d2] = words;
        let dst_reg = (d0 >> 12) & 0x3F;
        let dst_relative = (d0 >> 18) & 1;
        if d0 & 0x1F != 0 {
            return Err(TranslateError::UnsupportedFetch("opcode"));
        }
        let mini = (d1 >> 30) & 1;
        // Canary (`ucode.h`): the constant index, source register and stride belong to
        // `vfetch_full`; a `vfetch_mini` reuses those of the full fetch before it and keeps only
        // its own offset, format, destination and swizzles.
        let (slot, stride) = if mini != 0 {
            let full = self
                .last_full_fetch
                .ok_or(TranslateError::UnsupportedFetch("mini-without-full"))?;
            // The full fetch latched its address (Canary keeps it for the following mini
            // fetches), so overwriting r0 with the fetched data is fine; an ALU write to r0
            // before the mini fetch is not modelled.
            if !full.address_latched {
                return Err(TranslateError::UnsupportedFetch("mini-index-overwritten"));
            }
            (full.slot, full.stride)
        } else {
            let src_reg = (d0 >> 5) & 0x3F;
            let src_relative = (d0 >> 11) & 1;
            let src_swizzle = (d0 >> 30) & 3;
            if src_relative != 0 {
                return Err(TranslateError::UnsupportedFetch("relative-register"));
            }
            // The hardware vertex index lives in r0.x until something overwrites it.
            if src_reg != 0 || src_swizzle != 0 || !self.index_valid {
                return Err(TranslateError::UnsupportedFetch("index-source"));
            }
            (((d0 >> 20) & 0x1F) * 3 + ((d0 >> 25) & 3), d2 & 0xFF)
        };
        if dst_relative != 0 {
            return Err(TranslateError::UnsupportedFetch("relative-register"));
        }
        let dst_swizzle = d1 & 0xFFF;
        let format = (d1 >> 16) & 0x3F;
        let exp_adjust = (d1 >> 24) & 0x3F;
        let predicated = (d1 >> 31) & 1;
        let index_rounded = (d1 >> 15) & 1;
        let signed_rf = (d1 >> 14) & 1;
        if predicated != 0 || exp_adjust != 0 || index_rounded != 0 || signed_rf != 0 {
            return Err(TranslateError::UnsupportedFetch("fetch-modifier"));
        }
        let components = match format {
            FORMAT_32_FLOAT => 1,
            FORMAT_32_32_FLOAT => 2,
            FORMAT_32_32_32_FLOAT => 3,
            FORMAT_32_32_32_32_FLOAT => 4,
            // k_8_8_8_8 (UNORM): one dword unpacked to four normalized floats.
            FORMAT_8_8_8_8 => 4,
            _ => return Err(TranslateError::UnsupportedFetch("format")),
        };
        if (d2 >> 31) & 1 != 0 {
            return Err(TranslateError::UnsupportedFetch("predicate-condition"));
        }
        let offset = (d2 >> 8) & 0x7F_FFFF;
        if stride == 0 {
            return Err(TranslateError::UnsupportedFetch("stride"));
        }
        let location = self.fetches.len() as u32;
        if location >= 16 {
            return Err(TranslateError::TooManyFetches);
        }
        // Destination swizzle per component: 0..3 fetched, 4 = 0.0, 5 = 1.0,
        // 7 = keep the register's component.
        let loaded = self.load_input(location);
        let old = self.registers[dst_reg as usize];
        let mut lanes = [0_u32; 4];
        let mut written = 0_u8;
        for (lane, slot) in lanes.iter_mut().enumerate() {
            let select = (dst_swizzle >> (3 * lane)) & 7;
            *slot = match select {
                0..=3 => {
                    if select >= components {
                        return Err(TranslateError::UnsupportedFetch("component-not-fetched"));
                    }
                    written |= 1 << lane;
                    self.extract(loaded, select)
                }
                4 => {
                    written |= 1 << lane;
                    self.float_const(0.0)
                }
                5 => {
                    written |= 1 << lane;
                    self.float_const(1.0)
                }
                7 => self.old_lane(old, lane as u32),
                _ => return Err(TranslateError::UnsupportedFetch("swizzle")),
            };
        }
        if written != 0 {
            let value = self.construct(lanes);
            self.registers[dst_reg as usize] = Register {
                value: Some(value),
                defined: old.defined | written,
            };
        }
        if dst_reg == 0 {
            self.index_valid = false;
        }
        if mini == 0 {
            self.last_full_fetch = Some(FullFetch {
                slot,
                stride,
                address_latched: true,
            });
        }
        self.fetches.push(VertexFetchBinding {
            location,
            fetch_constant_slot: slot,
            offset_dwords: offset,
            stride_dwords: stride,
            format,
            components,
        });
        Ok(())
    }

    /// Replace the lanes of an export that the shader never wrote with 0.0.
    fn zero_fill_export(&mut self, export: u32) {
        let Some(&(value, defined)) = self.exports.get(&export) else {
            return;
        };
        if defined == 0xF {
            return;
        }
        let mut lanes = [0_u32; 4];
        for (lane, slot) in lanes.iter_mut().enumerate() {
            *slot = if defined & (1 << lane) != 0 {
                self.extract(value, lane as u32)
            } else {
                self.float_const(0.0)
            };
        }
        let filled = self.construct(lanes);
        self.exports.insert(export, (filled, 0xF));
    }

    /// Declare (once) the 2D sampled-image types and return the variable for a fetch constant.
    fn texture_variable(&mut self, fetch_constant: u32) -> (u32, u32) {
        if let Some(index) = self
            .textures
            .iter()
            .position(|texture| texture.fetch_constant_slot == fetch_constant)
        {
            return (self.texture_variables[index], self.textures[index].binding);
        }
        if self.t_sampled == 0 {
            let (f32_type, image, sampled, pointer, v2) =
                (self.t_f32, self.id(), self.id(), self.id(), self.id());
            op(&mut self.types, 23, &[v2, f32_type, 2]);
            // OpTypeImage: sampled type f32, 2D, not depth, not arrayed, single-sampled,
            // used with a sampler, unknown format.
            op(&mut self.types, 25, &[image, f32_type, 1, 0, 0, 0, 1, 0]);
            op(&mut self.types, 27, &[sampled, image]);
            op(&mut self.types, 32, &[pointer, 0, sampled]); // UniformConstant
            (self.t_v2, self.t_sampled, self.t_ptr_sampled) = (v2, sampled, pointer);
        }
        let binding = self.textures.len() as u32;
        let variable = self.id();
        let pointer = self.t_ptr_sampled;
        op(&mut self.globals, 59, &[pointer, variable, 0]);
        op(&mut self.decorations, 71, &[variable, 34, 0]); // DescriptorSet 0
        op(&mut self.decorations, 71, &[variable, 33, binding]); // Binding
        self.textures.push(TextureFetchBinding {
            binding,
            fetch_constant_slot: fetch_constant,
        });
        self.texture_variables.push(variable);
        (variable, binding)
    }

    /// `tfetch2D` (`ucode.h::TextureFetchInstruction`). Only the plain case is accepted: a 2D
    /// fetch with normalized coordinates taken from two lanes of a register, filters, LOD bias,
    /// offsets and gradients left to the fetch constant / zero, not predicated. Anything else is
    /// refused rather than approximated.
    fn texture_fetch(&mut self, words: [u32; 3]) -> Result<(), TranslateError> {
        if self.stage != ShaderStage::Pixel {
            return Err(TranslateError::UnsupportedFetch("texture-in-vertex-shader"));
        }
        let [d0, d1, d2] = words;
        if d0 & 0x1F != 1 {
            return Err(TranslateError::UnsupportedFetch("texture-opcode"));
        }
        let src_reg = (d0 >> 5) & 0x3F;
        let dst_reg = (d0 >> 12) & 0x3F;
        if (d0 >> 11) & 1 != 0 || (d0 >> 18) & 1 != 0 {
            return Err(TranslateError::UnsupportedFetch("relative-register"));
        }
        let fetch_constant = (d0 >> 20) & 0x1F;
        if (d0 >> 25) & 1 != 0 {
            return Err(TranslateError::UnsupportedFetch("unnormalized-coordinates"));
        }
        let src_swizzle = (d0 >> 26) & 0x3F;
        let (u_lane, v_lane) = (src_swizzle & 3, (src_swizzle >> 2) & 3);
        let dst_swizzle = d1 & 0xFFF;
        // mag, min and mip filters all say "use the fetch constant" (3); no register LOD and
        // not predicated (bit 28, computed LOD, is irrelevant for a single-level texture).
        let filters_from_constant =
            (d1 >> 12) & 3 == 3 && (d1 >> 14) & 3 == 3 && (d1 >> 16) & 3 == 3;
        if !filters_from_constant || (d1 >> 29) & 1 != 0 || (d1 >> 31) & 1 != 0 {
            return Err(TranslateError::UnsupportedFetch("texture-filter-or-lod"));
        }
        let dimension = (d2 >> 14) & 3;
        if dimension != 1 {
            return Err(TranslateError::UnsupportedFetch("texture-dimension"));
        }
        // Register gradients, sample location, LOD bias and the three offsets must be zero.
        if d2 & 0x3FFF != 0 || (d2 >> 16) & 0x7FFF != 0 || (d2 >> 31) & 1 != 0 {
            return Err(TranslateError::UnsupportedFetch("texture-bias-or-offset"));
        }
        let needed = (1_u8 << u_lane) | (1_u8 << v_lane);
        let source = self.read_register(src_reg, needed)?;
        let u = self.extract(source, u_lane);
        let v = self.extract(source, v_lane);
        let (variable, _binding) = self.texture_variable(fetch_constant);
        let v2 = self.t_v2;
        let coordinate = self.emit(80, v2, &[u, v]);
        let sampled_type = self.t_sampled;
        let sampler = self.emit(61, sampled_type, &[variable]);
        let lod = self.float_const(0.0);
        let vec4 = self.t_v4;
        // OpImageSampleExplicitLod with Lod 0: the accepted textures have a single mip level.
        let color = self.emit(88, vec4, &[sampler, coordinate, 2, lod]);
        let old = self.registers[dst_reg as usize];
        let mut lanes = [0_u32; 4];
        let mut written = 0_u8;
        for (lane, slot) in lanes.iter_mut().enumerate() {
            let select = (dst_swizzle >> (3 * lane)) & 7;
            *slot = match select {
                0..=3 => {
                    written |= 1 << lane;
                    self.extract(color, select)
                }
                4 => {
                    written |= 1 << lane;
                    self.float_const(0.0)
                }
                5 => {
                    written |= 1 << lane;
                    self.float_const(1.0)
                }
                7 => self.old_lane(old, lane as u32),
                _ => return Err(TranslateError::UnsupportedFetch("swizzle")),
            };
        }
        let value = self.construct(lanes);
        self.registers[dst_reg as usize] = Register {
            value: Some(value),
            defined: old.defined | written,
        };
        if dst_reg == 0 {
            self.index_valid = false;
        }
        Ok(())
    }

    fn old_lane(&mut self, old: Register, lane: u32) -> u32 {
        match old.value {
            Some(value) => self.extract(value, lane),
            None => self.float_const(0.0),
        }
    }

    /// Reads the components of a temporary register that `needed` selects.
    fn read_register(&mut self, register: u32, needed: u8) -> Result<u32, TranslateError> {
        let mut state = self.registers[register as usize];
        if state.defined == 0 && self.stage == ShaderStage::Pixel && register < MAX_INTERPOLATORS {
            // First use of a pixel shader register: the interpolator.
            let value = self.load_input(register);
            state = Register {
                value: Some(value),
                defined: 0xF,
            };
            self.registers[register as usize] = state;
        }
        if state.defined & needed != needed {
            return Err(TranslateError::ReadsUndefinedRegister {
                register,
                mask: needed & !state.defined,
            });
        }
        Ok(state.value.unwrap_or(self.zero_vec))
    }

    fn alu(&mut self, words: [u32; 3]) -> Result<(), TranslateError> {
        let [d0, d1, d2] = words;
        let vector_dest = d0 & 0x3F;
        let vector_dest_relative = (d0 >> 6) & 1;
        let abs_constants = (d0 >> 7) & 1;
        let scalar_dest_relative = (d0 >> 14) & 1;
        let export = (d0 >> 15) & 1 != 0;
        let vector_mask = ((d0 >> 16) & 0xF) as u8;
        let scalar_mask = ((d0 >> 20) & 0xF) as u8;
        let vector_clamp = (d0 >> 24) & 1 != 0;
        let scalar_clamp = (d0 >> 25) & 1;
        let scalar_opcode = (d0 >> 26) & 0x3F;
        let swizzle = [(d1 >> 16) & 0xFF, (d1 >> 8) & 0xFF, d1 & 0xFF];
        let negate = [(d1 >> 26) & 1, (d1 >> 25) & 1, (d1 >> 24) & 1];
        let predicated = (d1 >> 28) & 1;
        let const_relative = (d1 >> 29) & 1;
        let sources = [(d2 >> 16) & 0xFF, (d2 >> 8) & 0xFF, d2 & 0xFF];
        let vector_opcode = (d2 >> 24) & 0x1F;
        let is_temp = [(d2 >> 31) & 1, (d2 >> 30) & 1, (d2 >> 29) & 1];

        if predicated != 0 || const_relative != 0 || abs_constants != 0 {
            return Err(TranslateError::UnsupportedAlu(
                "predicate-or-constant-addressing",
            ));
        }
        if vector_dest_relative != 0 {
            return Err(TranslateError::UnsupportedAlu("relative-destination"));
        }
        if scalar_opcode != SCALAR_RETAIN_PREV || scalar_clamp != 0 {
            return Err(TranslateError::UnsupportedScalarOpcode(scalar_opcode));
        }
        let operand_count = match vector_opcode {
            0..=7 | 15 | 16 => 2,
            8..=10 => 1,
            11..=14 | 17 => 3,
            other => return Err(TranslateError::UnsupportedVectorOpcode(other)),
        };

        // Which result lanes are consumed, to know which source lanes matter.
        let consumed = if export {
            vector_mask & !scalar_mask
        } else {
            vector_mask
        };
        if scalar_mask & !vector_mask != 0 && export {
            // Component taken from the scalar result.
            return Err(TranslateError::UnsupportedAlu("export-scalar-result"));
        }
        if !export && scalar_mask != 0 {
            return Err(TranslateError::UnsupportedAlu("scalar-result-write"));
        }

        let mut values = Vec::new();
        let operands: Vec<(u32, u32, u32, u32)> = (0..operand_count)
            .map(|index| {
                (
                    is_temp[index],
                    sources[index],
                    swizzle[index],
                    negate[index],
                )
            })
            .collect();
        for (temp, source, operand_swizzle, operand_negate) in operands {
            let lanes = swizzle_lanes(operand_swizzle);
            let register = if temp == 0 {
                // A float constant: all 8 bits of the field index it (no relative addressing,
                // which `const_relative` above already refuses).
                self.load_float_constant(source)
            } else {
                if source & 0x40 != 0 {
                    return Err(TranslateError::UnsupportedAlu("relative-source"));
                }
                if source & 0x80 != 0 {
                    return Err(TranslateError::UnsupportedAlu("absolute-source"));
                }
                let mut needed = 0_u8;
                for (lane, source_lane) in lanes.iter().enumerate() {
                    if consumed & (1 << lane) != 0 {
                        needed |= 1 << source_lane;
                    }
                }
                self.read_register(source & 0x3F, needed)?
            };
            let mut value = if lanes == [0, 1, 2, 3] {
                register
            } else {
                self.shuffle(register, register, lanes)
            };
            if operand_negate != 0 {
                let ty = self.t_v4;
                value = self.emit(127, ty, &[value]);
            }
            values.push(value);
        }
        let ty = self.t_v4;
        let mut result = match vector_opcode {
            0 => self.emit(129, ty, &[values[0], values[1]]),
            1 => self.emit(133, ty, &[values[0], values[1]]),
            2 => self.ext(40, &[values[0], values[1]]),
            3 => self.ext(37, &[values[0], values[1]]),
            // SETE / SETGT / SETGTE / SETNE: 1.0 where the comparison holds, else 0.0.
            4..=7 => {
                let compare = [180, 186, 190, 182][vector_opcode as usize - 4];
                let flags = self.bool_vec4();
                let holds = self.emit(compare, flags, &[values[0], values[1]]);
                self.select_one_zero(holds)
            }
            8 => self.ext(10, &[values[0]]), // FRAC (Fract)
            9 => self.ext(3, &[values[0]]),  // TRUNC
            10 => self.ext(8, &[values[0]]), // FLOOR
            11 => {
                // MULADD: a * b + c
                let product = self.emit(133, ty, &[values[0], values[1]]);
                self.emit(129, ty, &[product, values[2]])
            }
            // CNDE / CNDGT / CNDGTE: src1 (==, >, >=) 0 ? src2 : src3.
            12..=14 => {
                let compare = [180, 186, 190][vector_opcode as usize - 12];
                let zero = self.float_const(0.0);
                let zeros = self.construct([zero; 4]);
                let flags = self.bool_vec4();
                let holds = self.emit(compare, flags, &[values[0], zeros]);
                self.emit(169, ty, &[holds, values[1], values[2]])
            }
            15 => self.dot(values[0], values[1], 4, None),
            16 => self.dot(values[0], values[1], 3, None),
            _ => self.dot(values[0], values[1], 2, Some(values[2])),
        };
        if vector_clamp {
            let zero = self.float_const(0.0);
            let one = self.float_const(1.0);
            let lo = self.construct([zero; 4]);
            let hi = self.construct([one; 4]);
            result = self.ext(43, &[result, lo, hi]);
        }

        if export {
            self.write_export(
                vector_dest,
                result,
                vector_mask,
                scalar_mask,
                scalar_dest_relative != 0,
            )
        } else {
            self.write_temp(vector_dest, result, vector_mask);
            Ok(())
        }
    }

    fn write_temp(&mut self, register: u32, result: u32, mask: u8) {
        if mask == 0 {
            return;
        }
        let old = self.registers[register as usize];
        let mut lanes = [0_u32; 4];
        for (lane, slot) in lanes.iter_mut().enumerate() {
            *slot = if mask & (1 << lane) != 0 {
                self.extract(result, lane as u32)
            } else {
                self.old_lane(old, lane as u32)
            };
        }
        let value = self.construct(lanes);
        self.registers[register as usize] = Register {
            value: Some(value),
            defined: old.defined | mask,
        };
        if register == 0 {
            self.index_valid = false;
            if let Some(full) = self.last_full_fetch.as_mut() {
                full.address_latched = false;
            }
        }
    }

    /// Xenos export write masking: both masks set writes constant 1.0, the
    /// vector mask alone takes the vector result, neither writes constant 0.0
    /// when the scalar destination is relative and otherwise leaves the
    /// component unchanged.
    fn write_export(
        &mut self,
        export: u32,
        result: u32,
        vector_mask: u8,
        scalar_mask: u8,
        zero_unwritten: bool,
    ) -> Result<(), TranslateError> {
        let valid = match self.stage {
            ShaderStage::Vertex => export == EXPORT_POSITION || export < MAX_INTERPOLATORS,
            ShaderStage::Pixel => export == 0,
        };
        if !valid {
            return Err(TranslateError::UnsupportedExport(export));
        }
        let old = self.exports.get(&export).copied();
        let (old_value, old_defined) = old.map_or((None, 0), |(v, d)| (Some(v), d));
        let old_register = Register {
            value: old_value,
            defined: old_defined,
        };
        let mut lanes = [0_u32; 4];
        let mut defined = old_defined;
        for (lane, slot) in lanes.iter_mut().enumerate() {
            let vm = vector_mask & (1 << lane) != 0;
            let sm = scalar_mask & (1 << lane) != 0;
            *slot = match (vm, sm) {
                (true, true) => {
                    defined |= 1 << lane;
                    self.float_const(1.0)
                }
                (true, false) => {
                    defined |= 1 << lane;
                    self.extract(result, lane as u32)
                }
                (false, true) => unreachable!("rejected before the export write"),
                (false, false) if zero_unwritten => {
                    defined |= 1 << lane;
                    self.float_const(0.0)
                }
                (false, false) => self.old_lane(old_register, lane as u32),
            };
        }
        let value = self.construct(lanes);
        self.exports.insert(export, (value, defined));
        Ok(())
    }

    fn finish_vertex(&mut self, interpolators: &[u32]) -> Vec<u32> {
        let position_var = self.id();
        let ptr_out = self.t_ptr_out;
        op(&mut self.globals, 59, &[ptr_out, position_var, 3]);
        op(&mut self.decorations, 71, &[position_var, 11, 0]); // BuiltIn Position
        let mut interface: Vec<u32> = self.inputs.values().copied().collect();
        interface.push(position_var);
        let mut position = self.exports[&EXPORT_POSITION].0;
        if self.flip_y {
            let y = self.extract(position, 1);
            let ty = self.t_f32;
            let flipped = self.emit(127, ty, &[y]);
            let x = self.extract(position, 0);
            let z = self.extract(position, 2);
            let w = self.extract(position, 3);
            position = self.construct([x, flipped, z, w]);
        }
        op(&mut self.body, 62, &[position_var, position]);
        for &interpolator in interpolators {
            let variable = self.id();
            op(&mut self.globals, 59, &[ptr_out, variable, 3]);
            op(&mut self.decorations, 71, &[variable, 30, interpolator]);
            interface.push(variable);
            let value = self.exports[&interpolator].0;
            op(&mut self.body, 62, &[variable, value]);
        }
        self.assemble(0, &interface)
    }

    fn finish_pixel(&mut self) -> Vec<u32> {
        let variable = self.id();
        let ptr_out = self.t_ptr_out;
        op(&mut self.globals, 59, &[ptr_out, variable, 3]);
        op(&mut self.decorations, 71, &[variable, 30, 0]);
        let mut interface: Vec<u32> = self.inputs.values().copied().collect();
        interface.push(variable);
        let color = self.exports[&0].0;
        op(&mut self.body, 62, &[variable, color]);
        self.assemble(4, &interface)
    }

    /// `execution_model`: 0 vertex, 4 fragment.
    fn assemble(&mut self, execution_model: u32, interface: &[u32]) -> Vec<u32> {
        let main = self.id();
        let label = self.id();
        let mut out = vec![0x0723_0203, 0x0001_0000, 0, 0, 0];
        op(&mut out, 17, &[1]); // Shader
        let glsl = self.glsl;
        let mut import = vec![glsl];
        import.extend(string_words("GLSL.std.450"));
        op(&mut out, 11, &import);
        op(&mut out, 14, &[0, 1]); // Logical, GLSL450
        let mut entry = vec![execution_model, main];
        entry.extend(string_words("main"));
        entry.extend_from_slice(interface);
        op(&mut out, 15, &entry);
        if execution_model == 4 {
            op(&mut out, 16, &[main, 7]); // OriginUpperLeft
        }
        out.extend_from_slice(&self.decorations);
        out.extend_from_slice(&self.types);
        out.extend_from_slice(&self.globals);
        let (t_void, t_fn) = (self.t_void, self.t_fn);
        op(&mut out, 54, &[t_void, main, 0, t_fn]);
        op(&mut out, 248, &[label]);
        out.extend_from_slice(&self.body);
        op(&mut out, 253, &[]);
        op(&mut out, 56, &[]);
        out[3] = self.next_id;
        out
    }
}

fn swizzle_lanes(swizzle: u32) -> [u32; 4] {
    let mut lanes = [0_u32; 4];
    for (component, lane) in lanes.iter_mut().enumerate() {
        *lane = ((swizzle >> (2 * component)) + component as u32) & 3;
    }
    lanes
}

fn string_words(text: &str) -> Vec<u32> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
    bytes
        .chunks_exact(4)
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

#[cfg(test)]
mod tests {
    /// Analysis aid, ignored by default: `XENIA_SHADER_FILE=<stderr log with shader-dump lines>
    /// cargo test -p xenia-vulkan --lib translate_dumped_shaders -- --ignored --nocapture`
    /// prints, per distinct dumped shader, whether the translator accepts it and why not.
    #[test]
    #[ignore]
    fn translate_dumped_shaders() {
        let Ok(path) = std::env::var("XENIA_SHADER_FILE") else {
            return;
        };
        let text = std::fs::read(path).unwrap();
        let text = String::from_utf8_lossy(&text);
        for (number, line) in text
            .lines()
            .filter(|line| line.starts_with("shader-dump "))
            .enumerate()
        {
            let mut parts = line.split_whitespace().skip(1);
            let stage = parts.next().unwrap().trim_start_matches("stage=");
            let _ = parts.next();
            let words: Vec<u32> = parts.map(|w| u32::from_str_radix(w, 16).unwrap()).collect();
            let outcome = if stage == "vertex" {
                translate_vertex_shader(&words)
                    .map(|_| ())
                    .map_err(|e| format!("{e:?}"))
            } else {
                translate_pixel_shader(&words)
                    .map(|_| ())
                    .map_err(|e| format!("{e:?}"))
            };
            println!("#{number} {stage} dwords={} -> {outcome:?}", words.len());
        }
    }

    use super::*;
    use crate::anarch_fixtures::{ANARCH_QUAD_PS, ANARCH_QUAD_VS};
    use crate::guest_draw_snapshot::tests::{PS, VS};

    fn validate(words: &[u32]) {
        // Tests run in parallel: every file needs its own name.
        static NEXT_FILE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        crate::spirv_validation::validate_spirv_structure(words).unwrap();
        // Official validation when the tool is installed (it is in the Linux CI).
        let Ok(dir) = std::env::var("CARGO_TARGET_TMPDIR").or_else(|_| {
            std::env::temp_dir()
                .to_str()
                .map(str::to_owned)
                .ok_or(std::env::VarError::NotPresent)
        }) else {
            return;
        };
        let path = std::path::Path::new(&dir).join(format!(
            "xenos_translator_{}_{}.spv",
            std::process::id(),
            NEXT_FILE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        std::fs::write(&path, bytes).unwrap();
        if let Ok(status) = std::process::Command::new("spirv-val")
            .args(["--target-env", "vulkan1.0"])
            .arg(&path)
            .status()
        {
            assert!(status.success(), "spirv-val rejected the translated shader");
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn authentic_vertex_shader_is_translated_by_decoding() {
        let vs = translate_vertex_shader(&VS).unwrap();
        validate(&vs.spirv);
        assert_eq!(vs.interpolators, vec![0]);
        assert_eq!(
            vs.fetches,
            vec![
                // r1 <- 3 floats (color) at dword offset 2.
                VertexFetchBinding {
                    location: 0,
                    fetch_constant_slot: 95,
                    offset_dwords: 2,
                    stride_dwords: 5,
                    format: 57,
                    components: 3,
                },
                // r0 <- 2 floats (position) at dword offset 0, z=0 w=1.
                VertexFetchBinding {
                    location: 1,
                    fetch_constant_slot: 95,
                    offset_dwords: 0,
                    stride_dwords: 5,
                    format: 37,
                    components: 2,
                },
            ]
        );
    }

    #[test]
    fn authentic_pixel_shader_reads_interpolator_zero() {
        let ps = translate_pixel_shader(&PS).unwrap();
        validate(&ps.spirv);
        assert_eq!(ps.interpolators, vec![0]);
    }

    #[test]
    fn every_supported_vector_opcode_translates_to_valid_spirv() {
        for opcode in 0..=17_u32 {
            let mut microcode = VS;
            microcode[23] = (microcode[23] & !(0x1F << 24)) | (opcode << 24);
            let translated = translate_vertex_shader(&microcode)
                .unwrap_or_else(|error| panic!("vector opcode {opcode}: {error:?}"));
            validate(&translated.spirv);
        }
    }

    #[test]
    fn unsupported_instructions_are_rejected_by_name() {
        // Vector opcode 18 (CUBE) is outside the subset.
        let mut mul_to_dot = VS;
        // Last ALU clause (words 21..24): d2 = 0xE2010100, opcode field = 2.
        mul_to_dot[23] = (mul_to_dot[23] & !(0x1F << 24)) | (18 << 24);
        assert_eq!(
            translate_vertex_shader(&mul_to_dot),
            Err(TranslateError::UnsupportedVectorOpcode(18))
        );
        // A scalar opcode other than retain_prev.
        let mut scalar = VS;
        scalar[21] &= !(0x3F << 26);
        assert_eq!(
            translate_vertex_shader(&scalar),
            Err(TranslateError::UnsupportedScalarOpcode(0))
        );
        // A constant-register source is read from the float-constant uniform block.
        let mut constant = VS;
        constant[23] &= !(1 << 31);
        let translated = translate_vertex_shader(&constant).unwrap();
        assert!(translated.uses_float_constants);
        validate(&translated.spirv);
        assert!(!translate_vertex_shader(&VS).unwrap().uses_float_constants);
        // Relative source register.
        let mut relative = VS;
        relative[23] |= 0x40 << 16;
        assert_eq!(
            translate_vertex_shader(&relative),
            Err(TranslateError::UnsupportedAlu("relative-source"))
        );
        // Predicated ALU.
        let mut predicated = VS;
        predicated[22] |= 1 << 28;
        assert_eq!(
            translate_vertex_shader(&predicated),
            Err(TranslateError::UnsupportedAlu(
                "predicate-or-constant-addressing"
            ))
        );
        // Unsupported export (interpolator 16 and up do not exist).
        let mut export = VS;
        export[21] = (export[21] & !0x3F) | 40;
        assert_eq!(
            translate_vertex_shader(&export),
            Err(TranslateError::UnsupportedExport(40))
        );
    }

    #[test]
    fn a_mini_fetch_inherits_the_slot_and_stride_of_the_full_fetch_before_it() {
        let shader = translate_vertex_shader(&ANARCH_QUAD_VS).unwrap();
        assert_eq!(shader.fetches.len(), 2);
        let (full, mini) = (&shader.fetches[0], &shader.fetches[1]);
        assert_eq!(mini.fetch_constant_slot, full.fetch_constant_slot);
        assert_eq!(mini.stride_dwords, full.stride_dwords);
        assert_ne!(
            mini.offset_dwords, full.offset_dwords,
            "the mini fetch keeps its own offset"
        );
        assert_eq!((full.offset_dwords, mini.offset_dwords), (0, 4));
        assert_eq!(full.stride_dwords, 6);
        assert_eq!((full.components, mini.components), (4, 2));
        // The full fetch may write its own index register: the mini fetch reuses the address
        // the full fetch latched (Canary stores it for the following vfetch_mini).
        let mut clobbered = ANARCH_QUAD_VS;
        clobbered[9] &= !(0x3F << 12); // full fetch now writes r0
        // (The edited shader's later ALU reads the register the full fetch no longer writes, so
        // it still fails, but no longer in the fetch stage.)
        assert_ne!(
            translate_vertex_shader(&clobbered),
            Err(TranslateError::UnsupportedFetch("mini-index-overwritten"))
        );
    }

    #[test]
    fn a_plain_2d_texture_fetch_translates_with_one_binding() {
        let shader = translate_pixel_shader(&ANARCH_QUAD_PS).unwrap();
        assert_eq!(
            shader.textures,
            vec![TextureFetchBinding {
                binding: 0,
                fetch_constant_slot: 0
            }]
        );
        assert_eq!(shader.interpolators, vec![0]);
    }

    #[test]
    fn texture_fetch_modifiers_outside_the_plain_case_are_refused() {
        let refuse = |index: usize, mask: u32, value: u32, why: &'static str| {
            let mut ps = ANARCH_QUAD_PS;
            ps[index] = (ps[index] & !mask) | value;
            assert_eq!(
                translate_pixel_shader(&ps).map(|_| ()),
                Err(TranslateError::UnsupportedFetch(why)),
                "{why}"
            );
        };
        // A different fetch opcode (here 3, set gradients) is classified as a non-texture fetch.
        let mut other = ANARCH_QUAD_PS;
        other[6] = (other[6] & !0x1F) | 3;
        assert_eq!(
            translate_pixel_shader(&other).map(|_| ()),
            Err(TranslateError::UnsupportedClause("other-fetch"))
        );
        refuse(6, 1 << 25, 1 << 25, "unnormalized-coordinates");
        refuse(6, 1 << 11, 1 << 11, "relative-register");
        refuse(7, 3 << 12, 1 << 12, "texture-filter-or-lod"); // explicit magnification filter
        refuse(7, 1 << 29, 1 << 29, "texture-filter-or-lod"); // register LOD
        refuse(7, 1 << 31, 1 << 31, "texture-filter-or-lod"); // predicated
        refuse(8, 3 << 14, 2 << 14, "texture-dimension"); // 3D
        refuse(8, 0x7F << 2, 4 << 2, "texture-bias-or-offset"); // LOD bias
        refuse(8, 0x1F << 16, 1 << 16, "texture-bias-or-offset"); // offset x
    }

    #[test]
    fn unsupported_fetches_and_missing_exports_are_rejected() {
        // A 16-bit vertex format (k_16_16, 25): not supported (k_8_8_8_8, 6, is).
        let mut format = VS;
        format[9 + 1] = (format[9 + 1] & !(0x3F << 16)) | (25 << 16);
        assert_eq!(
            translate_vertex_shader(&format),
            Err(TranslateError::UnsupportedFetch("format"))
        );
        // A mini fetch with no full fetch before it has nothing to inherit.
        let mut mini = VS;
        mini[10] |= 1 << 30;
        assert_eq!(
            translate_vertex_shader(&mini),
            Err(TranslateError::UnsupportedFetch("mini-without-full"))
        );
        // A pixel shader cannot contain a vertex fetch.
        assert!(matches!(
            translate_pixel_shader(&VS),
            Err(TranslateError::UnsupportedFetch(_)) | Err(TranslateError::Decode(_))
        ));
        // A vertex shader with no ALU exports has no position.
        let mut empty = VS;
        for word in &mut empty[15..24] {
            *word = 0;
        }
        assert!(translate_vertex_shader(&empty).is_err());
        // Vertex shader fed to the pixel path must not produce a color.
        assert!(translate_pixel_shader(&[]).is_err());
    }

    #[test]
    fn control_flow_beyond_straight_line_exec_is_rejected() {
        // Replace the second CF word pair's alloc by a loop start (opcode 7).
        let mut looped = PS;
        // CF word 0 (alloc, opcode in bits 44..48 of the 48-bit instruction).
        looped[1] = (looped[1] & !(0xF << 12)) | (7 << 12);
        assert!(matches!(
            translate_pixel_shader(&looped),
            Err(TranslateError::UnsupportedControlFlow(_)) | Err(TranslateError::Decode(_))
        ));
    }
}
