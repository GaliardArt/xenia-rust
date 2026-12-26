#!/usr/bin/env python3
"""Assembles Xenia-style PowerPC instruction tests (instr_*.s) into a plain vector file.

Usage: ppc-instruction-tests.py TESTS_DIR OUTPUT

The tests come from a local checkout of Canary (src/xenia/cpu/ppc/testing) and are not part of
this repository. `llvm-mc` assembles the standard instructions; VMX128 and the Cell
vector-unaligned loads are encoded here. The output is read by the `ppc_vectors` example:

    T name code_hex
    I r3 0123456789ABCDEF      (register before)
    M 10001000 00112233...     (memory before)
    O cr 80000000              (register after)
    N 10001000 00112233...     (memory after)
"""
import concurrent.futures
import pathlib
import re
import struct
import subprocess
import sys
import tempfile

VX128 = dict(
    vaddfp128=0x14000010, vand128=0x14000210, vandc128=0x14000250, vmaddcfp128=0x14000110,
    vmaddfp128=0x140000D0, vmaxfp128=0x18000280, vminfp128=0x180002C0, vmrghw128=0x18000300,
    vmrglw128=0x18000340, vmsum3fp128=0x14000190, vmsum4fp128=0x140001D0, vmulfp128=0x14000090,
    vnmsubfp128=0x14000150, vnor128=0x14000290, vor128=0x140002D0, vpkshss128=0x14000200,
    vpkshus128=0x14000240, vpkswss128=0x14000280, vpkswus128=0x140002C0, vpkuhum128=0x14000300,
    vpkuhus128=0x14000340, vpkuwum128=0x14000380, vpkuwus128=0x140003C0, vrlw128=0x18000050,
    vsel128=0x14000350, vslo128=0x14000390, vslw128=0x180000D0, vsraw128=0x18000150,
    vsro128=0x140003D0, vsrw128=0x180001D0, vsubfp128=0x14000050, vxor128=0x14000310,
    vcmpbfp128=0x18000180, vcmpeqfp128=0x18000000, vcmpequw128=0x18000200,
    vcmpgefp128=0x18000080, vcmpgtfp128=0x18000100)
VX128_UNARY = dict(
    vexptefp128=0x180006B0, vlogefp128=0x180006F0, vrefp128=0x18000630, vrfim128=0x18000330,
    vrfin128=0x18000370, vrfip128=0x180003B0, vrfiz128=0x180003F0, vrsqrtefp128=0x18000670,
    vupkhsb128=0x18000380, vupklsb128=0x180003C0)
VX128_IMM = dict(
    vcfpsxws128=0x18000230, vcfpuxws128=0x18000270, vcsxwfp128=0x180002B0,
    vcuxwfp128=0x180002F0, vspltw128=0x18000730)
VX128_MEM = dict(
    lvewx128=0x10000083, lvlx128=0x10000403, lvlxl128=0x10000603, lvrx128=0x10000443,
    lvrxl128=0x10000643, lvsl128=0x10000003, lvsr128=0x10000043, lvx128=0x100000C3,
    lvxl128=0x100002C3, stvewx128=0x10000183, stvlx128=0x10000503, stvlxl128=0x10000703,
    stvrx128=0x10000543, stvrxl128=0x10000743, stvx128=0x100001C3, stvxl128=0x100003C3)
CELL_MEM = dict(
    lvlx=0x7C00040E, lvlxl=0x7C00060E, lvrx=0x7C00044E, lvrxl=0x7C00064E,
    stvlx=0x7C00050E, stvlxl=0x7C00070E, stvrx=0x7C00054E, stvrxl=0x7C00074E)


def vd(n):
    return (n & 31) << 21 | (n >> 5) << 2


def va(n):
    return (n & 31) << 16 | (n >> 5 & 1) << 5 | (n >> 6) << 10


def vb(n):
    return (n & 31) << 11 | n >> 5


def encode(mnemonic, args):
    """The word of an instruction llvm-mc does not know, or None."""
    record = mnemonic.endswith(".")
    name = mnemonic.rstrip(".")
    n = [int(re.sub(r"^(?:cr|[rvf])(?=\d)", "", a), 0) for a in args]
    if name in VX128:
        return VX128[name] | vd(n[0]) | va(n[1]) | vb(
            n[3] if name == "vmaddcfp128" else n[2]) | (record << 6)
    if name in VX128_UNARY:
        return VX128_UNARY[name] | vd(n[0]) | vb(n[1])
    if name in VX128_IMM:
        return VX128_IMM[name] | vd(n[0]) | vb(n[1]) | n[2] << 16
    if name == "vupkd3d128":
        return 0x180007F0 | vd(n[0]) | vb(n[1]) | n[2] << 16
    if name == "vspltisw128":
        return 0x18000770 | vd(n[0]) | (n[1] & 31) << 16
    if name == "vpermwi128":
        return 0x18000210 | vd(n[0]) | vb(n[1]) | (n[2] & 31) << 16 | (n[2] >> 5) << 6
    if name == "vrlimi128":
        return 0x18000710 | vd(n[0]) | vb(n[1]) | n[2] << 16 | n[3] << 6
    if name == "vpkd3d128":
        return 0x18000610 | vd(n[0]) | vb(n[1]) | (n[2] << 2 | n[3]) << 16 | n[4] << 6
    if name == "vperm128":
        return 0x14000000 | vd(n[0]) | va(n[1]) | vb(n[2]) | n[3] << 6
    if name == "vsldoi128":
        return 0x10000010 | vd(n[0]) | va(n[1]) | vb(n[2]) | n[3] << 6
    if name in VX128_MEM:
        return VX128_MEM[name] | vd(n[0]) | n[1] << 16 | n[2] << 11
    if name in CELL_MEM:
        return CELL_MEM[name] | n[0] << 21 | n[1] << 16 | n[2] << 11
    if name == "mcrxr":
        return 0x7C000400 | n[0] << 23
    if name in ("ldbrx", "stdbrx"):
        return (0x7C000428 if name == "ldbrx" else 0x7C000528) | n[0] << 21 | n[1] << 16 | n[2] << 11
    if name == "dcbz128":
        return 0x7C2007EC | n[0] << 16 | n[1] << 11
    return None


def integer(text):
    text = re.sub(r"(?i)u?ll$", "", text)
    return (int(text, 16) if re.match(r"-?0x", text, re.I) else int(text)) & (1 << 64) - 1


def memory_bytes(text):
    """Canary's test runner reads two characters at a time, even over brackets and commas, and
    the expected values were recorded that way."""
    text, result, index = text.split("#")[0].rstrip(), "", 0
    while index < len(text):
        if text[index] == " ":
            index += 1
            continue
        digits = re.match(r"[0-9A-Fa-f]*", text[index:index + 2])[0]
        result += f"{int(digits or '0', 16):02X}"
        index += 2
    return result


def register(line):
    name, value = line.split(None, 1)
    name, value = name.lower(), value.split("#")[0].strip()
    if name[0] == "v":
        words = [w for w in re.split(r"[\s,\[\]]+", value) if w]
        assert len(words) == 4, line
        return name, "".join(f"{int(w, 16):08X}" for w in words)
    if name[0] == "f" and "0x" not in value.lower():
        if value[0] == "[":
            return name, f"{0:016X}"  # Canary's runner reads bracketed scalars as zero
        return name, struct.pack(">d", float(value)).hex().upper()
    return name, f"{integer(value):016X}"


def convert(path):
    source, tests, current = [], [], None
    for line in path.read_text().splitlines():
        text = line.strip()
        label = re.match(r"^(test_\w+):", text)
        if label:
            current = (label[1], [])
            tests.append(current)
            source.append(f"{label[1]}:")
        elif text.startswith("#_"):
            kind, rest = text[2:].split(None, 1)
            if kind.startswith("REGISTER"):
                name, value = register(rest)
                current[1].append(f"{'I' if kind.endswith('IN') else 'O'} {name} {value}")
            else:
                address, data = rest.split(None, 1)
                address = f"{int(address, 16):08X}"
                data = memory_bytes(data)
                current[1].append(f"{'M' if kind.endswith('IN') else 'N'} {address} {data}")
        else:
            code = text.split("#")[0].strip()
            code = re.sub(r"\b(m[ft]spr\b.*)\b(xer|lr|ctr)\b",
                          lambda m: m[1] + {"xer": "1", "lr": "8", "ctr": "9"}[m[2]], code)
            parts = code.split(None, 1)
            word = None
            if len(parts) == 2 and not parts[0].startswith("."):
                try:
                    word = encode(parts[0], [a.strip() for a in parts[1].split(",")])
                except (ValueError, IndexError):
                    word = None
            source.append(f".long 0x{word:08X}" if word is not None
                          else re.sub(r"\b(?:cr|[rvf])(\d+)\b", r"\1", code))
    with tempfile.TemporaryDirectory() as directory:
        assembly = pathlib.Path(directory, "a.s")
        assembly.write_text("\n".join(source) + "\n")
        result = subprocess.run(
            ["llvm-mc", "-triple=powerpc64", "-mcpu=pwr7", "-filetype=obj", "-o",
             f"{directory}/a.o", str(assembly)], capture_output=True, text=True)
        if result.returncode:
            return [], f"{path.name}: {result.stderr.splitlines()[0]}"
        subprocess.run(["llvm-objcopy", "-O", "binary", "--only-section=.text",
                        f"{directory}/a.o", f"{directory}/a.bin"], check=True)
        code = pathlib.Path(directory, "a.bin").read_bytes()
        symbols = subprocess.run(["llvm-nm", f"{directory}/a.o"], capture_output=True,
                                 text=True, check=True).stdout.splitlines()
    offsets = {s.split()[2]: int(s.split()[0], 16) for s in symbols if len(s.split()) == 3}
    starts = [offsets[name] for name, _ in tests] + [len(code)]
    lines = []
    for index, (name, state) in enumerate(tests):
        lines.append(f"T {name[5:]} {code[starts[index]:starts[index + 1]].hex()}")
        lines.extend(state)
    return lines, None


def main():
    skip = pathlib.Path(sys.argv[1], "skip.txt")
    skipped = set(skip.read_text().split()) if skip.exists() else set()
    paths = sorted(pathlib.Path(sys.argv[1]).glob("instr_*.s"))
    with concurrent.futures.ProcessPoolExecutor() as pool, open(sys.argv[2], "w") as output:
        for lines, error in pool.map(convert, paths):
            if error:
                print(error, file=sys.stderr)
            wanted = True
            for line in lines:
                if line[0] == "T":
                    wanted = line.split()[1] not in skipped
                if wanted:
                    output.write(line + "\n")


if __name__ == "__main__":
    main()
