# 0001: How we read and draw DWG files

Status: decided, 5 Dec 2026. Evidence comes from benchmarks on 13 real office drawings (private; never committed). They are called D01–D13 here; the mapping to projects stays on the office machine.
Benchmark code: throwaway crate in the session scratchpad (`dwg_bench`); results copied below.

## Decision

| Part | Choice | Why |
|---|---|---|
| DWG reader | **acadrust 0.6.9**, read with `without_roundtrip_data()` + `with_deferred_solid_reference_point()` | Opened 13/13. Model-space entity counts match cadkit exactly. 2–4× faster than cadkit. Lean options save 230–260 MB on big files. |
| Cross-check reader | **cadkit 0.5** (tests only) | Independent implementation; any count disagreement flags a reader bug. |
| Display list | **acadrust `render::compile` → `Scene`** | Already resolves layer colours, linetypes, block inserts, hatch patterns and SHX text (falls back to its own stroke font). Every primitive keeps its source handle + insert path, which gives provenance for free. |
| Rasteriser | **tiny-skia 0.12**, 256 px tiles rendered in parallel (rayon) | Image quality matches vello_cpu 0.4 exactly. tiny-skia is equal or faster in every configuration we tried and far more mature (83M downloads, stable API). |
| Overview speed | **Sub-pixel items are written as single pixels** (no rasteriser call) | Cuts a full redraw of 1–1.7M objects from 640–1160 ms to 28–79 ms. |
| Spatial index | **geo-index 0.4** (packed Hilbert R-tree) | Same hits as rstar on every query. Fastest viewport queries (2.5–6× faster than rstar) and 2–3.5× faster build. Its index can be saved and reloaded without rebuilding, which suits the reopen cache. |
| GPU path | Not used | GPUI cannot host a wgpu surface; offscreen GPU + readback would double the copies. The CPU tiles are already fast enough and work on any PC. |

## Results (1920×1080 frame, 16-core laptop; full redraw, no tile cache)

| Drawing | Size | Read (lean) | Compile | Strokes | Fills (tris) | Redraw all (tiles + pixel LOD) | Zoomed redraw |
|---|---|---|---|---|---|---|---|
| D01 (take-off, large) | 44 MB | 0.92 s | 2.26 s | 1,051,310 | 20,212 (820k) | 77 ms | 59–73 ms* |
| D13 (architectural, large) | 42 MB | 0.80 s | 2.38 s | 1,716,039 | 1,933 (28k) | 28 ms | 5–12 ms |
| D07 (villa, architectural) | — | 0.19 s | 1.36 s | 705,475 | 9,976 (585k) | 43 ms | 12–13 ms |
| D02 (architectural sheet) | — | 0.03 s | 0.16 s | 550,018 | 171 (4k) | 13 ms | 2–4 ms |
| D11 (small) | — | 0.02 s | 0.05 s | 38,233 | 934 (5k) | 11 ms | 4–5 ms |

*D01 holds 91% of its objects in a cluster drawn ~1000× smaller than the rest, so every zoom level still shows almost everything.

tiny-skia vs vello_cpu (same scene, same frame): single-thread full frame 747 vs 936 ms (D01), 394 vs 440 ms (D02). Tiles + LOD: 77 vs 79 ms, 13 vs 15 ms.

## Memory (peak RSS while loading)

| Drawing | acadrust document | + Scene | Peak |
|---|---|---|---|
| D01 (lean) | 1,306 MB | 1,642 MB | 2,244 MB |
| D13 (lean) | 1,441 MB | 1,863 MB | 2,449 MB |
| D07 (lean) | 223 MB | 540 MB | 890 MB |

Plan: extract what we need, drop the acadrust document, then convert the Scene to a compact model and drop it. Steady state should be a few hundred MB.

**Measured in the app (6 Dec 2026, Linux, RSS after opening):** with the default allocator D01 stayed at 2,064 MB although its model is about 560 MB: `malloc_trim` after loading dropped a probe from 1,992 to 620 MB, so the rest was freed memory the allocator kept. Fixes: shrink the model's buffers when loading ends (D01 points: 256 MB allocated for 146 MB used), use **mimalloc** as the global allocator, and call `mi_collect(true)` on the loading thread before it ends (its heap owns the freed memory; mimalloc alone, without the collect, still held 2,033 MB). Result:

| App state | RSS |
|---|---|
| Empty window | 140 MB |
| D11 (small) open | 312 MB |
| D07 open | 567 MB |
| D13 open | 620 MB |
| D01 open | 884 MB (was 2,064) |

Loading still peaks at about 2.4 GB on D01 and D13, because the acadrust document and the compiled Scene coexist. Next: profile the ~170 MB the app adds even for small drawings, and load in a child process (see the rkyv cache plan), which also keeps a crashing file from taking the app down.

## Known gaps found by the benchmark

- **Open time** for the two 42–44 MB files is ~3.5 s (compile is single-threaded). Fixes: rkyv cache for re-open; parallel compile (upstream contribution to acadrust).
- **Zoom extents is useless on some files** (stray objects or mixed scales). The viewer needs a "zoom to main content" that finds clusters, plus a list of clusters (sheets, plans) to jump between.
- **Hatch fallbacks:** 3–884 hatches per file are drawn as stand-ins (e.g. 884 in D05). Check which hatch kinds fail; fix upstream or in our importer.
- **Fonts:** ~~all text in these drawings is SHX~~ — wrong, most text is TrueType; see ADR-0003. Without the office's SHX files, acadrust draws its own stroke font, so Arabic SHX text shows as keyboard-mapped Latin. acadrust also can't read or draw real SHX files correctly; ADR-0003 covers how we find and draw them. acadrust doesn't draw TrueType text at all; ADR-0004 covers that.
- **Missing references:** unresolved xrefs and images that point to other people's folders are skipped and should be listed to the user.

## Spatial index benchmark (build once / 200 viewport queries, 1/32 of extents each)

| Drawing | Items | rstar 0.14 | static_aabb2d_index 2.1 | geo-index 0.4 |
|---|---|---|---|---|
| D13 | 1,717,972 | 461 ms / 58.6 ms | 114 ms / 20.6 ms | 198 ms / 13.2 ms |
| D01 | 1,071,522 | 293 ms / 3,306 ms | 28 ms / 1,556 ms | 84 ms / 524 ms |
| D07 | 715,451 | 207 ms / 53.9 ms | 35 ms / 11.6 ms | 62 ms / 9.3 ms |
| D02 | 550,189 | 177 ms / 9.9 ms | 30 ms / 2.2 ms | 46 ms / 1.8 ms |

All three returned identical hit counts. Queries happen per tile per frame; builds happen once per open. So query speed decides, and geo-index wins.
