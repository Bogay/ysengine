# Study: build shader pipelines off the main thread (2026-12-25, bogay-omarchy: i5-7500, GTX 1060, Vulkan, NVIDIA driver)

Prototype: ysengine branch claude/pipelines-background (one commit on 117e159e), `crates/gay-render/src/gpu/pipes.rs`. Same binary for all modes, picked with GAY_PIPES:
- off: today's code. Each change of the shader table rebuilds every shader of every open game; each shader gets up to 4 pipelines (2D alpha/add, 3D alpha/add), used or not, all on the main thread.
- reuse: still all of them on the main thread, but a pipeline whose WGSL, layout, blend, cull and format are unchanged is kept.
- lazy: reuse, and only pipelines a frame draws with, on the main thread.
- thread: lazy, on one background thread. A draw whose pipeline is not ready is skipped; a post pass lets the picture through unchanged.
- all: everything, on the background thread.
All modes but off also skip re-checking unchanged shaders (compile_shaders).

Long frames (ms, over 60 ms), from the compositor's log. Two runs of each unless noted.
| | off | reuse | lazy | thread |
|---|---|---|---|---|
| Wordhenge booth opens, empty cache | 1234, 1235 | 1125, 1131 | 290, 295 | none over 60; 76 |
| same, driver cache filled | 176, 189 | 79, 78 | 88, none | none |
| Nightglow booth opens, empty | 293+1076, 298+1081 | 170+949, 170+947 | none (its first screen uses none of its shaders) | none |
| street first frame, empty | 3.30 s | 3.3 s | 0.87 s | 0.35 s |
| walk down the whole street, empty: long frames after the opening | 17, 16 (sum 6.0 s) | 10 (1 run) | 3, longest 296 (1 run) | 1, 3 (longest 109) |
| same, filled | 17, 16 (sum about 2.75 s) | 4 (1 run) | 2 (1 run) | 1, 1 (longest 115) |
| Eaveline first launch, empty | 14.74, 14.85 s | - | 1.59 s (1 run) | 0.58, 0.59 s |
| Eaveline, filled | 0.69, 0.69 s | - | 0.42 s (1 run) | 0.39, 0.39 s |

Reading the table:
- The first-frame rows for thread show an incomplete picture. Eaveline's last pipeline lands at 1.7 s there, against a complete first picture at 1.6 s with lazy; the street at 1.15 s against 0.87 s. At launch the gain comes from building only what is drawn (6 of Eaveline's 43 shaders), not from the thread.
- Nightglow's rows say nothing about its shaders in lazy and thread: its first screen uses none, so they are built later, in play, which this run does not reach.
- compile_shaders (checking the WGSL) still runs on the main thread: 192 ms for Eaveline, about 20 ms when a booth opens.

Gaps of 60 to 130 ms with no pipeline work near them turn up at random in every mode.

While the thread compiles, frames keep a median of 16.5 ms (thread, 1.4 s window around the opening), so the NVIDIA driver does not block rendering. wgpu-core and wgpu-hal hold no lock during vkCreateGraphicsPipelines; the GL backend holds its context lock, so there it would block. 3 threads: no clear gain over 1. "all" builds about 50 more pipelines for nothing (59 vs 8 log lines) with a few more gaps of 70 to 100 ms.

Seen on pictures: at the first opening of the street there is about 0.8 s of sky and signs without the booths' models, then 0.2 s without the watercolour; a booth's screen is black for about 0.3 s. After editing a shader, twice 0.35 s apart: unstyled picture 0.2 s, then the right version each time.

Not covered: other GPUs and drivers (AMD, Intel, Metal, DX12), the browser (wgpu calls the synchronous WebGPU createRenderPipeline there; no threads), HDR switch, whether the pictures are identical to before by comparison, memory of kept pipelines (never evicted in the prototype), tests.
Known gaps in the prototype: feedback canvases lose what is drawn while a shader is pending; a failed build is asked for again each frame.

Bevy: same design (background task pool, draws skipped until ready, wgpu PipelineCache only in memory), off on macOS and wasm.
A wgpu PipelineCache saved to disk was not tried: with the driver's own cache filled a pipeline takes about 2 ms.

## Recommendation (after a review by a second Claude)
1. PR 1, all platforms: keep what did not change (pipelines and checked WGSL). No picture changes. It takes away most of today's stalls once the driver's cache is filled, little on a first run.
2. PR 2, native Vulkan (DX12 when somebody can test it): build on one background thread, what a frame draws with first, the rest after it, so that a first use in play finds its pipeline ready.
   - The first picture of a game waits for its pipelines; a hosted game keeps its booth card or last picture; an edited shader keeps the old version until the new one is there. Otherwise the draw is skipped.
   - `shot`, `movie`, tests and also pictures taken of a live window (remote control, effects: app/remote.rs, effects.rs) build at once.
   - A failed build is remembered and drawn with the built-in shader, not asked for again.
   - Canvases that skipped a draw are painted again, only those; feedback canvases wait.
   - Pipelines of closed games and old edits are dropped after a while.
   - The WGSL check moves to the thread too, where the caller does not need its answer at once.
   - GL (Linux without Vulkan), macOS and the browser stay on the main thread and keep building everything up front, as three.rs `prepare_3d` does on purpose. For the browser, measure first whether building only what is drawn is better there.
