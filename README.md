# Blur FishClicker

> **Unofficial fork** of [Blur-AutoClicker](https://github.com/Blur009/Blur-AutoClicker) by [Blur009](https://github.com/Blur009).
> All core features (Simple/Advanced mode, hotkeys, click points, zones, presets …) come from the original –
> see the original repo for its documentation, releases and support. This fork adds a **pixel trigger** and a few extras.
> Please do **not** report issues that only affect this fork to the original project.

---

## What this fork adds

### 🎯 Pixel Trigger (new "Trigger" tab)
Watches screen pixels and clicks as soon as a colour condition is met – e.g. timing/fishing mini-games where a marker
slides over a target zone. While enabled it replaces the normal click speed; start/stop with your usual hotkey.

- **Line match** – line A (marker, e.g. a white arrow) and line B (target zone, e.g. a green area).
  Blur finds the marker on line A and clicks when line B has the target colour **in the same column**.
  Works even when the target zone moves.
- **Pixel match** – up to 16 fixed pixels that must all have (or, with "not", must *not* have) their colour at the same time.
- Colour + tolerance per line/pixel, millisecond polling (GDI capture of only the strip that is needed).
- Live **MATCH / no match** status including the detected marker position.

### 🖱️ Click sequence on match ("On Match")
- Several click positions in a row, each with its own wait before it.
- **Cooldown** after the sequence and an adjustable mouse-button **hold time**.

### 🔁 Recast sequence / anti-disruption
- Recasts after **N matches** – or when **nothing matched for X ms** (idle fallback, also fires right after starting).
- Up to **8 steps**, each with its own position, mouse button (L/R/M) and wait, reorderable.
  Use it to click away notifications/popups first and then cast.

### 🎲 Random timings
- Optionally use a **range** instead of a fixed value for every wait, the cooldown, the recast steps and the hold time (e.g. 50–100 ms).

### 🧭 Usability & display
- **Right-click picker** to capture position + colour (the right click is swallowed, Esc cancels).
- **On-screen overlay** (can be turned off): lines A/B, pixels, click and recast positions with labels.
  Markers are drawn *next to* the sampled pixels so they never affect detection.
- Optional **live colour readout** under the cursor (off by default).
- **Self-click protection:** positions on the Blur window are rejected when capturing and blocked (with a stop message) when clicking.
- All trigger settings are stored in **presets**.

### ⏱️ Start delay
- *Settings → Behaviour → Start Delay*: waits X ms after the hotkey before the first click (press the hotkey again to cancel).

---

## macOS

This tree also builds and runs on **macOS 12.3+ (Apple silicon and Intel)**. The Windows code is untouched; macOS uses its own backend in `src-tauri/src/macos/`.

### First launch: permissions

macOS asks for three permissions (System Settings > Privacy & Security). The app shows a banner with a button for each one that is still missing:

| Permission | Needed for |
| --- | --- |
| Accessibility | sending clicks and key presses |
| Input Monitoring | global hotkeys |
| Screen Recording | the Pixel Trigger (reading screen pixels) |

The app is signed ad-hoc, so macOS treats **every rebuild as a new app** and drops the grants. After a rebuild, remove the app from each list, add it again and restart it.

### Build (macOS)

Requirements: Xcode Command Line Tools (`xcode-select --install`), Node.js 20+, Rust with the `aarch64-apple-darwin` (or `x86_64-apple-darwin`) target.

```bash
npm ci
npm run dev:mac      # development
npm run build:mac    # .app + .dmg -> src-tauri/target/release/bundle/
```

`--no-default-features` is required on macOS (the crashpad crash handler ships Windows binaries only); the two scripts above already pass it. The `macOS` GitHub Actions workflow builds, tests and bundles on `macos-14`.

### Differences from Windows

- Coordinates are macOS points (not physical pixels). Click points, stop zones and Pixel Trigger positions saved on Windows do not carry over; set them again.
- No administrator / elevation handling. macOS has no UAC equivalent; the related settings are hidden.
- "Close to tray" uses the menu bar icon. Autostart installs a LaunchAgent.
- Hotkeys are matched against a US keyboard layout. `Cmd` is available as a modifier.
- Pixel Trigger samples one pixel per point, so on Retina displays colours are read at the point's top-left physical pixel.

---

## Quick start (fishing mini-game example)

1. Open the **Trigger** tab, mode **Line match**.
2. **Line A → Capture**: right-click at the height of the marker (set the colour to `#ffffff` if needed).
3. **Line B → Capture**: right-click inside the target zone.
4. **Capture left / right**: left and right end of the bar.
5. Check: status/overlay shows **MATCH** while the marker is inside the zone.
6. **On Match**: capture your click position(s). **Recast**: capture the steps (e.g. close popup → right-click to cast) and set *After matches* and/or *Recast if idle for*.
7. Turn the trigger **On** and press your hotkey.

Windowed or borderless mode is recommended – reading pixels may fail in exclusive fullscreen.

---

## Building

Requirements (Windows): Node.js 20+, Rust (MSVC toolchain), Visual Studio Build Tools (C++), WebView2.
See [BUILDING.md](BUILDING.md) for details.

```powershell
npm ci
npm run dev      # development
npm run build    # installer -> src-tauri\target\release\bundle\nsis\
```

---

## Notes

- Use at your own risk. Automation may violate the terms of service of individual games or websites.
- Not an official Blur009 product.

## License

Like the original, licensed under the [GNU General Public License v3.0](LICENSE).
The macOS backend is derived from [loleksyuk/Blur-AutoClicker](https://github.com/loleksyuk/Blur-AutoClicker) (GPL-3.0) and [Djozman/Blur-AutoClickerMAC](https://github.com/Djozman/Blur-AutoClickerMAC); thanks to both authors.
This fork is a **modified version** of Blur-AutoClicker (© Blur009); the changes (pixel trigger, recast, random timings, overlay, start delay) were made in 2026 by CASyHD.
Original: https://github.com/Blur009/Blur-AutoClicker
