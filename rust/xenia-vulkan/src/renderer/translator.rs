//! Xenos microcode to WGSL (compiled to SPIR-V in-process by `naga`).
//!
//! Unlike [`crate::xenos_translator`], which refuses whatever it cannot prove, this covers the
//! whole ALU and fetch instruction set a title uses; the few operations left out (memory export,
//! texture weights, explicit gradients) degrade to a neutral value. Canary's `ucode.h` and
//! `shader_translator.cc` are the reference for encodings and semantics.

use crate::shader::{
    AluOperands, CfInstruction, CfOpcode, ShaderDecodeError, ShaderStage, decode_alu_operands,
    decode_control_flow,
};
use std::collections::BTreeSet;
use std::fmt::Write as _;

/// How host vertices are produced from guest ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VertexMode {
    /// One host vertex per guest vertex, through the index buffer.
    Indexed,
    /// Six host vertices per three-vertex guest rectangle.
    Rectangle,
    /// Six host vertices per guest point.
    Point,
}

/// Texture dimensionality as the fetch instruction sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FetchDimension {
    D2,
    D3,
    Cube,
}

/// One texture and sampler pair a shader reads. Filters are the raw instruction overrides
/// (3, or 7 for anisotropy, mean "use the fetch constant").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureSlot {
    pub fetch_constant: u8,
    pub dimension: FetchDimension,
    pub mag_filter: u8,
    pub min_filter: u8,
    pub mip_filter: u8,
    pub aniso_filter: u8,
}

/// A vertex fetch constant a shader reads, with the dwords it needs per index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexFetch {
    /// 0..95.
    pub constant: u8,
    pub stride: u32,
    /// End of the furthest element read, relative to the vertex.
    pub extent: u32,
    /// Only ever read at the index of the vertex, not at one the shader works out (bones,
    /// instances): the draw's indices then tell which part of the buffer is needed.
    pub by_vertex: bool,
}

#[derive(Clone, Debug)]
pub struct TranslatedShader {
    pub wgsl: String,
    pub textures: Vec<TextureSlot>,
    pub vertex_fetches: Vec<VertexFetch>,
    /// Pixel stage: bit n set when color n is exported.
    pub color_exports: u8,
    pub writes_depth: bool,
    /// Runs (first, count) of the bank's float constants the shader reads. They are uploaded one
    /// behind the other, and the shader counts them that way.
    pub constants: Vec<(u16, u16)>,
    /// Pixel stage: some pixels may be dropped.
    pub discards: bool,
    /// The Direct3D library's vertex shader for clears: positions come straight from the first
    /// three floats of the seven per vertex behind fetch constant 0.
    pub clears: bool,
}

#[derive(Clone, Debug)]
pub enum TranslateError {
    Decode(ShaderDecodeError),
    Compile(String),
}

/// Declarations shared by both stages. `System` mirrors `super::System`.
const PRELUDE: &str = r"
struct Slot {
    // Two vertex fetch constants, the last ones in the first slot, as titles use those most:
    // buffer dword offset, endianness.
    fetch: vec4<u32>,
    // One texture constant: width, height, depth, exponent scale...
    tex_size: vec4<f32>,
    // ...component signs (2 bits each), LOD bias bits.
    tex_info: vec4<u32>,
}
struct System {
    ndc_scale: vec4<f32>,
    ndc_offset: vec4<f32>,
    // x: vertex format flags, y: alpha function (8 = off), z: index base (dwords), w: index offset
    flags: vec4<u32>,
    // x: alpha reference, yz: constant point radius in NDC, w: unused
    misc: vec4<f32>,
    color_scale: vec4<f32>,
    // x: gamma target mask, y: param_gen register (255 = off), z: interpolator count,
    // w: alpha to mask (bits 0-7: 2x2 threshold offsets, 8-9: guest MSAA mode, 10: enabled)
    pixel: vec4<u32>,
    bools: array<vec4<u32>, 2>,
    loops: array<vec4<u32>, 8>,
    // Only as many as the draw uses are uploaded.
    slots: array<Slot, 48>,
}
@group(0) @binding(0) var<uniform> sys: System;
@group(0) @binding(1) var<uniform> vertex_constants: array<vec4<f32>, 256>;
@group(0) @binding(2) var<uniform> pixel_constants: array<vec4<f32>, 256>;
@group(0) @binding(3) var<storage, read> guest: array<u32>;

const FLT_MAX: f32 = 3.40282346e38;
var<private> ps: f32;
var<private> a0: i32;
var<private> p0: bool;
var<private> loop_index: array<i32, 5>;
var<private> loop_iteration: array<i32, 5>;
var<private> depth: i32;
var<private> fetch_lod: f32;

fn m1(a: f32, b: f32) -> f32 { return select(a * b, 0.0, a == 0.0 || b == 0.0); }
fn m4(a: vec4<f32>, b: vec4<f32>) -> vec4<f32> {
    return select(a * b, vec4<f32>(0.0), (a == vec4<f32>(0.0)) | (b == vec4<f32>(0.0)));
}
fn f4(c: vec4<bool>) -> vec4<f32> { return select(vec4<f32>(0.0), vec4<f32>(1.0), c); }
fn clamp_inf(v: f32) -> f32 { return clamp(v, -FLT_MAX, FLT_MAX); }
fn is_huge(v: f32) -> bool { return !(abs(v) <= FLT_MAX); }
fn inf_to_zero(v: f32) -> f32 { return select(v, 0.0, abs(v) > FLT_MAX); }
fn address(v: f32) -> i32 { return i32(clamp(v, -256.0, 255.0)); }
fn guest_bool(i: u32) -> bool {
    return ((sys.bools[i >> 7u][(i >> 5u) & 3u] >> (i & 31u)) & 1u) != 0u;
}
fn guest_loop(i: u32) -> u32 { return sys.loops[i >> 2u][i & 3u]; }
fn swap(v: u32, e: u32) -> u32 {
    if (e == 1u) { return ((v & 0x00FF00FFu) << 8u) | ((v >> 8u) & 0x00FF00FFu); }
    if (e == 2u) {
        let h = ((v & 0x00FF00FFu) << 8u) | ((v >> 8u) & 0x00FF00FFu);
        return (h << 16u) | (h >> 16u);
    }
    if (e == 3u) { return (v << 16u) | (v >> 16u); }
    return v;
}
fn cube_vector(v: vec4<f32>) -> vec4<f32> {
    // The operand arrives swizzled as zzxy.
    let x = v.z; let y = v.w; let z = v.x;
    if (abs(z) >= abs(x) && abs(z) >= abs(y)) {
        return vec4<f32>(-y, select(x, -x, z < 0.0), 2.0 * z, select(4.0, 5.0, z < 0.0));
    }
    if (abs(y) >= abs(x)) {
        return vec4<f32>(select(z, -z, y < 0.0), x, 2.0 * y, select(2.0, 3.0, y < 0.0));
    }
    return vec4<f32>(-y, select(-z, z, x < 0.0), 2.0 * x, select(0.0, 1.0, x < 0.0));
}
fn cube_direction(c: vec3<f32>) -> vec3<f32> {
    let s = 2.0 * c.x - 3.0; let t = 2.0 * c.y - 3.0;
    switch (i32(c.z + 0.5)) {
        case 0: { return vec3<f32>(1.0, -t, -s); }
        case 1: { return vec3<f32>(-1.0, -t, s); }
        case 2: { return vec3<f32>(s, 1.0, t); }
        case 3: { return vec3<f32>(s, -1.0, -t); }
        case 4: { return vec3<f32>(s, -t, 1.0); }
        default: { return vec3<f32>(-s, -t, -1.0); }
    }
}
fn from_gamma(v: f32) -> f32 {
    // The console's piecewise-linear approximation of the sRGB curve.
    if (v < 0.25098) { return v * 0.25; }
    if (v < 0.37647) { return v * 0.5 - 0.0627451; }
    if (v < 0.75294) { return v - 0.25098; }
    return v * 2.0 - 1.00392;
}
fn to_gamma(x: f32) -> f32 {
    let v = clamp(x, 0.0, 1.0);
    if (v < 0.0627451) { return v * 4.0; }
    if (v < 0.12549) { return v * 2.0 + 0.12549; }
    if (v < 0.50196) { return v + 0.25098; }
    return min(v * 0.5 + 0.50196, 1.0);
}
fn component_sign(v: f32, s: u32) -> f32 {
    // Signed data in an unsigned 8-bit image: reinterpret as two's complement.
    if (s == 1u) { return max(select(v * 255.0, v * 255.0 - 256.0, v > 0.5) / 127.0, -1.0); }
    if (s == 2u) { return v * 2.0 - 1.0; }
    if (s == 3u) { return from_gamma(v); }
    return v;
}
fn fetched(v: vec4<f32>, i: u32) -> vec4<f32> {
    let s = sys.slots[i].tex_info.x;
    return vec4<f32>(
        component_sign(v.x, s & 3u), component_sign(v.y, (s >> 2u) & 3u),
        component_sign(v.z, (s >> 4u) & 3u), component_sign(v.w, (s >> 6u) & 3u),
    ) * sys.slots[i].tex_size.w;
}
";

struct Translator<'a> {
    stage: ShaderStage,
    words: &'a [u32],
    body: String,
    textures: Vec<TextureSlot>,
    vertex_fetches: Vec<VertexFetch>,
    color_exports: u8,
    writes_depth: bool,
    registers: usize,
    /// Stride and constant of the last full vertex fetch, reused by mini fetches.
    last_fetch: (u32, u32),
    /// The last full vertex fetch was at the index of the vertex.
    last_by_vertex: bool,
    /// Something was written over the index of the vertex, `r[0].x`.
    index_overwritten: bool,
    temporaries: usize,
    constants: BTreeSet<u8>,
    /// Some constant is chosen by a register: all of them have to be there.
    any_constant: bool,
}

/// Encloses the number of a constant in the code until all of them are known.
const CONSTANT: char = '§';
const XYZW: [char; 4] = ['x', 'y', 'z', 'w'];

impl Translator<'_> {
    fn line(&mut self, text: &str) {
        self.body.push_str(text);
        self.body.push('\n');
    }

    fn fresh(&mut self) -> usize {
        self.temporaries += 1;
        self.temporaries
    }

    fn register(&mut self, index: u8, relative: bool) -> String {
        if relative {
            self.registers = 64;
            format!("r[clamp(loop_index[depth] + {index}, 0, 63)]")
        } else {
            self.registers = self.registers.max(usize::from(index) + 1);
            format!("r[{index}]")
        }
    }

    fn constant(&mut self, index: u8, relative: bool, by_address: bool) -> String {
        self.constants.insert(index);
        self.any_constant |= relative;
        let bank = match self.stage {
            ShaderStage::Vertex => "vertex_constants",
            ShaderStage::Pixel => "pixel_constants",
        };
        if relative {
            let base = if by_address {
                "a0"
            } else {
                "loop_index[depth]"
            };
            format!("{bank}[clamp({base} + {index}, 0, 255)]")
        } else {
            format!("{bank}[{CONSTANT}{index}{CONSTANT}]")
        }
    }

    /// Gives the constants their places in the upload and puts those into the code.
    fn place_constants(&mut self) -> Vec<(u16, u16)> {
        let used: Vec<u16> = if self.any_constant {
            (0..256).collect()
        } else {
            self.constants.iter().copied().map(u16::from).collect()
        };
        let body = std::mem::take(&mut self.body);
        for (index, part) in body.split(CONSTANT).enumerate() {
            if index % 2 == 0 {
                self.body.push_str(part);
            } else {
                let constant: u16 = part.parse().expect("written by `constant`");
                let place = used.binary_search(&constant).expect("noted by `constant`");
                let _ = write!(self.body, "{place}");
            }
        }
        let mut runs: Vec<(u16, u16)> = Vec::new();
        for constant in used {
            match runs.last_mut() {
                Some((first, count)) if *first + *count == constant => *count += 1,
                _ => runs.push((constant, 1)),
            }
        }
        runs
    }

    /// The operand with its modifiers applied, as a `vec4<f32>` expression.
    fn operand(&mut self, alu: &AluOperands, index: usize) -> String {
        let source = alu.sources[index];
        let base = if source.is_temporary {
            self.register(source.register, source.temporary_relative)
        } else {
            self.constant(
                source.register,
                source.constant_relative,
                alu.const_address_register_relative,
            )
        };
        let swizzle: String = (0..4)
            .map(|i| XYZW[((usize::from(source.swizzle) >> (2 * i)) + i) & 3])
            .collect();
        let mut value = if swizzle == "xyzw" {
            base
        } else {
            format!("{base}.{swizzle}")
        };
        let absolute = if source.is_temporary {
            source.temporary_absolute
        } else {
            alu.abs_constants
        };
        if absolute {
            value = format!("abs({value})");
        }
        if source.negate {
            value = format!("(-{value})");
        }
        value
    }

    fn vector_operation(&mut self, opcode: u8) {
        let kill = self.stage == ShaderStage::Pixel;
        let compare = |op: &str| format!("f4(s0 {op} s1)");
        let select = |op: &str| format!("select(s2, s1, s0 {op} vec4<f32>(0.0))");
        let value = match opcode {
            0 => "s0 + s1".to_owned(),
            1 => "m4(s0, s1)".to_owned(),
            2 | 29 => {
                if opcode == 29 {
                    self.line("a0 = address(floor(s0.w + 0.5));");
                }
                "select(s1, s0, s0 >= s1)".to_owned()
            }
            3 => "select(s1, s0, s0 < s1)".to_owned(),
            4 => compare("=="),
            5 => compare(">"),
            6 => compare(">="),
            7 => compare("!="),
            8 => "s0 - floor(s0)".to_owned(),
            9 => "trunc(s0)".to_owned(),
            10 => "floor(s0)".to_owned(),
            11 => "m4(s0, s1) + s2".to_owned(),
            12 => select("=="),
            13 => select(">="),
            14 => select(">"),
            15 => {
                self.line("let q = m4(s0, s1);");
                "vec4<f32>(q.x + q.y + q.z + q.w)".to_owned()
            }
            16 => {
                self.line("let q = m4(s0, s1);");
                "vec4<f32>(q.x + q.y + q.z)".to_owned()
            }
            17 => {
                self.line("let q = m4(s0, s1);");
                "vec4<f32>(q.x + q.y + s2.x)".to_owned()
            }
            18 => "cube_vector(s0)".to_owned(),
            19 => "vec4<f32>(max(max(s0.x, s0.y), max(s0.z, s0.w)))".to_owned(),
            20..=23 => {
                let op = ["==", "!=", ">", ">="][usize::from(opcode - 20)];
                let _ = writeln!(self.body, "p0 = s0.w == 0.0 && s1.w {op} 0.0;");
                format!("vec4<f32>(select(s0.x + 1.0, 0.0, s0.x == 0.0 && s1.x {op} 0.0))")
            }
            24..=27 => {
                let op = ["==", ">", ">=", "!="][usize::from(opcode - 24)];
                let _ = writeln!(self.body, "let k = any(s0 {op} s1);");
                if kill {
                    self.line("if (k) { discard; }");
                }
                "vec4<f32>(select(0.0, 1.0, k))".to_owned()
            }
            28 => "vec4<f32>(1.0, m1(s0.y, s1.y), s0.z, s1.w)".to_owned(),
            _ => "vec4<f32>(0.0)".to_owned(),
        };
        let _ = writeln!(self.body, "var v = {value};");
    }

    fn scalar_operation(&mut self, alu: &AluOperands) {
        let opcode = alu.scalar_opcode;
        if opcode == 50 {
            return;
        }
        if (42..=47).contains(&opcode) {
            let constant = self.constant(
                alu.scalar_special_const_register,
                alu.scalar_special_const_relative,
                alu.const_address_register_relative,
            );
            let temporary = self.register(alu.scalar_special_temp_register, false);
            let swizzle = usize::from(alu.sources[2].swizzle);
            let mut a = format!("{constant}.{}", XYZW[((swizzle >> 6) + 3) & 3]);
            let mut b = format!("{temporary}.{}", XYZW[swizzle & 3]);
            if alu.abs_constants {
                a = format!("abs({a})");
                b = format!("abs({b})");
            }
            if alu.sources[2].negate {
                a = format!("(-{a})");
                b = format!("(-{b})");
            }
            let value = match opcode {
                42 | 43 => format!("m1({a}, {b})"),
                44 | 45 => format!("{a} + {b}"),
                _ => format!("{a} - {b}"),
            };
            let _ = writeln!(self.body, "ps = {value};");
            return;
        }
        // `b` moves to Z when the vector operation uses the third operand as well.
        let b = if matches!(alu.vector_opcode, 11..=14 | 17) {
            "z"
        } else {
            "x"
        };
        let _ = writeln!(self.body, "let a = s2.w; let b = s2.{b};");
        let predicate = |op: &str| format!("p0 = a {op} 0.0; ps = select(1.0, 0.0, p0);");
        let kill = |condition: &str| {
            let discard = if self.stage == ShaderStage::Pixel {
                "if (sk) { discard; }"
            } else {
                ""
            };
            format!("let sk = {condition}; {discard} ps = select(0.0, 1.0, sk);")
        };
        let text = match opcode {
            0 => "ps = a + b;".to_owned(),
            1 => "ps = a + ps;".to_owned(),
            2 => "ps = m1(a, b);".to_owned(),
            3 => "ps = m1(a, ps);".to_owned(),
            4 => "ps = select(m1(a, ps), -FLT_MAX, ps == -FLT_MAX || is_huge(ps) || is_huge(b) || b <= 0.0);".to_owned(),
            5 => "ps = select(b, a, a >= b);".to_owned(),
            6 => "ps = select(b, a, a < b);".to_owned(),
            7 => "ps = select(0.0, 1.0, a == 0.0);".to_owned(),
            8 => "ps = select(0.0, 1.0, a > 0.0);".to_owned(),
            9 => "ps = select(0.0, 1.0, a >= 0.0);".to_owned(),
            10 => "ps = select(0.0, 1.0, a != 0.0);".to_owned(),
            11 => "ps = a - floor(a);".to_owned(),
            12 => "ps = trunc(a);".to_owned(),
            13 => "ps = floor(a);".to_owned(),
            14 => "ps = exp2(a);".to_owned(),
            15 => "ps = clamp_inf(log2(a));".to_owned(),
            16 => "ps = log2(a);".to_owned(),
            17 => "ps = clamp_inf(1.0 / a);".to_owned(),
            18 => "ps = inf_to_zero(1.0 / a);".to_owned(),
            19 => "ps = 1.0 / a;".to_owned(),
            20 => "ps = clamp_inf(inverseSqrt(a));".to_owned(),
            21 => "ps = inf_to_zero(inverseSqrt(a));".to_owned(),
            22 => "ps = inverseSqrt(a);".to_owned(),
            23 => "a0 = address(floor(a + 0.5)); ps = select(b, a, a >= b);".to_owned(),
            24 => "a0 = address(floor(a)); ps = select(b, a, a >= b);".to_owned(),
            25 => "ps = a - b;".to_owned(),
            26 => "ps = a - ps;".to_owned(),
            27 => predicate("=="),
            28 => predicate("!="),
            29 => predicate(">"),
            30 => predicate(">="),
            31 => "p0 = a == 1.0; ps = select(select(a, 1.0, a == 0.0), 0.0, p0);".to_owned(),
            32 => "p0 = a - 1.0 <= 0.0; ps = select(a - 1.0, 0.0, p0);".to_owned(),
            33 => "p0 = false; ps = FLT_MAX;".to_owned(),
            34 => "p0 = a == 0.0; ps = select(a, 0.0, p0);".to_owned(),
            35 => kill("a == 0.0"),
            36 => kill("a > 0.0"),
            37 => kill("a >= 0.0"),
            38 => kill("a != 0.0"),
            39 => kill("a == 1.0"),
            40 => "ps = sqrt(a);".to_owned(),
            48 => "ps = sin(a);".to_owned(),
            49 => "ps = cos(a);".to_owned(),
            _ => "ps = 0.0;".to_owned(),
        };
        self.line(&text);
    }

    fn export_target(&mut self, index: u8) -> Option<String> {
        match (self.stage, index) {
            (ShaderStage::Vertex, 0..=15) => Some(format!("interpolators[{index}]")),
            (ShaderStage::Vertex, 62) => Some("position".to_owned()),
            (ShaderStage::Vertex, 63) => Some("point_size".to_owned()),
            (ShaderStage::Pixel, 0..=3) => {
                self.color_exports |= 1 << index;
                Some(format!("colors[{index}]"))
            }
            (ShaderStage::Pixel, 61) => {
                self.writes_depth = true;
                Some("fragment_depth".to_owned())
            }
            _ => None,
        }
    }

    /// Notes a write to a component of a register, for [`VertexFetch::by_vertex`].
    fn note_write(&mut self, target: &str, component: usize) {
        self.index_overwritten |=
            component == 0 && (target == "r[0]" || target.starts_with("r[clamp"));
    }

    fn write(&mut self, target: &str, mask: u8, vector: Option<&str>, scalar: &str) {
        for (component, name) in XYZW.iter().enumerate() {
            if mask & (1 << component) != 0 {
                let value = match vector {
                    Some(vector) => format!("{vector}.{name}"),
                    None => scalar.to_owned(),
                };
                self.note_write(target, component);
                let _ = writeln!(self.body, "{target}.{name} = {value};");
            }
        }
    }

    fn alu(&mut self, words: [u32; 3]) {
        let alu = decode_alu_operands(words);
        if alu.predicated {
            let _ = writeln!(self.body, "if (p0 == {}) {{", alu.predicate_condition);
        } else {
            self.line("{");
        }
        for index in 0..3 {
            // The third slot of the constant/temporary scalar family is not a plain operand.
            let value = if index == 2 && (42..=47).contains(&alu.scalar_opcode) {
                "vec4<f32>(0.0)".to_owned()
            } else {
                self.operand(&alu, index)
            };
            let _ = writeln!(self.body, "let s{index} = {value};");
        }
        self.vector_operation(alu.vector_opcode);
        self.scalar_operation(&alu);
        if alu.vector_clamp {
            self.line("v = clamp(v, vec4<f32>(0.0), vec4<f32>(1.0));");
        }
        // The clamp applies to the written value, not to the previous-scalar register.
        self.line(if alu.scalar_clamp {
            "let w = clamp(ps, 0.0, 1.0);"
        } else {
            "let w = ps;"
        });
        let (vector, scalar) = (alu.vector_mask, alu.scalar_mask);
        if alu.export {
            if let Some(target) = self.export_target(alu.vector_destination) {
                self.write(&target, vector & !scalar, Some("v"), "");
                self.write(&target, scalar & !vector, None, "w");
                self.write(&target, vector & scalar, None, "1.0");
                if alu.scalar_destination_relative {
                    self.write(&target, 0xF & !(vector | scalar), None, "0.0");
                }
            }
        } else {
            if vector != 0 {
                let target = self.register(alu.vector_destination, alu.vector_destination_relative);
                self.write(&target, vector, Some("v"), "");
            }
            if scalar != 0 {
                let target = self.register(alu.scalar_destination, alu.scalar_destination_relative);
                self.write(&target, scalar, None, "w");
            }
        }
        self.line("}");
    }

    fn fetch_result(&mut self, words: [u32; 3], value: &str) {
        let destination = self.register(((words[0] >> 12) & 0x3F) as u8, words[0] >> 18 & 1 != 0);
        for (component, name) in XYZW.iter().enumerate() {
            let value = match (words[1] >> (3 * component)) & 7 {
                select @ 0..=3 => format!("{value}.{}", XYZW[select as usize]),
                4 | 6 => "0.0".to_owned(),
                5 => "1.0".to_owned(),
                _ => continue,
            };
            self.note_write(&destination, component);
            let _ = writeln!(self.body, "{destination}.{name} = {value};");
        }
    }

    fn vertex_fetch(&mut self, words: [u32; 3]) {
        let mini = words[1] >> 30 & 1 != 0;
        if !mini {
            let constant = (words[0] >> 20 & 0x1F) * 3 + (words[0] >> 25 & 3);
            self.last_fetch = (words[2] & 0xFF, constant.min(95));
            let source = self.register(((words[0] >> 5) & 0x3F) as u8, words[0] >> 11 & 1 != 0);
            let component = XYZW[(words[0] >> 30) as usize];
            self.last_by_vertex = source == "r[0]" && component == 'x' && !self.index_overwritten;
            let rounding = if words[1] >> 15 & 1 != 0 {
                " + 0.5"
            } else {
                ""
            };
            let _ = writeln!(
                self.body,
                "fetch_address = i32(floor({source}.{component}{rounding})) * {};",
                self.last_fetch.0
            );
        }
        let constant = self.last_fetch.1;
        let offset = ((words[2] << 1) as i32) >> 9;
        let format = words[1] >> 16 & 0x3F;
        let signed = words[1] >> 12 & 1 != 0;
        let integer = words[1] >> 13 & 1 != 0;
        let no_zero = words[1] >> 14 & 1 != 0;
        let exponent = ((words[1] << 2) as i32) >> 26;
        let count = match format {
            26 | 32 | 34 | 37 => 2,
            57 => 3,
            35 | 38 => 4,
            _ => 1,
        };
        let extent = offset.max(0) as u32 + count;
        let stride = self.last_fetch.0;
        let by_vertex = self.last_by_vertex;
        match self
            .vertex_fetches
            .iter_mut()
            .find(|fetch| u32::from(fetch.constant) == constant)
        {
            Some(fetch) => {
                fetch.stride = fetch.stride.max(stride);
                fetch.extent = fetch.extent.max(extent);
                fetch.by_vertex &= by_vertex;
            }
            None => self.vertex_fetches.push(VertexFetch {
                constant: constant as u8,
                stride,
                extent,
                by_vertex,
            }),
        }
        let _ = writeln!(self.body, "{}", vertex_base(constant, &offset.to_string()));
        for word in 0..count {
            let _ = writeln!(self.body, "let d{word} = swap(guest[base + {word}u], e);");
        }
        // (word, shift, bits) per component.
        let packed: &[(u32, u32, u32)] = match format {
            6 => &[(0, 0, 8), (0, 8, 8), (0, 16, 8), (0, 24, 8)],
            7 => &[(0, 0, 10), (0, 10, 10), (0, 20, 10), (0, 30, 2)],
            16 => &[(0, 0, 11), (0, 11, 11), (0, 22, 10)],
            17 => &[(0, 0, 10), (0, 10, 11), (0, 21, 11)],
            25 => &[(0, 0, 16), (0, 16, 16)],
            26 => &[(0, 0, 16), (0, 16, 16), (1, 0, 16), (1, 16, 16)],
            33 => &[(0, 0, 32)],
            34 => &[(0, 0, 32), (1, 0, 32)],
            35 => &[(0, 0, 32), (1, 0, 32), (2, 0, 32), (3, 0, 32)],
            _ => &[],
        };
        let mut parts: Vec<String> = if packed.is_empty() {
            match format {
                31 => vec!["unpack2x16float(d0)".to_owned(), "0.0, 0.0".to_owned()],
                32 => vec![
                    "unpack2x16float(d0)".to_owned(),
                    "unpack2x16float(d1)".to_owned(),
                ],
                36 | 37 | 38 | 57 => (0..count)
                    .map(|word| format!("bitcast<f32>(d{word})"))
                    .collect(),
                _ => Vec::new(),
            }
        } else {
            packed
                .iter()
                .map(|&(word, shift, bits)| {
                    let maximum = ((1_u64 << (bits - u32::from(signed))) - 1) as f64;
                    let raw = if signed {
                        format!("f32(extractBits(bitcast<i32>(d{word}), {shift}u, {bits}u))")
                    } else {
                        format!("f32(extractBits(d{word}, {shift}u, {bits}u))")
                    };
                    if integer {
                        raw
                    } else if signed && no_zero {
                        format!("(({raw} * 2.0 + 1.0) / {:?})", maximum * 2.0 + 1.0)
                    } else if signed {
                        format!("max({raw} / {maximum:?}, -1.0)")
                    } else {
                        format!("({raw} / {maximum:?})")
                    }
                })
                .collect()
        };
        if !matches!(format, 31 | 32) {
            while parts.len() < 4 {
                parts.push("0.0".to_owned());
            }
        }
        let scale = if exponent == 0 {
            String::new()
        } else {
            format!(" * {:?}", f64::from(exponent).exp2())
        };
        let _ = writeln!(self.body, "let f = vec4<f32>({}){scale};", parts.join(", "));
        self.fetch_result(words, "f");
    }

    fn texture_slot(&mut self, slot: TextureSlot) -> usize {
        if let Some(index) = self.textures.iter().position(|known| *known == slot) {
            return index;
        }
        self.textures.push(slot);
        self.textures.len() - 1
    }

    fn texture_fetch(&mut self, words: [u32; 3]) {
        let opcode = words[0] & 0x1F;
        let source = self.register(((words[0] >> 5) & 0x3F) as u8, words[0] >> 11 & 1 != 0);
        let swizzle: String = (0..3)
            .map(|i| XYZW[(words[0] >> (26 + 2 * i) & 3) as usize])
            .collect();
        let _ = writeln!(self.body, "var c = {source}.{swizzle};");
        let pixel = self.stage == ShaderStage::Pixel;
        match opcode {
            1 => {}
            17 => {
                // The computed LOD is only ever fed back to a later fetch.
                self.line("let f = vec4<f32>(0.0);");
                self.fetch_result(words, "f");
                return;
            }
            18 => {
                self.line(if pixel {
                    "let f = vec4<f32>(dpdx(c.x), dpdx(c.y), dpdy(c.x), dpdy(c.y)).xzyw;"
                } else {
                    "let f = vec4<f32>(0.0);"
                });
                self.fetch_result(words, "f");
                return;
            }
            24 => {
                self.line("fetch_lod = c.x;");
                return;
            }
            25 | 26 => return,
            _ => {}
        }
        let constant = (words[0] >> 20 & 0x1F) as u8;
        let dimension_bits = words[2] >> 14 & 3;
        let dimension = match dimension_bits {
            2 => FetchDimension::D3,
            3 => FetchDimension::Cube,
            _ => FetchDimension::D2,
        };
        if words[0] >> 25 & 1 != 0 {
            // Unnormalized coordinates.
            let _ = writeln!(self.body, "c = c / sys.slots[{constant}].tex_size.xyz;");
        }
        let offset = |shift: u32| f64::from(((words[2] << (27 - shift)) as i32) >> 27) * 0.5;
        let offsets = [offset(16), offset(21), offset(26)];
        if offsets != [0.0; 3] && dimension != FetchDimension::Cube {
            let _ = writeln!(
                self.body,
                "c = c + vec3<f32>({:?}, {:?}, {:?}) / sys.slots[{constant}].tex_size.xyz;",
                offsets[0], offsets[1], offsets[2]
            );
        }
        if opcode == 19 {
            let _ = writeln!(
                self.body,
                "let f = vec4<f32>(fract(c * sys.slots[{constant}].tex_size.xyz - 0.5), 0.0);"
            );
            self.fetch_result(words, "f");
            return;
        }
        if opcode != 1 {
            self.line("let f = vec4<f32>(0.0);");
            self.fetch_result(words, "f");
            return;
        }
        let slot = self.texture_slot(TextureSlot {
            fetch_constant: constant,
            dimension,
            mag_filter: (words[1] >> 12 & 3) as u8,
            min_filter: (words[1] >> 14 & 3) as u8,
            mip_filter: (words[1] >> 16 & 3) as u8,
            aniso_filter: (words[1] >> 18 & 7) as u8,
        });
        let coordinates = match (dimension, dimension_bits) {
            (FetchDimension::D3, _) => "c",
            (FetchDimension::Cube, _) => "cube_direction(c)",
            (_, 0) => "vec2<f32>(c.x, 0.5)",
            _ => "c.xy",
        };
        let bias = f64::from(((words[2] << 23) as i32) >> 25) / 16.0;
        let register_lod = words[1] >> 29 & 1 != 0;
        let computed_lod = words[1] >> 28 & 1 != 0 && pixel;
        let bias = format!("bitcast<f32>(sys.slots[{constant}].tex_info.y) + ({bias:?})");
        let register = if register_lod { " + fetch_lod" } else { "" };
        let sample = if computed_lod {
            format!("textureSampleBias(t{slot}, s{slot}, {coordinates}, {bias}{register})")
        } else {
            format!("textureSampleLevel(t{slot}, s{slot}, {coordinates}, {bias}{register})")
        };
        // `s0`..`s2` name ALU operands elsewhere; samplers are module scope and not shadowed here.
        let _ = writeln!(self.body, "let f = fetched({sample}, {constant}u);");
        self.fetch_result(words, "f");
    }

    fn clause(&mut self, cf: CfInstruction) {
        let address = (cf.raw & 0xFFF) as usize;
        let count = (cf.raw >> 12 & 7) as usize;
        let sequence = cf.raw >> 16 & 0xFFF;
        for slot in 0..count {
            let at = (address + slot) * 3;
            let Some(words) = self.words.get(at..at + 3) else {
                return;
            };
            let words = [words[0], words[1], words[2]];
            if sequence >> (2 * slot) & 1 == 0 {
                self.alu(words);
                continue;
            }
            if words[1] >> 31 != 0 {
                let _ = writeln!(self.body, "if (p0 == {}) {{", words[2] >> 31 != 0);
            } else {
                self.line("{");
            }
            if words[0] & 0x1F == 0 {
                self.vertex_fetch(words);
            } else {
                self.texture_fetch(words);
            }
            self.line("}");
        }
    }

    /// The condition of a conditional clause, jump or call; `None` when unconditional.
    fn condition(cf: CfInstruction) -> Option<String> {
        let expected = cf.raw >> 42 & 1 != 0;
        let constant = cf.raw >> 34 & 0xFF;
        match cf.opcode {
            // The last two depend on a constant too, whatever their name: they are what the
            // compiler makes of a clause that sets the predicate (Canary, `kCondExecPredClean`).
            CfOpcode::CondExec
            | CfOpcode::CondExecEnd
            | CfOpcode::CondExecPredClean
            | CfOpcode::CondExecPredCleanEnd => {
                Some(format!("guest_bool({constant}u) == {expected}"))
            }
            CfOpcode::CondExecPred | CfOpcode::CondExecPredEnd => Some(format!("p0 == {expected}")),
            CfOpcode::CondJump | CfOpcode::CondCall => {
                if cf.raw >> 13 & 1 != 0 {
                    None
                } else if cf.raw >> 14 & 1 != 0 {
                    Some(format!("p0 == {expected}"))
                } else {
                    Some(format!("guest_bool({constant}u) == {expected}"))
                }
            }
            _ => None,
        }
    }

    fn loop_start(&mut self, cf: CfInstruction) {
        let constant = cf.raw >> 16 & 0x1F;
        let id = self.fresh();
        let _ = writeln!(self.body, "let l{id} = guest_loop({constant}u);");
        let start = if cf.raw >> 13 & 1 != 0 {
            "loop_index[depth]".to_owned()
        } else {
            format!("i32((l{id} >> 8u) & 0xFFu)")
        };
        let _ = writeln!(
            self.body,
            "let i{id} = {start}; depth = min(depth + 1, 4); loop_index[depth] = i{id}; loop_iteration[depth] = 0;"
        );
    }

    /// Advances the innermost loop; the emitted `again` tells whether the body runs once more.
    fn loop_end(&mut self, cf: CfInstruction) {
        let constant = cf.raw >> 16 & 0x1F;
        let _ = writeln!(
            self.body,
            "let l = guest_loop({constant}u); loop_iteration[depth] += 1; var again = loop_iteration[depth] < i32(l & 0xFFu);"
        );
        if cf.raw >> 21 & 1 != 0 {
            let expected = cf.raw >> 42 & 1 != 0;
            let _ = writeln!(self.body, "if (p0 == {expected}) {{ again = false; }}");
        }
        self.line("if (again) { loop_index[depth] += i32(l << 8u) >> 24u; }");
    }

    /// Straight code and properly nested loops: emitted as structured control flow.
    fn structured(&mut self, flow: &[CfInstruction]) {
        for &cf in flow {
            match cf.opcode {
                CfOpcode::LoopStart => {
                    self.line("{");
                    self.loop_start(cf);
                    let constant = cf.raw >> 16 & 0x1F;
                    let _ = writeln!(
                        self.body,
                        "if ((guest_loop({constant}u) & 0xFFu) != 0u) {{ loop {{"
                    );
                }
                CfOpcode::LoopEnd => {
                    self.loop_end(cf);
                    self.line("if (!again) { break; }\n} }\ndepth -= 1;\n}");
                }
                opcode if opcode.is_execution() => {
                    let condition = Self::condition(cf);
                    if let Some(condition) = &condition {
                        let _ = writeln!(self.body, "if ({condition}) {{");
                    }
                    self.clause(cf);
                    if opcode.conditionally_ends_shader() {
                        self.line("return;");
                    }
                    if condition.is_some() {
                        self.line("}");
                    }
                }
                _ => {}
            }
        }
    }

    /// Jumps and calls: a program counter over the control-flow instructions.
    fn state_machine(&mut self, flow: &[CfInstruction]) {
        self.line("var pc = 0; var link = array<i32, 4>(0, 0, 0, 0); var calls = 0;");
        self.line("loop { switch (pc) {");
        for (index, &cf) in flow.iter().enumerate() {
            let next = index + 1;
            let target = cf.raw & 0x1FFF;
            let _ = writeln!(self.body, "case {index}: {{ pc = {next};");
            let condition = Self::condition(cf).unwrap_or_else(|| "true".to_owned());
            match cf.opcode {
                CfOpcode::LoopStart => {
                    self.loop_start(cf);
                    let constant = cf.raw >> 16 & 0x1F;
                    let _ = writeln!(
                        self.body,
                        "if ((guest_loop({constant}u) & 0xFFu) == 0u) {{ depth -= 1; pc = {target}; }}"
                    );
                }
                CfOpcode::LoopEnd => {
                    self.loop_end(cf);
                    let _ = writeln!(
                        self.body,
                        "if (again) {{ pc = {target}; }} else {{ depth -= 1; }}"
                    );
                }
                CfOpcode::CondJump => {
                    let _ = writeln!(self.body, "if ({condition}) {{ pc = {target}; }}");
                }
                CfOpcode::CondCall => {
                    let _ = writeln!(
                        self.body,
                        "if ({condition}) {{ link[calls & 3] = {next}; calls += 1; pc = {target}; }}"
                    );
                }
                CfOpcode::Return => {
                    self.line("if (calls > 0) { calls -= 1; pc = link[calls & 3]; }");
                }
                opcode if opcode.is_execution() => {
                    let _ = writeln!(self.body, "if ({condition}) {{");
                    self.clause(cf);
                    if opcode.unconditionally_ends_shader() || opcode.conditionally_ends_shader() {
                        self.line("return;");
                    }
                    self.line("}");
                }
                _ => {}
            }
            self.line("}");
        }
        self.line("default: { return; }\n} }");
    }
}

pub fn translate(
    stage: ShaderStage,
    microcode: &[u32],
    mode: VertexMode,
) -> Result<TranslatedShader, TranslateError> {
    let flow = decode_control_flow(stage, microcode).map_err(TranslateError::Decode)?;
    let mut translator = Translator {
        stage,
        words: microcode,
        body: String::new(),
        textures: Vec::new(),
        vertex_fetches: Vec::new(),
        color_exports: 0,
        writes_depth: false,
        // Interpolators and the vertex index are loaded into the first registers.
        registers: 16,
        last_fetch: (0, 0),
        last_by_vertex: false,
        index_overwritten: false,
        temporaries: 0,
        constants: BTreeSet::new(),
        any_constant: false,
    };
    let jumps = flow.instructions.iter().any(|cf| {
        matches!(
            cf.opcode,
            CfOpcode::CondJump | CfOpcode::CondCall | CfOpcode::Return
        )
    });
    let mut open = 0_i32;
    let nested = flow.instructions.iter().all(|cf| {
        match cf.opcode {
            CfOpcode::LoopStart => open += 1,
            CfOpcode::LoopEnd => open -= 1,
            _ => {}
        }
        open >= 0
    }) && open == 0;
    if jumps || !nested {
        translator.state_machine(&flow.instructions);
    } else {
        translator.structured(&flow.instructions);
    }
    // Where code runs more than once, a later write may come before an earlier fetch.
    let repeats = jumps
        || flow
            .instructions
            .iter()
            .any(|cf| cf.opcode == CfOpcode::LoopStart);
    if repeats && translator.index_overwritten {
        for fetch in &mut translator.vertex_fetches {
            fetch.by_vertex = false;
        }
    }
    let constants = translator.place_constants();
    let mut wgsl = PRELUDE.to_owned();
    let group = match stage {
        ShaderStage::Vertex => 1,
        ShaderStage::Pixel => 2,
    };
    for (index, slot) in translator.textures.iter().enumerate() {
        let kind = match slot.dimension {
            FetchDimension::D2 => "texture_2d<f32>",
            FetchDimension::D3 => "texture_3d<f32>",
            FetchDimension::Cube => "texture_cube<f32>",
        };
        let _ = writeln!(
            wgsl,
            "@group({group}) @binding({}) var t{index}: {kind};\n@group({group}) @binding({}) var s{index}: sampler;",
            index * 2,
            index * 2 + 1
        );
    }
    let _ = writeln!(
        wgsl,
        "var<private> r: array<vec4<f32>, {}>;",
        translator.registers
    );
    match stage {
        ShaderStage::Vertex => vertex_entry(&mut wgsl, &translator.body, mode),
        ShaderStage::Pixel => pixel_entry(&mut wgsl, &translator),
    }
    Ok(TranslatedShader {
        wgsl,
        textures: translator.textures,
        vertex_fetches: translator.vertex_fetches,
        color_exports: translator.color_exports,
        constants,
        discards: translator.body.contains("discard"),
        clears: essence(&translator.body) == essence(include_str!("clear_vertex.wgsl")),
        writes_depth: translator.writes_depth,
    })
}

/// The lines of a shader that have an effect. Versions of the Direct3D library differ in the
/// operands their built-in shaders name without using them.
fn essence(body: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    for block in body.split("\n}") {
        let sets = |line: &str| !["{", "let ", "var "].iter().any(|it| line.starts_with(it));
        if block.lines().any(|line| !line.is_empty() && sets(line)) {
            let used = block.matches("s2").count() > 1;
            let line = |line: &&str| !line.is_empty() && (used || !line.starts_with("let s2 "));
            lines.extend(block.lines().filter(line));
        }
    }
    lines
}

/// Declares where the data of a vertex fetch starts and its endianness.
fn vertex_base(constant: u32, offset: &str) -> String {
    let (slot, half) = (47 - constant / 2, constant % 2 * 2);
    format!(
        "let base = sys.slots[{slot}].fetch[{half}] + u32(fetch_address + ({offset})); let e = sys.slots[{slot}].fetch[{}];",
        half + 1
    )
}

fn vertex_entry(wgsl: &mut String, body: &str, mode: VertexMode) {
    let _ = write!(
        wgsl,
        r"
var<private> position: vec4<f32>;
var<private> point_size: vec4<f32>;
var<private> interpolators: array<vec4<f32>, 16>;
var<private> fetch_address: i32;
fn guest_main() {{
{body}
}}
fn run(index: u32) {{
    for (var i = 0; i < 16; i++) {{ interpolators[i] = vec4<f32>(0.0); r[i] = vec4<f32>(0.0); }}
    position = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    point_size = vec4<f32>(-1.0, 0.0, 0.0, 0.0);
    ps = 0.0; a0 = 0; p0 = false; depth = 0; fetch_lod = 0.0;
    loop_index[0] = 0;
    r[0].x = f32((index + sys.flags.w) & 0xFFFFFFu);
    guest_main();
    var p = position;
    if ((sys.flags.x & 4u) == 0u) {{ p.w = 1.0 / p.w; }}
    if ((sys.flags.x & 1u) != 0u) {{ p = vec4<f32>(p.xy * p.w, p.zw); }}
    if ((sys.flags.x & 2u) != 0u) {{ p.z = p.z * p.w; }}
    position = vec4<f32>(p.xyz * sys.ndc_scale.xyz + sys.ndc_offset.xyz * p.w, p.w);
}}
struct Output {{
    @invariant @builtin(position) position: vec4<f32>,
"
    );
    for index in 0..16 {
        let _ = writeln!(wgsl, "    @location({index}) i{index}: vec4<f32>,");
    }
    wgsl.push_str("    @location(16) point: vec2<f32>,\n}\nfn finish(point: vec2<f32>) -> Output {\n    var o: Output;\n    o.position = position;\n    o.point = point;\n");
    for index in 0..16 {
        let _ = writeln!(wgsl, "    o.i{index} = interpolators[{index}];");
    }
    wgsl.push_str("    return o;\n}\n");
    wgsl.push_str(match mode {
        VertexMode::Indexed => {
            "@vertex fn main(@builtin(vertex_index) vertex: u32) -> Output { run(vertex); return finish(vec2<f32>(0.0)); }\n"
        }
        VertexMode::Rectangle => {
            r"
fn corner(primitive: u32, which: u32) -> u32 { return guest[sys.flags.z + primitive * 3u + which]; }
@vertex fn main(@builtin(vertex_index) vertex: u32) -> Output {
    let primitive = vertex / 6u;
    var p: array<vec4<f32>, 3>;
    var data: array<array<vec4<f32>, 16>, 3>;
    for (var i = 0u; i < 3u; i++) {
        run(corner(primitive, i));
        p[i] = position;
        data[i] = interpolators;
    }
    let q0 = p[0].xy / p[0].w; let q1 = p[1].xy / p[1].w; let q2 = p[2].xy / p[2].w;
    let e01 = dot(q1 - q0, q1 - q0); let e12 = dot(q2 - q1, q2 - q1); let e02 = dot(q2 - q0, q2 - q0);
    // `c` is the right-angle corner; `a` and `b` end the diagonal both triangles share.
    var a = 1u; var b = 2u; var c = 0u;
    if (e01 >= e12 && e01 >= e02) { a = 0u; b = 1u; c = 2u; }
    else if (e02 >= e12) { a = 0u; b = 2u; c = 1u; }
    var pick = c;
    switch (vertex % 6u) {
        case 1u, 4u: { pick = a; }
        case 2u, 5u: { pick = b; }
        default: {}
    }
    if (vertex % 6u == 3u) {
        position = p[a] + p[b] - p[c];
        for (var i = 0; i < 16; i++) { interpolators[i] = data[a][i] + data[b][i] - data[c][i]; }
    } else {
        position = p[pick];
        interpolators = data[pick];
    }
    return finish(vec2<f32>(0.0));
}
"
        }
        VertexMode::Point => {
            r"
@vertex fn main(@builtin(vertex_index) vertex: u32) -> Output {
    run(guest[sys.flags.z + vertex / 6u]);
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0));
    let corner = corners[vertex % 6u];
    var radius = sys.misc.yz;
    // An exported size is a diameter in pixels; `ndc_scale.w`/`ndc_offset.w` are pixel sizes.
    if (point_size.x >= 0.0) { radius = point_size.x * 0.5 * vec2<f32>(sys.ndc_scale.w, sys.ndc_offset.w); }
    let shift = (corner * 2.0 - 1.0) * radius * position.w;
    position = vec4<f32>(position.xy + shift, position.zw);
    return finish(corner);
}
"
        }
    });
}

fn pixel_entry(wgsl: &mut String, translator: &Translator<'_>) {
    let _ = write!(
        wgsl,
        r"
var<private> colors: array<vec4<f32>, 4>;
var<private> fragment_depth: vec4<f32>;
fn guest_main() {{
{}
}}
struct Input {{
    @builtin(position) position: vec4<f32>,
    @builtin(front_facing) front: bool,
",
        translator.body
    );
    for index in 0..16 {
        let _ = writeln!(wgsl, "    @location({index}) i{index}: vec4<f32>,");
    }
    wgsl.push_str("    @location(16) point: vec2<f32>,\n}\nstruct Output {\n");
    // A pixel shader that exports nothing still needs an output member for the entry point.
    let exports = translator.color_exports | u8::from(!translator.writes_depth);
    for index in 0..4 {
        if exports & (1 << index) != 0 {
            let _ = writeln!(wgsl, "    @location({index}) c{index}: vec4<f32>,");
        }
    }
    if translator.writes_depth {
        wgsl.push_str("    @builtin(frag_depth) depth: f32,\n");
    }
    wgsl.push_str(
        r"}
fn alpha_passes(a: f32) -> bool {
    let reference = sys.misc.x;
    switch (sys.flags.y) {
        case 0u: { return false; }
        case 1u: { return a < reference; }
        case 2u: { return a == reference; }
        case 3u: { return a <= reference; }
        case 4u: { return a > reference; }
        case 5u: { return a != reference; }
        case 6u: { return a >= reference; }
        default: { return true; }
    }
}
// One host sample stands for all of a guest pixel's, so the thresholds of the samples are
// spread over 2x2 pixels, on top of the guest's own dithering offsets.
fn mask_passes(a: f32, position: vec2<f32>) -> bool {
    let mask = sys.pixel.w;
    if (mask == 0u) { return true; }
    let at = vec2<u32>(position) & vec2<u32>(1u);
    let offset = f32((mask >> ((at.y | (at.x << 1u)) * 2u)) & 3u);
    switch ((mask >> 8u) & 3u) {
        case 0u: { return a >= 1.0 - offset * 0.25; }
        case 1u: { return a >= select(0.5, 1.0, at.x != at.y) - offset * 0.125; }
        default: {
            let base = select(select(0.75, 0.25, at.x != 0u), select(0.5, 1.0, at.x != 0u), at.y != 0u);
            return a >= base - offset * 0.0625;
        }
    }
}
fn stored(value: vec4<f32>, index: u32) -> vec4<f32> {
    let c = value * sys.color_scale[index];
    if ((sys.pixel.x & (1u << index)) != 0u) {
        return vec4<f32>(to_gamma(c.x), to_gamma(c.y), to_gamma(c.z), c.w);
    }
    return c;
}
@fragment fn main(in: Input) -> Output {
    ps = 0.0; a0 = 0; p0 = false; depth = 0; fetch_lod = 0.0;
    loop_index[0] = 0;
",
    );
    for index in 0..16 {
        let _ = writeln!(
            wgsl,
            "    if ({index}u < sys.pixel.z) {{ r[{index}] = in.i{index}; }}"
        );
    }
    wgsl.push_str(
        r"    if (sys.pixel.y < 16u) {
        // The sign of x carries the face, y the primitive kind; zw are the point coordinates.
        let x = floor(in.position.x);
        r[sys.pixel.y] = vec4<f32>(select(-x, x, in.front), floor(in.position.y), in.point);
    }
    guest_main();
",
    );
    if translator.color_exports & 1 != 0 {
        wgsl.push_str("    if (!alpha_passes(colors[0].w)) { discard; }\n");
        wgsl.push_str("    if (!mask_passes(colors[0].w, in.position.xy)) { discard; }\n");
    }
    wgsl.push_str("    var o: Output;\n");
    for index in 0..4 {
        if exports & (1 << index) != 0 {
            let _ = writeln!(wgsl, "    o.c{index} = stored(colors[{index}], {index}u);");
        }
    }
    if translator.writes_depth {
        wgsl.push_str("    o.depth = fragment_depth.x;\n");
    }
    wgsl.push_str("    return o;\n}\n");
}

/// WGSL to SPIR-V. Coordinates are Vulkan's already, so no axis is flipped.
pub fn compile(wgsl: &str) -> Result<Vec<u32>, TranslateError> {
    let module = naga::front::wgsl::parse_str(wgsl)
        .map_err(|error| TranslateError::Compile(error.emit_to_string(wgsl)))?;
    // Guest shaders sample textures under any control flow, as the console allows.
    let flags =
        naga::valid::ValidationFlags::all() - naga::valid::ValidationFlags::CONTROL_FLOW_UNIFORMITY;
    let info = naga::valid::Validator::new(flags, naga::valid::Capabilities::all())
        .validate(&module)
        .map_err(|error| TranslateError::Compile(error.emit_to_string(wgsl)))?;
    let mut options = naga::back::spv::Options {
        lang_version: (1, 3),
        ..Default::default()
    };
    options.flags = naga::back::spv::WriterFlags::empty();
    options.bounds_check_policies = naga::proc::BoundsCheckPolicies {
        buffer: naga::proc::BoundsCheckPolicy::Unchecked,
        ..Default::default()
    };
    let mut spirv = naga::back::spv::write_vec(&module, &info, &options, None)
        .map_err(|error| TranslateError::Compile(error.to_string()))?;
    if module
        .entry_points
        .iter()
        .any(|entry| entry.stage == naga::ShaderStage::Vertex)
    {
        forbid_contraction(&mut spirv);
    }
    Ok(spirv)
}

/// Titles draw the same surface in several passes and compare depth for equality. Different
/// shaders must then compute the very same position, so the driver may not fuse a multiplication
/// and an addition in one and not in the other. (WGSL cannot say this; `@invariant` alone does
/// not reach the arithmetic behind the position.)
fn forbid_contraction(spirv: &mut Vec<u32>) {
    const HEADER: usize = 5;
    const OP_DECORATE: u32 = 71;
    const NO_CONTRACTION: u32 = 42;
    let mut decorations = Vec::new();
    let mut first_type = None;
    let mut at = HEADER;
    while at < spirv.len() {
        let (opcode, length) = (spirv[at] & 0xFFFF, (spirv[at] >> 16) as usize);
        match opcode {
            // OpTypeVoid to OpTypeFunction: the annotations end before the first of them.
            19..=33 => {
                first_type.get_or_insert(at);
            }
            // FNegate, FAdd, FSub, FMul, FDiv, FRem, FMod, and the vector and matrix products.
            127 | 129 | 131 | 133 | 136 | 140..=148 => {
                decorations.extend([3 << 16 | OP_DECORATE, spirv[at + 2], NO_CONTRACTION]);
            }
            _ => {}
        }
        at += length.max(1);
    }
    if let Some(at) = first_type {
        spirv.splice(at..at, decorations);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clear_shader_is_known_as_the_translator_writes_it() {
        let known = include_str!("clear_vertex.wgsl");
        for offset in ["0", "3"] {
            assert!(known.contains(&vertex_base(0, offset)), "{offset}");
        }
        // Another version names other registers where the result is not used.
        let (last, start) = (
            "let s0 = vertex_constants[0];",
            "let s2 = vertex_constants[0];",
        );
        let other = known
            .replace(last, "let s0 = r[0];")
            .replace(start, "let s2 = r[0];");
        assert_ne!(other, known);
        assert_eq!(essence(&other), essence(known));
        let moved = known.replace("position.x = v.x;", "position.x = v.y;");
        assert_ne!(essence(&moved), essence(known));
    }

    /// One ALU instruction in an `exece` clause.
    fn program(alu: [u32; 3]) -> Vec<u32> {
        // exece address=1 count=1, all-ALU sequence.
        let exec_end: u64 = 1 | 1 << 12 | 2 << 44;
        let mut words = vec![exec_end as u32, (exec_end >> 32) as u32, 0];
        words.extend(alu);
        words
    }

    fn assert_compiles(stage: ShaderStage, words: &[u32], mode: VertexMode) -> TranslatedShader {
        let shader = translate(stage, words, mode).expect("translates");
        if let Err(TranslateError::Compile(error)) = compile(&shader.wgsl) {
            panic!("{error}");
        }
        shader
    }

    #[test]
    fn every_alu_opcode_compiles_in_both_stages() {
        for stage in [ShaderStage::Vertex, ShaderStage::Pixel] {
            for opcode in 0..64_u32 {
                let vector = opcode.min(29);
                // Export 0, all components from the vector unit, three temporary operands.
                let words = [
                    opcode << 26 | 0xF << 16 | 1 << 15,
                    0,
                    0b111 << 29 | vector << 24 | 1 << 16 | 2 << 8 | 3,
                ];
                assert_compiles(stage, &program(words), VertexMode::Indexed);
            }
        }
    }

    #[test]
    fn rectangle_and_point_expansion_compile() {
        let words = program([50 << 26 | 0xF << 16 | 1 << 15 | 62, 0, 0b111 << 29]);
        for mode in [
            VertexMode::Indexed,
            VertexMode::Rectangle,
            VertexMode::Point,
        ] {
            assert_compiles(ShaderStage::Vertex, &words, mode);
        }
    }

    #[test]
    fn conditional_clauses_test_a_constant_or_the_predicate() {
        // One clause of the given kind for bool constant 130 being true, then the end.
        for (opcode, condition) in [
            (3, "if (guest_bool(130u) == true)"),
            (4, "if (guest_bool(130u) == true)"),
            (5, "if (p0 == true)"),
            (6, "if (p0 == true)"),
            (13, "if (guest_bool(130u) == true)"),
            (14, "if (guest_bool(130u) == true)"),
        ] {
            let clause: u64 = 1 | 1 << 12 | 130 << 34 | 1 << 42 | opcode << 44;
            let end: u64 = 2 << 44;
            let packed = u128::from(clause) | u128::from(end) << 48;
            let mut words: Vec<_> = (0..3).map(|word| (packed >> (32 * word)) as u32).collect();
            words.extend([50 << 26 | 0xF << 16 | 1 << 15, 0, 0b111 << 29]);
            let shader = assert_compiles(ShaderStage::Pixel, &words, VertexMode::Indexed);
            assert!(shader.wgsl.contains(condition), "{opcode}: {}", shader.wgsl);
        }
    }

    #[test]
    fn fetches_at_a_computed_index_are_told_apart() {
        // Two full fetches in one clause: constant 95 at r0.x into r1 (or r0), then constant 0.
        let program = |first_destination: u32, second_source: u32| {
            let exec_end: u64 = 1 | 2 << 12 | 0b0101 << 16 | 2 << 44;
            let mut words = vec![exec_end as u32, (exec_end >> 32) as u32, 0];
            let fetch = |constant: u32, source: u32, destination: u32| {
                [
                    source << 5 | destination << 12 | (constant / 3) << 20 | (constant % 3) << 25,
                    0o3210 | 57 << 16,
                    3,
                ]
            };
            words.extend(fetch(95, 0, first_destination));
            words.extend(fetch(0, second_source, 2));
            words
        };
        let by_vertex = |words: &[u32]| {
            assert_compiles(ShaderStage::Vertex, words, VertexMode::Indexed)
                .vertex_fetches
                .iter()
                .map(|fetch| (fetch.constant, fetch.by_vertex))
                .collect::<Vec<_>>()
        };
        assert_eq!(by_vertex(&program(1, 0)), [(95, true), (0, true)]);
        // The index comes from what was fetched, in another register or over the vertex's.
        assert_eq!(by_vertex(&program(1, 1)), [(95, true), (0, false)]);
        assert_eq!(by_vertex(&program(0, 0)), [(95, true), (0, false)]);
    }

    #[test]
    fn vertex_arithmetic_is_not_contracted() {
        let count = |words: &[u32]| {
            let (mut arithmetic, mut decorated, mut at) = (0, 0, 5);
            while at < words.len() {
                match words[at] & 0xFFFF {
                    127 | 129 | 131 | 133 | 136 | 140..=148 => arithmetic += 1,
                    71 if words[at + 2] == 42 => decorated += 1,
                    _ => {}
                }
                at += (words[at] >> 16) as usize;
            }
            (arithmetic, decorated)
        };
        // Vector multiply-add to the position.
        let words = program([
            50 << 26 | 0xF << 16 | 1 << 15 | 62,
            0,
            0b111 << 29 | 11 << 24 | 1 << 16 | 2 << 8 | 3,
        ]);
        let vertex = assert_compiles(ShaderStage::Vertex, &words, VertexMode::Rectangle);
        let (arithmetic, decorated) = count(&compile(&vertex.wgsl).unwrap());
        assert!(arithmetic > 10);
        assert_eq!(arithmetic, decorated);
    }

    #[test]
    fn color_and_depth_exports_are_reported() {
        let color = program([50 << 26 | 0xF << 16 | 1 << 15, 0, 0b111 << 29]);
        let shader = assert_compiles(ShaderStage::Pixel, &color, VertexMode::Indexed);
        assert_eq!((shader.color_exports, shader.writes_depth), (1, false));
        let depth = program([50 << 26 | 1 << 16 | 1 << 15 | 61, 0, 0b111 << 29]);
        let shader = assert_compiles(ShaderStage::Pixel, &depth, VertexMode::Indexed);
        assert_eq!((shader.color_exports, shader.writes_depth), (0, true));
    }
}
