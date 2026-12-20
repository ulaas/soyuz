# Vendored crates

## epaint 0.38.1 and egui-wgpu 0.38.1 (MIT OR Apache-2.0, https://github.com/emilk/egui)

The crates.io sources with LCD subpixel text added, because egui draws grayscale text only.
Wired in through `[patch.crates-io]`. Every change is marked `Soyuz:`:

- `epaint`: `HintingTarget::SmoothLcd` and `LcdOrder`, `rasterize_lcd` in `text/font_face.rs` (three times
  the width, FreeType's FIR5 filter), and the coverage curve per channel in `image.rs`. LCD
  texels are `(r, g, b, 0)` in the ordinary atlas: premultiplied colours never have colour
  without alpha.
- `egui-wgpu`: `renderer.rs` builds its one pipeline from `egui_lcd.wgsl` with dual-source
  blending when the device has the feature, and the unchanged one otherwise. Non-LCD texels
  blend exactly as before.

Dropped from `epaint`: the benchmarks. Soyuz only uses `HintingTarget::SmoothLcd` when the device has
`DUAL_SOURCE_BLENDING` (`theme::fonts::set_lcd_supported`), since other renderers would draw
those texels wrong.

Updating egui means reapplying these changes to the new sources: `grep -rn "Soyuz:"` finds them.

## Removed forks

- `egui-phosphor` (0.14.0 moved to egui 0.37): dropped with the move to egui 0.38, since
  egui-phosphor 0.15.0 on crates.io depends on egui 0.38.
- `eframe` (0.37.0 with `check_redraw_requests` run inside the event-loop context in
  `new_events`, for the "user callback was never called" panic when a launch opened a window
  while the main window was minimized): dropped with the move to eframe 0.38.1, which has
  the same fix upstream.
