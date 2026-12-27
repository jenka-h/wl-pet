# wl-pet

A lightweight, zero-IPC, native Wayland (`wlr-layer-shell`, `Layer::Top`) Shimeji runner designed to work cleanly on **Hyprland** (plus Sway, Niri, River, and other wlroots-based compositors).

## Why `wl-pet`?

- **No `wl_subsurface` edge squishing:** Renders all mascots onto a single transparent `Layer::Top` canvas instead of per-mascot subsurfaces, avoiding compositor subsurface clipping glitches (e.g. `Hyprland#10515`).
- **Sits cleanly between windows and shell UI:** Appears in front of workspace windows and automatically behind `Overlay` panels/docks and fullscreen apps.
- **Direct Shimeji-EE pack support:** Reads standard `img/` or `img/<coat>/` PNG packs directly with zero conversion step.
- **Tiny footprint:** Pure software dirty-rect blitting into `wl_shm` — zero GPU context, zero JVM, zero XWayland.

## Security Model

- **`#![forbid(unsafe_code)]`** in the entire application crate.
- **Zero IPC & zero window spying:** Never connects to Hyprland IPC (`$HYPRLAND_INSTANCE_SIGNATURE`) or inspects window titles/apps.
- **Zero network & zero subprocesses:** No HTTP/socket crates, no `std::process::Command`, no script/JS evaluation.
- **Bounded PNG loading:** Rejects files larger than 4 MiB, images larger than 512×512 px, more than 256 unique sprites per coat, and symlinks escaping the canonicalized pack root.
- **Fail-safe input masking:** Uses `wl_surface.set_input_region` restricted to each mascot's bounding box; temporarily expands while dragging and unconditionally shrinks back on release, cancel, or `wl_pointer::Leave`.

## Build

```bash
cargo build --release
```

Binary output: `target/release/wl-pet`.

## Usage

```bash
# List coat variants inside a Shimeji-EE pack
wl-pet --pack "/path/to/Shiba Inu Shimeji" --list-coats

# Spawn a pet
wl-pet --pack "/path/to/Shiba Inu Shimeji" --coat Black --scale 1.0 --count 1 --fps 30
```

### Controls

- **Left-click:** Pet (or spin when airborne)
- **Left-drag & release:** Pick up, swing, and throw with inertia
- **Right-click:** Cycle coat variant (or spin if only one coat)
- **Middle-click:** Toggle sit / stand

## License

MIT — see [LICENSE](LICENSE).
