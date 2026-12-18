//! Shaders of anarch360's textured quad (draw 3 of every frame), exactly as Canary receives
//! them in its GPU trace. Test fixtures only.

/// The vertex shader of anarch360's textured quad, as Canary submits it (draw 3 of every
/// frame): a `vfetch_full` of the position and a `vfetch_mini` of the texture coordinates.
pub(crate) const ANARCH_QUAD_VS: [u32; 24] = [
    0x30052003, 0x00001200, 0xC2000000, 0x00001005, 0x00001200, 0xC4000000, 0x00001006, 0x00002200,
    0x00000000, 0x2DF81000, 0x00263688, 0x00000006, 0x05F80000, 0x40253FC8, 0x00000406, 0xC80F803E,
    0x00000000, 0xE2010100, 0xC8038000, 0x00B0B000, 0xE2000000, 0, 0, 0,
];

/// The pixel shader of anarch360's textured quad, as Canary submits it: sample fetch
/// constant 0 at interpolator 0 and export the result.
pub(crate) const ANARCH_QUAD_PS: [u32; 15] = [
    0x00011002, 0x00001200, 0xC4000000, 0x00001003, 0x00002200, 0x00000000, 0x10080001, 0x1F1FF688,
    0x00004000, 0xC80F8000, 0x00000000, 0xE2000000, 0, 0, 0,
];
