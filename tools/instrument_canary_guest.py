#!/usr/bin/env python3
"""Instrument a TEMPORARY Canary C++ checkout, never the Rust source tree.

The checkpoint is a completed guest function call. It is not an instruction
step trace and must not be compared to an intermediate Rust quantum PC.
"""
import argparse
from pathlib import Path

ANCHOR = "  auto result = function->Call(thread_state, uint32_t(context->lr));"
PROBE = """  // Diagnostic-only runtime evidence, injected into a disposable checkout.
  // Entry PC is the guest function entry; it is NOT the post-return PPC PC.
  if (std::getenv("XENIA_DIFFERENTIAL_TRACE") != nullptr) {
    XELOGI("XENIA_GUEST_RETURN entry_pc={:08X} gpr3={:016X} thread={}",
           address, context->r[3], context->thread_id);
  }
"""

def instrument(root: Path) -> None:
    path = root / "src/xenia/cpu/processor.cc"
    source = path.read_text(encoding="utf-8")
    if source.count(ANCHOR) != 1 or "XENIA_GUEST_RETURN" in source:
        raise ValueError("Canary call site changed or already instrumented")
    if "#include <cstdlib>" not in source:
        # The C standard library getenv declaration must be available on both OSes.
        source = source.replace('#include "xenia/cpu/processor.h"',
                                '#include "xenia/cpu/processor.h"\n\n#include <cstdlib>', 1)
    source = source.replace(ANCHOR, ANCHOR + "\n" + PROBE, 1)
    path.write_text(source, encoding="utf-8")

    # The upstream "null" GPU still initializes Vulkan to support its GUI.
    # That fails in Linux CI without a compatible Vulkan driver, even when
    # --gpu=null is correctly recognized. Suppress it ONLY in this throwaway
    # diagnostic build, and only when the explicit trace env var is set.
    null_path = root / "src/xenia/gpu/null/null_graphics_system.cc"
    null_source = null_path.read_text(encoding="utf-8")
    vulkan_call = (
        "  provider_ = xe::ui::vulkan::VulkanProvider::Create("
        "false, with_presentation);"
    )
    if null_source.count(vulkan_call) != 1:
        raise ValueError("Canary null GPU Vulkan creation site changed")
    null_source = null_source.replace(
        vulkan_call,
        "\n".join([
            '  if (std::getenv("XENIA_DIFFERENTIAL_TRACE") == nullptr) {',
            vulkan_call,
            "  } else {",
            "    provider_ = nullptr;",
            "  }",
        ]),
        1,
    )
    if "#include <cstdlib>" not in null_source:
        null_source = null_source.replace(
            '#include "xenia/gpu/null/null_graphics_system.h"',
            "\n".join([
                '#include "xenia/gpu/null/null_graphics_system.h"',
                "#include <cstdlib>",
            ]),
            1,
        )
    null_path.write_text(null_source, encoding="utf-8")

    # The existing CPU PPC test executable runs guest instructions without the
    # window, Vulkan, audio or Xbox kernel. Its Function::Call path does NOT
    # pass through Processor::Execute, so capture this boundary explicitly.
    test_path = root / "src/xenia/cpu/ppc/testing/ppc_testing_main.cc"
    test_source = test_path.read_text(encoding="utf-8")
    call_site = '    fn->Call(thread_state_.get(), uint32_t(ctx->lr));'
    if test_source.count(call_site) != 1 or "XENIA_GUEST_RETURN" in test_source:
        raise ValueError("Canary CPU test call site changed or already instrumented")
    marker = """
    if (std::getenv("XENIA_DIFFERENTIAL_TRACE") != nullptr) {
      std::fprintf(stdout,
                   "XENIA_GUEST_RETURN entry_pc=%08X gpr3=%016llX thread=%u\\n",
                   test_case.address,
                   static_cast<unsigned long long>(ctx->r[3]),
                   static_cast<unsigned>(ctx->thread_id));
      std::fflush(stdout);
    }
"""
    test_source = test_source.replace(call_site, call_site + "\n" + marker, 1)
    for header in ("<cstdio>", "<cstdlib>"):
        if "#include " + header not in test_source:
            test_source = test_source.replace(
                "#include <atomic>", "#include " + header + "\n#include <atomic>", 1
            )
    # Match the synthetic XEX entrypoint in the temporary raw PPC module.
    old_start = "constexpr uint32_t START_ADDRESS = 0x80000000;"
    if test_source.count(old_start) != 1:
        raise ValueError("Canary PPC test start-address definition changed")
    test_source = test_source.replace(
        old_start, "constexpr uint32_t START_ADDRESS = 0x82001000;", 1
    )
    test_path.write_text(test_source, encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--checkout", type=Path, required=True)
    args = parser.parse_args()
    instrument(args.checkout)
    print("Instrumented disposable Canary guest-return checkpoints (application and CPU harness)")
