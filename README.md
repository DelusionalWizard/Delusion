# Delusion 2.0 RC1

**Windows x64 Xbox Series (GDK) compatibility runtime**

[Download Delusion 2.0 RC1 for Windows](https://github.com/DelusionalWizard/Delusion/releases/download/v2.0.0-rc.1/Delusion-2.0.0-rc.1-win64.zip) · [Release notes and checksums](https://github.com/DelusionalWizard/Delusion/releases/tag/v2.0.0-rc.1) · [Report an issue](https://github.com/DelusionalWizard/Delusion/issues)

Delusion pairs a Windows launcher with a locally built compatibility engine based on LMB 0.6.3. The launcher manages graphics, controls, optional libraries, mods and save transfers. This is a release candidate. Keep a backup of your saves.

**Start with `Setup.cmd`.** The Windows ZIP includes the compiled launcher and the source changes. Setup builds the engine on your PC. The first build needs development tools and an internet connection. Game files, replacement game shaders, vendor runtime binaries, saves and caches are excluded from the download.

**Already running RC1?** Close Delusion and the game, extract the refreshed Windows ZIP to a separate folder and replace only `Delusion.exe` in your existing RC1 folder. Keep `bin`, `data`, `cache-v06` and your settings. No engine rebuild is needed for this launcher update.

## Requirements

- Windows x64, an x86-64-v3 compatible processor, a DirectX 12 GPU and a current graphics driver.
- Your own legally obtained, compatible GDK title files. Compatibility varies by title and build.
- [Git for Windows](https://git-scm.com/downloads/win), [Rustup](https://rustup.rs/) with the MSVC toolchain, and [Visual Studio Build Tools (direct Microsoft installer)](https://aka.ms/vs/stable/vs_BuildTools.exe). You can also open the [Microsoft downloads page](https://visualstudio.microsoft.com/downloads/) and find **Build Tools for Visual Studio** under **Tools for Visual Studio**. In the installer, select **Desktop development with C++** and the Windows 11 SDK including the x64 DirectX Shader Compiler (`dxc.exe`).
- Internet access to retrieve pinned open-source inputs, Rust packages and the runtime libraries you select. Allow several minutes for the first build.

## Install and play

**If Windows blocked the original `Setup.ps1`**, download the refreshed Windows ZIP and extract it into a new folder. Check that `BuildEngine.exe` is next to `Setup.cmd`. The new setup program builds the engine without PowerShell. No machine or user execution policy change is required. If you already finished setup, you can keep playing.

1. Download **Delusion-2.0.0-rc.1-win64.zip** above. Use the Windows asset for the prebuilt launcher. The GitHub source archives are for developers.
2. Extract the whole ZIP to a fresh, writable folder such as `C:\Games\Delusion-RC1`. Keep it separate from the title folder and older installations.
3. Double-click **Setup.cmd**. Wait until it says **Done**. Setup checks the LMB source, applies the Delusion changes and builds the engine. It never scans your game folder.
4. Open **Delusion.exe**. Select **Choose folder** and point it at the folder containing your supported title executable.
5. On the setup screen, install **DirectX 12 Agility SDK** and **SDL 3**. Install optional graphics libraries only if you use their features. These are separate downloads from the publishers, subject to their terms.
6. Choose your graphics settings, save and select **Play**. The first launch can take longer while the local shader cache is prepared. Use **F10** for the in-game menu.

## What to try in RC1

Start with the default settings and check that the title loads. Under **Graphics → Performance**, change one setting at a time. Save and restart the game after each change.

| Setting | Default | What it does |
| --- | --- | --- |
| Hybrid UM | Off | The Home card shows this setting independently of GPU reuse. Reuses readback storage and sends changed ranges when ownership can be verified. Some shared memory operations still require compatibility handling. |
| Adaptive VRAM | Off | On GPUs with less than 10 GiB, reuses allocation gaps, packs textures and releases idle heaps. It leaves the requested texture detail unchanged. |
| GPU reuse | Off | Shares compatible pipeline objects and combines eligible buffer copies. |
| CPU experiment | Default | Lets you independently test worker limits, pipeline priority or RT cache sharding. Default keeps the original scheduling and RT cache behavior. |

For a first performance comparison, try Series S, 1080p, full texture detail, frame generation off and DLSS Quality on supported RTX hardware. Compare the same scene after the cache warms. Record average native FPS, 1% lows and dedicated VRAM. Gains vary by hardware and scene.

**Controls and languages.** The launcher includes key bindings, controller profiles, Switch 2 / Pro prompts and language options. Some labels may fall back to English. A controller presented to Windows as an Xbox controller may need a manual prompt choice.

**Saves and upgrades.** Back up the old installation's `data` folder. Use the launcher's transfer tools with the game closed. Verify the save loads before retiring the old installation. Keep the new `cache-v06` separate from older 9.x caches. RC1 uses manual updates.

### NVIDIA shader heap

The launch check reads the effective driver profile for `larp.exe`. If the heap is below 2,048 MiB, you can choose **Set NVIDIA shader heap to 2048 MiB (admin)**. This is optional. Windows asks for approval only when you choose the change. The launcher checks the result and leaves the disk shader cache alone. The profile may apply to other installations named `larp.exe`. Restart the game after a successful change.

If an older launcher reports **code 2**, update the launcher first. An unrecognized command could previously look like a permissions problem. You do not need to run the entire launcher as administrator.

## Troubleshooting

- **Setup stops.** Check the last message in the window. Reopen your terminal after installing the build tools. Run `git --version`, `rustup show` and `cargo --version`. If the SDK compiler is missing, add the Windows SDK component. The builder requires .NET Framework 4.8 and Windows x64. The included EXEs are not code-signed. If your PC requires signed applications, use an approved environment. Do not lower your security settings.
- **Source mismatch.** Stop and check the supplied archive. Setup deliberately rejects changed files. See [building and verification](BUILDING.md) for local source input.
- **The game closes or renders incorrectly.** Try a fresh profile, disable mods and optional experiments, and check `logs/play.log`. Keep the original save backup.
- **Reporting a bug.** Include the RC version, CPU, GPU, driver, Windows version, settings and reproduction steps. Share only a short, redacted log excerpt. Do not upload game content, cache files, dumps, keys or saves.

## Source and credits

The launcher and Delusion changes are provided under [GPL-3.0-or-later](LICENSE). Thanks to the [LMB team and upstream larp contributors](https://github.com/larp-more-better/larp-more-better) for the engine, translation work, UI and runtime improvements. See [notices](NOTICES.md) and [build instructions](BUILDING.md).

This is an independent community project. No game, console firmware or proprietary SDK is distributed here.
