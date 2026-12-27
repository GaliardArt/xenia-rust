{
fetch_address = i32(floor(r[0].x)) * 7;
let base = sys.slots[47].fetch[0] + u32(fetch_address + (0)); let e = sys.slots[47].fetch[1];
let d0 = swap(guest[base + 0u], e);
let d1 = swap(guest[base + 1u], e);
let d2 = swap(guest[base + 2u], e);
let f = vec4<f32>(bitcast<f32>(d0), bitcast<f32>(d1), bitcast<f32>(d2), 0.0);
r[1].x = f.x;
r[1].y = f.y;
r[1].z = f.z;
r[1].w = 1.0;
}
{
let base = sys.slots[47].fetch[0] + u32(fetch_address + (3)); let e = sys.slots[47].fetch[1];
let d0 = swap(guest[base + 0u], e);
let d1 = swap(guest[base + 1u], e);
let d2 = swap(guest[base + 2u], e);
let d3 = swap(guest[base + 3u], e);
let f = vec4<f32>(bitcast<f32>(d0), bitcast<f32>(d1), bitcast<f32>(d2), bitcast<f32>(d3));
r[0].x = f.x;
r[0].y = f.y;
r[0].z = f.z;
r[0].w = f.w;
}
{
let s0 = r[0];
let s1 = r[0];
let s2 = vertex_constants[0];
var v = select(s1, s0, s0 >= s1);
let w = ps;
interpolators[0].x = v.x;
interpolators[0].y = v.y;
interpolators[0].z = v.z;
interpolators[0].w = v.w;
}
{
let s0 = r[1];
let s1 = r[1];
let s2 = vertex_constants[0];
var v = select(s1, s0, s0 >= s1);
let w = ps;
position.x = v.x;
position.y = v.y;
position.z = v.z;
position.w = v.w;
}
{
let s0 = vertex_constants[0];
let s1 = vertex_constants[0];
let s2 = vertex_constants[0];
var v = select(s1, s0, s0 >= s1);
let w = ps;
}
