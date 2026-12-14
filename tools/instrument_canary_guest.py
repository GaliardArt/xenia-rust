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

if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--checkout", type=Path, required=True)
    args = parser.parse_args()
    instrument(args.checkout)
    print("Instrumented disposable Canary guest-function return checkpoint")
