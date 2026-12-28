// Copies a rectangle of a depth surface to a float color image.

struct Rectangle {
    origin: vec2<u32>,
    position: vec2<u32>,
    extent: vec2<u32>,
}

var<push_constant> job: Rectangle;
@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var color: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (all(id.xy < job.extent)) {
        let value = textureLoad(depth, job.origin + id.xy, 0);
        textureStore(color, job.position + id.xy, vec4<f32>(value, 0.0, 0.0, 1.0));
    }
}
