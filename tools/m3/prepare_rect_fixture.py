#!/usr/bin/env python3
"""Create a clearly labelled M3-only XSDK guest fixture from the pinned triangle sample."""
from pathlib import Path

root = Path("samples/m3_rect_probe")
root.mkdir(parents=True, exist_ok=True)
import shutil
shutil.copytree(Path("samples/triangle"), root, dirs_exist_ok=True)

source = root / "main.c"
text = source.read_text()
replacements = [
    ('#include "triangle_shaders.h"', '#include "m3_rect_probe_shaders.h"'),
    ('#include "xsdk/splash.h"\n', ''),
    ('\tSPLASH_MS = 2000,\n', ''),
    ('\tMAX_WIDTH = 1280,', '\tMAX_WIDTH = 1280,\n\tM3_RECTANGLE_LIST = 0x08,'),
    ('\tCLEAR_ARGB = 0xFF202020,', '\tCLEAR_ARGB = 0xFF000000,'),
    ('\tBEGIN_TIMEOUT_MS = 5000,\n', ''),
    ('\tTURN_FRAMES = 60,\n', ''),
    ('\txsdk_gpu_draw(XSDK_PRIMITIVE_TRIANGLE_LIST, CORNERS);',
     '\txsdk_gpu_draw(M3_RECTANGLE_LIST, CORNERS);'),
    ('\t\tINPUT_STATE input = { 0 };\n'
     '\t\tif (XamInputGetState(0, 0, &input) == ERROR_SUCCESS && input.gamepad.buttons & INPUT_GAMEPAD_BACK)\n'
     '\t\t\tbreak;\n',
     '\t\t// One-frame diagnostic: avoid an unrelated controller HLE dependency.\n'),
    ('\t\tuint32_t address;\n'
     '\t\tconst NTSTATUS status = xsdk_present_begin(&address, BEGIN_TIMEOUT_MS);\n'
     '\t\tif (!NT_SUCCESS(status)) {\n'
     '\t\t\txsdk_log_write("triangle: xsdk_present_begin failed: 0x%08X", (unsigned)status);\n'
     '\t\t\treturn;\n'
     '\t\t}',
     '\t\tuint32_t address = xsdk_present_buffer_address(frame % BUFFERS);'),
    ('\t\txsdk_present_end();', '\t\txsdk_present_end();\n\t\treturn;'),
    ('\trun(&vertex, &pixel, vertices, width, height);\n'
     '\txsdk_present_close();\n'
     '\txsdk_gpu_free(vertices);\n'
     '\txsdk_shader_free(&pixel);\n'
     '\txsdk_shader_free(&vertex);\n'
     '\tstatus = xsdk_gpu_close();\n'
     '\tif (!NT_SUCCESS(status))\n'
     '\t\txsdk_log_write("triangle: xsdk_gpu_close failed: 0x%08X", (unsigned)status);\n'
     '\txsdk_log_write("triangle: done");\n'
     '\tlog_checks();\n'
     '\treturn 0;',
     '\trun(&vertex, &pixel, vertices, width, height);\n'
     '\tlog_checks();\n'
     '\treturn 0;'),
    ('\txsdk_log_write("triangle: a triangle whose colours move round once a second; press Back to end");\n'
     '\tconst NTSTATUS splash = xsdk_splash_show(SPLASH_MS);\n'
     '\tif (!NT_SUCCESS(splash))\n'
     '\t\txsdk_log_write("triangle: xsdk_splash_show failed: 0x%08X", (unsigned)splash);',
     '\txsdk_log_write("M3_RECT_PROBE: guest shader + geometry, explicit RT, RECTANGLE_LIST=0x08; no splash");'),
    ('"triangle:', '"M3_RECT_PROBE:'),
    ('triangle: ', 'M3_RECT_PROBE: '),
]
for old, new in replacements:
    if old not in text:
        raise SystemExit(f"expected source fragment missing: {old!r}")
    text = text.replace(old, new)
# Bootstrap the first guest RT with a full-surface RECTANGLE_LIST. The
# following resolve explicitly clears EDRAM to opaque black; the second draw
# is the original interpolated RGB parallelogram and is checked by the title.
bootstrap = r"""
static void write_bootstrap_vertices(volatile uint32_t *vertices)
{
    const float corners[CORNERS][VERTEX_FLOATS] = {
        { -1.0f, -1.0f, 1.0f, 0.0f, 0.0f },
        {  1.0f, -1.0f, 1.0f, 0.0f, 0.0f },
        { -1.0f,  1.0f, 1.0f, 0.0f, 0.0f },
    };
    uint32_t words[VERTICES_BYTES / 4];
    memcpy(words, corners, sizeof corners);
    for (uint32_t i = 0; i < VERTICES_BYTES / 4; i++)
        vertices[i] = words[i];
    xsdk_gpu_invalidate(xsdk_gpu_address(vertices), VERTICES_BYTES);
}

"""
if "static void write_bootstrap_vertices(" not in text:
    text = text.replace("static void draw(", bootstrap + "static void draw(")
run_start = text.index("static void run(")
run_end = text.index("\nint main(void)", run_start)
run = r"""static void run(
    const XsdkShader *vertex, const XsdkShader *pixel, volatile uint32_t *vertices, uint32_t width, uint32_t height)
{
    // Keep the resolve clear color-only; depth clear is not part of this
    // fixture's authenticated EDRAM path.
    xsdk_gpu_set_resolve_clears(true, false);
    // First prove a guest-authored full overwrite so the Vulkan backend can
    // authenticate the RT. The resolve then clears EDRAM before the RGB test.
    write_bootstrap_vertices(vertices);
    uint32_t address = xsdk_present_buffer_address(0);
    draw(vertex, pixel, xsdk_gpu_address(vertices), address, width, height);
    NTSTATUS status = xsdk_gpu_wait(xsdk_gpu_fence(), FENCE_TIMEOUT_MS);
    if (!NT_SUCCESS(status)) {
        xsdk_log_write("M3_RECT_PROBE: bootstrap fence failed: 0x%08X", (unsigned)status);
        return;
    }

    // Exercise the real guest interpolator path after EDRAM has a known clear.
    write_vertices(vertices, 0);
    draw(vertex, pixel, xsdk_gpu_address(vertices), address, width, height);
    check_frame(address, width, height, 0, "M3_RECT_PROBE: the frame shows red, green and blue corners on black");
    xsdk_present_end();
}
"""
text = text[:run_start] + run + text[run_end:]
if "CLEAR_ARGB = 0xFF000000" not in text:
    raise SystemExit("expected opaque-black resolve clear not set")
if "write_bootstrap_vertices(vertices);" not in text:
    raise SystemExit("bootstrap draw not installed")
source.write_text(text)

cmake = root / "CMakeLists.txt"
text = cmake.read_text()
for old, new in [
    ("project(triangle C)", "project(m3_rect_probe C)"),
    ("add_executable(triangle main.c)", "add_executable(m3_rect_probe main.c)"),
    ("set_target_properties(triangle PROPERTIES", "set_target_properties(m3_rect_probe PROPERTIES"),
    ("target_compile_options(triangle PRIVATE", "target_compile_options(m3_rect_probe PRIVATE"),
    ("target_compile_definitions(triangle PRIVATE", "target_compile_definitions(m3_rect_probe PRIVATE"),
    ("xsdk_add_shaders(triangle ", "xsdk_add_shaders(m3_rect_probe "),
    ("xsdk_add_xex(triangle)", 'xsdk_add_xex(m3_rect_probe TITLE_ID 0x58534D33 NAME "M3 XSDK RECTANGLE_LIST diagnostic fixture")'),
]:
    if old not in text:
        raise SystemExit(f"expected CMake fragment missing: {old!r}")
    text = text.replace(old, new)
cmake.write_text(text)

assert 'xsdk_splash_show' not in source.read_text()
assert 'xsdk_present_begin' not in source.read_text()
assert 'xsdk_present_buffer_address(0)' in source.read_text()
assert 'write_bootstrap_vertices(vertices);' in source.read_text()
assert 'xsdk_present_end();' in source.read_text()
assert 'xsdk_gpu_set_target(width, height);' in source.read_text()
assert 'xsdk_gpu_draw(M3_RECTANGLE_LIST, CORNERS);' in source.read_text()
assert 'XamInputGetState' not in source.read_text()
assert 'xsdk_present_end();' in source.read_text()
print("M3_FIXTURE_SOURCE_OK: pinned XSDK triangle adapted; splash removed; RT setup and VdSwap path retained; primitive=0x08")
