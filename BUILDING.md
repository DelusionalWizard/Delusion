# Building RC1

The Windows release includes the launcher. The source archive also contains the launcher project, an engine patch and the SHA-256 manifests used by setup. Run the following from a fresh checkout with the tools in the [README](README.md) installed.

```powershell
.\tools\Build-Launcher.ps1
.\tools\CompileSetup.cmd
.\BuildEngine.exe
```

The launcher is a separate Cargo project. The engine uses the [LMB 0.6.3 source snapshot](https://github.com/larp-more-better/larp-more-better/tree/5c6340cd221b5b738eb7d7e24cb888c097bac423), based on engine revision `e605cbd`. Setup selects only the files listed in `engine/inputs.json` and verifies their contents before applying `engine/delusion.patch`. The second manifest checks the result. The open-source menu HLSL is compiled locally with DXC. The portable Rust audio decoder is used. A local format table is verified at setup and again by the runtime.

The default build folder is `%LOCALAPPDATA%\Delusion\build\rc1`. For a pre-downloaded source archive, use this example. Offline compilation also requires a populated Cargo cache, the pinned Rust toolchain and the Windows tools.

```powershell
.\BuildEngine.exe --source 'D:\Sources\larp-more-better-v0.6.3.zip' --check --offline
.\BuildEngine.exe --source 'D:\Sources\larp-more-better-v0.6.3.zip' --offline
```

Use an empty destination for a new installation. The source check does not install an engine. The Windows package requires separate library installation from the launcher's setup screen. Setup does not change persistent execution policies. If your organisation restricts scripts, use an approved build environment.

## Verification

```powershell
cargo test --locked --manifest-path launcher/Cargo.toml
.\tools\test-delusion.ps1 -Package .
```

The package check exercises launch settings, cancellation and the engine settings bridge using a temporary test directory. It does not launch a game. Do not commit locally generated files. For release checksums, compare `certutil -hashfile Delusion-2.0.0-rc.1-win64.zip SHA256` with the SHA-256 in the release assets.
