#!/usr/bin/env python3
"""Guard rust-rewrite from importing the inherited C++ source tree."""
import pathlib
import subprocess
import sys

ALLOWED_TOP = {
    ".github", ".gitignore", "Cargo.lock", "Cargo.toml",
    "LICENSE", "README.md", "AGENTS.md", "rust-toolchain.toml",
    ".githooks", "scripts", "docs", "rust", "tools",
}
CPP_SUFFIXES = {".c", ".cc", ".cpp", ".cxx", ".h", ".hh", ".hpp", ".hxx", ".inl"}
LEGACY_TOP = {"src", "third_party", "build", "test", "tools/gyp", "xenia-build.py",
              "CMakeLists.txt", "premake5.lua"}

def violations(paths):
    bad = []
    for path in paths:
        path = path.replace("\\", "/")
        parts = pathlib.PurePosixPath(path).parts
        if not parts:
            continue
        if (parts[0] not in ALLOWED_TOP
                or path in LEGACY_TOP
                or parts[0] in LEGACY_TOP
                or pathlib.PurePosixPath(path).suffix.lower() in CPP_SUFFIXES):
            bad.append(path)
    return sorted(bad)

def main():
    result = subprocess.run(["git", "ls-files", "-z"], check=True,
                            stdout=subprocess.PIPE)
    paths = [p.decode("utf-8", errors="replace")
             for p in result.stdout.split(b"\0") if p]
    bad = violations(paths)
    if bad:
        print("rust-rewrite contains inherited/non-Rust files:", file=sys.stderr)
        for path in bad:
            print("  " + path, file=sys.stderr)
        return 1
    print(f"Rust branch purity: {len(paths)} tracked files, no legacy C/C++ sources")
    return 0

if __name__ == "__main__":
    sys.exit(main())
