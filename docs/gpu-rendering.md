# GPU Rendering & Real-Time Inspection

RawSuite: Pick renders its main Loupe and 2-Up Compare viewports directly through `wgpu` using `eframe::egui_wgpu::CallbackTrait` ([src/gpu_canvas.rs](../src/gpu_canvas.rs)) and a custom WGSL shader ([src/shader_viewport.wgsl](../src/shader_viewport.wgsl)).

## Adapter & Device Limits ([src/main.rs](../src/main.rs))

- Requests `wgpu::PowerPreference::HighPerformance` to select discrete GPUs (such as NVIDIA RTX GPUs) over integrated graphics.
- Overrides `egui_wgpu`'s default `8192` texture limit via `device_descriptor`, requesting `adapter.limits().max_texture_dimension_2d.min(16384)`. This allows 60 MP images (`9504 × 6336`, `9564 × 6376`) to upload natively as single `wgpu::Texture`s without software tiling.

## Asynchronous VRAM Upload & 512 MB LRU Cache

`GpuViewportState` spawns a dedicated background GPU upload thread (`sc-gpu-upload`) exposed via `GpuUploaderHandle`. Full-resolution previews and 1:1 textures (`Preview`, `FullRes`, `FullRaw`)—including lookahead-prefetched neighbor images—are created and transferred via `queue.write_texture` asynchronously off the UI render pass, eliminating frame hitches on 60 MP uploads.

While a higher-resolution texture upload is still in flight, `ViewportPaintCallback::paint` seamlessly renders any already-resident lower-resolution texture for the same image path (`fallback_key`), and tiny thumbnail placeholders upload immediately for zero-flicker transitions.

`VramTextureCache` enforces a **512 MB (`MAX_MAIN_VRAM_BYTES`)** byte-budgeted LRU in VRAM across all open tabs (always permitting at least one active frame even for full 61 MP textures). Each cached texture stores:
- The uploaded `Rgba8Unorm` `wgpu::Texture` and its exact VRAM byte footprint
- A linear-filtering `BindGroup` (`FilterMode::Linear`) for fit-to-screen and mild zoom
- A nearest-neighbor `BindGroup` (`FilterMode::Nearest`) switched on automatically when `zoom >= 2.5` (`250%`) for crisp unblurred pixel inspection.

## Custom WGSL Inspection Shader

The fragment shader (`fs_main` in [src/shader_viewport.wgsl](../src/shader_viewport.wgsl)) runs all inspection tools on the GPU at display refresh rate with zero CPU pixel mutation:

1. **Aspect-Correct Pan & Zoom**: Transforms normalized quad UVs using `uv_scale` and `uv_offset` computed around the pointer position on mouse-wheel zoom.
2. **Alpha Checkerboard**: Composites translucent pixels (e.g., `.PNG` files) over a neutral dark checkerboard when enabled.
3. **Linear-Light EV Exposure Trim (`-2.5 .. +2.5 EV`)**: Converts sRGB values to linear light (`srgb_to_linear`), multiplies by `exp2(exposure_ev)`, and re-encodes back to sRGB (`linear_to_srgb`).
4. **Highlight & Shadow Clipping Warnings (`J`)**: Flags near-saturated pixels (`max(rgb) >= 0.992`) in crimson and crushed blacks (`min(rgb) <= 0.008`) in cobalt blue.
5. **Sobel Focus Peaking (`K`)**: Computes a 3×3 Sobel luminance gradient (`sqrt(gx^2 + gy^2)`) and highlights crisp in-focus edges in emerald-cyan.
