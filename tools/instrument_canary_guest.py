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

    # A second headless path exercises the REAL C++ XexModule::Load and
    # LoadContinue production functions, not the raw-PPC fixture adapter.
    # No GUI, Vulkan, Xbox kernel, or imported C++ files on rust-rewrite.
    test_source = test_source.replace(
        '#include "xenia/cpu/raw_module.h"',
        '#include "xenia/cpu/raw_module.h"\\n#include "xenia/cpu/xex_module.h"'.replace('\\n', '\n'),
        1,
    )
    for header in ("<fstream>", "<iterator>"):
        if "#include " + header not in test_source:
            test_source = test_source.replace(
                "#include <atomic>", "#include " + header + "\n#include <atomic>", 1
            )
    flag_anchor = 'DEFINE_transient_string(test_name, "", "Test suite name.", "General");'
    if test_source.count(flag_anchor) != 1:
        raise ValueError("Canary PPC test cvar location changed")
    test_source = test_source.replace(
        flag_anchor,
        flag_anchor + '\nDEFINE_transient_path(xex_probe_path, "", '
        '"Synthetic XEX loader diagnostic path.", "General");',
        1,
    )
    main_anchor = 'int main(const std::vector<std::string>& args) {'
    if test_source.count(main_anchor) != 1:
        raise ValueError("Canary PPC test main location changed")
    headless = r"""
  if (!cvars::xex_probe_path.empty()) {
    std::ifstream in(cvars::xex_probe_path, std::ios::binary);
    if (!in) {
      std::fprintf(stderr, "XENIA_XEX_PROBE_FAILED stage=open\\n");
      return 2;
    }
    std::vector<uint8_t> bytes((std::istreambuf_iterator<char>(in)),
                               std::istreambuf_iterator<char>());
    if (bytes.empty()) {
      std::fprintf(stderr, "XENIA_XEX_PROBE_FAILED stage=empty\\n");
      return 2;
    }
    auto memory = std::make_unique<Memory>();
    memory->Initialize();
    std::unique_ptr<xe::cpu::backend::Backend> backend;
#if XE_ARCH_AMD64
    backend.reset(new xe::cpu::backend::x64::X64Backend());
#elif XE_ARCH_ARM64
    backend.reset(new xe::cpu::backend::a64::A64Backend());
#endif
    if (!backend) {
      std::fprintf(stderr, "XENIA_XEX_PROBE_FAILED stage=backend\\n");
      return 3;
    }
    auto processor = std::make_unique<Processor>(memory.get(), nullptr);
    processor->Setup(std::move(backend));
    auto xex = std::make_unique<XexModule>(processor.get(), nullptr);
    if (!xex->Load("synthetic", "synthetic.xex", bytes.data(), bytes.size())) {
      std::fprintf(stderr, "XENIA_XEX_PROBE_FAILED stage=load\\n");
      return 4;
    }
    if (!xex->LoadContinue()) {
      std::fprintf(stderr, "XENIA_XEX_PROBE_FAILED stage=continue\\n");
      return 5;
    }
    uint32_t entry = 0;
    if (!xex->GetOptHeader(XEX_HEADER_ENTRY_POINT, &entry)) {
      std::fprintf(stderr, "XENIA_XEX_PROBE_FAILED stage=entry\\n");
      return 6;
    }
    uint8_t* code = memory->TranslateVirtual(entry);
    if (!code) {
      std::fprintf(stderr, "XENIA_XEX_PROBE_FAILED stage=mapped_code\\n");
      return 7;
    }
    auto opcode = [code](unsigned index) -> uint32_t {
      const unsigned pos = 4 * index;
      return (uint32_t(code[pos]) << 24) |
             (uint32_t(code[pos + 1]) << 16) |
             (uint32_t(code[pos + 2]) << 8) | uint32_t(code[pos + 3]);
    };
    std::fprintf(stdout,
                 "XENIA_XEX_LOADED base=%08X entry_pc=%08X "
                 "op0=%08X op1=%08X op2=%08X\\n",
                 xex->base_address(), entry, opcode(0), opcode(1), opcode(2));
    std::fflush(stdout);
    return 0;
  }
"""
    test_source = test_source.replace(main_anchor, main_anchor + "\n" + headless, 1)

    test_path.write_text(test_source, encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--checkout", type=Path, required=True)
    args = parser.parse_args()
    instrument(args.checkout)
    print("Instrumented disposable Canary guest-return checkpoints (application and CPU harness)")
