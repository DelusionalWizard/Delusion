# Delusion

Delusion is a launcher and modified build of larp for running an Xbox Series title on Windows with your own game files. It was called DelusionFix through v1.7.2. This repository contains the compatibility layer and launcher. It is independent of the game's developer and publisher.

**Delusion 2.0 Experimental 2** is a test build. Use the [Releases page](https://github.com/DelusionalWizard/Delusion/releases) to download it. For the stable build, choose [DelusionFix v1.7.2](https://github.com/DelusionalWizard/Delusion/releases/tag/v1.7.2).

## Install

1. Extract **Delusion.zip** into an empty folder and open **Delusion.exe**.
2. Choose the folder containing **game_scarlett_master.exe**.
3. Install the items marked **Needed** in Setup. Optional downloads include NVIDIA DLSS and Ray Reconstruction, NVIDIA frame generation, AMD FSR where offered, and Intel XeSS Frame Generation.
4. Review the recommended settings and press **Play**. During shader preparation, you can see completed pipelines and estimated time remaining, or press **Cancel** to return to Home.
5. To migrate an older Delusion or larp install, open **Saves & caches** and use **Copy in from a folder…**. The launcher backs up existing saves and keeps compatible cache entries.

Requires 64-bit Windows 10 22H2 or newer, a DirectX 12 GPU with Enhanced Barriers and current drivers, and your own copy of the game.

## Experimental 2

| Area | Changes |
| --- | --- |
| Shader preparation | Live progress, time estimate, and Cancel. Compatible shader translations can migrate across supported versions. Pipeline preparation checks individual shader dependencies after rule or replacement changes. |
| Controls | Native keyboard movement and basic on-foot combat, F10 key rebinding, and bound-key prompts. The launcher can remap Xbox, DualShock / DualSense, and Switch Pro pads. Game prompts reflect the saved controller bindings. |
| Graphics | Optional SDR XeSS Frame Generation 2×, RTX Ray Reconstruction, native scRGB HDR, optional hardware or software ray tracing, and an experimental Reflex 2 Frame Warp path. Frame Warp requires a separately supplied compatible runtime. |
| Rendering fixes | Scoped RT barriers, overlap handling, scratch reuse, a targeted fix for mirror-decoration reads, full motion on fast camera turns, and AMD and NVIDIA shader workarounds. |
| Mods | The launcher and **F10 → Mods** manage load order for game-build-compatible RPF and Bink replacements. Apply changes at the next launch. |
| Languages | Thirteen launcher and F10 languages, with a separate game-language selector for the title's supported languages. |
| Advanced settings | Optional ready-phase promotion, RT worker priority boost, and capture of a numbered frame's worker timeline. |

Hardware startup, graphics and gameplay changes remain experimental. The opt-in **tv-minigame-test.cmd** is a workaround for the reported New Game TV crash. Successful story progression still needs verification. For reports, include your GPU, driver, build ID, and **logs/play.log**. Add **logs/prepare.log** for shader-preparation issues.

## Build

Requires Rust from `rust-toolchain.toml`, a C++17 compiler, and `dxc` from the Windows SDK or the `DXC` environment variable.

```powershell
cargo build --locked --release --workspace
cargo build --manifest-path .\launcher\Cargo.toml --locked --release
.\tools\make-package.ps1 -Build .\target -Launcher .\launcher\target\release\delusion-launcher.exe -Out .\dist\Delusion -WithoutRuntimes
```

## Credits

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and **[larp](https://github.com/larpcity/larp)** contributors for the compatibility-layer foundation and upstream fixes. **[XCL](https://github.com/ivall/xcl)** by ivall and contributors was used as a behavioral reference.
- **[Darner](https://git.gtahub.st/TrustNo1/Darner)** by TrustNo1 and contributors for native mouse, keyboard, and menu work. **[Vodka](https://github.com/skuza-oss/vodka)** and its contributors, including Jaerin's Ray Reconstruction work, for the Ray Reconstruction, Frame Warp, and input and prompt work referenced here.
- **[LarpCeption](https://github.com/larpalpatin/LarpCeption)** by larpalpatin, REA and contributors for mouse fixes and the reference for RT synchronization and phase scheduling. Thanks to SASKOMANDO for the camera-turn-limit work referenced through LarpCeption.
- **DropItLikeItsHot (dilih)** and **bandaid** for CPU and pipeline work. Thanks to **Larp Frontier**, **GimzzyLarp**, **Yotikz**, and **Skodar** for comparison builds and graphics references.
- **[sov87](https://github.com/sov87/larp-weather-fix)** for the weather fix, **affluentlizard** for RT local-shadow work, **RyzeLARP-AMD** and upstream contributors for AMD compiler investigation, and **PoPoGH** and upstream contributors for NVIDIA shader fixes.
- Thanks to the testers, issue reporters, and everyone credited in the [earlier DelusionFix releases](https://github.com/DelusionalWizard/Delusion/releases). Runtime downloads come from their respective publishers.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
