# OChart renderer: contracts, display lists, CPU reference and Direct3D 11 backend

Status: M1 foundation implemented in issue #16 (workstream: `ochart-gfx`, `ochart-render`,
`ochart-gfx-d3d11`). This document is the public reference for the 2D pipeline the chart engine,
UI toolkit and app build on.

## 1. Pipeline at a glance

```text
ochart-engine / ochart-ui / app
        |  fills DisplayList (physical pixels)
        v
ochart-render::Renderer::build_frame(&DisplayList, w, h, clear, &mut TextRasterizer)
        |  tessellates shapes, lays out + rasterizes text, applies clip stack
        v
ochart_gfx::DrawFrame { width, height, clear, textures, batches }
        |                                  |
        | GPU path                         | CPU reference path
        v                                  v
ochart-gfx-d3d11::D3d11Backend      ochart-render::rasterize -> RgbaImage -> encode_png
(Direct3D 11, flip-discard swap chain)  (goldens, snapshots, any CI runner)
```

| Crate | Dependencies | Role |
|---|---|---|
| `ochart-gfx` | none | Pure GPU contracts and frame data. `#![forbid(unsafe_code)]`. |
| `ochart-render` | `ochart-gfx` | Display-list vocabulary, tessellation, text vocabulary + layout, interpreter with text cache, CPU reference rasterizer, PNG encoder. `#![forbid(unsafe_code)]`. No OS or GPU calls. |
| `ochart-gfx-d3d11` | `ochart-gfx`, `windows` 0.101.0 | Direct3D 11 + DXGI backend. Only place with D3D11/DXGI calls behind the HAL. Also retains the M0 spike `Renderer` API for `ochart spike-a`. |

## 2. Conventions

- **Coordinates:** physical pixels, origin at the top-left, `x` right, `y` down. There is no
  implicit DPI scaling in the renderer; callers multiply DIP values by the monitor scale.
- **Colors:** `ochart-render::Color` is 8-bit straight-alpha RGBA; `ochart-gfx` uses
  straight-alpha `[f32; 4]` in `0.0..=1.0`.
- **Textures:** single-channel coverage masks (`R8_UNORM` on the GPU). Coverage multiplies the
  vertex color's alpha; vertex RGB tints the mask. Untextured batches behave as opaque coverage
  baked into the vertex color. The GPU binds a 1x1 white alpha texture for solid batches.
- **Blending:** source-over compositing. The D3D11 backend uses independent blending: color
  `SRC_ALPHA / INV_SRC_ALPHA`, alpha `ONE / INV_SRC_ALPHA`, which equals straight-alpha
  source-over exactly while the destination is opaque (the swap chain is cleared with an opaque
  color every frame, so its alpha is 1). The CPU rasterizer stores straight alpha and divides RGB
  by the output alpha when compositing over a destination with alpha < 1, whereas the D3D blend
  leaves premultiplied-style RGB there; CPU and GPU therefore agree on opaque targets and can
  diverge on translucent destinations. Use an opaque clear for GPU readback/golden comparisons.
  GPU UNORM conversion can also differ from the CPU rounding by up to one least-significant bit
  for values exactly on a half step (verified with the GPU readback smoke test).
- **Degenerate input:** non-finite numbers, non-positive sizes/widths, empty clips and malformed
  textures never panic. The interpreter drops or skips them; `DrawFrame::validate` reports them
  for backend callers; the CPU rasterizer tolerates them.
- **No unsafe code** in `ochart-gfx` or `ochart-render`. `ochart-gfx-d3d11` keeps all `unsafe`
  FFI blocks behind documented `// SAFETY:` comments for the boundary scan.

## 3. `ochart-gfx` contracts

```rust
pub type TextureId = u32;

#[repr(C)]
pub struct Vertex { pub x: f32, pub y: f32, pub u: f32, pub v: f32, pub color: [f32; 4] } // 32 bytes

pub struct Scissor { pub x: i32, pub y: i32, pub width: i32, pub height: i32 }
pub struct Batch { pub texture: Option<TextureId>, pub scissor: Option<Scissor>, pub vertices: Vec<Vertex> }
pub struct TextureUpload { pub id: TextureId, pub width: u32, pub height: u32, pub alpha: Vec<u8> }
pub struct DrawFrame { pub width: u32, pub height: u32, pub clear: [f32; 4], pub textures: Vec<TextureUpload>, pub batches: Vec<Batch> }

pub enum GfxErrorKind { DeviceLost, Unsupported, Other }
pub struct GfxError { /* kind, message */ } // new(kind, msg), kind(), message(), is_device_lost(), Display, Error

pub trait GfxBackend {
    fn resize(&mut self, width: u32, height: u32) -> Result<(), GfxError>;
    fn render(&mut self, frame: &DrawFrame) -> Result<(), GfxError>;
    fn present(&mut self) -> Result<(), GfxError>;
}
```

- `Batch::vertices` is a triangle list; consecutive batches with the same texture/scissor state
  merge automatically. `texture: None` draws solid colors; `scissor: None` draws unclipped.
- `TextureUpload::validate` and `DrawFrame::validate` enforce: non-zero frame dimensions,
  finite clear color, unique texture ids with non-zero dimensions and `alpha.len() == width * height`,
  triangle-multiple vertex counts, finite vertex fields and that every referenced texture id is
  listed in `DrawFrame::textures`. Both backends hand frames to validation; the CPU rasterizer
  `rasterize` also validates nothing but skips malformed pieces defensively.
- `DrawFrame::texture(id)` looks up an upload. `Scissor` provides `new`, `is_empty`, `right`,
  `bottom` with saturating arithmetic.
- `GfxError::DeviceLost` means the backend must be dropped and rebuilt; see
  `D3d11Backend::recover`.

## 4. `ochart-render`

### 4.1 Modules and public API

| Module | Contents |
|---|---|
| `color` | `Color` with `rgb`, `rgba`, `WHITE`, `BLACK`, `TRANSPARENT`, `to_f32`, `with_alpha`, `lerp` (clamped, non-finite `t` -> 0). |
| `geometry` | `Point { x, y }`, `Rect { x, y, w, h }` with `new`, `right`, `bottom`, `is_empty`, `is_finite_non_empty`, `contains(x, y)` (half-open), `inset(amount)` (clamps at zero), `intersect(&other) -> Option<Rect>` (positive area only, rejects non-finite input). |
| `display_list` | `DisplayItem`, `DisplayList`, `Border { width, color }`, `Stroke { width, color }`. |
| `text` | `TextStyle`, `TextAlign`, `TextMetrics`, `RasterizedText`, `TextError`, `TextRasterizer`, `LayoutLine`, `TextLayout`, `layout_text`, `layout_text_ellipsized`. |
| `interpreter` (re-exported) | `Renderer`, `DEFAULT_TEXT_CACHE_CAPACITY` (2048). |
| `raster` (re-exported) | `RgbaImage`, `rasterize`. |
| `png` (re-exported) | `encode_png(width, height, rgba) -> Vec<u8>`. |
| `tessellate` (private) | Pure triangle emission shared by the interpreter. |

### 4.2 Display list

`DisplayList { pub items: Vec<DisplayItem> }` derives `Clone, Debug, PartialEq, Default` and offers
`clear`, `push`, `rect`, `fill_rect`, `rounded_rect`, `line`, `polyline`, `polygon`, `text`,
`text_with`, `push_clip`, `pop_clip` in addition to `len`/`is_empty`.

Chart appearance effects added in issue #58 use only these existing primitives: the gradient
plot background is emitted as 32 tiling horizontal `Rect` fills (interpolated top-to-bottom),
the watermark and candle-close countdown are `Text` items, split candle colours change the
`fill`/`border` of existing `Rect` items and hidden scales simply shrink/omit rects and lines.
No new `DisplayItem` variant, shader or renderer capability is required.

| Item | Rendering semantics |
|---|---|
| `Rect { rect, radius, fill, border }` | `radius` is clamped to half the smaller side; values `<= 0` or non-finite give sharp corners. Fill is drawn first, then `border` as an inset border inside `rect` bounds (border width clamped to half the smaller side; a thick border fills the whole shape). Invalid rectangles are skipped. |
| `Line { from, to, color, width }` | Butt-capped quad of the requested width. Zero-length, non-finite or non-positive-width lines are skipped. |
| `Polyline { points, color, width, closed }` | One butt-jointed quad per consecutive segment; `closed` adds the closing segment for three or more points (a two-point closed polyline draws one segment, not two). |
| `Polygon { points, fill, stroke }` | Fill via ear-clipping triangulation (simple polygons, either winding; consecutive duplicates and a repeated closing point are removed). When no ear can be clipped (self-intersecting/degenerate remainder) the remaining vertices are fanned deterministically. `stroke` is drawn as a closed polyline over the fill. Fewer than three points, non-finite points or zero area skip the fill. |
| `Text { x, y, max_width, text, style, color, align, wrap, ellipsis }` | `(x, y)` is the top-left anchor of the text block. Laid out with `layout_text`/`layout_text_ellipsized`, each non-empty line rasterized through the supplied `TextRasterizer` and drawn as an alpha-mask textured quad tinted by `color`. Non-finite anchors skip the item; a non-finite `max_width` is treated as unconstrained. |
| `PushClip { rect }` | Intersects `rect` with the active clip and the viewport and pushes the result (an empty intersection stays empty until popped). |
| `PopClip` | Pops the top clip; unmatched pops are ignored and surplus pushes simply expire at frame end. |

Clip rectangles become integer batch scissors: `left = floor(x)`, `top = floor(y)`,
`right = ceil(right)`, `bottom = ceil(bottom)`, clamped to the viewport. Items under a clip that
intersects to empty emit no geometry and text under such a clip is not even rasterized. Outside any
clip the batch scissor is `None`.

### 4.3 Text vocabulary and layout

`ochart-text` is implemented in parallel in its own worktree; to avoid a cross-workstream
dependency this crate owns the small text vocabulary the interpreter needs:

```rust
pub struct TextStyle { pub family: String, pub size_px: f32, pub weight: u16, pub italic: bool }
pub enum TextAlign { Left, Center, Right }
pub struct TextMetrics { pub width: f32, pub height: f32, pub ascent: f32, pub descent: f32, pub line_height: f32 }
pub struct RasterizedText { pub width: u32, pub height: u32, pub offset_x: i32, pub offset_y: i32, pub baseline_y: f32, pub alpha: Vec<u8> }
pub struct TextError { /* message */ }
pub trait TextRasterizer {
    fn measure_line(&mut self, text: &str, style: &TextStyle) -> TextMetrics;
    fn rasterize_line(&mut self, text: &str, style: &TextStyle) -> Result<RasterizedText, TextError>;
}
```

`TextStyle` equality and hashing use the IEEE-754 bit pattern of `size_px`; `Default` is
`"Segoe UI"`, 13 px, weight 400, upright. A `RasterizedText` is valid when `width > 0`,
`height > 0` and `alpha.len() == width * height` (`is_valid()`). Each bitmap's top-left corner is
placed at `(anchor_x + line.x + offset_x, anchor_y + line.y + offset_y)`; `baseline_y` is measured
from the bitmap's top edge (the interpreter positions the quad from `offset_x`/`offset_y`).

Layout rules (`layout_text(rasterizer, text, style, max_width, wrap, align)` and
`layout_text_ellipsized(rasterizer, text, style, max_width, wrap, align)`):

- Explicit `\n` starts a new line; a trailing `\r` before `\n` is stripped.
- `line_height` is `TextMetrics::line_height`, falling back to glyph `height`, then to
  `1.2 * style.size_px`, then to `1.0` when the rasterizer reports non-positive metrics. Every
  `LayoutLine` has that height and `y = index * line_height`; block height is
  `lines.len() * line_height`.
- Wrapping (`wrap == true` and a finite positive `max_width`) greedily fits whitespace-separated
  words. The whitespace run at a wrap point is dropped, trailing line whitespace is trimmed, and a
  single word wider than the box breaks at character boundaries. Leading whitespace of a paragraph
  is kept when it fits.
- The layout box width is the finite `max_width` (clamped at zero) or otherwise the widest line.
  `Left` places lines at `x = 0`, `Center` at `(box - width) / 2`, `Right` at `box - width`;
  lines wider than the box align to the left instead of overflowing left.
- Ellipsis applies to any line wider than `max_width`: it keeps the longest character prefix for
  which `prefix + "\u{2026}"` fits, using the ellipsis glyph U+2026 HORIZONTAL ELLIPSIS
  (`"…"`); when even that glyph does not fit the line becomes empty. A finite non-positive
  `max_width` yields empty lines and a zero-width box; a non-finite `max_width` behaves like
  `layout_text` with `None` (unconstrained, no ellipsis), matching the interpreter's treatment of
  non-finite widths. Because wrapping already fits lines, `wrap = true` normally needs no
  ellipsis (only a single glyph wider than a very narrow box is trimmed).

**Bridging to `ochart-text` when it lands:** implement
`ochart_render::TextRasterizer` for (or adapt) `ochart_text::TextRasterizer`: map `TextStyle`
field-for-field and `RasterizedText`/`TextMetrics` field-for-field, and convert `TextError`
messages. UI/app code can replace `ochart_render::text::layout_text` with `ochart_text::layout_text`
through a thin layout adapter, or rely on this crate's layout until `ochart-text` is merged. Call
`Renderer::clear_text_cache()` whenever the rasterizer (font set, DPI, theme DPI) changes so cached
bitmaps are re-rasterized.

### 4.4 Interpreter and text cache

`Renderer::new()` creates a renderer with a FIFO text block cache of 2048 entries;
`Renderer::with_text_cache_capacity(n)` customizes it (clamped to at least 1);
`Renderer::cached_text_blocks()` reports occupancy; `Renderer::clear_text_cache()` drops every
cached block. `build_frame(list, width, height, clear, &mut text_rasterizer)` returns a
`DrawFrame`:

- Zero width or height returns an empty frame (no batches, no textures).
- **Batching:** consecutive vertices with the same `(texture, scissor)` state merge into one
  `Batch`; a state change flushes the open batch, preserving painter's order.
- **Tessellation:** rect fill (2 triangles or a rounded fan, see below), borders, line quads,
  polyline quads and polygon fills all emit solid vertices (`u = v = 0`, color = item color).
- **Rounded corners:** quarter-circle arcs use
  `segments = clamp(ceil(0.75 * radius), 2, 24)` steps per corner. Fill is a triangle fan around
  the rectangle center over the clockwise perimeter (four arcs). A rounded border with inner radius
  `radius - width > 0` is a ring of quads between the outer perimeter and the perimeter of the
  inset rectangle (`x + width`, `y + width`, `w - 2*width`, `h - 2*width`) with the inner radius;
  when the inner radius is `<= 0` the border fills the rounded shape.
- **Text caching:** blocks are keyed by `(text, style, max_width bits, align, wrap, ellipsis)`
  (with `-0.0` normalized to `0.0`). A cache hit skips layout and rasterization and reuses the
  same texture id. Each non-empty line gets its own deterministic, monotonically increasing
  `TextureId` (starting at 1); ids are never reused while their block is live and stay retired
  after eviction or cache clear. Eviction is FIFO when inserting beyond the capacity. If any line's
  `rasterize_line` fails or returns an invalid bitmap, the whole block is not cached and emits no
  geometry (so transient failures retry on the next frame; partially built ids stay retired).
- **Texture uploads:** every texture referenced by this frame's batches is listed once in
  `DrawFrame::textures` (even on cache hits) so a backend that lost its textures on device recovery
  can rebuild them from the next frame. A backend may cache by id and skip redundant uploads when
  content is unchanged (the D3D11 backend does).
- Empty text still creates a cache entry with no lines; text clipped away completely is not
  rasterized or cached.
- An exhaustively allocated texture id space (`u32::MAX` ids) retires the cache and restarts at 1;
  the D3D11 content hash prevents stale-content collisions.

### 4.5 CPU reference rasterizer

`rasterize(frame: &DrawFrame, width: u32, height: u32) -> RgbaImage`:

- Output is `width` x `height` straight-alpha RGBA8, initialized with `frame.clear` converted
  with round-to-nearest (`c.clamp(0, 1) * 255`, non-finite -> 0). Frame coordinates stay in frame
  space; if output dimensions differ from `frame` dimensions, everything outside the output is
  clipped. Oversized dimensions return an empty `0 x 0` image instead of allocating or panicking.
- Batches and triangles are drawn in order. Each batch's `scissor` is intersected with the output
  bounds using 64-bit arithmetic (negative origins clip correctly, extreme values saturate).
  Empty, out-of-bounds or negative-size scissors draw nothing. Trailing vertices that do not form a
  complete triangle are ignored; non-finite triangles are skipped.
- Triangles are rasterized with f64 edge functions at pixel centers `(x + 0.5, y + 0.5)` using
  the **top-left fill rule**, so shared edges between adjacent triangles are shaded exactly once
  (no double blending on seams). Winding is normalized by swapping vertices when the signed area is
  negative. Colors and texture coordinates are interpolated affinely with barycentric weights.
- **Texture sampling:** bilinear filtering with clamp-to-edge addressing, mapping UV `0..1` to
  texel centers (`u * width - 0.5`); a pixel-aligned glyph quad therefore samples exact texels.
  Missing textures, zero-sized textures and textures whose `alpha.len()` does not match
  `width * height` behave as opaque coverage (matching the GPU's white fallback texture). Duplicate
  texture ids use the last upload.
- **Blending:** source alpha is `interpolated_vertex_alpha * coverage` clamped to `0..1`; RGB is
  vertex RGB (clamped) tinted only by alpha. Compositing uses the straight-alpha source-over formula
  `out_a = sa + da * (1 - sa)`, `out_rgb = (src_rgb * sa + dst_rgb * da * (1 - sa)) / out_a`.
  On an opaque destination (`da = 1`) this reduces to the D3D11 blend result; with `da < 1` the
  CPU output is true straight alpha while the D3D blend keeps premultiplied-style RGB (section 2).
- `RgbaImage` exposes `width`, `height`, `pixels`, `pixel(x, y) -> Option<[u8; 4]>` (bounds and
  length checked), `encode_png()` and `save_png(path)`.

### 4.6 PNG encoder

`encode_png(width, height, rgba) -> Vec<u8>` is a std-only encoder for 8-bit RGBA (color type 6):

- PNG signature; `IHDR` (bit depth 8, color type 6, deflate, adaptive filtering, no interlace);
  `IDAT` with zlib header `0x78 0x01`, stored deflate blocks of at most 65,535 bytes, and an
  Adler-32 checksum; `IEND`. Every chunk carries a CRC-32 (IEEE, 0xEDB88320) over type + data.
- Filter type 0 (None) per scanline. Output is deterministic for equal input.
- Missing pixel bytes are encoded as zero, extra bytes are ignored. Zero width/height or
  overflowing sizes return an empty vector. Compression ratio is 1:1 by design: stored blocks keep
  the encoder tiny and the committed goldens decodable by a small test helper.

### 4.7 CPU goldens

Committed scenes live under `crates/ochart-render/tests/goldens/` and are produced by
`tests/goldens.rs` with a deterministic 3x5 bitmap rasterizer scaled 2x (test-only helper in
`tests/common/mod.rs`). Each test renders the scene through a fresh `Renderer`, asserts the
frame validates, rasterizes it with `rasterize`, encodes PNG, checks chunk CRCs/Adler-32 by
decoding the golden with an independent stored-deflate decoder, compares every pixel (reporting the
first differing coordinate) and finally compares the encoded PNG bytes for encoder determinism.

| Golden | Size | Scene |
|---|---|---|
| `rects.png` | 160x120 | Title text, sharp fill, two rounded fills, rounded fill + border, sharp fill + border, outline-only rect, translucent overlapping rects. |
| `vectors.png` | 160x120 | Lines of three widths, open and closed polylines, convex triangle with stroke, concave six-point polygon with translucent fill and stroke. |
| `text.png` | 200x140 | Left/center/right aligned runs in explicit boxes, ellipsized label, wrapped paragraph (word wrap + trimmed spaces), explicit multi-line text. |
| `clips.png` | 160x120 | Two clip rectangles, nested clip intersection, clipped text, popped clip restoring drawing, unclipped outlines around clipped regions. |
| `blending.png` | 160x120 | Translucent solid rects, translucent rounded rect with translucent border, translucent polygon + stroke, translucent line, text over a mid-gray clear. |

To regenerate goldens intentionally after a reviewed rendering change:

```powershell
$env:OCHART_BLESS_GOLDENS = "1"
cargo test -p ochart-render --test goldens --locked
Remove-Item Env:OCHART_BLESS_GOLDENS
```

Open and inspect every changed PNG before committing; the default test run never rewrites goldens
and fails with the first mismatching pixel when rendered output differs.

## 5. `ochart-gfx-d3d11`

**Name note:** the crate root still re-exports the spike renderer's `GfxError`, `TextureUpload`,
`AxisTextures`, `FrameRequest`, `CandleInstance`, `PixelRect` and `Renderer` types (kept so
`apps/ochart`'s `spike-a` command continues to compile). `D3d11Backend` implements
`ochart_gfx::GfxBackend` and uses `ochart_gfx::GfxError`, `ochart_gfx::TextureUpload` and
`ochart_gfx::DrawFrame`; both error types expose `is_device_lost()`. `BackendInfo` is shared
by both renderers. Import the `ochart_gfx` types when calling `D3d11Backend` directly.

### 5.1 Shared device layer

`src/device.rs` centralizes what the retained M0 spike `Renderer` and the new `D3d11Backend` share:

- `create_device_and_swapchain`: hardware `D3D11CreateDeviceAndSwapChain` with feature levels
  11.1 then 11.0, `D3D11_CREATE_DEVICE_BGRA_SUPPORT`, and a two-buffer BGRA8
  `DXGI_SWAP_EFFECT_FLIP_DISCARD` swap chain sized to the window handle.
- `create_render_target`: render target view for back buffer 0.
- `is_device_lost_hresult`: true only for `DXGI_ERROR_DEVICE_REMOVED` and
  `DXGI_ERROR_DEVICE_RESET` (not e.g. `DXGI_ERROR_DEVICE_HUNG`).
- `device_removed_reason`, `query_adapter_name` (DXGI adapter description) and
  `feature_level_name`.
- `DeviceError` and the shared `SWAP_CHAIN_BUFFER_COUNT = 2`.

`Renderer` (spike A, `src/renderer.rs`, `src/candle.hlsl`) keeps its public API unchanged and now
uses the shared device helpers. Its six HLSL entry points still compile at runtime and are covered
by unit tests.

### 5.2 Generic 2D backend (`src/backend.rs`, `src/sprite.hlsl`)

```rust
let mut backend = D3d11Backend::new(hwnd, width, height, vsync)?;
backend.backend_info(); // &BackendInfo { adapter, feature_level, shader_bytes }
backend.size();         // (width, height)
backend.vsync();
backend.texture_count();
backend.resize(width, height)?;
backend.render(&frame)?; // validates frame, uploads textures, submits batches
backend.present()?;      // Present(0 or 1, 0)
let (w, h, rgba) = backend.read_back_buffer_rgba()?; // before present
let rebuilt = backend.recover()?; // consumes self, drops all DXGI objects, rebuilds
// also implements ochart_gfx::GfxBackend (resize / render / present)
```

- **Shaders:** `sprite.hlsl` has `SpriteVS` / `SpritePS` (SM 5.0) compiled at runtime from
  `d3dcompiler_47.dll` with `D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3 |
  D3DCOMPILE_WARNINGS_ARE_ERRORS`. `SpriteVS` converts pixel coordinates to clip space using a
  `float4 viewport` constant buffer (`width, height, 0, 0`) so no per-vertex projection matrix is
  needed. `SpritePS` samples `Texture2D<float>` `R8_UNORM` coverage and returns
  `float4(color.rgb, color.a * coverage)`. Shader bytecode totals 1780 bytes on the current
  compiler (reported by `backend_info().shader_bytes`).
- **Vertex layout:** `ochart_gfx::Vertex` (32 bytes): `POSITION` R32G32_FLOAT at offset 0,
  `TEXCOORD` R32G32_FLOAT at 8, `COLOR` R32G32B32A32_FLOAT at 16; triangle list topology.
- **State:** scissor-enabled, cull-none, solid-fill rasterizer; blend state with color
  `SRC_ALPHA / INV_SRC_ALPHA` and alpha `ONE / INV_SRC_ALPHA`, add operations, all channels
  written; linear min/mag/mip sampler with clamp addressing; full-viewport viewport.
- **Textures:** every upload becomes a `D3D11_USAGE_DEFAULT` `R8_UNORM` texture with an SRV.
  The backend hashes each upload's alpha (FNV-1a 64-bit) and keeps `(texture, view, width, height,
  hash)` per id: same id + dimensions + hash reuses it, same id + dimensions + new hash calls
  `UpdateSubresource`, anything else recreates it. Uploads not listed in the frame are evicted, so
  GPU memory follows the current frame's text. A 1x1 white `R8_UNORM` SRV is bound for solid
  batches or if an id is missing. Resource slot 0 is unbound before syncing and after drawing so
  textures are never updated while bound.
- **Vertex buffer:** one `D3D11_USAGE_DYNAMIC` vertex buffer starts at 64 KiB and grows by
  powers of two to the smallest capacity covering the batch (up to 4 GiB, otherwise an error).
  Each batch maps with `WRITE_DISCARD`, copies its vertices, unmaps, and draws `vertices.len()`
  vertices in one `Draw` call. `Unmap` is always paired, including error paths.
- **Scissors:** batch scissor rectangles are clamped to the viewport in 64-bit arithmetic and set
  before each draw; empty or fully outside rectangles skip the batch. Full-viewport scissor is set
  when no clip is active.
- **Frame rules:** `render` validates the frame via `DrawFrame::validate`, then requires
  `frame.width == self.width && frame.height == self.height` (error message says to call
  `resize` first). `resize(0, *) / resize(*, 0)` and same-size resizes are no-ops.
- **Device loss and recovery:** every failed Direct3D call is classified by
  `device::is_device_lost(code, removed_reason)`, which is true when the operation HRESULT is
  `DXGI_ERROR_DEVICE_REMOVED`, `DXGI_ERROR_DEVICE_RESET` or `DXGI_ERROR_DRIVER_INTERNAL_ERROR`,
  or when the D3D11 `GetDeviceRemovedReason()` value is not healthy (`S_OK`/0) and names removed,
  reset, hung or driver-internal error. Classified failures become `GfxErrorKind::DeviceLost` with
  the operation HRESULT and removed reason; all other failures become `GfxErrorKind::Other` with
  the HRESULT error text. This covers render-target creation in `new` and `resize`, pipeline and
  state creation, texture and vertex-buffer creation/maps, `ResizeBuffers`, the readback calls,
  and `Present` (raw HRESULT classified the same way; positive codes such as
  `DXGI_STATUS_OCCLUDED` are success). A `create_device_and_swapchain` failure in
  `D3d11Backend::new` happens before a device exists to query, so it is classified from the
  creation HRESULT alone: the same three codes become `DeviceLost`, everything else is `Other`.
  `resize` releases the render target before calling `ResizeBuffers` and recreates it; if it
  fails the render target stays `None` and the next `render` reports "render target is
  unavailable" until `recover` is called. `recover(self)` captures handle/size/vsync, drops the
  whole backend first (releasing the flip-model swap chain's exclusive hold on the window), then
  constructs a fresh device, swap chain, pipeline, states and white texture. It also works on a
  healthy device as a forced rebuild (the smoke test uses that path). Texture caches and the vertex
  buffer start empty and are re-uploaded from the next frame.
- **Readback helper:** `read_back_buffer_rgba` copies back buffer 0 into a
  `D3D11_USAGE_STAGING` / CPU-read texture and converts BGRA8 to RGBA8. Use it after `render`
  and before `present` (flip-discard presentation discards the back-buffer contents). It exists
  for GPU snapshot tests and manual verification.

### 5.3 GPU smoke and submission-timing test

`crates/ochart-gfx-d3d11/tests/gpu_smoke.rs` is ignored by default. It creates a hidden Win32
popup, builds a `D3d11Backend`, and exercises solid, textured and scissored batches, a texture
content update in place, resize (including a zero-size no-op), device-loss recovery via
`recover()`, and a 1280x720 submission benchmark (720 solid quads = 4320 vertices plus 120
textured quads = 720 vertices, two batches per frame, uncapped `Present(0)`).

At the initial 640x360 size the smoke scene is:

- opaque solid red quad `[0.9, 0.3, 0.25, 1.0]` at x 51.2..320, y 36..126 (no scissor);
- translucent solid blue quad `[0.2, 0.55, 0.9, 0.75]` at x 192..512, y 198..306 (no scissor);
- textured quad `[1.0, 0.8, 0.6, 1.0]` at x 352..472, y 72..192 using a 2x2 alpha mask
  `[0, 255, 255, 255]` (texel (0,0) transparent, column 1 opaque; any sample with `u >= 0.75` is
  fully opaque regardless of `v`);
- scissor on the textured batch `(0.6w, 0.25h, 70, 70)` = x 384..454, y 90..160, so the textured
  quad straddles all four scissor edges (32 px past the left, 18 px past the right, 18 px past the
  top, 32 px past the bottom).

The GPU readback assertions are:

| Probe | Location | Why it proves something | Expected (approx.) |
|---|---|---|---|
| clear | (2, 2) | clear color conversion | `[18, 23, 31, 255]` |
| solid | (76, 54) | opaque solid quad | `[229, 76, 64, 255]` (CPU formula 230, 77, 64) |
| `textured_inside` | (448, 100) | inside scissor, `u = 0.8` so opaque texel column 1, tinted by vertex color | `[255, 204, 153, 255]` |
| `clipped_right` | (466, 100) | inside the quad and opaque (`u = 0.95`) but 12 px right of the scissor; no other batch covers it | clear `[18, 23, 31, 255]` |
| `clipped_bottom` | (448, 176) | inside the quad and opaque (`u = 0.8`) but 16 px below the scissor; no other batch covers it | clear `[18, 23, 31, 255]` |
| `texture update probe` | (390, 95) | after raising texel (0,0) from 0 to 220 with the same texture id, bilinear coverage rises from ~0.142 to ~0.882 | updated `[227, 183, 139, 255]` |

Both outside-scissor probes sample texel column 1 (opaque coverage) and would read the textured
color if scissor clipping were ignored, so their clear values directly assert GPU scissor clipping.
All tolerances are +/-2 per channel for the static probes (alpha exact) and +/-5 for the bilinear
texture-update probe.

```powershell
cargo test -p ochart-gfx-d3d11 --test gpu_smoke --locked -- --ignored --nocapture
cargo test -p ochart-gfx-d3d11 --release --test gpu_smoke --locked -- --ignored --nocapture
```

Recorded output on the reference machine (Radeon RX 570, Windows 10 22H2, Rust 1.100.1
`x86_64-pc-windows-gnu`):

```text
# debug
adapter: Radeon RX 570 Series | feature_level: 11.1 | sprite_shader_bytes: 1780
readback pixels: clear=[18, 23, 31, 255] solid=[229, 76, 64, 255] textured_inside=[255, 204, 153, 255] clipped_right=[18, 23, 31, 255] clipped_bottom=[18, 23, 31, 255]
texture update probe: [227, 183, 138, 255]
bench 1280x720 frames=120 submit_ms: p50=0.991 p95=2.638 max=7.990
test gpu_smoke_renders_presents_resizes_and_recovers ... ok

# release
adapter: Radeon RX 570 Series | feature_level: 11.1 | sprite_shader_bytes: 1780
readback pixels: clear=[18, 23, 31, 255] solid=[229, 76, 64, 255] textured_inside=[255, 204, 153, 255] clipped_right=[18, 23, 31, 255] clipped_bottom=[18, 23, 31, 255]
texture update probe: [227, 183, 138, 255]
bench 1280x720 frames=120 submit_ms: p50=0.307 p95=0.841 max=4.428
test gpu_smoke_renders_presents_resizes_and_recovers ... ok
```

The benchmark numbers measure CPU-side `render` + `present` submission (not GPU completion or
vsync pacing); they show the 1280x720 2D path submits well inside a 60 Hz frame on the reference
GPU. The test machine is shared, so treat individual max values as noisy.

Manual verification steps (if the ignored test cannot run in an environment):

1. `cargo test -p ochart-gfx-d3d11 --locked` proves the embedded candle and sprite HLSL compile
   with strict + opt3 + warnings-as-errors through `d3dcompiler_47.dll`, and unit-tests the
   device-lost classifiers and scissor clamping math.
2. `cargo xtask build` (release workspace build) proves the release path compiles.
3. On a Windows desktop with a D3D11 GPU, run the ignored `gpu_smoke` test above and check its
   readback lines and `test ... ok`.
4. `ochart spike-a --benchmark` continues to exercise the retained spike `Renderer`.

## 6. Tests and gates

Owned by this workstream (run from `app/` with `CARGO_HOME=<cargo-home>`):

| Command | Result |
|---|---|
| `cargo test -p ochart-gfx -p ochart-render -p ochart-gfx-d3d11 --locked` | ochart-gfx 8 unit; ochart-render 73 unit + 5 golden; ochart-gfx-d3d11 11 unit + 1 ignored GPU smoke; doc-tests 0. All passing. |
| `cargo test -p ochart-gfx-d3d11 --release --test gpu_smoke --locked -- --ignored --nocapture` | 1 passed on the reference machine (see 5.3). |
| `cargo xtask check` | Passed on the branch: fmt check; workspace clippy `-D warnings` on all targets; workspace tests including doc-tests; crate boundary check passed (20 packages via cargo metadata + source scan); `cargo deny check` (advisories, bans, licenses, sources ok); gitleaks (no leaks found); `xtask check: all gates passed`. |

## 7. Deviations, gaps and next steps

- **Parallel-build text vocabulary:** `ochart-render` intentionally does not depend on
  `ochart-text`; it defines its own `TextStyle`/`TextRasterizer`/`RasterizedText` vocabulary and
  simplified layout (word wrap, char-level long-word breaks, per-line ellipsis, alignment). There is
  no bidi shaping, font fallback, caret/selection geometry or glyph atlas here; bridging to
  `ochart-text`/`ochart-text-directwrite` and switching UI/app callers is the integration step
  described in section 4.3.
- **No anti-aliased shape edges:** rectangles (including rounded corners), lines, polylines and
  polygons use hard triangles; only text is anti-aliased via coverage masks. Analytical AA edges
  and multisampling are later M1+ renderer work.
- **Corner/joint approximation:** rounded corners use up to 24 arc segments per quarter circle;
  lines/polylines use butt caps and butt joins (overlapping quads at joints, which can double-blend
  translucent strokes at corners). Polygons with self-intersections or stall conditions fall back to
  a deterministic fan triangulation instead of reporting an error.
- **Alpha-mask textures only:** `ochart-gfx` defines single-channel coverage uploads for text and
  icons; full-color images/gradients and layer render targets are not part of this issue.
- **No damage regions/layers yet:** every `build_frame` walks the full list; batching merges only
  adjacent same-state vertices.
- **CPU rasterizer scope:** no perspective correction (not needed for 2D), affine interpolation,
  bilinear texture sampling only, and per-pixel f32 math; it is a reference, not the performance
  path.
- **PNG encoder scope:** stored deflate only (no compression), RGBA8 non-interlaced; sufficient for
  goldens and snapshots. The app's PNG export rasterizes the active pane on the CPU reference
  rasterizer and encodes through the WIC `ImageCodec`; the stored-deflate encoder is not used for
  user PNG exports.
- **D3D11 backend scope:** one render target (the swap-chain back buffer), no offscreen targets,
  layers, instancing or batching beyond prebuilt `DrawFrame` batches; the vertex buffer grows to a
  single batch size (not total frame size across batches) and is rewritten per batch with
  `WRITE_DISCARD`. GPU readback is synchronous (staging copy + map) and intended for tests.
- **CPU/GPU parity and rounding:** on an opaque target the CPU rasterizer's straight-alpha blend
  matches the D3D blend; on a translucent destination the CPU divides RGB by the output alpha while
  D3D leaves premultiplied-style RGB (section 2). GPU UNORM rounding can also differ from the CPU
  by 1 LSB at exact half steps; keep GPU readback targets opaque and allow a small per-channel
  tolerance.
- **Device-lost coverage:** the GPU smoke test calls `recover()` on a healthy device (it proves
  teardown, rebuild and texture re-upload, not a real TDR/adapter removal), so device-removed,
  reset, hung and driver-internal classification is covered by unit tests
  (`is_device_lost_hresult`, `is_device_lost`, `map_device_creation_error`, `scissor_rect`) and
  shared mapping code rather than by forcing an actual device loss. The in-place texture update is
  pixel-asserted in the smoke test.
- **Shared device refactor:** `renderer.rs` now calls `device.rs` helpers; its public API and
  behavior are unchanged. `ochart-gfx-d3d11` adds `Win32_Graphics_Gdi`,
  `Win32_System_LibraryLoader` and `Win32_UI_WindowsAndMessaging` features from the same pinned
  `windows` crate for the GPU smoke test's hidden window; no new external crates were added and
  `Cargo.lock` only records the new internal `ochart-gfx` dependency edges.
- **Not touched:** `index.md`, `CHANGELOG.md`, ADRs and shared docs outside `docs/renderer.md` are
  left for the lead to update during integration.
