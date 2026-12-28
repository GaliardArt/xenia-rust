#!/usr/bin/env bash
# Builds the emulator arranged by how it is really used (profile-guided optimization).
#
#   scripts/build-guided.sh train   builds a version that records what it executes; play with it,
#                                   close its window, and the record is kept
#   scripts/build-guided.sh build   builds target/release/xenia-rust from the records
#
# Records stay outside the repository, in $XDG_CACHE_HOME/xenia-rust/profile. They still serve
# after changes to the source: only functions that changed are built without them.
set -euo pipefail
cd "$(dirname "$0")/.."

profile="${XDG_CACHE_HOME:-$HOME/.cache}/xenia-rust/profile"
mkdir -p "$profile"

build() { # directory, flags
    RUSTFLAGS="$2" CARGO_TARGET_DIR="target/$1" cargo build --release --locked -p xenia-rust
}

case "${1:-}" in
train)
    # The path is only known to the finished program: build scripts would leave records too.
    LLVM_PROFILE_FILE=/dev/null build guided-train "-Cprofile-generate=$profile"
    echo "Play with: target/guided-train/release/xenia-rust run GAME"
    ;;
build)
    command -v llvm-profdata >/dev/null || {
        echo "llvm-profdata is missing (package llvm, or rustup component llvm-tools)" >&2
        exit 1
    }
    shopt -s nullglob
    records=("$profile"/*.profraw)
    if ((${#records[@]})); then
        llvm-profdata merge -o "$profile/merged.new" "${records[@]}"
        mv "$profile/merged.new" "$profile/merged.profdata"
    fi
    if [[ ! -e "$profile/merged.profdata" ]]; then
        echo "No records yet: run '$0 train' first" >&2
        exit 1
    fi
    build guided "-Cprofile-use=$profile/merged.profdata"
    mkdir -p target/release
    # A new file: the old one may be running.
    cp target/guided/release/xenia-rust target/release/xenia-rust.new
    mv target/release/xenia-rust.new target/release/xenia-rust
    ;;
*)
    sed -n '2,11s/^# \{0,1\}//p' "$0"
    exit 2
    ;;
esac
