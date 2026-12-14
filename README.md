# Xenia Dashboard

Cross-platform desktop dashboard for the Xenia ecosystem, implemented in Rust with Slint.

The visual target is the Xbox 360 dashboard generation from 2011–2012. This repository branch is developed independently from the emulator Core, HUD, and Content Manager.

## Requirements

- Rust 1.95 or newer (stable toolchain recommended).
- Linux development libraries for the selected Winit window-system backends.
- Windows build tools supported by the Rust MSVC toolchain when building with the MSVC target.

### Fedora Linux

Install the common X11, Wayland, OpenGL, font, and input development packages:

```bash
sudo dnf install gcc gcc-c++ pkgconf-pkg-config \
  libX11-devel libxcb-devel libxkbcommon-devel libxkbcommon-x11-devel \
  wayland-devel mesa-libEGL-devel mesa-libGL-devel \
  fontconfig-devel freetype-devel
```

### Ubuntu / Debian Linux

```bash
sudo apt update
sudo apt install build-essential pkg-config \
  libx11-dev libx11-xcb-dev libxcb1-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev wayland-protocols \
  libegl1-mesa-dev libgl1-mesa-dev libfontconfig1-dev libfreetype6-dev
```

## Build and run

```bash
cargo run
```

Start in fullscreen mode using Slint's Winit backend option:

```bash
SLINT_FULLSCREEN=1 cargo run
```

Set the log level with `RUST_LOG`, for example `RUST_LOG=debug cargo run`.

Release build:

```bash
cargo build --release
```

## Quality checks

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

## Rendering

The initial configuration uses Slint 1.19.x with its stable default Winit backend and FemtoVG renderer, while keeping the software renderer enabled as a compatibility fallback. The renderer can be selected at runtime using Slint's `SLINT_BACKEND` environment variable where the corresponding renderer is compiled in.

The FemtoVG WGPU renderer is not enabled in this foundation commit; it will be evaluated separately before becoming a required production path.

## UI shell preview

The current Slint shell contains the 2011–2012-inspired top navigation, reusable dashboard tabs and content tiles, local-profile placeholder, selection states, and controller-action legend. These are presentation/demo elements only; semantic keyboard/gamepad navigation is now being implemented in Stage 3; real library and service integration remain scheduled for later stages.

## Project roadmap

See [docs/DASHBOARD_ROADMAP.md](docs/DASHBOARD_ROADMAP.md) for the seven development stages and their acceptance criteria.

## Input

Stage 3 adds keyboard navigation (arrow keys, Enter/Space, Escape/Backspace, D for details, F for search) and an initial gamepad mapping through `gilrs`. Standard gamepad D-pad/left stick and South/East/West/North buttons are translated into semantic Dashboard commands. A controller status indicator is shown in the shell. Physical-device validation and configurable repeat/dead-zone settings are still pending.
