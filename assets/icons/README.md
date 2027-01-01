# The app's icons

| File | Sizes in pixels | Made from | Used by |
|---|---|---|---|
| `icon.ico` | 16, 24, 32, 48, 64, 256 | `source/app-icon.svg` | the Windows program and its installer |
| `32x32.png`, `128x128.png`, `128x128@2x.png` | 32, 128, 256 | `source/app-icon.svg` | the Linux packages |
| `icon.png` | 512 | `source/app-icon.svg` | nothing today |
| `icon.icns` | 16 to 1024 | `source/app-icon-macos.svg` | the macOS app |
| `tray-mark-light.png`, `tray-mark-dark.png` | 32 | `logo-mark-light.svg`, `logo-mark-dark.svg` | the GPUI app's icon in Windows' notification area, on a dark and on a light taskbar |
| `logo-mark-light.svg`, `logo-mark-dark.svg` | | drawn by hand | the READMEs |

- **`source/app-icon.svg`** is for Windows and Linux: a rounded tile that fills most of the
  canvas, so that it can be read at 16 to 32 px on a dark or a light taskbar.
- **`source/app-icon-macos.svg`** is on Apple's icon grid: a body of 824 px on the canvas of
  1024 px.

The `.ico`, the `.icns` and the `.png` files were last made on 2026-11-22 with the Tauri CLI, one
run for each source (`npx @tauri-apps/cli@2.11.2 icon <source> -o <folder>`; of the second run only
`icon.icns` was kept), and the two tray marks on 2026-11-23 with the same tool (`--png 32`). Nothing
in the repository makes them: after a change to a source, make the files again, with that or another
tool, in the same sizes.
