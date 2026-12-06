# Etqan Toolkit

A desktop toolkit for engineering consultants, built with Rust and [GPUI](https://gpui.rs) / [gpui-kit](https://github.com/longbridge/gpui-kit).

The first tool is a fast DWG viewer, which then grows into room detection and quantity take-off (bills of quantities). Every quantity links back to the plan geometry it came from. Automation suggests and the engineer confirms.

Status: early. The DWG engine (reading, drawing, spatial index) works and is tested on real office drawings. The desktop app is being built now.

## Layout

| Path | What it is |
|---|---|
| `crates/drawing` | Opens a DWG into a compact model: layers, geometry, the saved view, islands of content, and a report of what could not be shown |
| `crates/viewport` | Draws the model into 256 px tiles (tiny-skia), with a camera and level of detail |
| `crates/cli` | `etk info` and `etk render`, for trying the engine on a drawing |
| `crates/app` | The desktop app |
| `docs/DESIGN.md` | The binding design spec for the interface |
| `docs/decisions/` | Technical decisions and the benchmarks behind them |

## Build

```sh
cargo build --release
cargo test
./target/release/etk info drawing.dwg
./target/release/etk render drawing.dwg out.png --view content
```

The sample-drawing tests run only when `ETK_SAMPLES` points at a folder of `.dwg` files. Drawings are never committed.

## Licences of key dependencies

[acadrust](https://crates.io/crates/acadrust) (MPL-2.0) reads DWG files; gpui-kit and GPUI are Apache-2.0.
