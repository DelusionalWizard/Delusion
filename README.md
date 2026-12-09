# Delusion

A launcher and a modified build of larp, a compatibility layer that runs an Xbox
Series title natively on Windows from files the user supplies. Delusion was
called DelusionFix up to v1.7.2.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's
developer or publisher.

> [!WARNING]
> **2.0 is experimental.** It is published as a pre-release for testing. The
> launcher does not offer it as an update to v1.7.x; download it from
> [Releases](https://github.com/DelusionalWizard/Delusion/releases) yourself.
> Keep a copy of your saves (the launcher can export them, see below).

## What's in 2.0

- **The Delusion launcher** (`Delusion.exe`). It finds your game folder, downloads
  what's missing from the publishers (each file checked against a known
  fingerprint), recommends settings for your PC, and starts the game. The tabs
  along the top are:
  - **Home:** Play, and what's on.
  - **Graphics:** resolution, upscaler, frame-rate target, textures, console
    profile, HDR, ray tracing (hardware, software or off), VRAM trimming, MFG
    Unlocker, weather fix and updates. Hover any **(?)** to see what it does.
  - **Game settings:** every option of the in-game F10 menu, with the game's
    own checks. A value you change in the game is kept, never overwritten.
  - **Saves & caches:** copy saves, settings and shader caches in from another
    Delusion or larp folder, or export them for another PC. Existing saves are
    backed up first; nothing is deleted.
  - **Help & tools:** a launch-problem fixer (blocked files, laptop GPU choice,
    DirectX 12 check), downloads, the log.
- **8 GB cards:**
  - **VRAM trimming is off by default.** Memory is freed when the game is done
    with it, plus a small fixed (384 MB) texture cache, so it stays flat
    without trimming stutters. You can turn trimming on in Graphics or F10.
  - **Software ray tracing** for cards without DXR 1.1, and an option to turn
    ray tracing off.
- **Weather fix:** weather no longer stays stuck after missions, and seasons
  follow the story (sov87's larp-weather-fix). On by default.
- **Mouse:** fast swipes no longer skip or flick the character (from
  LarpCeption). Slow aiming is unchanged.
- **MFG Unlocker support** (off by default): point the launcher at your own
  `winmm.dll` and frame generation offers 3x and 4x on RTX 30 and 40 cards.
  The DLL is not included.
- **The game window** says Delusion, with the frame rate.

## Installing

1. Download `Delusion.zip` from
   [Releases](https://github.com/DelusionalWizard/Delusion/releases) and
   extract all of it into a folder of its own.
2. Run `Delusion.exe`, choose the folder with `game_scarlett_master.exe`,
   install what Setup marks Needed, check the recommended settings and press
   Play.
3. Coming from DelusionFix or another larp build: open **Saves & caches** and
   use **Copy in from a folder…** on your old folder to bring your saves and
   shader cache across.

Requirements: Windows 10 22H2+ or 11 (64-bit), a DirectX 12 GPU with Enhanced
Barriers and current drivers, and your own copy of the game.

## Building

Requirements: Windows 10/11 x64, Rust (pinned in `rust-toolchain.toml`), a
C++17 compiler, and `dxc` (the one `DXC` names, else the newest of the Windows
Kits, else `dxc` on the path).

```powershell
cargo build --release -p larp
cd launcher; cargo build --release; cd ..
.\tools\make-package.ps1 -Out dist\Delusion
```

`target\release\larp.exe run <game dir>\<the title's exe> --execute` runs the
layer on its own.

## Credits

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its
  contributors is the base of everything here. Licensed GPL-3.0-or-later; so
  is this fork.
- **[XCL](https://github.com/ivall/xcl)** by ivall and its contributors
  (GPL-2.0-only) was used as a reference for how the same title behaves under
  another layer. Fixes inspired by it were written anew in VIctory's code.
- **[Darner](https://git.gtahub.st/TrustNo1/Darner)** by TrustNo1 and its
  contributors (GPL-3.0) is the source of the mouse and keyboard support:
  the bindings, the 1:1 look hook and the map and menu hooks were ported
  from its v2026.12.04.01 release.
- **[larp-weather-fix](https://github.com/sov87/larp-weather-fix)** by sov87
  (GPL-3.0-or-later): the weather fix, ported unchanged.
- **[LarpCeption](https://github.com/larpalpatin/LarpCeption)** by larpalpatin:
  the fast-swipe mouse fix (commit `d2f1ae8`), adapted.
- The larp and larp-fork authors credited in the
  [DelusionFix v1.x releases](https://github.com/DelusionalWizard/Delusion/releases).

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
