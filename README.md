<div align="center">

<img 
  src="https://github.com/user-attachments/assets/962887ec-636b-4e0f-90eb-0862c0feefca" 
  width="72"
/>

# Bloom

<br/>

<!-- HERO SHOWCASE — full-width cinematic shot or video -->
<!-- ![Hero](your-hero-url) -->
<img width="1920" height="1080" alt="Bloom Hero" src="https://github.com/user-attachments/assets/22041f25-a69e-457d-80d9-7dfbfbed2d29" />

<video width="1920" height="1080" src="https://github.com/user-attachments/assets/fa7f949b-d9c3-4a92-b00d-e1132c0f3ff1">

</div>

---

> [!NOTE]
> **This is a fork of [little-systems/bloom](https://github.com/little-systems/bloom), based on v3.10.2.** The `optimized` branch adds the changes below. Everything else works like upstream.

### What this fork changes

**1. Multi-monitor support.** Official Bloom only shows the notch and dock on the primary monitor. Here the main process starts one extra Bloom process (a "satellite", `bloom.exe --bloom-satellite <monitor> <pid>`) for each secondary monitor. Each satellite draws its own notch and dock on that screen. The main process keeps the parts that exist once: the native taskbar, the tray icon, the keyboard hook, the volume/brightness HUD, the updater and Settings. Monitors added or removed while Bloom runs are picked up automatically. Pinning or reordering apps on any dock updates every dock. Code: `src-tauri/src/multimon.rs`.
On a single-monitor PC no satellites start, so nothing changes.
Turn it off with `"bloom-multi-monitor": "false"` in `%APPDATA%\com.sehaz.bloom\settings.json`.

**2. Lighter on RAM and CPU.**
- Every WebView2 window runs V8 with `--js-flags=--optimize-for-size` (`tauri.conf.json`).
- The audio visualizer sends at most one frame per 32 ms tick. Previously it sent about three, and only the newest could be drawn.
- The visualizer stops entirely while the notch is hidden (smart/peek mode) or a fullscreen app is in front on any monitor. The bars rest once instead of freezing mid-height. Turn the fullscreen pause off with `"bloom-visualizer-pause-in-fullscreen": "false"`.
- Album artwork, a large data URI, is sent once per track instead of with every media update every two seconds. A notch that reloads asks for it again.

**3. Brightness slider works on external monitors.** The brightness worker skipped any physical monitor whose DDC/CI handle was `0`. In dxva2 a handle of 0 is valid and is often the only one, so on desktops with external monitors the slider moved but the screen never changed. Laptop panels, which go through WMI, were not affected. The monitor itself must have DDC/CI enabled, and some monitors ignore brightness while an ECO or contrast mode is on.

**4. End task from the dock.** Right-click a running app's dock icon and pick *End task* to force-end its process, like Task Manager does. The app gets no chance to ask about unsaved work. File Explorer windows are closed normally instead, because `explorer.exe` is also the Windows shell. Apps running as administrator cannot be ended, since Bloom is not elevated.

### Install this version on another PC

**Easiest:** download `Bloom-3.10.2-optimized-x64-setup.exe` from [Releases](https://github.com/Sobhaan/bloom/releases/latest) and run it. It is not code-signed, so SmartScreen may warn about it: click *More info → Run anyway*.

Or build it yourself:

1. Install [Rust](https://rustup.rs/) (stable, MSVC toolchain), [Bun](https://bun.sh/) and Git. WebView2 ships with Windows 11.
2. Build:
   ```bash
   git clone -b optimized https://github.com/Sobhaan/bloom.git
   cd bloom
   bun install
   bun run tauri build --no-bundle
   ```
3. The app is `src-tauri\target\release\bloom.exe`. Run it from there, or copy it over an existing Bloom install while Bloom is closed. Settings and pinned apps live in `%APPDATA%\com.sehaz.bloom` and carry over.

An official Bloom update replaces the exe with upstream's and removes these changes, so leave auto-update off (`"bloom-auto-update"`, off by default).

---

Bloom makes your Windows desktop feel alive.

Every transition is a physics simulation.
Every element responds to touch.
Every pixel is in motion.

Your desktop has been asleep for years.
This wakes it up.

---

## The Island

<!-- SHOWCASE: GIF or short clip — Island expanding, cycling through modes (3-5s) -->
<!-- ![Island Demo](your-island-gif-url) -->

<p align="center">
  <img width="430" height="70" alt="Bloom Island" src="https://github.com/user-attachments/assets/0d723558-9df4-4214-b20e-4a1f97eb1f22" />
</p>

A notch at the top of your screen that adapts to what you're doing.

Scroll or swipe to switch modes.
Watch it transform.

**Music** — album art, track info, playback controls. A visualizer that reacts to five frequency bands with spring physics. It moves when the music plays.

<!-- SHOWCASE: GIF — music mode reacting to a song -->
<!-- ![Music Visualizer](your-music-gif-url) -->

**Command Center** — WiFi, Bluetooth, Do Not Disturb, volume, brightness. Everything you usually dig through settings for.

<!-- SHOWCASE: GIF — command center toggling controls -->
<!-- ![Command Center](your-command-center-gif-url) -->

**Status** — Battery, weather. Your desktop, summarized.

**Calendar** — A month view with a Pomodoro timer. Focus without switching apps.

Each transition is spring-loaded.
Width, height, border-radius, position — all animate independently.
It feels mechanical. In a good way.

---

## The Dock

<!-- SHOWCASE: GIF — dock appearing on hover, drag-reorder, window previews -->
<!-- ![Dock Demo](your-dock-gif-url) -->

<p align="center">
  <img width="576" height="102" alt="Bloom Dock" src="https://github.com/user-attachments/assets/96229f0e-1246-4baf-b8ad-3e8f77142a12" />
</p>

A taskbar that actually moves.

Bloom replaces your native Windows taskbar.
It sits at the bottom of your screen, always there when you need it.

Drag to reorder.
Hover for window previews.
Right-click for context menus.

It's not an overlay.
It _is_ your taskbar.

<!-- SHOWCASE: GIF — dock hover previews in action -->
<!-- ![Window Previews](your-preview-gif-url) -->

---

## Under the Hood

<!-- SHOWCASE: Optional — architecture diagram or visual of the 5-window system -->
<!-- ![Architecture](your-arch-url) -->

A Rust backend that speaks directly to the Windows shell.

Global hooks intercepting keys before Windows sees them.
WASAPI capturing system audio in real-time.
COM controlling your media sessions.
WMI monitoring your hardware.

The whole thing sleeps when you don't need it.
The audio visualizer pauses when nothing's playing.
The cursor monitor hides when the dock is gone.
Thumbnails only refresh on focus.

It's fast because it has to be.

---

<!-- SHOWCASE: Full-width cinematic video or GIF montage -->
<!-- ![Bloom Montage](your-montage-url) -->

---

## 🛡️ Microsoft Defender

Some users may see a Microsoft Defender warning when installing Bloom.

The executable was submitted directly to Microsoft for analysis. Microsoft reviewed the file and confirmed that it **does not meet their criteria for malware or potentially unwanted applications**, and **the detection has been removed**.

<p align="center">
  <img width="800" alt="Microsoft Security Intelligence" src="https://github.com/user-attachments/assets/67ddddde-9c68-4338-a0f2-c5645e416514" />
</p>

<details>
<summary>Still seeing the detection?</summary>

Your system may still have the previous Defender signature cached. Microsoft recommends updating your Defender security intelligence.

Open **Command Prompt as Administrator** and run:

```cmd
cd "C:\Program Files\Windows Defender"
MpCmdRun.exe -removedefinitions -dynamicsignatures
MpCmdRun.exe -SignatureUpdate
```

</details>

## Get It Running

**Download** the latest build from [Releases](https://github.com/SehajveerSingh2005/bloom/releases/latest).

Or build from source:

```bash
git clone https://github.com/SehajveerSingh2005/bloom.git
cd bloom
bun install
bun run tauri dev
```

You'll need [Rust](https://rustup.rs/) and [Bun](https://bun.sh/). That's it.

---

## Contributing

Bloom is open source.
Found a bug? Open an issue.
Have an idea? Open a feature request first — we'll agree on the approach before you write code. See [CONTRIBUTING.md](CONTRIBUTING.md).
Want to just say it's cool? A star goes a long way.

## Keep it blooming

Bloom runs on spring physics. I run on coffee.

[Buy me a coffee ↗](https://buymeacoffee.com/sehaz)

Licensed under [GPLv3](LICENSE).

---

<div align="center">

**Your desktop is waiting.**

</div>
