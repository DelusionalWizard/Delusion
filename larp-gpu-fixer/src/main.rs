mod i18n;

use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE_D3D12_OPTIONS12, D3D12_FEATURE_DATA_D3D12_OPTIONS12, D3D12CreateDevice, ID3D12Device,
    ID3D12Device10,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1, IDXGIFactory4,
};
use windows::core::{IUnknown, Interface};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, REG_SZ, RegCloseKey, RegCreateKeyW, RegSetValueExW};

struct AdapterProbe {
    index: u32,
    name: String,
    vendor_id: u32,
    vram_mb: u64,
    software: bool,
    device_ok: bool,
    enhanced_barriers: bool,
    device10: bool,
    error: Option<String>,
}

fn to_wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn wait_for_enter() {
    print!("{}", i18n::text("press_enter"));
    let _ = io::stdout().flush();
    let mut line = String::new();
    let _ = io::stdin().read_line(&mut line);
}

fn prompt_line(prompt: &str) -> String {
    print!("{prompt}");
    let _ = io::stdout().flush();
    let mut line = String::new();
    let _ = io::stdin().read_line(&mut line);
    line.trim().trim_matches('"').to_owned()
}

fn prompt_yes_no(prompt: &str) -> bool {
    let ans = prompt_line(prompt);
    ans.is_empty()
        || ans.eq_ignore_ascii_case("y")
        || ans.eq_ignore_ascii_case("yes")
        || ans == "是"
}

fn strip_extended_prefix(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p
    }
}

/// Normalizes any user-supplied path (root Larp dir, `bin\`, or `larp.exe`) to `(root_dir, bin_dir)`.
fn resolve_larp_dirs(candidate: &Path) -> Option<(PathBuf, PathBuf)> {
    let abs = strip_extended_prefix(fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_path_buf()));
    if abs.is_file() {
        let parent = abs.parent()?;
        if parent.file_name().is_some_and(|n| n.eq_ignore_ascii_case("bin")) {
            let root = parent.parent()?;
            return Some((root.to_path_buf(), parent.to_path_buf()));
        }
        return Some((parent.to_path_buf(), parent.to_path_buf()));
    }
    if abs.join("bin").join("larp.exe").is_file() || abs.join("bin").join("larp-switch.exe").is_file() {
        return Some((abs.clone(), abs.join("bin")));
    }
    if (abs.join("larp.exe").is_file() || abs.join("larp-switch.exe").is_file())
        && abs.file_name().is_some_and(|n| n.eq_ignore_ascii_case("bin"))
    {
        return Some((abs.parent()?.to_path_buf(), abs));
    }
    if abs.join("larp.exe").is_file() {
        return Some((abs.clone(), abs));
    }
    None
}

fn find_larp_dirs(args: &[String]) -> Option<(PathBuf, PathBuf)> {
    for arg in args {
        if arg.starts_with("--") {
            continue;
        }
        let p = PathBuf::from(arg);
        if let Some(found) = resolve_larp_dirs(&p) {
            return Some(found);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        if let Some(found) = resolve_larp_dirs(dir) {
            return Some(found);
        }
        if let Some(parent) = dir.parent()
            && let Some(found) = resolve_larp_dirs(parent)
        {
            return Some(found);
        }
    }
    if let Ok(cwd) = std::env::current_dir()
        && let Some(found) = resolve_larp_dirs(&cwd)
    {
        return Some(found);
    }
    None
}

/// Parses `game_dir` from `options.ini` or reads `game-dir.txt`.
fn parse_game_dir(root: &Path) -> Option<PathBuf> {
    if let Ok(text) = fs::read_to_string(root.join("options.ini")) {
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') || line.starts_with(';') || line.is_empty() {
                continue;
            }
            if let Some((k, v)) = line.split_once('=')
                && k.trim().eq_ignore_ascii_case("game_dir")
            {
                let val = v.trim().trim_matches('"');
                if !val.is_empty() {
                    let p = PathBuf::from(val);
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    if let Ok(text) = fs::read_to_string(root.join("game-dir.txt")) {
        let val = text.trim().trim_matches('"');
        if !val.is_empty() {
            let p = PathBuf::from(val);
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

fn unblock_downloaded_files(dir: &Path) -> usize {
    let mut unblocked = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !name.eq_ignore_ascii_case("cache")
                    && !name.eq_ignore_ascii_case("data")
                    && !name.eq_ignore_ascii_case("logs")
                {
                    stack.push(path);
                }
            } else if path.is_file() {
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if matches!(ext.to_ascii_lowercase().as_str(), "exe" | "dll" | "cmd" | "ps1") {
                    let mut ads = path.as_os_str().to_os_string();
                    ads.push(":Zone.Identifier");
                    let ads_path = PathBuf::from(ads);
                    if ads_path.exists() && fs::remove_file(&ads_path).is_ok() {
                        unblocked += 1;
                    }
                }
            }
        }
    }
    unblocked
}

fn probe_adapters() -> Result<Vec<AdapterProbe>, String> {
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|e| format!("CreateDXGIFactory2 failed: {e}"))?;
    let mut out = Vec::new();
    let mut idx = 0;
    loop {
        let adapter: IDXGIAdapter1 = match unsafe { factory.EnumAdapters1(idx) } {
            Ok(a) => a,
            Err(_) => break,
        };
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            idx += 1;
            continue;
        };
        let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
        let name = String::from_utf16_lossy(&desc.Description[..end]);
        let software = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0;

        let unk: IUnknown = adapter.cast().map_err(|e| format!("cast IUnknown: {e}"))?;
        let mut device: Option<ID3D12Device> = None;
        let create_res = unsafe { D3D12CreateDevice(&unk, D3D_FEATURE_LEVEL_12_0, &mut device) };
        let (device_ok, enhanced_barriers, device10, error) = match (create_res, device) {
            (Ok(()), Some(dev)) => {
                let mut opts = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
                let opts_ok = unsafe {
                    dev.CheckFeatureSupport(
                        D3D12_FEATURE_D3D12_OPTIONS12,
                        (&raw mut opts).cast(),
                        size_of_val(&opts) as u32,
                    )
                    .is_ok()
                };
                let eb = opts_ok && opts.EnhancedBarriersSupported.as_bool();
                let d10 = dev.cast::<ID3D12Device10>().is_ok();
                (true, eb, d10, None)
            }
            (Err(e), _) => (false, false, false, Some(e.to_string())),
            _ => (false, false, false, Some("null device".to_owned())),
        };

        out.push(AdapterProbe {
            index: idx,
            name,
            vendor_id: desc.VendorId,
            vram_mb: (desc.DedicatedVideoMemory as u64) >> 20,
            software,
            device_ok,
            enhanced_barriers,
            device10,
            error,
        });
        idx += 1;
    }
    Ok(out)
}

fn gpu_pref_value(high_perf: bool) -> &'static str {
    if high_perf { "GpuPreference=2;" } else { "GpuPreference=0;" }
}

/// Writes Windows per-app High Performance GPU preference (`GpuPreference=2;`) to HKCU.
fn set_high_performance_gpu(exe_path: &Path) -> Result<(), String> {
    let subkey = to_wide(OsStr::new(r"Software\Microsoft\DirectX\UserGpuPreferences"));
    let mut hkey: HKEY = std::ptr::null_mut();
    let status = unsafe { RegCreateKeyW(HKEY_CURRENT_USER, subkey.as_ptr(), &mut hkey) };
    if status != ERROR_SUCCESS {
        return Err(i18n::format("reg.create_failed", &[&status]));
    }

    let val_name = to_wide(exe_path.as_os_str());
    let val_data = to_wide(OsStr::new(gpu_pref_value(true)));
    let byte_len = (val_data.len() * size_of::<u16>()) as u32;
    let set_status = unsafe { RegSetValueExW(hkey, val_name.as_ptr(), 0, REG_SZ, val_data.as_ptr().cast(), byte_len) };
    unsafe { RegCloseKey(hkey) };
    if set_status != ERROR_SUCCESS {
        return Err(i18n::format("reg.set_failed", &[&set_status]));
    }
    Ok(())
}

fn try_run_nv_cmd(exe: &Path, args: &[&str]) -> io::Result<std::process::Output> {
    Command::new(exe).args(args).output()
}

fn run_elevated(exe: &Path, args: &[&str]) -> Result<i32, String> {
    let arg_list = args.join(" ");
    let script = format!(
        "$p = Start-Process -FilePath '{}' -ArgumentList '{}' -Verb RunAs -PassThru -Wait; exit $p.ExitCode",
        exe.to_string_lossy().replace('\'', "''"),
        arg_list.replace('\'', "''")
    );
    let status = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script])
        .status()
        .map_err(|e| i18n::format("elevated.start_failed", &[&e]))?;
    Ok(status.code().unwrap_or(1))
}

fn configured_shader_heap(status: &str, exe: &str) -> Option<u32> {
    status.lines().find_map(|line| {
        let (name, profile) = line.split_once(": profile ")?;
        if !name.eq_ignore_ascii_case(exe) {
            return None;
        }
        let (_, value) = profile.rsplit_once(", shader heap ")?;
        let (mb, _) = value.split_once(" MiB")?;
        mb.parse::<u32>().ok().filter(|&mb| mb > 512)
    })
}

fn apply_nvidia_shader_heap(larp_exe: &Path) {
    println!("{}", i18n::text("heap.checking"));
    if let (Some(exe), Ok(status)) = (larp_exe.file_name().and_then(|n| n.to_str()), try_run_nv_cmd(larp_exe, &["nv-profile"]))
        && status.status.success()
        && let Some(mb) = configured_shader_heap(&String::from_utf8_lossy(&status.stdout), exe)
    {
        println!("{}", i18n::format("heap.keep_existing", &[&mb, &exe]));
        return;
    }
    // Try `nv-profile --mb 2048` (community forks) first, then `nvprofile` (upstream larp).
    for candidate in [&["nv-profile", "--mb", "2048"][..], &["nvprofile"][..]] {
        match try_run_nv_cmd(larp_exe, candidate) {
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                let stdout = String::from_utf8_lossy(&out.stdout);
                let code = out.status.code().unwrap_or(1);
                if code == 2 && (stderr.contains("unexpected argument") || stderr.contains("unrecognized subcommand")) {
                    continue;
                }
                let needs_admin = code == 2
                    || (code != 0
                        && (stderr.to_ascii_lowercase().contains("administrator")
                            || stdout.to_ascii_lowercase().contains("administrator")));
                match code {
                    0 => {
                        println!("{}", i18n::text("heap.already_configured"));
                        if !stdout.trim().is_empty() {
                            println!("       {}", stdout.trim());
                        }
                        return;
                    }
                    3 => {
                        println!("{}", i18n::text("heap.no_action"));
                        return;
                    }
                    _ if needs_admin => {
                        println!("{}", i18n::text("heap.admin_needed"));
                        if prompt_yes_no(i18n::text("heap.prompt")) {
                            match run_elevated(larp_exe, candidate) {
                                Ok(0) => println!("{}", i18n::text("heap.applied")),
                                Ok(c) => println!("{}", i18n::format("elevated.code", &[&c])),
                                Err(e) => println!("{}", i18n::format("elevated.cancelled", &[&e])),
                            }
                        } else {
                            println!("{}", i18n::format("heap.skipped", &[&larp_exe.display(), &candidate.join(" ")]));
                        }
                        return;
                    }
                    other => {
                        println!(
                            "{}",
                            i18n::format("heap.returned", &[&larp_exe.display(), &candidate.join(" "), &other, &stderr.trim()])
                        );
                        return;
                    }
                }
            }
            Err(e) => {
                println!("{}", i18n::format("heap.unlaunchable", &[&larp_exe.display(), &e]));
                return;
            }
        }
    }
    println!("{}", i18n::format("heap.no_subcommand", &[&larp_exe.display()]));
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let no_pause = args.iter().any(|a| a == "--no-pause");
    // `--lang zh-CN` (or `--lang=zh-CN`) names the language; every other argument names a folder.
    let mut lang: Option<String> = None;
    let mut folders = Vec::new();
    let mut rest = args.into_iter();
    while let Some(arg) = rest.next() {
        if arg == "--lang" {
            lang = rest.next();
        } else if let Some(tag) = arg.strip_prefix("--lang=") {
            lang = Some(tag.to_owned());
        } else {
            folders.push(arg);
        }
    }
    i18n::initialize(lang.as_deref());
    println!("{}", i18n::text("title"));
    println!("{}", i18n::format("runtime.language", &[&i18n::language(), &i18n::language_name()]));
    println!();

    let (root, bin) = match find_larp_dirs(&folders) {
        Some(dirs) => dirs,
        None => {
            if no_pause {
                println!("{}", i18n::text("runtime.no_folder"));
                std::process::exit(1);
            }
            let input = prompt_line(i18n::text("runtime.prompt_folder"));
            match resolve_larp_dirs(Path::new(&input)) {
                Some(dirs) => dirs,
                None => {
                    println!("{}", i18n::format("runtime.not_found", &[&input]));
                    wait_for_enter();
                    std::process::exit(1);
                }
            }
        }
    };

    println!("{}", i18n::format("runtime.root", &[&root.display()]));
    println!("{}", i18n::format("bin_folder", &[&bin.display()]));

    // 1. Check required runtime DLLs and unblock downloaded files.
    println!("{}", i18n::text("required.checking"));
    let unblocked = unblock_downloaded_files(&root);
    if unblocked > 0 {
        println!("{}", i18n::format("required.unblocked", &[&unblocked]));
    }
    let required = [
        ("larp.exe", bin.join("larp.exe")),
        ("SDL3.dll", bin.join("SDL3.dll")),
        ("D3D12\\D3D12Core.dll", bin.join("D3D12").join("D3D12Core.dll")),
    ];
    let mut missing_files = Vec::new();
    for (label, path) in &required {
        if path.is_file() {
            println!("{}", i18n::format("files.found", &[label]));
        } else {
            println!("{}", i18n::format("files.missing", &[label, &path.display()]));
            missing_files.push((*label, path.clone()));
        }
    }
    if !missing_files.is_empty() {
        println!("{}", i18n::text("action_needed.bin_incomplete"));
    }

    // 2. Set High-Performance GPU preference for executables.
    println!("{}", i18n::text("gpu_pref.setting"));
    let mut exes = Vec::new();
    for name in ["larp.exe", "larp-switch.exe"] {
        let p = bin.join(name);
        if p.is_file() {
            exes.push(p);
        }
    }
    if let Some(game_dir) = parse_game_dir(&root) {
        let game_exe = game_dir.join("game_scarlett_master.exe");
        if game_exe.is_file() {
            exes.push(game_exe);
        }
    }
    for exe in &exes {
        match set_high_performance_gpu(exe) {
            Ok(()) => println!("{}", i18n::format("gpu_pref.applied", &[&exe.display()])),
            Err(e) => println!("{}", i18n::format("gpu_pref.failed", &[&exe.display(), &e])),
        }
    }

    // 3. Probe GPUs and D3D12 Enhanced Barriers support.
    println!("{}", i18n::text("probe.checking"));
    let mut has_nvidia = false;
    let mut any_eb = false;
    match probe_adapters() {
        Ok(adapters) => {
            for a in &adapters {
                if a.vendor_id == 0x10DE {
                    has_nvidia = true;
                }
                if !a.software && a.enhanced_barriers && a.device10 {
                    any_eb = true;
                }
                let kind = if a.software { i18n::text("adapter.kind.software") } else { i18n::text("adapter.kind.hardware") };
                let vendor = match a.vendor_id {
                    0x10DE => "NVIDIA",
                    0x1002 => "AMD",
                    0x8086 => "Intel",
                    _ => i18n::text("adapter.other"),
                };
                println!(
                    "{}",
                    i18n::format(
                        "adapter.line",
                        &[
                            &a.index,
                            &a.name,
                            &vendor,
                            &kind,
                            &a.vram_mb,
                            &i18n::text(if a.device_ok { "device.ok" } else { "device.fail" }),
                            &i18n::text(if a.enhanced_barriers { "answer.yes" } else { "answer.no" }),
                            &i18n::text(if a.device10 { "answer.yes" } else { "answer.no" }),
                        ]
                    )
                );
                if let Some(err) = &a.error {
                    println!("{}", i18n::format("adapter.error", &[&err]));
                }
            }
            if !any_eb {
                println!("{}", i18n::text("probe.no_eb"));
                println!("{}", i18n::text("probe.driver_hint"));
                println!("{}", i18n::text("probe.windows_hint"));
                println!("{}", i18n::text("probe.agility_hint"));
            }
        }
        Err(e) => println!("{}", i18n::format("adapter.probe_failed", &[&e])),
    }

    // 4. NVIDIA Shader Heap Profile.
    let larp_exe = bin.join("larp.exe");
    if has_nvidia && larp_exe.is_file() {
        if no_pause {
            println!("{}", i18n::text("heap.skipped_no_pause"));
        } else {
            apply_nvidia_shader_heap(&larp_exe);
        }
    } else if !has_nvidia {
        println!("{}", i18n::text("heap.no_nvidia"));
    }

    println!("{}", i18n::text("summary.title"));
    if missing_files.is_empty() {
        println!("{}", i18n::text("summary.all_good"));
    } else {
        println!("{}", i18n::text("summary.missing"));
    }
    if !no_pause {
        wait_for_enter();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_heap_check_keeps_a_tuned_value_for_the_actual_launcher() {
        let status = "another.exe: profile \"Other\", shader heap 2048 MiB (0x80000000)\n\
                      larp.exe: profile \"Larp\", shader heap 1024 MiB (0x40000000)";
        assert_eq!(configured_shader_heap(status, "LARP.EXE"), Some(1024));
        assert_eq!(configured_shader_heap(status, "larp-switch.exe"), None);
        assert_eq!(configured_shader_heap("larp.exe: profile \"Larp\", shader heap 512 MiB (0x20000000)", "larp.exe"), None);
        assert_eq!(configured_shader_heap("larp.exe: in no profile, shader heap not set (the driver's 512 MiB)", "larp.exe"), None);
    }

    #[test]
    fn gpu_preference_strings_match_windows_spec() {
        assert_eq!(gpu_pref_value(true), "GpuPreference=2;");
        assert_eq!(gpu_pref_value(false), "GpuPreference=0;");
    }

    #[test]
    fn resolves_root_and_bin_folders() {
        let base = std::env::temp_dir().join("larp_gpu_fixer_test_dir");
        let bin = base.join("bin");
        let _ = fs::create_dir_all(&bin);
        let exe = bin.join("larp.exe");
        let _ = fs::write(&exe, b"");

        let (r1, b1) = resolve_larp_dirs(&base).expect("root dir");
        assert_eq!(fs::canonicalize(&r1).unwrap(), fs::canonicalize(&base).unwrap());
        assert_eq!(fs::canonicalize(&b1).unwrap(), fs::canonicalize(&bin).unwrap());

        let (r2, b2) = resolve_larp_dirs(&exe).expect("exe path");
        assert_eq!(r2, strip_extended_prefix(fs::canonicalize(&base).unwrap()));
        assert_eq!(b2, strip_extended_prefix(fs::canonicalize(&bin).unwrap()));
        assert!(!r2.to_string_lossy().starts_with(r"\\?\"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn strips_win32_extended_path_prefix() {
        assert_eq!(
            strip_extended_prefix(PathBuf::from(r"\\?\C:\Games\Larp")),
            PathBuf::from(r"C:\Games\Larp")
        );
        assert_eq!(
            strip_extended_prefix(PathBuf::from(r"\\?\UNC\server\share\Larp")),
            PathBuf::from(r"\\server\share\Larp")
        );
    }
}
