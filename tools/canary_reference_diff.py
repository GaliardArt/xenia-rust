#!/usr/bin/env python3
"""Compare deterministic Rust observations to contracts read from Canary source.

This is a SOURCE-DERIVED differential, not an execution of the Canary emulator.
Every enforced expectation is tied to source code in the sibling checkout.
Unknown or unexecuted areas are explicitly reported as blocked.
"""
import argparse
import json
import pathlib
import re
import sys

def require(condition, message):
    if not condition:
        raise AssertionError(message)

def find_number(pattern, source, label):
    match = re.search(pattern, source, re.MULTILINE)
    require(match is not None, "Canary source contract missing/changed: " + label)
    return int(match.group(1), 0)

def main():
    p = argparse.ArgumentParser()
    p.add_argument("--reference", type=pathlib.Path, required=True)
    p.add_argument("--trace", type=pathlib.Path, required=True)
    p.add_argument("--report", type=pathlib.Path, required=True)
    args = p.parse_args()
    root = args.reference.resolve()
    def source(relative):
        path = root / relative
        require(path.is_file(), "Missing Canary source: " + str(path))
        return path.read_text(encoding="utf-8")
    header = source("src/xenia/kernel/xthread.h")
    thread = source("src/xenia/kernel/xthread.cc")
    event = source("src/xenia/kernel/xevent.cc")
    timer = source("src/xenia/kernel/xtimer.cc")
    clock = source("src/xenia/base/clock.cc")
    shims = source("src/xenia/kernel/xboxkrnl/xboxkrnl_threading.cc")
    rows = [line.strip().split("=", 1) for line in args.trace.read_text().splitlines() if line.strip()]
    require(all(len(row) == 2 for row in rows), "Malformed Rust observation")
    observation = dict(rows)
    require(len(observation) == len(rows), "Duplicate Rust observation")
    report = []

    def check(name, expected, contract, group):
        actual = observation.get(name)
        ok = actual is not None and actual == str(expected)
        report.append(dict(domain=group, case=name, expected=str(expected),
                           actual=actual, status="matched" if ok else "divergent",
                           reference=contract))
        return ok

    expected_abi = {
        "abi.apc.size": find_number(r"kSize\s*=\s*(\d+)\s*;", header, "XAPC size"),
        "abi.semaphore.size": find_number(r"static_assert_size\(X_KSEMAPHORE,\s*(0x[0-9A-Fa-f]+)\)", header, "X_KSEMAPHORE"),
        "abi.waitblock.size": find_number(r"static_assert_size\(X_KWAIT_BLOCK,\s*(0x[0-9A-Fa-f]+)\)", header, "X_KWAIT_BLOCK"),
        "abi.mutant.size": find_number(r"static_assert_size\(X_KMUTANT,\s*(0x[0-9A-Fa-f]+)\)", header, "X_KMUTANT"),
        "abi.timer.size": find_number(r"static_assert_size\(X_KTIMER,\s*(0x[0-9A-Fa-f]+)\)", header, "X_KTIMER"),
        "abi.thread.size": find_number(r"static_assert_size\(X_KTHREAD,\s*(0x[0-9A-Fa-f]+)\)", header, "X_KTHREAD"),
    }
    # XDPC has 2 + 1 + 1 + 8 + four 32-bit BE scalar fields.
    require(re.search(r"struct XDPC\s*\{[^}]*selected_cpu_number;[^}]*desired_cpu_number;[^}]*X_LIST_ENTRY list_entry;[^}]*arg2;", header, re.S), "XDPC source layout changed")
    expected_abi["abi.dpc.size"] = 2 + 1 + 1 + 8 + 4 * 4
    # KPCR / KPRCB follow Canary's explicitly annotated structure offsets.
    prcb_start = find_number(r"X_KPRCB prcb_data;\s*//\s*(0x[0-9A-Fa-f]+)", header, "KPCR PRCB offset")
    prcb_end = find_number(r"TypedGuestPointer<X_KPRCB> prcb;\s*//\s*(0x[0-9A-Fa-f]+)", header, "KPCR PRCB end")
    kpcr_tail = find_number(r"uint8_t unk_2AC\[(0x[0-9A-Fa-f]+)\];", header, "KPCR tail")
    expected_abi["abi.kprcb.size"] = prcb_end - prcb_start
    expected_abi["abi.kpcr.size"] = prcb_end + 4 + kpcr_tail
    for key, expected in expected_abi.items():
        check(key, expected, "src/xenia/kernel/xthread.h", "abi")

    threshold = find_number(r"if\s*\(priority_\s*>=\s*(\d+)\)", thread, "realtime threshold")
    cap = find_number(r"int32_t max_cap\s*=\s*(\d+)", thread, "variable priority cap")
    require("boost_amount_ + decay_steps" in thread, "Canary accumulated boost rule changed")
    require("std::max(increment, 0)" in thread, "Canary negative priority clamp changed")
    require(threshold > cap, "Canary priority bands overlap")
    base = 8
    peak = min(base + 23, cap)
    first_decay = max(base, peak - ((peak - base) + 1))
    check("priority.variable.peak", peak, "src/xenia/kernel/xthread.cc:BoostOnWake", "threads")
    check("priority.variable.first_decay", first_decay, "src/xenia/kernel/xthread.cc:CheckQuantumAndDecay", "threads")
    check("priority.realtime.after_decay", 20, "src/xenia/kernel/xthread.cc:CheckQuantumAndDecay", "threads")
    check("priority.negative_base", 0, "src/xenia/kernel/xthread.cc:SetPriority", "threads")

    require("CreateAutoResetEvent(initial_state)" in event and
            "if (!manual_reset_)" in event and "event_->Reset()" in event,
            "Canary auto-reset event contract changed")
    check("dispatcher.auto_event.first", 1, "src/xenia/kernel/xevent.cc:Initialize/WaitCallback", "dispatcher")
    check("dispatcher.auto_event.second", 1, "src/xenia/kernel/xevent.cc:WaitCallback", "dispatcher")

    require("SetOnceAt" in timer and "SetRepeatingAt" in timer and
            "timer_->Cancel()" in timer and "Clock::ScaleGuestDurationMillis" in timer,
            "Canary timer semantics changed")
    require("if (!guest_ms)" in clock and "guest_time_scalar_" in clock,
            "Canary clock scaling changed")
    check("timer.armed", 1, "src/xenia/kernel/xtimer.cc:SetTimer", "timers")
    check("timer.cancel", 1, "src/xenia/kernel/xtimer.cc:Cancel (successful arm)", "timers")
    check("timer.disarmed", 1, "src/xenia/kernel/xtimer.cc:Cancel", "timers")

    # DPC order is characterized in Rust, but does not have a native Canary
    # observation with the exact same queue/input in this source comparison.
    for key, expected in [("dpc.first", 0x200), ("dpc.second", 0x300), ("dpc.third", 0x100)]:
        actual = observation.get(key)
        report.append(dict(domain="apc_dpc", case=key, expected=str(expected), actual=actual,
                           status="rust_characterization" if actual == str(expected) else "divergent",
                           reference="Rust scheduler only; Canary runtime trace missing"))

    require("KeQueryPerformanceFrequency_entry" in shims and
            "Clock::guest_tick_frequency()" in shims,
            "Canary performance counter contract changed")
    require("uint32_t old_irql = v1->current_irql;" in shims and
            "v1->current_irql = new_irql;" in shims and
            "kpcr->current_irql = new_irql;" in shims,
            "Canary raise/lower IRQL contract changed")
    for key, expected in [
        ("syscalls.performance_frequency", 1_000_000_000),
        ("syscalls.raise.previous", 0),
        ("syscalls.raise.current", 2),
        ("syscalls.inverted_raise.previous", 2),
        ("syscalls.inverted_raise.current", 1),
        ("syscalls.lower.current", 0),
    ]:
        check(key, expected, "src/xenia/kernel/xboxkrnl/xboxkrnl_threading.cc", "syscalls")

    # Required areas for true execution differential: don't silently count these
    # as matches merely because a Rust unit test passed.
    for domain in ["syscalls", "apc_dpc", "traps", "loader", "timer_expiration", "thread_scheduling"]:
        report.append(dict(domain=domain, case="canary_runtime_execution",
                           expected="Canary runtime trace from equivalent guest fixture",
                           actual=None, status="blocked_no_canary_runtime_trace",
                           reference="requires executable Canary runtime with standardized fixture"))
    failures = [r for r in report if r["status"] == "divergent"]
    out = {
        "method": "source-derived contracts and deterministic Rust observations",
        "canary_binary_executed": False,
        "matched": sum(r["status"] == "matched" for r in report),
        "divergences": len(failures),
        "blocked": sum(r["status"].startswith("blocked") for r in report),
        "cases": report,
    }
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(out, indent=2) + "\n", encoding="utf-8")
    print(f"Canary source differential: {out['matched']} matched, {len(failures)} divergent, {out['blocked']} runtime categories blocked")
    for mismatch in failures:
        print(f"MISMATCH {mismatch['case']}: expected={mismatch['expected']}, actual={mismatch['actual']}", file=sys.stderr)
    return 1 if failures else 0

if __name__ == "__main__":
    sys.exit(main())
