//! Desktop actions, INI import/export dialogs, safe cache clearing,
//! official SDK downloads (SHA-256 + Authenticode), and process launching.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::process::{Child, Command};

use anyhow::{Context, Result, bail};

use crate::config::{BudgetSelection, ConsoleSelection, FrameGenBackend, TriState, WarmMode};
use crate::detect::{GpuInfo, recommend_profile};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const AGILITY_VERSION: &str = "1.620.2";
const AGILITY_URL: &str = "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/1.620.2/microsoft.direct3d.d3d12.1.620.2.nupkg";
const AGILITY_SHA256: &str = "70489669C2BBEAF318B62D72B0AC3E753D521387BFC848C9763791C4E920BFCC";

const SDL3_URL: &str = "https://github.com/libsdl-org/SDL/releases/download/release-3.4.0/SDL3-3.4.0-win32-x64.zip";
const SDL3_SHA256: &str = "FDB00563E2A17E7125681DA0E8B06AFCC7E0EF7AB73B7EDCD8F2F7BD0AE73D3E";

const STREAMLINE_URL: &str = "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip";
const STREAMLINE_SHA256: &str = "32041E51DB0CAB709A271B72A352281B690C2ABBD669A827809401A5DD23956B";

const CACHE_SUBDIRS: [&str; 3] = ["shaders", "images", "dstorage"];
const PIPELINES_SUBDIR: &str = "pipelines";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheUsage {
    pub clearable_bytes: u64,
    pub pipelines_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

const NVIDIA_DLSS_FILES: [(&str, &str, u64, &str); 1] = [(
    "nvngx_dlss.dll",
    "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel/nvngx_dlss.dll",
    58_962_000,
    "D00B5B0AB29C3CA101B70C3A5ECB3A01B7EF33766A3383A28A18623083E6123E",
)];

const AMD_FSR_FILES: [(&str, &str, u64, &str); 3] = [
    (
        "amd_fidelityfx_loader_dx12.dll",
        "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX/signedbin/amd_fidelityfx_loader_dx12.dll",
        42_000,
        "E2191D3C0828BE45EB8AFFD4E3EC0378F2293ADC345B772A7170EDCF3B021ECB",
    ),
    (
        "amd_fidelityfx_upscaler_dx12.dll",
        "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX/signedbin/amd_fidelityfx_upscaler_dx12.dll",
        57_660_000,
        "AAD4FCCCCB29084A655F9A4F9F613BD22C8C03FB4A0F8840148CC6543B4CCACE",
    ),
    (
        "amd_fidelityfx_framegeneration_dx12.dll",
        "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX/signedbin/amd_fidelityfx_framegeneration_dx12.dll",
        29_670_000,
        "E6843252F58B0341A0D80F6A20BC0D840643EE95BC48C22CAC08745344577BB6",
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevationOutcome {
    Success,
    Cancelled,
}

pub fn pick_folder(initial: Option<&Path>) -> Option<PathBuf> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
        IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
    };
    use windows::core::PCWSTR;

    unsafe {
        let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let initialized = co_hr.is_ok();
        let result = (|| -> Option<PathBuf> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(opts | FOS_PICKFOLDERS | FOS_PATHMUSTEXIST | FOS_FORCEFILESYSTEM)
                .ok()?;
            if let Some(dir) = initial.filter(|d| d.is_dir()) {
                let wide = to_wide(dir.as_os_str());
                if let Ok(item) =
                    SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None)
                {
                    let _ = dialog.SetFolder(&item);
                }
            }
            if dialog.Show(None).is_err() {
                return None;
            }
            let item = dialog.GetResult().ok()?;
            let raw_path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = PathBuf::from(raw_path.to_string().ok()?);
            CoTaskMemFree(Some(raw_path.0.cast()));
            Some(path)
        })();
        if initialized {
            CoUninitialize();
        }
        result
    }
}

pub fn pick_open_ini(initial_dir: Option<&Path>) -> Option<PathBuf> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, IShellItem,
        SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
    };
    use windows::core::{PCWSTR, w};

    unsafe {
        let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let initialized = co_hr.is_ok();
        let result = (|| -> Option<PathBuf> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(opts | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)
                .ok()?;
            let spec = [COMDLG_FILTERSPEC {
                pszName: w!("INI files (*.ini)"),
                pszSpec: w!("*.ini"),
            }];
            let _ = dialog.SetFileTypes(&spec);
            if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
                let wide = to_wide(dir.as_os_str());
                if let Ok(item) =
                    SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None)
                {
                    let _ = dialog.SetFolder(&item);
                }
            }
            if dialog.Show(None).is_err() {
                return None;
            }
            let item = dialog.GetResult().ok()?;
            let raw_path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = PathBuf::from(raw_path.to_string().ok()?);
            CoTaskMemFree(Some(raw_path.0.cast()));
            Some(path)
        })();
        if initialized {
            CoUninitialize();
        }
        result
    }
}

pub fn pick_save_ini(initial_dir: Option<&Path>, default_name: &str) -> Option<PathBuf> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FileSaveDialog, IFileSaveDialog, IShellItem,
        SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
    };
    use windows::core::{PCWSTR, w};

    unsafe {
        let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let initialized = co_hr.is_ok();
        let result = (|| -> Option<PathBuf> {
            let dialog: IFileSaveDialog =
                CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(opts | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM)
                .ok()?;
            let spec = [COMDLG_FILTERSPEC {
                pszName: w!("INI files (*.ini)"),
                pszSpec: w!("*.ini"),
            }];
            let _ = dialog.SetFileTypes(&spec);
            let _ = dialog.SetDefaultExtension(w!("ini"));
            let name_w: Vec<u16> = default_name.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = dialog.SetFileName(PCWSTR(name_w.as_ptr()));
            if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
                let wide = to_wide(dir.as_os_str());
                if let Ok(item) =
                    SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None)
                {
                    let _ = dialog.SetFolder(&item);
                }
            }
            if dialog.Show(None).is_err() {
                return None;
            }
            let item = dialog.GetResult().ok()?;
            let raw_path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = PathBuf::from(raw_path.to_string().ok()?);
            CoTaskMemFree(Some(raw_path.0.cast()));
            Some(path)
        })();
        if initialized {
            CoUninitialize();
        }
        result
    }
}

pub fn open_folder(path: &Path) -> Result<()> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{PCWSTR, w};

    if !path.exists() {
        fs::create_dir_all(path).with_context(|| format!("creating {}", path.display()))?;
    }
    let wide = to_wide(path.as_os_str());
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        bail!("failed to open folder {}", path.display());
    }
    Ok(())
}

pub fn measure_cache_usage(cache_dir: &Path) -> CacheUsage {
    let mut clearable_bytes = 0u64;
    for sub in CACHE_SUBDIRS {
        clearable_bytes =
            clearable_bytes.saturating_add(dir_size_recursive(&cache_dir.join(sub)));
    }
    let pipelines_bytes = dir_size_recursive(&cache_dir.join(PIPELINES_SUBDIR));
    CacheUsage {
        clearable_bytes,
        pipelines_bytes,
    }
}

fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn dir_size_recursive(dir: &Path) -> u64 {
    let Ok(root_meta) = fs::symlink_metadata(dir) else {
        return 0;
    };
    if is_reparse_or_symlink(&root_meta) || !root_meta.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if is_reparse_or_symlink(&meta) {
            continue;
        }
        if meta.is_dir() {
            total = total.saturating_add(dir_size_recursive(&path));
        } else if meta.is_file() {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

fn format_prefix(prefix: Prefix<'_>) -> String {
    match prefix {
        Prefix::VerbatimDisk(d) | Prefix::Disk(d) => {
            format!("disk:{}", (d as char).to_ascii_lowercase())
        }
        Prefix::VerbatimUNC(srv, share) | Prefix::UNC(srv, share) => {
            format!(
                "unc:{}:{}",
                srv.to_string_lossy().to_lowercase(),
                share.to_string_lossy().to_lowercase()
            )
        }
        Prefix::Verbatim(s) => format!("verbatim:{}", s.to_string_lossy().to_lowercase()),
        Prefix::DeviceNS(s) => format!("dev:{}", s.to_string_lossy().to_lowercase()),
    }
}

fn push_components_into(parts: &mut Vec<String>, path: &Path, min_len: usize) -> Result<()> {
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => {
                if parts.is_empty() {
                    parts.push(format_prefix(p.kind()));
                }
            }
            Component::RootDir => {
                if parts.is_empty() {
                    parts.push("/".to_owned());
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if parts.len() <= min_len {
                    bail!("path escapes its root: {}", path.display());
                }
                parts.pop();
            }
            Component::Normal(seg) => {
                let s = seg.to_string_lossy().to_lowercase();
                #[cfg(windows)]
                let s = s.trim_end_matches(['.', ' ']).to_owned();
                parts.push(s);
            }
        }
    }
    Ok(())
}

fn normalize_path_components(path: &Path) -> Result<Vec<String>> {
    if path.as_os_str().is_empty() {
        bail!("path is empty");
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .context("reading current working directory")?
            .join(path)
    };
    let mut parts = Vec::new();
    push_components_into(&mut parts, &abs, 1)?;
    if parts.is_empty() {
        bail!("path has no components: {}", path.display());
    }
    Ok(parts)
}

fn resolve_path_components(path: &Path, label: &str) -> Result<Vec<String>> {
    if path.as_os_str().is_empty() {
        bail!("{label} path is empty");
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .with_context(|| format!("resolving {label}"))?
            .join(path)
    };

    let mut cur = abs.clone();
    let mut tail: Vec<PathBuf> = Vec::new();
    loop {
        match fs::symlink_metadata(&cur) {
            Ok(_) => {
                let canon = fs::canonicalize(&cur).with_context(|| {
                    format!(
                        "refusing to clear cache: {label} contains an unresolvable or broken link/junction ({})",
                        cur.display()
                    )
                })?;
                let mut parts = Vec::new();
                push_components_into(&mut parts, &canon, 1)?;
                let anchor_len = parts.len().min(1);
                for seg in tail.into_iter().rev() {
                    push_components_into(&mut parts, &seg, anchor_len)?;
                }
                return Ok(parts);
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let Some(name) = cur.file_name() else {
                    break;
                };
                tail.push(PathBuf::from(name));
                let Some(parent) = cur.parent() else {
                    break;
                };
                cur = parent.to_path_buf();
            }
            Err(err) => {
                return Err(err).with_context(|| {
                    format!(
                        "refusing to clear cache: failed to inspect {label} ({})",
                        cur.display()
                    )
                });
            }
        }
    }

    normalize_path_components(&abs)
}

fn paths_overlap(a: &[String], b: &[String]) -> bool {
    !a.is_empty() && !b.is_empty() && (a.starts_with(b) || b.starts_with(a))
}

fn ensure_no_reparse_in_tree(dir: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(dir)
        .with_context(|| format!("inspecting {}", dir.display()))?;
    if is_reparse_or_symlink(&meta) {
        bail!("refusing to traverse or remove link/junction {}", dir.display());
    }
    if !meta.is_dir() {
        return Ok(());
    }
    let entries = fs::read_dir(dir)
        .with_context(|| format!("reading directory {}", dir.display()))?;
    for entry in entries {
        let entry = entry.with_context(|| format!("reading entry in {}", dir.display()))?;
        let child = entry.path();
        let child_meta = fs::symlink_metadata(&child)
            .with_context(|| format!("inspecting {}", child.display()))?;
        if is_reparse_or_symlink(&child_meta) {
            bail!(
                "refusing to remove cache folder containing link/junction {}",
                child.display()
            );
        }
        if child_meta.is_dir() {
            ensure_no_reparse_in_tree(&child)?;
        }
    }
    Ok(())
}

pub fn clear_cache(cache_dir: &Path, data_dir: &Path, game_dir: Option<&Path>) -> Result<u64> {
    if cache_dir.as_os_str().is_empty() || cache_dir.parent().is_none() {
        bail!("refusing to clear an empty or root directory");
    }

    let cache_lex = normalize_path_components(cache_dir)?;
    let cache_res = resolve_path_components(cache_dir, "cache folder")?;
    if cache_lex.len() <= 1 || cache_res.len() <= 1 {
        bail!("refusing to clear a root directory");
    }

    let mut protected: Vec<(&str, Vec<String>, Vec<String>)> = vec![(
        "save/data folder",
        normalize_path_components(data_dir)?,
        resolve_path_components(data_dir, "save/data folder")?,
    )];
    if let Some(game) = game_dir {
        protected.push((
            "game folder",
            normalize_path_components(game)?,
            resolve_path_components(game, "game folder")?,
        ));
    }

    for (label, prot_lex, prot_res) in &protected {
        if cache_lex.starts_with(prot_lex) || cache_res.starts_with(prot_res) {
            bail!("cache folder cannot be equal to or inside the {label}");
        }
    }

    let mut targets: Vec<PathBuf> = Vec::new();
    for sub in CACHE_SUBDIRS {
        let target = cache_dir.join(sub);
        let meta = match fs::symlink_metadata(&target) {
            Ok(m) => m,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => {
                return Err(err).with_context(|| format!("inspecting {}", target.display()));
            }
        };
        if is_reparse_or_symlink(&meta) {
            bail!("refusing to remove cache link/junction {}", target.display());
        }
        if !meta.is_dir() {
            continue;
        }

        ensure_no_reparse_in_tree(&target)?;

        let target_lex = normalize_path_components(&target)?;
        let target_res = resolve_path_components(&target, &format!("cache target {sub}"))?;
        for (label, prot_lex, prot_res) in &protected {
            if paths_overlap(&target_lex, prot_lex) || paths_overlap(&target_res, prot_res) {
                bail!(
                    "refusing to clear cache: target {} overlaps protected {label}",
                    target.display()
                );
            }
        }

        targets.push(target);
    }

    let mut freed = 0u64;
    for target in &targets {
        freed = freed.saturating_add(dir_size_recursive(target));
        fs::remove_dir_all(target)
            .with_context(|| format!("removing {}", target.display()))?;
    }
    Ok(freed)
}

pub fn format_bytes(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * MIB;
    if (bytes as f64) >= GIB {
        format!("{:.2} GiB", bytes as f64 / GIB)
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / MIB)
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NvProfileAction {
    SetMb(u32),
    Remove,
}

pub fn run_nv_profile_elevated(larp_exe: &Path, action: NvProfileAction) -> Result<ElevationOutcome> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
    use windows::core::{PCWSTR, w};

    let exe_w = to_wide(larp_exe.as_os_str());
    let params = match action {
        NvProfileAction::SetMb(1024 | 2048) => {
            let NvProfileAction::SetMb(mb) = action else {
                unreachable!()
            };
            format!("nv-profile --mb {mb}")
        }
        NvProfileAction::SetMb(other) => bail!("unsupported NVIDIA shader heap size: {other} MiB"),
        NvProfileAction::Remove => "nv-profile --remove".to_owned(),
    };
    let params_w: Vec<u16> = params.encode_utf16().chain(std::iter::once(0)).collect();
    let dir_w = larp_exe.parent().map(|d| to_wide(d.as_os_str()));

    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        hwnd: Default::default(),
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe_w.as_ptr()),
        lpParameters: PCWSTR(params_w.as_ptr()),
        lpDirectory: dir_w
            .as_ref()
            .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        nShow: SW_HIDE.0,
        hInstApp: Default::default(),
        lpIDList: std::ptr::null_mut(),
        lpClass: PCWSTR::null(),
        hkeyClass: Default::default(),
        dwHotKey: 0,
        Anonymous: unsafe { std::mem::zeroed() },
        hProcess: Default::default(),
    };

    let ok = unsafe { ShellExecuteExW(&mut info) };
    if let Err(err) = ok {
        let code = unsafe { GetLastError() };
        if code == ERROR_CANCELLED || err.code() == ERROR_CANCELLED.to_hresult() {
            return Ok(ElevationOutcome::Cancelled);
        }
        return Err(err).context("ShellExecuteExW runas failed");
    }

    if !info.hProcess.is_invalid() {
        let wait = unsafe { WaitForSingleObject(info.hProcess, INFINITE) };
        let mut exit_code = 1u32;
        if wait == WAIT_OBJECT_0 {
            let _ = unsafe { GetExitCodeProcess(info.hProcess, &mut exit_code) };
        }
        let _ = unsafe { CloseHandle(info.hProcess) };
        if exit_code != 0 {
            bail!("elevated `larp {params}` exited with code {exit_code}");
        }
    }
    Ok(ElevationOutcome::Success)
}

fn sha256_hex(bytes: &[u8]) -> Result<String> {
    use windows::Win32::Security::Cryptography::{
        BCRYPT_ALG_HANDLE, BCRYPT_HASH_HANDLE, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS,
        BCRYPT_SHA256_ALGORITHM, BCryptCloseAlgorithmProvider, BCryptCreateHash, BCryptDestroyHash,
        BCryptFinishHash, BCryptHashData, BCryptOpenAlgorithmProvider,
    };

    unsafe {
        let mut alg = BCRYPT_ALG_HANDLE::default();
        BCryptOpenAlgorithmProvider(
            &mut alg,
            BCRYPT_SHA256_ALGORITHM,
            None,
            BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
        )
            .ok()
            .context("BCryptOpenAlgorithmProvider(SHA256) failed")?;
        let mut hash = BCRYPT_HASH_HANDLE::default();
        let res = (|| -> Result<String> {
            BCryptCreateHash(alg, &mut hash, None, None, 0)
                .ok()
                .context("BCryptCreateHash failed")?;
            BCryptHashData(hash, bytes, 0)
                .ok()
                .context("BCryptHashData failed")?;
            let mut digest = [0u8; 32];
            BCryptFinishHash(hash, &mut digest, 0)
                .ok()
                .context("BCryptFinishHash failed")?;
            let mut out = String::with_capacity(64);
            for b in digest {
                out.push_str(&format!("{b:02X}"));
            }
            Ok(out)
        })();
        if !hash.is_invalid() {
            let _ = BCryptDestroyHash(hash);
        }
        let _ = BCryptCloseAlgorithmProvider(alg, 0);
        res
    }
}

fn verify_sha256(bytes: &[u8], expected_upper: &str, label: &str) -> Result<()> {
    let actual = sha256_hex(bytes)?;
    if !actual.eq_ignore_ascii_case(expected_upper) {
        bail!("{label} SHA-256 mismatch: expected {expected_upper}, got {actual}");
    }
    Ok(())
}

pub fn install_agility_sdk(
    runtime_root: &Path,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<()> {
    let nupkg = download_url_with_progress(AGILITY_URL, &mut on_progress)?;
    verify_sha256(&nupkg, AGILITY_SHA256, "Agility SDK archive")?;
    let entries = extract_zip_entries(
        &nupkg,
        &[
            "build/native/bin/x64/d3d12core.dll",
            "build/native/bin/x64/d3d12sdklayers.dll",
        ],
    )?;

    let core_bytes = entries
        .get("build/native/bin/x64/d3d12core.dll")
        .context("D3D12Core.dll missing inside NuGet package")?;
    let layers_bytes = entries
        .get("build/native/bin/x64/d3d12sdklayers.dll")
        .context("d3d12SDKLayers.dll missing inside NuGet package")?;

    let files = [
        ("D3D12Core.dll", core_bytes.as_slice()),
        ("d3d12SDKLayers.dll", layers_bytes.as_slice()),
    ];
    stage_verify_and_install(runtime_root, "D3D12", &files, &["Microsoft"])
}

pub fn install_sdl3(
    runtime_root: &Path,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<()> {
    let zip_bytes = download_url_with_progress(SDL3_URL, &mut on_progress)?;
    verify_sha256(&zip_bytes, SDL3_SHA256, "SDL3 archive")?;
    let entries = extract_zip_entries(&zip_bytes, &["sdl3.dll"])?;
    let sdl_bytes = entries
        .get("sdl3.dll")
        .context("SDL3.dll missing inside archive")?;

    let staging = runtime_root.join(format!("sdl3.staging.{}", std::process::id()));
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    fs::create_dir_all(&staging)?;
    let res = (|| -> Result<()> {
        let src = staging.join("SDL3.dll");
        fs::write(&src, sdl_bytes)?;
        fs::create_dir_all(runtime_root)?;
        copy_atomic(&src, &runtime_root.join("SDL3.dll"))?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(&staging);
    res
}

pub fn install_nvidia_dlss(
    runtime_root: &Path,
    on_progress: impl FnMut(DownloadProgress),
) -> Result<PathBuf> {
    download_signed_bundle(runtime_root, "dlss", &NVIDIA_DLSS_FILES, &["NVIDIA"], on_progress)?;
    Ok(runtime_root.join("dlss"))
}

pub fn install_nvidia_streamline(
    runtime_root: &Path,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<PathBuf> {
    let zip_bytes = download_url_with_progress(STREAMLINE_URL, &mut on_progress)?;
    verify_sha256(&zip_bytes, STREAMLINE_SHA256, "Streamline archive")?;
    let wanted = [
        "bin/x64/sl.interposer.dll",
        "bin/x64/sl.common.dll",
        "bin/x64/sl.dlss_g.dll",
        "bin/x64/sl.reflex.dll",
        "bin/x64/sl.pcl.dll",
        "bin/x64/nvngx_dlssg.dll",
    ];
    let entries = extract_zip_entries(&zip_bytes, &wanted)?;
    let files_owned: Vec<(&str, &[u8])> = [
        ("sl.interposer.dll", "bin/x64/sl.interposer.dll"),
        ("sl.common.dll", "bin/x64/sl.common.dll"),
        ("sl.dlss_g.dll", "bin/x64/sl.dlss_g.dll"),
        ("sl.reflex.dll", "bin/x64/sl.reflex.dll"),
        ("sl.pcl.dll", "bin/x64/sl.pcl.dll"),
        ("nvngx_dlssg.dll", "bin/x64/nvngx_dlssg.dll"),
    ]
    .iter()
    .map(|&(name, key)| {
        let bytes = entries
            .get(key)
            .with_context(|| format!("{key} missing inside Streamline archive"))?;
        Ok((name, bytes.as_slice()))
    })
    .collect::<Result<Vec<_>>>()?;

    stage_verify_and_install(runtime_root, "streamline", &files_owned, &["NVIDIA"])?;
    Ok(runtime_root.join("streamline"))
}

pub fn install_amd_fsr(
    runtime_root: &Path,
    on_progress: impl FnMut(DownloadProgress),
) -> Result<PathBuf> {
    download_signed_bundle(
        runtime_root,
        "fsr",
        &AMD_FSR_FILES,
        &["Advanced Micro Devices", "AMD"],
        on_progress,
    )?;
    Ok(runtime_root.join("fsr"))
}

fn download_signed_bundle(
    runtime_root: &Path,
    folder_name: &str,
    specs: &[(&str, &str, u64, &str)],
    expected_signers: &[&str],
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<()> {
    let mut est_totals: Vec<u64> = specs.iter().map(|(_, _, est, _)| *est).collect();
    let mut completed_bytes = 0u64;
    let mut downloaded: Vec<(&str, Vec<u8>)> = Vec::with_capacity(specs.len());

    for (idx, &(file_name, url, _, expected_sha)) in specs.iter().enumerate() {
        let bytes = download_url_with_progress(url, &mut |p| {
            if let Some(real_total) = p.total_bytes {
                est_totals[idx] = real_total;
            }
            let overall_total: u64 = est_totals.iter().sum();
            on_progress(DownloadProgress {
                downloaded_bytes: completed_bytes.saturating_add(p.downloaded_bytes),
                total_bytes: Some(overall_total),
            });
        })
        .with_context(|| format!("downloading {file_name}"))?;

        verify_sha256(&bytes, expected_sha, file_name)?;
        est_totals[idx] = bytes.len() as u64;
        completed_bytes = completed_bytes.saturating_add(bytes.len() as u64);
        downloaded.push((file_name, bytes));
    }

    let refs: Vec<(&str, &[u8])> = downloaded
        .iter()
        .map(|(name, buf)| (*name, buf.as_slice()))
        .collect();
    stage_verify_and_install(runtime_root, folder_name, &refs, expected_signers)
}

fn stage_verify_and_install(
    runtime_root: &Path,
    folder_name: &str,
    files: &[(&str, &[u8])],
    expected_signers: &[&str],
) -> Result<()> {
    let staging = runtime_root.join(format!("{folder_name}.staging.{}", std::process::id()));
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    fs::create_dir_all(&staging).with_context(|| format!("creating {}", staging.display()))?;

    let verify_result = (|| -> Result<()> {
        let mut staged_paths = Vec::with_capacity(files.len());
        for &(name, bytes) in files {
            let p = staging.join(name);
            fs::write(&p, bytes).with_context(|| format!("writing {}", p.display()))?;
            verify_authenticode_signer(&p, expected_signers)?;
            staged_paths.push((name, p));
        }

        let final_dir = runtime_root.join(folder_name);
        fs::create_dir_all(&final_dir)
            .with_context(|| format!("creating {}", final_dir.display()))?;
        for (name, src) in staged_paths {
            copy_atomic(&src, &final_dir.join(name))?;
        }
        Ok(())
    })();

    let _ = fs::remove_dir_all(&staging);
    verify_result
}

fn copy_atomic(src: &Path, dst: &Path) -> Result<()> {
    let part = dst.with_extension("dll.part");
    fs::copy(src, &part).with_context(|| format!("copying {}", dst.display()))?;
    fs::rename(&part, dst).with_context(|| format!("renaming {}", dst.display()))?;
    Ok(())
}

pub fn parse_https_url(url: &str) -> Result<(&str, &str)> {
    let rest = url
        .strip_prefix("https://")
        .context("only HTTPS URLs are allowed")?;
    let (host, _) = rest.split_once('/').context("URL missing path component")?;
    if host.is_empty() {
        bail!("URL host is empty");
    }
    Ok((host, rest[host.len()..].trim()))
}

fn download_url_with_progress(
    url: &str,
    on_progress: &mut dyn FnMut(DownloadProgress),
) -> Result<Vec<u8>> {
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
    };

    let (host, path) = parse_https_url(url)?;
    let first = download_winhttp(host, path, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, on_progress);
    match first {
        Ok(bytes) => Ok(bytes),
        Err(first_err) => {
            download_winhttp(host, path, WINHTTP_ACCESS_TYPE_NO_PROXY, on_progress).with_context(
                || format!("automatic proxy failed ({first_err:#}); direct fallback failed"),
            )
        }
    }
}

fn download_winhttp(
    host: &str,
    path: &str,
    access: windows::Win32::Networking::WinHttp::WINHTTP_ACCESS_TYPE,
    on_progress: &mut dyn FnMut(DownloadProgress),
) -> Result<Vec<u8>> {
    use std::time::{Duration, Instant};
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS,
        WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
        WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    };
    use windows::core::{PCWSTR, w};

    struct HandleGuard(*mut core::ffi::c_void);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let agent: Vec<u16> = format!("larp-launcher/{AGILITY_VERSION}\0")
        .encode_utf16()
        .collect();
    let host_w: Vec<u16> = host.encode_utf16().chain(std::iter::once(0)).collect();
    let path_w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let session = HandleGuard(WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            access,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            bail!("WinHttpOpen failed");
        }

        let conn = HandleGuard(WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), 443, 0));
        if conn.0.is_null() {
            bail!("WinHttpConnect({host}) failed");
        }

        let req = HandleGuard(WinHttpOpenRequest(
            conn.0,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if req.0.is_null() {
            bail!("WinHttpOpenRequest failed");
        }

        let _ = WinHttpSetOption(
            Some(req.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS.to_ne_bytes()),
        );

        WinHttpSendRequest(req.0, None, None, 0, 0, 0).context("WinHttpSendRequest failed")?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut())
            .context("WinHttpReceiveResponse failed")?;

        let status_code: u32 = query_winhttp_header_u64(req.0, WINHTTP_QUERY_STATUS_CODE)
            .context("reading HTTP status code")? as u32;
        if status_code != 200 {
            bail!("HTTP {status_code} downloading from {host}");
        }

        let total_bytes = query_winhttp_header_u64(req.0, WINHTTP_QUERY_CONTENT_LENGTH);
        on_progress(DownloadProgress {
            downloaded_bytes: 0,
            total_bytes,
        });

        let initial_cap = total_bytes
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n <= 128 * 1024 * 1024)
            .unwrap_or(1024 * 1024);
        let mut body = Vec::with_capacity(initial_cap);
        let mut last_emit = Instant::now();

        loop {
            let mut avail = 0u32;
            WinHttpQueryDataAvailable(req.0, &mut avail)
                .context("WinHttpQueryDataAvailable failed")?;
            if avail == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + avail as usize, 0);
            let mut read = 0u32;
            WinHttpReadData(req.0, body[start..].as_mut_ptr().cast(), avail, &mut read)
                .context("WinHttpReadData failed")?;
            body.truncate(start + read as usize);
            if read == 0 {
                break;
            }
            if last_emit.elapsed() >= Duration::from_millis(75) {
                on_progress(DownloadProgress {
                    downloaded_bytes: body.len() as u64,
                    total_bytes,
                });
                last_emit = Instant::now();
            }
        }
        on_progress(DownloadProgress {
            downloaded_bytes: body.len() as u64,
            total_bytes: total_bytes.or(Some(body.len() as u64)),
        });
        Ok(body)
    }
}

unsafe fn query_winhttp_header_u64(request: *mut core::ffi::c_void, query: u32) -> Option<u64> {
    use windows::Win32::Networking::WinHttp::WinHttpQueryHeaders;
    use windows::core::PCWSTR;

    let mut buf = [0u16; 32];
    let mut byte_len = (buf.len() * size_of::<u16>()) as u32;
    unsafe {
        WinHttpQueryHeaders(
            request,
            query,
            PCWSTR::null(),
            Some(buf.as_mut_ptr().cast()),
            &mut byte_len,
            std::ptr::null_mut(),
        )
        .ok()?;
    }
    let chars = (byte_len as usize) / size_of::<u16>();
    String::from_utf16_lossy(&buf[..chars])
        .trim()
        .parse::<u64>()
        .ok()
}

const CERT_E_REVOKED: i32 = 0x800B_010C_u32 as i32;
const CERT_E_REVOCATION_FAILURE: i32 = 0x800B_010E_u32 as i32;
const CRYPT_E_NO_REVOCATION_CHECK: i32 = 0x8009_2012_u32 as i32;
const CRYPT_E_REVOCATION_OFFLINE: i32 = 0x8009_2013_u32 as i32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrustOutcome {
    Trusted,
    Revoked,
    RevocationUnavailable(i32),
    Failed(i32),
}

fn classify_trust_status(status: i32) -> TrustOutcome {
    match status {
        0 => TrustOutcome::Trusted,
        CERT_E_REVOKED => TrustOutcome::Revoked,
        CERT_E_REVOCATION_FAILURE | CRYPT_E_NO_REVOCATION_CHECK | CRYPT_E_REVOCATION_OFFLINE => {
            TrustOutcome::RevocationUnavailable(status)
        }
        other => TrustOutcome::Failed(other),
    }
}

unsafe fn run_wintrust_verify(wide_path: &[u16], cache_only: bool) -> i32 {
    use windows::Win32::Security::WinTrust::{
        WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
        WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
        WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
        WinVerifyTrust,
    };
    use windows::core::PCWSTR;

    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide_path.as_ptr()),
        hFile: Default::default(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let prov_flags = if cache_only {
        WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT | WTD_CACHE_ONLY_URL_RETRIEVAL
    } else {
        WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        pPolicyCallbackData: std::ptr::null_mut(),
        pSIPClientData: std::ptr::null_mut(),
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 {
            pFile: &mut file_info,
        },
        dwStateAction: WTD_STATEACTION_VERIFY,
        hWVTStateData: Default::default(),
        pwszURLReference: Default::default(),
        dwProvFlags: prov_flags,
        dwUIContext: Default::default(),
        pSignatureSettings: std::ptr::null_mut(),
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let trust_status =
        unsafe { WinVerifyTrust(Default::default(), &mut action, (&raw mut data).cast()) };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    let _ = unsafe { WinVerifyTrust(Default::default(), &mut action, (&raw mut data).cast()) };
    trust_status
}

fn verify_authenticode_signer(file_path: &Path, expected_signers: &[&str]) -> Result<()> {
    use windows::Win32::Security::Cryptography::{
        CERT_NAME_SIMPLE_DISPLAY_TYPE, CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
        CERT_QUERY_FORMAT_FLAG_BINARY, CERT_QUERY_OBJECT_FILE, CertCloseStore,
        CertEnumCertificatesInStore, CertGetNameStringW, CryptMsgClose, CryptQueryObject,
        HCERTSTORE,
    };

    let wide = to_wide(file_path.as_os_str());
    unsafe {
        let initial = run_wintrust_verify(&wide, false);
        match classify_trust_status(initial) {
            TrustOutcome::Trusted => {}
            TrustOutcome::Revoked => {
                bail!("Authenticode revoked for {}", file_path.display());
            }
            TrustOutcome::RevocationUnavailable(_) => {
                let cached = run_wintrust_verify(&wide, true);
                match classify_trust_status(cached) {
                    TrustOutcome::Trusted => {}
                    TrustOutcome::Revoked => {
                        bail!("Authenticode revoked for {}", file_path.display());
                    }
                    TrustOutcome::RevocationUnavailable(code) => {
                        bail!(
                            "Authenticode revocation unavailable for {} ({code:#x})",
                            file_path.display()
                        );
                    }
                    TrustOutcome::Failed(code) => {
                        bail!(
                            "Authenticode verification failed for {} ({code:#x})",
                            file_path.display()
                        );
                    }
                }
            }
            TrustOutcome::Failed(code) => {
                bail!(
                    "Authenticode verification failed for {} ({code:#x})",
                    file_path.display()
                );
            }
        }

        let mut store = HCERTSTORE::default();
        let mut msg: *mut core::ffi::c_void = std::ptr::null_mut();
        CryptQueryObject(
            CERT_QUERY_OBJECT_FILE,
            wide.as_ptr().cast(),
            CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
            CERT_QUERY_FORMAT_FLAG_BINARY,
            0,
            None,
            None,
            None,
            Some(&mut store),
            Some(&mut msg),
            None,
        )
        .with_context(|| format!("reading certificate of {}", file_path.display()))?;

        let mut matched_signer = false;
        let mut cert = CertEnumCertificatesInStore(store, None);
        while !cert.is_null() {
            let mut name_buf = [0u16; 256];
            let written = CertGetNameStringW(
                cert,
                CERT_NAME_SIMPLE_DISPLAY_TYPE,
                0,
                None,
                Some(&mut name_buf),
            );
            if written > 1 {
                let name = String::from_utf16_lossy(&name_buf[..(written as usize - 1)]);
                if expected_signers.iter().any(|s| name.contains(s)) {
                    matched_signer = true;
                }
            }
            cert = CertEnumCertificatesInStore(store, Some(cert));
        }

        let _ = CertCloseStore(Some(store), 0);
        if !msg.is_null() {
            let _ = CryptMsgClose(Some(msg));
        }

        if !matched_signer {
            bail!(
                "{} is not signed by any expected publisher ({})",
                file_path.display(),
                expected_signers.join(", ")
            );
        }
    }
    Ok(())
}

pub fn extract_zip_entries(zip_bytes: &[u8], wanted: &[&str]) -> Result<HashMap<String, Vec<u8>>> {
    let eocd_pos = find_eocd(zip_bytes).context("invalid ZIP archive (EOCD not found)")?;
    let total_entries = read_u16_le(zip_bytes, eocd_pos + 10)? as usize;
    let cd_offset = read_u32_le(zip_bytes, eocd_pos + 16)? as usize;

    let mut result = HashMap::new();
    let mut cursor = cd_offset;
    for _ in 0..total_entries {
        if read_u32_le(zip_bytes, cursor)? != 0x0201_4B50 {
            bail!("corrupt ZIP central directory entry");
        }
        let method = read_u16_le(zip_bytes, cursor + 10)?;
        let expected_crc = read_u32_le(zip_bytes, cursor + 16)?;
        let comp_size = read_u32_le(zip_bytes, cursor + 20)? as usize;
        let uncomp_size = read_u32_le(zip_bytes, cursor + 24)? as usize;
        let name_len = read_u16_le(zip_bytes, cursor + 28)? as usize;
        let extra_len = read_u16_le(zip_bytes, cursor + 30)? as usize;
        let comment_len = read_u16_le(zip_bytes, cursor + 32)? as usize;
        let local_offset = read_u32_le(zip_bytes, cursor + 42)? as usize;

        let name_start = cursor + 46;
        let name_bytes = zip_bytes
            .get(name_start..name_start + name_len)
            .context("truncated ZIP entry name")?;
        let norm_name = String::from_utf8_lossy(name_bytes)
            .replace('\\', "/")
            .to_ascii_lowercase();

        cursor = name_start + name_len + extra_len + comment_len;

        if !wanted.iter().any(|w| w.eq_ignore_ascii_case(&norm_name)) {
            continue;
        }

        if read_u32_le(zip_bytes, local_offset)? != 0x0403_4B50 {
            bail!("corrupt ZIP local file header for {norm_name}");
        }
        let l_name_len = read_u16_le(zip_bytes, local_offset + 26)? as usize;
        let l_extra_len = read_u16_le(zip_bytes, local_offset + 28)? as usize;
        let data_start = local_offset + 30 + l_name_len + l_extra_len;
        let comp_slice = zip_bytes
            .get(data_start..data_start + comp_size)
            .context("truncated ZIP entry data")?;

        let data = match method {
            0 => comp_slice.to_vec(),
            8 => inflate_raw(comp_slice, uncomp_size)
                .with_context(|| format!("decompressing {norm_name}"))?,
            other => bail!("unsupported ZIP compression method {other} for {norm_name}"),
        };
        if data.len() != uncomp_size {
            bail!("size mismatch extracting {norm_name}");
        }
        if crc32(&data) != expected_crc {
            bail!("CRC32 mismatch extracting {norm_name}");
        }
        result.insert(norm_name, data);
    }

    Ok(result)
}

fn find_eocd(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 22 {
        return None;
    }
    let min_pos = bytes.len().saturating_sub(22 + 65535);
    (min_pos..=bytes.len() - 22)
        .rev()
        .find(|&i| bytes[i..i + 4] == 0x0605_4B50u32.to_le_bytes())
}

fn read_u16_le(bytes: &[u8], at: usize) -> Result<u16> {
    let slice = bytes.get(at..at + 2).context("unexpected EOF reading u16")?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], at: usize) -> Result<u32> {
    let slice = bytes.get(at..at + 4).context("unexpected EOF reading u32")?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn inflate_raw(packed: &[u8], expected_len: usize) -> Result<Vec<u8>> {
    let mut state = zlib_rs::Inflate::new(false, 15);
    let mut out = vec![0u8; expected_len];
    let (mut in_pos, mut out_pos) = (0usize, 0usize);
    loop {
        let status = state
            .decompress(
                &packed[in_pos..],
                &mut out[out_pos..],
                zlib_rs::InflateFlush::NoFlush,
            )
            .map_err(|e| anyhow::anyhow!("zlib inflate error: {e:?}"))?;
        let next_in = state.total_in() as usize;
        let next_out = state.total_out() as usize;
        match status {
            zlib_rs::Status::StreamEnd => {
                out.truncate(next_out);
                return Ok(out);
            }
            zlib_rs::Status::Ok if next_in != in_pos || next_out != out_pos => {
                in_pos = next_in;
                out_pos = next_out;
            }
            other => bail!("unexpected inflate status {other:?}"),
        }
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

pub fn effective_console(selected: ConsoleSelection, gpu: Option<&GpuInfo>) -> ConsoleSelection {
    match selected {
        ConsoleSelection::Auto => recommend_profile(gpu).console,
        other => other,
    }
}

pub fn effective_stream_budget(selected: BudgetSelection, gpu: Option<&GpuInfo>) -> Option<u64> {
    match selected {
        BudgetSelection::Auto => match recommend_profile(gpu).stream_budget {
            BudgetSelection::Mb(mb) => Some(mb),
            BudgetSelection::Auto | BudgetSelection::Default => None,
        },
        BudgetSelection::Default => None,
        BudgetSelection::Mb(mb) => Some(mb),
    }
}

pub fn resolve_frame_rate(raw: &str) -> String {
    let t = raw.trim();
    if t.eq_ignore_ascii_case("uncapped") || t.eq_ignore_ascii_case("unlimited") || t == "0" {
        "1000".to_owned()
    } else if let Ok(n) = t.parse::<u32>() {
        n.clamp(1, 1000).to_string()
    } else {
        "60".to_owned()
    }
}

pub fn resolve_owned_addons(raw: &str) -> Option<String> {
    let t = raw.trim().to_ascii_lowercase();
    if t.is_empty() || t == "none" {
        return None;
    }
    let mut ids = Vec::new();
    let has_all = t == "all";
    if has_all || t.split(',').any(|p| p.trim() == "ultimate") {
        ids.push("0x1B87654A");
    }
    if has_all || t.split(',').any(|p| p.trim() == "vcp") {
        ids.push("0x074A98B6");
    }
    (!ids.is_empty()).then(|| ids.join(","))
}

pub struct LaunchParams<'a> {
    pub larp_exe: &'a Path,
    pub game_dir: &'a Path,
    pub game_exe: &'a Path,
    pub data_dir: &'a Path,
    pub cache_dir: &'a Path,
    pub shader_replace_dir: &'a Path,
    pub dlss_dir: Option<&'a Path>,
    pub streamline_dir: Option<&'a Path>,
    pub fsr_dir: Option<&'a Path>,
    pub dlss_nr_dir: Option<&'a Path>,
    pub bindings_ini: Option<&'a Path>,
    pub console: ConsoleSelection,
    pub resolution: &'a str,
    pub frame_rate: &'a str,
    pub stream_budget_mb: Option<u64>,
    pub warm: WarmMode,
    pub licenses: &'a str,
    pub frame_generator: FrameGenBackend,
    pub low_vram: TriState,
    pub record_side: TriState,
    pub even_pacing: TriState,
    pub reflex_limit: TriState,
    pub audio_lock: TriState,
    pub preload_threads: &'a str,
    pub pipeline_wait_ms: &'a str,
    pub d3d12_adapter: &'a str,
    pub language: &'a str,
    pub skip_intro: bool,
    pub env_overrides: &'a BTreeMap<String, String>,
}

pub fn build_larp_command(params: &LaunchParams<'_>) -> Command {
    let runtime_dir = params.larp_exe.parent().unwrap_or_else(|| Path::new("."));

    let mut cmd = Command::new(params.larp_exe);
    cmd.current_dir(runtime_dir)
        .arg("run")
        .arg(params.game_exe)
        .arg("--execute")
        .arg("--console")
        .arg(match params.console {
            ConsoleSelection::SeriesS => "series-s",
            ConsoleSelection::Auto | ConsoleSelection::SeriesX => "series-x",
        });

    if let Some(mb) = params.stream_budget_mb {
        cmd.arg("--stream-budget").arg(mb.to_string());
    }
    if params.skip_intro {
        cmd.arg("--").arg("-skipToIIS");
    }

    cmd.env("LARP_GAME_DIR", params.game_dir)
        .env("LARP_DATA_DIR", params.data_dir)
        .env("LARP_CACHE_DIR", params.cache_dir)
        .env("LARP_SHADER_REPLACE", params.shader_replace_dir);

    if !params.frame_rate.trim().is_empty()
        && !crate::settings_sync::is_standard_f10_frame_rate(params.frame_rate)
    {
        cmd.env("LARP_FRAME_RATE", resolve_frame_rate(params.frame_rate));
    }

    if params.warm != WarmMode::All {
        cmd.env("LARP_WARM", params.warm.as_str());
    }
    if let Some(owned) = resolve_owned_addons(params.licenses) {
        cmd.env("LARP_OWNED", owned);
    }
    if let Some(dlss) = params.dlss_dir {
        cmd.env("LARP_DLSS_PATH", dlss);
    }
    if let Some(sl) = params.streamline_dir {
        cmd.env("LARP_STREAMLINE_DIR", sl);
    }
    if let Some(fsr) = params.fsr_dir {
        cmd.env("LARP_FSR_PATH", fsr);
    }
    if let Some(dlss_nr) = params.dlss_nr_dir {
        cmd.env("LARP_DLSS_NR_PATH", dlss_nr);
    }
    if let Some(bindings) = params.bindings_ini {
        cmd.env("LARP_MNK_BINDINGS", bindings);
    }
    if let Some(v) = params.low_vram.env_value() {
        cmd.env("LARP_LOW_VRAM", v);
    }
    if let Some(v) = params.record_side.env_value() {
        cmd.env("LARP_RECORD_SIDE", v);
    }
    if let Some(v) = params.even_pacing.env_value() {
        cmd.env("LARP_EVEN_PACING", v);
    }
    if let Some(v) = params.reflex_limit.env_value() {
        cmd.env("LARP_REFLEX_LIMIT", v);
    }
    if let Some(v) = params.audio_lock.env_value() {
        cmd.env("LARP_AUDIO_LOCK", v);
    }
    if !params.preload_threads.trim().is_empty() {
        cmd.env("LARP_PRELOAD_THREADS", params.preload_threads.trim());
    }
    if !params.pipeline_wait_ms.trim().is_empty() {
        cmd.env("LARP_PIPELINE_WAIT_MS", params.pipeline_wait_ms.trim());
    }
    if !params.d3d12_adapter.trim().is_empty() {
        cmd.env("LARP_D3D12_ADAPTER", params.d3d12_adapter.trim());
    }

    for (key, val) in params.env_overrides {
        let trimmed = val.trim();
        if !trimmed.is_empty() && crate::options::is_allowed_env_key(key) {
            cmd.env(key, trimmed);
        }
    }

    cmd
}

pub fn spawn_larp(params: &LaunchParams<'_>) -> Result<Child> {
    fs::create_dir_all(params.data_dir)
        .with_context(|| format!("creating {}", params.data_dir.display()))?;
    fs::create_dir_all(params.cache_dir)
        .with_context(|| format!("creating {}", params.cache_dir.display()))?;

    let res_trimmed = params.resolution.trim();
    let fps_trimmed = params.frame_rate.trim();
    let patch = crate::settings_sync::TitleSettings {
        resolution: Some(if res_trimmed.is_empty() {
            "default".to_owned()
        } else {
            res_trimmed.to_owned()
        }),
        frame_rate: crate::settings_sync::is_standard_f10_frame_rate(fps_trimmed).then(|| {
            if fps_trimmed.is_empty() {
                "default".to_owned()
            } else {
                fps_trimmed.to_owned()
            }
        }),
        frame_generator: Some(params.frame_generator.as_str().to_owned()),
        language: Some(crate::settings_sync::launcher_lang_to_ini(params.language)),
    };
    let _ = crate::settings_sync::write_title_settings(params.data_dir, &patch);

    build_larp_command(params)
        .spawn()
        .with_context(|| format!("launching {}", params.larp_exe.display()))
}

pub fn run_zip_logs(larp_exe: &Path, data_dir: &Path) -> Result<String> {
    let runtime_dir = larp_exe.parent().unwrap_or_else(|| Path::new("."));
    let out = Command::new(larp_exe)
        .current_dir(runtime_dir)
        .arg("zip-logs")
        .env("LARP_DATA_DIR", data_dir)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .context("running larp.exe zip-logs")?;

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if !out.status.success() {
        bail!("{}", combined.trim());
    }

    for line in combined.lines() {
        let t = line.trim();
        if let Some(at) = t.to_ascii_lowercase().find("larp-logs-") {
            return Ok(t[at..].trim().to_owned());
        }
        if t.to_ascii_lowercase().ends_with(".zip") {
            return Ok(t.to_owned());
        }
    }
    Ok(logs_folder_for(Some(larp_exe), runtime_dir)
        .display()
        .to_string())
}

pub fn logs_folder_for(larp_exe: Option<&Path>, fallback_dir: &Path) -> PathBuf {
    let base = match larp_exe.and_then(Path::parent) {
        Some(p) if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("bin")) => {
            p.parent().unwrap_or(fallback_dir)
        }
        Some(p) => p,
        None => fallback_dir,
    };
    base.join("logs")
}

pub fn read_play_log_tail(logs_dir: &Path, max_lines: usize) -> Option<String> {
    let log_file = logs_dir.join("play.log");
    let text = fs::read_to_string(log_file).ok()?;
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return None;
    }
    let start = lines.len().saturating_sub(max_lines);
    Some(lines[start..].join("\n"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitDiagnosis {
    Clean,
    DeviceRemoved,
    AccessViolation,
    WaterTarget,
    Breakpoint,
    Other,
}

pub fn classify_exit_code(code: i32) -> ExitDiagnosis {
    match code {
        0 => ExitDiagnosis::Clean,
        -2005270523 | -2005270522 => ExitDiagnosis::DeviceRemoved,
        -1073741819 => ExitDiagnosis::AccessViolation,
        -1073740791 => ExitDiagnosis::WaterTarget,
        -2147483645 => ExitDiagnosis::Breakpoint,
        _ => ExitDiagnosis::Other,
    }
}

pub fn format_exit_hex(code: i32) -> String {
    format!("0x{:08X}", code as u32)
}

fn to_wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn sha256_matches_known_vector() {
        let hex = sha256_hex(b"abc").unwrap();
        assert_eq!(
            hex,
            "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
        );
    }

    #[test]
    fn build_larp_command_wires_df_options_and_external_sdks() {
        let larp_exe = PathBuf::from(r"D:\Larp\bin\larp.exe");
        let game_exe = PathBuf::from(r"D:\Games\Title\game_scarlett_master.exe");
        let game_dir = PathBuf::from(r"D:\Games\Title");
        let data_dir = PathBuf::from(r"D:\Saves");
        let cache_dir = PathBuf::from(r"D:\Cache");
        let shader_replace = PathBuf::from(r"D:\Larp\bin\shader-replace");
        let sl_dir = PathBuf::from(r"D:\SDK\Streamline\bin\x64");
        let nr_dir = PathBuf::from(r"D:\SDK\DLSS5");
        let overrides = BTreeMap::from([("LARP_HDR".to_owned(), "1".to_owned())]);

        let cmd = build_larp_command(&LaunchParams {
            larp_exe: &larp_exe,
            game_dir: &game_dir,
            game_exe: &game_exe,
            data_dir: &data_dir,
            cache_dir: &cache_dir,
            shader_replace_dir: &shader_replace,
            dlss_dir: Some(&sl_dir),
            streamline_dir: Some(&sl_dir),
            fsr_dir: None,
            dlss_nr_dir: Some(&nr_dir),
            bindings_ini: None,
            console: ConsoleSelection::SeriesX,
            resolution: "2560x1440",
            frame_rate: "60",
            stream_budget_mb: None,
            warm: WarmMode::All,
            licenses: "vcp, ultimate",
            frame_generator: FrameGenBackend::Skodar,
            low_vram: TriState::Off,
            record_side: TriState::On,
            even_pacing: TriState::Auto,
            reflex_limit: TriState::Auto,
            audio_lock: TriState::On,
            preload_threads: "16",
            pipeline_wait_ms: "4",
            d3d12_adapter: "RTX 5070",
            language: "zh-CN",
            skip_intro: true,
            env_overrides: &overrides,
        });

        let envs: HashMap<&OsStr, Option<&OsStr>> = cmd.get_envs().collect();
        assert_eq!(envs.get(OsStr::new("LARP_STREAMLINE_DIR")).copied().flatten(), Some(sl_dir.as_os_str()));
        assert_eq!(envs.get(OsStr::new("LARP_DLSS_NR_PATH")).copied().flatten(), Some(nr_dir.as_os_str()));
        assert_eq!(envs.get(OsStr::new("LARP_RESOLUTION")).copied().flatten(), None);
        assert_eq!(envs.get(OsStr::new("LARP_FRAME_GENERATOR")).copied().flatten(), None);
        assert_eq!(envs.get(OsStr::new("LARP_LANGUAGE")).copied().flatten(), None);
        assert_eq!(envs.get(OsStr::new("LARP_FRAME_RATE")).copied().flatten(), None);
        assert_eq!(envs.get(OsStr::new("LARP_RECORD_SIDE")).copied().flatten(), Some(OsStr::new("1")));
        assert_eq!(envs.get(OsStr::new("LARP_PIPELINE_WAIT_MS")).copied().flatten(), Some(OsStr::new("4")));
        assert_eq!(envs.get(OsStr::new("LARP_D3D12_ADAPTER")).copied().flatten(), Some(OsStr::new("RTX 5070")));
        assert_eq!(envs.get(OsStr::new("LARP_OWNED")).copied().flatten(), Some(OsStr::new("0x1B87654A,0x074A98B6")));
        assert_eq!(envs.get(OsStr::new("LARP_HDR")).copied().flatten(), Some(OsStr::new("1")));

        let custom_cmd = build_larp_command(&LaunchParams {
            larp_exe: &larp_exe,
            game_dir: &game_dir,
            game_exe: &game_exe,
            data_dir: &data_dir,
            cache_dir: &cache_dir,
            shader_replace_dir: &shader_replace,
            dlss_dir: Some(&sl_dir),
            streamline_dir: Some(&sl_dir),
            fsr_dir: None,
            dlss_nr_dir: Some(&nr_dir),
            bindings_ini: None,
            console: ConsoleSelection::SeriesX,
            resolution: "2560x1440",
            frame_rate: "200",
            stream_budget_mb: None,
            warm: WarmMode::All,
            licenses: "vcp, ultimate",
            frame_generator: FrameGenBackend::Skodar,
            low_vram: TriState::Off,
            record_side: TriState::On,
            even_pacing: TriState::Auto,
            reflex_limit: TriState::Auto,
            audio_lock: TriState::On,
            preload_threads: "16",
            pipeline_wait_ms: "4",
            d3d12_adapter: "RTX 5070",
            language: "zh-CN",
            skip_intro: true,
            env_overrides: &overrides,
        });
        let custom_envs: HashMap<&OsStr, Option<&OsStr>> = custom_cmd.get_envs().collect();
        assert_eq!(
            custom_envs.get(OsStr::new("LARP_FRAME_RATE")).copied().flatten(),
            Some(OsStr::new("200"))
        );
    }
}
