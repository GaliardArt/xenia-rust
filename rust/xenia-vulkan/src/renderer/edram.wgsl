// Moves tiles of guest render target memory (EDRAM) to and from host texels in a buffer.
// Every invocation handles four pixels side by side, whose stencil values share a word.

struct Move {
    // 0: texels to EDRAM, 1: EDRAM to texels.
    load: u32,
    // Render target format; 32 is depth and stencil.
    format: u32,
    float_depth: u32,
    // The halves of a tile are the other way round in depth surfaces.
    swap_halves: u32,
    // First tile of the surface, tiles in one of its rows, and the range to move.
    base: u32,
    row_tiles: u32,
    first: u32,
    count: u32,
    // log2 of the samples in a pixel, and of the words in a sample.
    shift_x: u32,
    shift_y: u32,
    wide: u32,
    // Word where the stencil bytes begin.
    stencil: u32,
}

@group(0) @binding(0) var<uniform> job: Move;
@group(0) @binding(1) var<storage, read_write> texels: array<u32>;
@group(0) @binding(2) var<storage, read_write> edram: array<u32>;

const TILES: u32 = 2048u;
const DEPTH: u32 = 32u;

fn encode_7e3(value: f32) -> u32 {
    let x = clamp(value, 0.0, 31.875);
    if (x < 0.25) { return u32(round(x * 512.0)); }
    let bits = bitcast<u32>(x);
    let code = (((bits >> 23u) - 124u) << 7u) | ((bits >> 16u) & 0x7Fu);
    return min(code + ((bits >> 15u) & 1u), 0x3FFu);
}

fn decode_7e3(code: u32) -> f32 {
    let mantissa = f32(code & 0x7Fu) / 128.0;
    let exponent = (code >> 7u) & 7u;
    if (exponent == 0u) { return mantissa / 4.0; }
    return (1.0 + mantissa) * f32(1u << exponent) / 8.0;
}

fn encode_depth(depth: f32) -> u32 {
    let x = clamp(depth, 0.0, 1.0);
    if (job.float_depth == 0u) { return u32(round(x * 16777215.0)); }
    let bits = bitcast<u32>(x);
    let exponent = bits >> 23u;
    if (exponent <= 112u) { return 0u; }
    return ((exponent - 112u) << 20u) | ((bits >> 3u) & 0xFFFFFu);
}

fn decode_depth(code: u32) -> f32 {
    if (job.float_depth == 0u) { return f32(code) / 16777215.0; }
    let exponent = code >> 20u;
    let mantissa = code & 0xFFFFFu;
    if (exponent == 0u) { return f32(mantissa) / 1048576.0 / 16384.0; }
    return bitcast<f32>(((exponent + 112u) << 23u) | (mantissa << 3u));
}

fn encode_fixed(value: vec2<f32>) -> u32 { return pack2x16snorm(value / 32.0); }
fn decode_fixed(word: u32) -> vec2<f32> { return unpack2x16snorm(word) * 32.0; }

// Host texel (one or two words) to guest sample and back.
fn to_guest(host: vec2<u32>) -> vec2<u32> {
    switch (job.format) {
        case 3u: {
            let rg = unpack2x16float(host.x);
            let ba = unpack2x16float(host.y);
            let alpha = u32(round(clamp(ba.y, 0.0, 1.0) * 3.0));
            return vec2<u32>(encode_7e3(rg.x) | (encode_7e3(rg.y) << 10u)
                | (encode_7e3(ba.x) << 20u) | (alpha << 30u), 0u);
        }
        case 4u: { return vec2<u32>(encode_fixed(unpack2x16float(host.x)), 0u); }
        case 5u: {
            return vec2<u32>(encode_fixed(unpack2x16float(host.x)),
                encode_fixed(unpack2x16float(host.y)));
        }
        default: { return host; }
    }
}

fn to_host(guest: vec2<u32>) -> vec2<u32> {
    switch (job.format) {
        case 3u: {
            let word = guest.x;
            return vec2<u32>(
                pack2x16float(vec2<f32>(decode_7e3(word & 0x3FFu), decode_7e3((word >> 10u) & 0x3FFu))),
                pack2x16float(vec2<f32>(decode_7e3((word >> 20u) & 0x3FFu), f32(word >> 30u) / 3.0)));
        }
        case 4u: { return vec2<u32>(pack2x16float(decode_fixed(guest.x)), 0u); }
        case 5u: {
            return vec2<u32>(pack2x16float(decode_fixed(guest.x)), pack2x16float(decode_fixed(guest.y)));
        }
        default: { return guest; }
    }
}

// The components of a host texel, to average samples.
fn components(host: vec2<u32>) -> vec4<f32> {
    switch (job.format) {
        case 2u: {
            return vec4<f32>(f32(host.x & 0x3FFu) / 1023.0, f32((host.x >> 10u) & 0x3FFu) / 1023.0,
                f32((host.x >> 20u) & 0x3FFu) / 1023.0, f32(host.x >> 30u) / 3.0);
        }
        case 3u, 5u, 7u: { return vec4<f32>(unpack2x16float(host.x), unpack2x16float(host.y)); }
        case 4u, 6u: { return vec4<f32>(unpack2x16float(host.x), 0.0, 0.0); }
        case 14u, 15u: { return vec4<f32>(bitcast<f32>(host.x), bitcast<f32>(host.y), 0.0, 0.0); }
        default: { return unpack4x8unorm(host.x); }
    }
}

fn texel_of(value: vec4<f32>) -> vec2<u32> {
    switch (job.format) {
        case 2u: {
            let c = vec4<u32>(round(value * vec4<f32>(1023.0, 1023.0, 1023.0, 3.0)));
            return vec2<u32>(c.x | (c.y << 10u) | (c.z << 20u) | (c.w << 30u), 0u);
        }
        case 3u, 5u, 7u: { return vec2<u32>(pack2x16float(value.xy), pack2x16float(value.zw)); }
        case 4u, 6u: { return vec2<u32>(pack2x16float(value.xy), 0u); }
        case 14u, 15u: { return vec2<u32>(bitcast<u32>(value.x), bitcast<u32>(value.y)); }
        default: { return vec2<u32>(pack4x8unorm(value), 0u); }
    }
}

fn sample_address(tile: u32, x: u32, y: u32) -> u32 {
    var column = x << job.wide;
    if (job.swap_halves != 0u) { column = (column + 40u) % 80u; }
    return ((job.base + tile) % TILES) * 1280u + y * 80u + column;
}

@compute @workgroup_size(4, 4, 8)
fn main(@builtin(global_invocation_id) at: vec3<u32>) {
    let tile_width = 80u >> (job.shift_x + job.wide);
    let tile_height = 16u >> job.shift_y;
    if (at.x * 4u >= tile_width || at.y >= tile_height || at.z >= job.count) { return; }
    let tile = job.first + at.z;
    let row = tile / job.row_tiles - job.first / job.row_tiles;
    let pitch = job.row_tiles * tile_width;
    let origin = (row * tile_height + at.y) * pitch + (tile % job.row_tiles) * tile_width + at.x * 4u;
    let words = select(1u, 2u, job.format == 3u || job.format == 5u || job.format == 7u || job.format == 15u);
    let columns = 1u << job.shift_x;
    let samples = columns << job.shift_y;
    var stencil = 0u;
    if (job.load == 0u && job.format == DEPTH) { stencil = texels[job.stencil + origin / 4u]; }
    for (var i = 0u; i < 4u; i++) {
        let texel = (origin + i) * words;
        if (job.load == 0u) {
            var host = vec2<u32>(texels[texel], 0u);
            if (words == 2u) { host.y = texels[texel + 1u]; }
            var guest: vec2<u32>;
            if (job.format == DEPTH) {
                guest.x = (encode_depth(bitcast<f32>(host.x)) << 8u) | ((stencil >> (8u * i)) & 0xFFu);
            } else {
                guest = to_guest(host);
            }
            for (var s = 0u; s < samples; s++) {
                let x = ((at.x * 4u + i) << job.shift_x) + s % columns;
                let y = (at.y << job.shift_y) + s / columns;
                let address = sample_address(tile, x, y);
                edram[address] = guest.x;
                if (job.wide != 0u) { edram[address + 1u] = guest.y; }
            }
            continue;
        }
        var first = vec2<u32>(0u);
        var total = vec4<f32>(0.0);
        var mixed = false;
        for (var s = 0u; s < samples; s++) {
            let x = ((at.x * 4u + i) << job.shift_x) + s % columns;
            let y = (at.y << job.shift_y) + s / columns;
            let address = sample_address(tile, x, y);
            var guest = vec2<u32>(edram[address], 0u);
            if (job.wide != 0u) { guest.y = edram[address + 1u]; }
            if (s == 0u) { first = guest; }
            mixed = mixed || any(guest != first);
            if (job.format != DEPTH) { total += components(to_host(guest)); }
        }
        if (job.format == DEPTH) {
            texels[texel] = bitcast<u32>(decode_depth(first.x >> 8u));
            stencil |= (first.x & 0xFFu) << (8u * i);
            continue;
        }
        // Surfaces keep one sample per pixel: the average, as a resolve would take it.
        var host = to_host(first);
        if (mixed) { host = texel_of(total / f32(samples)); }
        texels[texel] = host.x;
        if (words == 2u) { texels[texel + 1u] = host.y; }
    }
    if (job.load != 0u && job.format == DEPTH) { texels[job.stencil + origin / 4u] = stencil; }
}
