//! The fixer's console language: English, Simplified Chinese and Traditional Chinese.
//!
//! Chosen by `--lang`, then `LARP_LANGUAGE`, then the Windows display language; English otherwise.
//! The text of the Windows prompts the fixer starts (UAC, `larp nv-profile`) stays the system's.

use std::borrow::Cow;
use std::fmt::Display;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const LANGUAGE: &str = "LARP_LANGUAGE";

struct Catalog {
    tag: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    messages: &'static [(&'static str, &'static str)],
}

impl Catalog {
    fn message(&self, key: &str) -> Option<&'static str> {
        let index = self.messages.binary_search_by_key(&key, |&(key, _)| key).ok()?;
        Some(self.messages[index].1)
    }
}

const CATALOGS: &[Catalog] = &[
    Catalog {
        tag: "en",
        name: "English",
        aliases: &["en-US", "en-GB"],
        messages: &[
            ("action_needed.bin_incomplete", "\n  [ACTION NEEDED] Your Larp\\bin\\ folder is incomplete (often caused by partial zip\n  extraction or antivirus quarantine). Restore/re-extract all files into bin\\ before playing."),
            ("adapter.error", "          Error: {0}"),
            ("adapter.kind.hardware", "Hardware"),
            ("adapter.kind.software", "Software"),
            ("adapter.line", "  GPU #{0}: {1} ({2}, {3}, {4} MB VRAM) -> Device={5} | EnhancedBarriers={6} | Device10={7}"),
            ("adapter.other", "Other"),
            ("adapter.probe_failed", "  [WARN] Adapter probe failed: {0}"),
            ("answer.no", "NO"),
            ("answer.yes", "YES"),
            ("bin_folder", "Bin folder:  {0}"),
            ("device.fail", "FAIL"),
            ("device.ok", "OK"),
            ("elevated.cancelled", "  [WARN] Elevation failed/cancelled: {0}"),
            ("elevated.code", "  [WARN] Elevated command exited with code {0}."),
            ("elevated.start_failed", "Failed to start elevated process: {0}"),
            ("files.found", "  [OK] Found {0}"),
            ("files.missing", "  [MISSING] {0} not found at {1}"),
            ("gpu_pref.applied", "  [FIXED] High Performance GPU set for {0}"),
            ("gpu_pref.failed", "  [WARN] Could not set GPU preference for {0}: {1}"),
            ("gpu_pref.setting", "\n[2/4] Setting Windows High-Performance GPU preference (no iGPU)..."),
            ("heap.admin_needed", "  [NEED ADMIN] Updating NVIDIA driver profile requires Administrator rights."),
            ("heap.already_configured", "  [OK] NVIDIA shader heap profile already configured or updated."),
            ("heap.applied", "  [FIXED] Applied NVIDIA shader heap profile (as Administrator)."),
            ("heap.checking", "\n[4/4] Checking NVIDIA shader heap profile..."),
            ("heap.keep_existing", "  [OK] Keeping the existing {0} MiB NVIDIA shader heap for {1}."),
            ("heap.no_action", "  [INFO] No NVIDIA driver action needed (exit code 3)."),
            ("heap.no_nvidia", "\n[4/4] No NVIDIA GPU detected; skipping NVIDIA shader heap check."),
            ("heap.no_subcommand", "  [INFO] {0} does not expose `nv-profile` or `nvprofile`; skipping."),
            ("heap.prompt", "  Run elevated UAC prompt now to apply NVIDIA shader heap? [Y/n]: "),
            ("heap.returned", "  [WARN] `{0} {1}` returned code {2}: {3}"),
            ("heap.skipped", "  [SKIPPED] You can apply it later from an Admin PowerShell: {0} {1}"),
            ("heap.skipped_no_pause", "\n[4/4] Skipping interactive NVIDIA UAC prompt in --no-pause mode."),
            ("heap.unlaunchable", "  [WARN] Could not launch {0}: {1}"),
            ("press_enter", "\nPress Enter to exit..."),
            ("probe.agility_hint", "         - Ensure bin\\D3D12\\D3D12Core.dll (Agility SDK) is present alongside larp.exe"),
            ("probe.checking", "\n[3/4] Checking GPU adapters & D3D12 Enhanced Barriers..."),
            ("probe.driver_hint", "         - Make sure your GPU driver is up to date (WDDM 3.1+ Game Ready driver)"),
            ("probe.no_eb", "\n  [WARN] No hardware GPU passed EnhancedBarriers using system D3D12."),
            ("probe.windows_hint", "         - Make sure Windows 10 (22H2+) / Windows 11 is updated"),
            ("reg.create_failed", "RegCreateKeyW failed with error {0}"),
            ("reg.set_failed", "RegSetValueExW failed with error {0}"),
            ("required.checking", "\n[1/4] Checking required files & unblocking downloaded files..."),
            ("required.unblocked", "  [FIXED] Removed Windows download block (Zone.Identifier) from {0} file(s)."),
            ("runtime.language", "Language: {0} ({1})"),
            ("runtime.no_folder", "[ERROR] No Larp folder specified or detected."),
            ("runtime.not_found", "[ERROR] Could not find `larp.exe` or `bin\\larp.exe` in `{0}`."),
            ("runtime.prompt_folder", "Enter or drag-and-drop your Larp folder path: "),
            ("runtime.root", "Larp folder: {0}"),
            ("summary.all_good", "All core Larp files are present and High-Performance GPU preference is applied.\nTry launching with series-s.cmd or series-x.cmd now."),
            ("summary.missing", "High-Performance GPU preference was applied, BUT missing files in bin\\ still need\nto be restored from your archive before the game will launch properly."),
            ("summary.title", "\n=== Summary ==="),
            ("title", "=== Larp GPU & Launch Fixer (Fixes 0x887A0004 / Exit -1073740791) ==="),
        ],
    },
    Catalog {
        tag: "zh-CN",
        name: "简体中文",
        aliases: &["zh", "zh-Hans", "zh-Hans-CN", "zh-SG", "zh-Hans-SG"],
        messages: &[
            ("action_needed.bin_incomplete", "\n  [需要处理] Larp\\bin\\ 文件夹不完整（常见原因是压缩包解压不完整，\n  或文件被杀毒软件隔离）。请先恢复或重新解压全部文件到 bin\\，再运行游戏。"),
            ("adapter.error", "          错误：{0}"),
            ("adapter.kind.hardware", "硬件"),
            ("adapter.kind.software", "软件"),
            ("adapter.line", "  GPU #{0}：{1}（{2}，{3}，{4} MB 显存）-> 设备={5} | 增强屏障={6} | Device10={7}"),
            ("adapter.other", "其他"),
            ("adapter.probe_failed", "  [警告] GPU 适配器检测失败：{0}"),
            ("answer.no", "否"),
            ("answer.yes", "是"),
            ("bin_folder", "bin 文件夹：{0}"),
            ("device.fail", "失败"),
            ("device.ok", "正常"),
            ("elevated.cancelled", "  [警告] 提权失败或已取消：{0}"),
            ("elevated.code", "  [警告] 提权命令退出代码为 {0}。"),
            ("elevated.start_failed", "无法启动提权进程：{0}"),
            ("files.found", "  [正常] 已找到 {0}"),
            ("files.missing", "  [缺失] 在 {1} 未找到 {0}"),
            ("gpu_pref.applied", "  [已修复] 已为 {0} 设置高性能 GPU"),
            ("gpu_pref.failed", "  [警告] 无法为 {0} 设置 GPU 首选项：{1}"),
            ("gpu_pref.setting", "\n[2/4] 正在设置 Windows 高性能 GPU 首选项（避免使用核显）……"),
            ("heap.admin_needed", "  [需要管理员权限] 更新 NVIDIA 驱动配置需要管理员权限。"),
            ("heap.already_configured", "  [正常] NVIDIA 着色器堆已配置或已更新。"),
            ("heap.applied", "  [已修复] 已以管理员身份应用 NVIDIA 着色器堆配置。"),
            ("heap.checking", "\n[4/4] 正在检查 NVIDIA 着色器堆配置……"),
            ("heap.keep_existing", "  [正常] 保留 {1} 现有的 {0} MiB NVIDIA 着色器堆设置。"),
            ("heap.no_action", "  [提示] 无需处理 NVIDIA 驱动（退出代码 3）。"),
            ("heap.no_nvidia", "\n[4/4] 未检测到 NVIDIA GPU，跳过 NVIDIA 着色器堆检查。"),
            ("heap.no_subcommand", "  [提示] {0} 不支持 `nv-profile` 或 `nvprofile`，已跳过。"),
            ("heap.prompt", "  是否立即以管理员身份应用 NVIDIA 着色器堆设置？[Y/n]："),
            ("heap.returned", "  [警告] `{0} {1}` 返回代码 {2}：{3}"),
            ("heap.skipped", "  [已跳过] 稍后可在管理员 PowerShell 中执行：{0} {1}"),
            ("heap.skipped_no_pause", "\n[4/4] --no-pause 模式下跳过交互式 NVIDIA UAC 提示。"),
            ("heap.unlaunchable", "  [警告] 无法启动 {0}：{1}"),
            ("press_enter", "\n按回车键退出……"),
            ("probe.agility_hint", "         - 请确认 bin\\D3D12\\D3D12Core.dll（Agility SDK）与 larp.exe 位于同一目录"),
            ("probe.checking", "\n[3/4] 正在检查 GPU 适配器与 D3D12 增强屏障……"),
            ("probe.driver_hint", "         - 请确认显卡驱动为最新版本（WDDM 3.1+ Game Ready 驱动）"),
            ("probe.no_eb", "\n  [警告] 没有硬件 GPU 通过系统 D3D12 的增强屏障检测。"),
            ("probe.windows_hint", "         - 请确认 Windows 10（22H2+）或 Windows 11 已安装最新更新"),
            ("reg.create_failed", "RegCreateKeyW 失败，错误码 {0}"),
            ("reg.set_failed", "RegSetValueExW 失败，错误码 {0}"),
            ("required.checking", "\n[1/4] 正在检查必需文件并解除下载锁定……"),
            ("required.unblocked", "  [已修复] 已解除 {0} 个文件的 Windows 下载锁定（Zone.Identifier）。"),
            ("runtime.language", "语言：{0}（{1}）"),
            ("runtime.no_folder", "[错误] 未指定或未检测到 Larp 文件夹。"),
            ("runtime.not_found", "[错误] 在 `{0}` 中找不到 `larp.exe` 或 `bin\\larp.exe`。"),
            ("runtime.prompt_folder", "请输入或拖放 Larp 文件夹路径："),
            ("runtime.root", "Larp 文件夹：{0}"),
            ("summary.all_good", "所有 Larp 核心文件均已就位，高性能 GPU 首选项已应用。\n现在可尝试通过 series-s.cmd 或 series-x.cmd 启动。"),
            ("summary.missing", "高性能 GPU 首选项已应用，但 bin\\ 中缺失的文件仍需\n从原始压缩包中恢复，游戏才能正常启动。"),
            ("summary.title", "\n=== 摘要 ==="),
            ("title", "=== Larp GPU 与启动修复工具（修复 0x887A0004 / 退出代码 -1073740791）==="),
        ],
    },
    Catalog {
        tag: "zh-TW",
        name: "繁體中文",
        aliases: &["zh-Hant", "zh-HK", "zh-MO", "zh-CHT"],
        messages: &[
            ("action_needed.bin_incomplete", "\n  [需要處理] Larp\\bin\\ 資料夾不完整（常見原因是壓縮檔解壓縮不完整，\n  或檔案被防毒軟體隔離）。請先還原或重新解壓縮全部檔案到 bin\\，再執行遊戲。"),
            ("adapter.error", "          錯誤：{0}"),
            ("adapter.kind.hardware", "硬體"),
            ("adapter.kind.software", "軟體"),
            ("adapter.line", "  GPU #{0}：{1}（{2}，{3}，{4} MB 視訊記憶體）-> 裝置={5} | 增強屏障={6} | Device10={7}"),
            ("adapter.other", "其他"),
            ("adapter.probe_failed", "  [警告] GPU 介面卡偵測失敗：{0}"),
            ("answer.no", "否"),
            ("answer.yes", "是"),
            ("bin_folder", "bin 資料夾：{0}"),
            ("device.fail", "失敗"),
            ("device.ok", "正常"),
            ("elevated.cancelled", "  [警告] 提權失敗或已取消：{0}"),
            ("elevated.code", "  [警告] 提權命令結束代碼為 {0}。"),
            ("elevated.start_failed", "無法啟動提權處理程序：{0}"),
            ("files.found", "  [正常] 已找到 {0}"),
            ("files.missing", "  [遺漏] 在 {1} 找不到 {0}"),
            ("gpu_pref.applied", "  [已修正] 已為 {0} 設定高效能 GPU"),
            ("gpu_pref.failed", "  [警告] 無法為 {0} 設定 GPU 偏好設定：{1}"),
            ("gpu_pref.setting", "\n[2/4] 正在設定 Windows 高效能 GPU 偏好設定（避免使用內顯）……"),
            ("heap.admin_needed", "  [需要系統管理員權限] 更新 NVIDIA 驅動程式設定需要系統管理員權限。"),
            ("heap.already_configured", "  [正常] NVIDIA 著色器堆積已設定或已更新。"),
            ("heap.applied", "  [已修正] 已以系統管理員身分套用 NVIDIA 著色器堆積設定。"),
            ("heap.checking", "\n[4/4] 正在檢查 NVIDIA 著色器堆積設定……"),
            ("heap.keep_existing", "  [正常] 保留 {1} 現有的 {0} MiB NVIDIA 著色器堆積設定。"),
            ("heap.no_action", "  [提示] 無需處理 NVIDIA 驅動程式（結束代碼 3）。"),
            ("heap.no_nvidia", "\n[4/4] 未偵測到 NVIDIA GPU，略過 NVIDIA 著色器堆積檢查。"),
            ("heap.no_subcommand", "  [提示] {0} 不支援 `nv-profile` 或 `nvprofile`，已略過。"),
            ("heap.prompt", "  是否立即以系統管理員身分套用 NVIDIA 著色器堆積設定？[Y/n]："),
            ("heap.returned", "  [警告] `{0} {1}` 傳回代碼 {2}：{3}"),
            ("heap.skipped", "  [已略過] 稍後可在系統管理員 PowerShell 中執行：{0} {1}"),
            ("heap.skipped_no_pause", "\n[4/4] --no-pause 模式下略過互動式 NVIDIA UAC 提示。"),
            ("heap.unlaunchable", "  [警告] 無法啟動 {0}：{1}"),
            ("press_enter", "\n按 Enter 鍵結束……"),
            ("probe.agility_hint", "         - 請確認 bin\\D3D12\\D3D12Core.dll（Agility SDK）與 larp.exe 位於同一資料夾"),
            ("probe.checking", "\n[3/4] 正在檢查 GPU 介面卡與 D3D12 增強屏障……"),
            ("probe.driver_hint", "         - 請確認顯示卡驅動程式為最新版本（WDDM 3.1+ Game Ready 驅動程式）"),
            ("probe.no_eb", "\n  [警告] 沒有硬體 GPU 通過系統 D3D12 的增強屏障檢測。"),
            ("probe.windows_hint", "         - 請確認 Windows 10（22H2+）或 Windows 11 已安裝最新更新"),
            ("reg.create_failed", "RegCreateKeyW 失敗，錯誤碼 {0}"),
            ("reg.set_failed", "RegSetValueExW 失敗，錯誤碼 {0}"),
            ("required.checking", "\n[1/4] 正在檢查必要檔案並解除下載封鎖……"),
            ("required.unblocked", "  [已修正] 已解除 {0} 個檔案的 Windows 下載封鎖（Zone.Identifier）。"),
            ("runtime.language", "語言：{0}（{1}）"),
            ("runtime.no_folder", "[錯誤] 未指定或未偵測到 Larp 資料夾。"),
            ("runtime.not_found", "[錯誤] 在 `{0}` 中找不到 `larp.exe` 或 `bin\\larp.exe`。"),
            ("runtime.prompt_folder", "請輸入或拖放 Larp 資料夾路徑："),
            ("runtime.root", "Larp 資料夾：{0}"),
            ("summary.all_good", "所有 Larp 核心檔案均已就位，高效能 GPU 偏好設定已套用。\n現在可嘗試透過 series-s.cmd 或 series-x.cmd 啟動。"),
            ("summary.missing", "高效能 GPU 偏好設定已套用，但 bin\\ 中遺漏的檔案仍需\n從原始壓縮檔還原，遊戲才能正常啟動。"),
            ("summary.title", "\n=== 摘要 ==="),
            ("title", "=== Larp GPU 與啟動修復工具（修復 0x887A0004 / 結束代碼 -1073740791）==="),
        ],
    },
];

const ENGLISH: usize = 0;
const UNSET: usize = usize::MAX;
static SELECTED: AtomicUsize = AtomicUsize::new(UNSET);

fn find_index(tag: &str) -> Option<usize> {
    let tag = tag.trim().split(['.', '@']).next().unwrap_or_default();
    let tag = if tag.contains('_') { Cow::Owned(tag.replace('_', "-")) } else { Cow::Borrowed(tag) };
    let mut candidate = tag.as_ref();
    loop {
        if let Some(index) = CATALOGS.iter().position(|locale| {
            locale.tag.eq_ignore_ascii_case(candidate)
                || locale.aliases.iter().any(|alias| alias.eq_ignore_ascii_case(candidate))
        }) {
            return Some(index);
        }
        (candidate, _) = candidate.rsplit_once('-')?;
    }
}

fn select_index(explicit: Option<&str>, env: Option<&str>, system: &[String]) -> usize {
    fn non_empty(s: Option<&str>) -> Option<&str> {
        s.map(str::trim).filter(|tag| !tag.is_empty())
    }
    let idx = match non_empty(explicit).or_else(|| non_empty(env)) {
        Some(tag) if !tag.eq_ignore_ascii_case("auto") && !tag.eq_ignore_ascii_case("system") => find_index(tag),
        _ => system.iter().find_map(|tag| find_index(tag)),
    };
    idx.unwrap_or(ENGLISH)
}

pub fn initialize(explicit: Option<&str>) {
    let specified = explicit.map(str::trim).filter(|tag| !tag.is_empty());
    let env = specified.is_none().then(|| std::env::var(LANGUAGE).ok()).flatten();
    let idx = select_index(specified, env.as_deref(), &system_languages());
    SELECTED.store(idx, Ordering::Release);
}

#[cfg(windows)]
fn system_languages() -> Vec<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserPreferredUILanguages(flags: u32, count: *mut u32, names: *mut u16, size: *mut u32) -> i32;
    }

    const MUI_LANGUAGE_NAME: u32 = 8;
    let (mut count, mut size) = (0, 0);
    // SAFETY: a null buffer queries the required count of UTF-16 units.
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, std::ptr::null_mut(), &mut size) } == 0 {
        return Vec::new();
    }
    let mut names = vec![0; size as usize];
    // SAFETY: the UTF-16 output buffer contains size units.
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, names.as_mut_ptr(), &mut size) } == 0 {
        return Vec::new();
    }
    names
        .split(|&unit| unit == 0)
        .take_while(|tag| !tag.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

#[cfg(not(windows))]
fn system_languages() -> Vec<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|key| std::env::var(key).ok().filter(|tag| !tag.is_empty()))
        .into_iter()
        .collect()
}

fn current_catalog() -> &'static Catalog {
    let idx = SELECTED.load(Ordering::Acquire);
    if idx < CATALOGS.len() {
        &CATALOGS[idx]
    } else {
        &CATALOGS[ENGLISH]
    }
}

pub fn language() -> &'static str {
    current_catalog().tag
}

pub fn language_name() -> &'static str {
    current_catalog().name
}

pub fn text(key: &str) -> &str {
    let selected = current_catalog();
    selected
        .message(key)
        .or_else(|| CATALOGS[ENGLISH].message(key))
        .unwrap_or(key)
}

pub fn format(key: &str, args: &[&dyn Display]) -> String {
    format_template(text(key), args)
}

fn format_template(mut message: &str, args: &[&dyn Display]) -> String {
    use std::fmt::Write;

    let mut out = String::with_capacity(message.len());
    while let Some((before, rest)) = message.split_once('{') {
        out.push_str(before);
        if let Some((index, after)) = rest.split_once('}')
            && let Ok(index) = index.parse::<usize>()
            && let Some(value) = args.get(index)
        {
            write!(out, "{value}").unwrap();
            message = after;
        } else {
            out.push('{');
            message = rest;
        }
    }
    out.push_str(message);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_normalise_separators_encodings_aliases_and_subtags() {
        let tag = |value: &str| find_index(value).map(|idx| CATALOGS[idx].tag);
        assert_eq!(tag("en"), Some("en"));
        assert_eq!(tag("en-GB"), Some("en"));
        assert_eq!(tag("zh"), Some("zh-CN"));
        assert_eq!(tag("ZH_cn.UTF-8@Hans"), Some("zh-CN"));
        assert_eq!(tag("zh-Hant-TW"), Some("zh-TW"));
        assert_eq!(tag("zh-HK"), Some("zh-TW"));
        assert_eq!(tag("  zh-TW  "), Some("zh-TW"));
        assert_eq!(tag(""), None);
        assert_eq!(tag("xx-YY"), None);
    }

    #[test]
    fn explicit_overrides_environment_and_system_while_auto_uses_system() {
        let tag = |idx: usize| CATALOGS[idx].tag;

        assert_eq!(tag(select_index(Some("en"), Some("zh-CN"), &["zh-CN".to_owned()])), "en");
        assert_eq!(tag(select_index(Some("   "), Some("zh-TW"), &["en".to_owned()])), "zh-TW");
        assert_eq!(
            tag(select_index(Some("auto"), Some("en"), &["xx_YY.UTF-8".to_owned(), "zh_TW.UTF-8".to_owned()])),
            "zh-TW"
        );
        // An unknown explicit tag falls back to English rather than picking a different language.
        assert_eq!(tag(select_index(Some("xx-YY"), Some("zh-CN"), &["zh-CN".to_owned()])), "en");
    }

    #[test]
    fn templates_replace_numbered_arguments_and_keep_other_braces_literal() {
        assert_eq!(format_template("{1} of {0} ({0} again)", &[&"two", &1]), "1 of two (two again)");
        assert_eq!(format_template("missing {2}, named {name}, trailing {", &[&"a"]), "missing {2}, named {name}, trailing {");
    }

    fn placeholders(text: &str) -> std::collections::BTreeSet<&str> {
        let mut set = std::collections::BTreeSet::new();
        let mut rest = text;
        while let Some((_, after_open)) = rest.split_once('{') {
            if let Some((token, after_close)) = after_open.split_once('}') {
                set.insert(token);
                rest = after_close;
            } else {
                break;
            }
        }
        set
    }

    #[test]
    fn every_catalog_is_sorted_unique_complete_and_keeps_english_placeholders() {
        let english = &CATALOGS[ENGLISH];
        let mut seen_names = Vec::<&str>::new();
        for locale in CATALOGS {
            for id in std::iter::once(locale.tag).chain(locale.aliases.iter().copied()) {
                assert!(
                    !seen_names.iter().any(|prev| prev.eq_ignore_ascii_case(id)),
                    "duplicate locale tag or alias {id:?}"
                );
                seen_names.push(id);
            }
            for pair in locale.messages.windows(2) {
                assert!(pair[0].0 < pair[1].0, "{}: unsorted keys {:?} >= {:?}", locale.tag, pair[0].0, pair[1].0);
            }
            assert_eq!(
                locale.messages.len(),
                english.messages.len(),
                "{}: must translate every English key (got {} of {})",
                locale.tag,
                locale.messages.len(),
                english.messages.len()
            );
            for &(key, translated) in locale.messages {
                let base = english
                    .message(key)
                    .unwrap_or_else(|| panic!("{}: key {key:?} missing in English", locale.tag));
                assert_eq!(placeholders(translated), placeholders(base), "{}: placeholder mismatch on {key:?}", locale.tag);
            }
        }
    }
}
