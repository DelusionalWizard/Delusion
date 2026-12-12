//! What the launcher recommends from the whole PC (`larp hardware`), and the
//! one sentence that explains it. Pure: no Windows calls, all tested.

/// The PC as `larp hardware` reports it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hardware {
    pub cpu: String,
    pub threads: u32,
    pub ram_mb: u64,
    pub gpu: String,
    pub vendor: u32,
    pub vram_mb: u64,
    pub integrated: bool,
    pub capable: bool,
    /// The display's mode as Windows runs it: width, height, refresh.
    pub display: (u32, u32, u32),
    pub laptop: bool,
    pub on_battery: bool,
    /// `nvme`, `ssd`, `hdd` or `unknown`.
    pub storage: String,
    /// Windows HDR is on for a display.
    pub hdr: bool,
}

pub const NVIDIA: u32 = 0x10DE;
#[allow(dead_code)]
pub const AMD: u32 = 0x1002;

impl Hardware {
    /// Reads `key = value` lines; unknown keys are ignored.
    pub fn parse(text: &str) -> Hardware {
        let mut h = Hardware::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once(" = ") else { continue };
            let v = v.trim();
            match k.trim() {
                "cpu.name" => h.cpu = v.into(),
                "cpu.threads" => h.threads = v.parse().unwrap_or(0),
                "ram.mb" => h.ram_mb = v.parse().unwrap_or(0),
                "gpu.name" => h.gpu = v.into(),
                "gpu.vendor" => h.vendor = u32::from_str_radix(v.trim_start_matches("0x"), 16).unwrap_or(0),
                "gpu.vram_mb" => h.vram_mb = v.parse().unwrap_or(0),
                "gpu.integrated" => h.integrated = v == "true",
                "gpu.capable" => h.capable = v == "true",
                "display.current" => h.display = parse_mode(v).unwrap_or_default(),
                "power.laptop" => h.laptop = v == "true",
                "power.on_battery" => h.on_battery = v == "true",
                "storage.game" => h.storage = v.into(),
                "display.hdr" => h.hdr = v == "true",
                _ => {}
            }
        }
        h
    }

    /// The GPU's name without the maker, as players say it ("RTX 5060 Laptop GPU").
    pub fn gpu_short(&self) -> String {
        let n = self.gpu.replace("NVIDIA ", "").replace("GeForce ", "").replace("AMD ", "").replace("Radeon(TM) ", "Radeon ");
        let n = n.replace("Intel(R) ", "Intel ");
        if n.is_empty() { "graphics card".into() } else { n }
    }
}

fn parse_mode(v: &str) -> Option<(u32, u32, u32)> {
    let (size, hz) = v.split_once('@').unwrap_or((v, "60"));
    let (w, h) = size.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?, hz.parse().ok()?))
}

/// The output sizes the game supports (`resolution` in options.ini).
pub const OUTPUTS: [(u32, u32); 7] = [(3840, 2160), (3440, 1440), (2560, 1600), (2560, 1440), (1920, 1080), (1664, 936), (1280, 720)];

/// The upscaler modes (`upscaler_mode` in settings.ini) and their scale.
pub const MODES: [(&str, &str, f32); 6] = [
    ("native", "Native", 1.0),
    ("ultra quality", "Ultra Quality", 0.77),
    ("quality", "Quality", 2.0 / 3.0),
    ("balanced", "Balanced", 0.58),
    ("performance", "Performance", 0.5),
    ("ultra performance", "Ultra Performance", 1.0 / 3.0),
];

/// Frame-rate caps the game offers.
pub const FRAME_RATES: [u32; 6] = [30, 40, 60, 90, 120, 144];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upscaler {
    Off,
    Dlss,
    Fsr,
}

impl Upscaler {
    pub fn key(self) -> &'static str {
        match self {
            Upscaler::Off => "off",
            Upscaler::Dlss => "dlss",
            Upscaler::Fsr => "fsr",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Upscaler::Off => "Game's own",
            Upscaler::Dlss => "DLSS",
            Upscaler::Fsr => "FSR",
        }
    }
    pub fn from_key(k: &str) -> Option<Upscaler> {
        [Upscaler::Off, Upscaler::Dlss, Upscaler::Fsr].into_iter().find(|u| u.key() == k)
    }
}

/// Texture detail (`texture_detail`): 0 full, 1 or 2 levels down.
pub const TEXTURES: [(&str, &str); 3] = [("full", "Full"), ("1 level down", "1 level down"), ("2 levels down", "2 levels down")];

/// One set of the settings Delusion supports, recommended or chosen.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub preset: &'static str,
    pub output: (u32, u32),
    pub upscaler: Upscaler,
    /// An index in [`MODES`].
    pub mode: usize,
    pub frame_rate: u32,
    /// An index in [`TEXTURES`].
    pub textures: usize,
    /// The Xbox Series S profile: the console's lower memory targets.
    pub series_s: bool,
    /// HDR10 output (where Windows HDR is on).
    pub hdr: bool,
}

impl Choice {
    /// The size the game draws at before upscaling.
    pub fn render(&self) -> (u32, u32) {
        let scale = match self.upscaler {
            // the game's own upscaler renders at two thirds of the output
            Upscaler::Off => 2.0 / 3.0,
            _ => MODES[self.mode].2,
        };
        let r = |v: u32| ((v as f32 * scale) / 8.0).round() as u32 * 8;
        (r(self.output.0), r(self.output.1))
    }

    pub fn mode_label(&self) -> &'static str {
        match self.upscaler {
            Upscaler::Off => "two-thirds size",
            _ => MODES[self.mode].1,
        }
    }
}

/// A rough GPU class from 0 (integrated or very old) to 5 (the fastest
/// cards), from the name and memory; laptop parts one class lower.
pub fn gpu_class(h: &Hardware) -> f32 {
    if h.integrated || !h.capable {
        return 0.0;
    }
    let name = h.gpu.to_ascii_uppercase();
    let laptop = name.contains("LAPTOP") || name.contains("MOBILE") || name.contains("MAX-Q");
    let number = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter_map(|w| w.trim_end_matches(|c: char| c.is_ascii_alphabetic()).parse::<u32>().ok())
        .find(|&n| (1000..10000).contains(&n));
    let mut class = if name.contains("RTX") {
        let n = number.unwrap_or(3060);
        let tier = (n % 100) as f32; // 50, 60, 70, 80, 90
        let generation = (n / 1000) as f32; // 2, 3, 4, 5
        let base = match tier as u32 {
            0..=55 => 1.0,
            56..=65 => 2.0,
            66..=75 => 3.0,
            76..=85 => 4.0,
            _ => 5.0,
        };
        base + (generation - 4.0) * 0.5
    } else if name.contains("RADEON") || name.contains("RX ") {
        let n = number.unwrap_or(6600);
        let tier = (n % 1000) / 100; // 5, 6, 7, 8, 9
        let generation = n / 1000; // 6, 7, 9
        let base = match tier {
            0..=5 => 1.0,
            6 => 2.0,
            7 => 3.0,
            8 => 4.0,
            _ => 5.0,
        };
        base + match generation {
            9 => 0.5,
            7 => 0.0,
            _ => -0.5,
        }
    } else if name.contains("ARC") {
        2.0
    } else if name.contains("GTX") {
        0.5
    } else {
        // unknown: from memory alone
        match h.vram_mb {
            0..=4500 => 1.0,
            4501..=8500 => 2.0,
            8501..=12500 => 3.0,
            _ => 4.0,
        }
    };
    if laptop {
        class -= 1.0;
    }
    class.clamp(0.0, 5.0)
}

/// The recommendation for `h`, and the sentence that explains it.
pub fn recommend(h: &Hardware) -> (Choice, String) {
    let class = gpu_class(h).round() as u32;
    let vram_gb = (h.vram_mb as f64 / 1024.0).round() as u64;
    let (dw, dh, hz) = if h.display.0 == 0 { (1920, 1080, 60) } else { h.display };

    // Output: the largest supported size that fits the display, then what memory allows.
    let ultrawide = dw * 9 > dh * 16 + dh;
    // 16:10 panels (2560x1600 laptops and monitors, also 1920x1200 at 4K-class sizes)
    let sixteen_ten = dw * 10 == dh * 16;
    let mut output = OUTPUTS
        .iter()
        .copied()
        .filter(|&(w, hh)| w <= dw && hh <= dh && (ultrawide || w * 9 == hh * 16 || (w, hh) == (1664, 936) || (sixteen_ten && (w, hh) == (2560, 1600))))
        .find(|&(w, _)| ultrawide || w != 3440)
        .unwrap_or((1280, 720));
    let (preset_by_memory, cap) = match h.vram_mb {
        0..=4500 => (Some("4 GB VRAM"), (1280, 720)),
        4501..=6500 => (Some("6 GB VRAM"), (1920, 1080)),
        // the separate 8 GB edition's one change: a 1920x1080 output
        6501..=8500 => (Some("8 GB VRAM"), (1920, 1080)),
        8501..=12500 => (None, (2560, 1440)),
        _ => (None, (3840, 2160)),
    };
    // 2560x1600 costs about what 2560x1440 does (its back buffers and HUD
    // pool, 11% more pixels), so it goes where 1440p's cap allows
    let fits = if output == (2560, 1600) { cap.0 >= 2560 } else { output.1 <= cap.1 };
    if !fits {
        output = cap;
    }
    // README's advice for 8 GB cards and under: the Series S profile
    let series_s = h.vram_mb <= 8500;
    let textures = match h.vram_mb {
        0..=4500 => 2,
        4501..=6500 => 1,
        _ => 0,
    };

    // Upscaler: DLSS on RTX cards, FSR on other capable cards, the game's own otherwise.
    let upscaler = if !h.capable || h.integrated {
        Upscaler::Off
    } else if h.vendor == NVIDIA && h.gpu.to_ascii_uppercase().contains("RTX") {
        Upscaler::Dlss
    } else {
        Upscaler::Fsr
    };
    // The internal height the GPU class can carry.
    let budget = [540.0, 720.0, 720.0, 1080.0, 1260.0, 1440.0][class.min(5) as usize];
    let mode = (0..MODES.len())
        .find(|&i| output.1 as f32 * MODES[i].2 <= budget + 1.0)
        .unwrap_or(MODES.len() - 1)
        // native is for spare power only: quality at most below the top class
        .max(if class >= 5 { 0 } else { 2 });

    // Frame rate: the GPU class, then the CPU, RAM, battery and display.
    let mut fps = [30, 30, 60, 60, 90, 120][class.min(5) as usize];
    if h.threads != 0 && h.threads < 8 {
        fps = fps.min(40);
    } else if h.threads != 0 && h.threads < 12 {
        fps = fps.min(60);
    }
    if h.ram_mb != 0 && h.ram_mb < 15000 {
        fps = fps.min(30);
    }
    if h.on_battery {
        fps = fps.min(30);
    }
    let fps = FRAME_RATES.iter().copied().filter(|&f| f <= hz.max(30) && f <= fps).max().unwrap_or(30);

    let preset = preset_by_memory.unwrap_or(match class {
        0 | 1 => "Low",
        2 => "Medium",
        3 => "High",
        4 => "Very High",
        _ => "Ultra",
    });
    // HDR10 wherever Windows has HDR on: the game falls back to SDR by itself otherwise
    let hdr = h.hdr;
    let choice = Choice { preset, output, upscaler, mode, frame_rate: fps, textures, series_s, hdr };

    let (rw, rh) = choice.render();
    let memory = if h.vram_mb > 0 { format!(" has {vram_gb} GB of video memory, so") } else { ",".into() };
    let how = match upscaler {
        Upscaler::Off => format!("draws {rw}×{rh} with the game's own upscaling to {}×{}", output.0, output.1),
        _ => format!(
            "draws {rw}×{rh} and upscales to {}×{} with {} {}",
            output.0,
            output.1,
            upscaler.label(),
            choice.mode_label()
        ),
    };
    let extra = if h.on_battery {
        "; plug your laptop in, as it runs slower on battery".to_owned()
    } else if h.ram_mb != 0 && h.ram_mb < 15000 {
        format!("; with {} GB of RAM the game may stutter, so close other apps", (h.ram_mb + 512) / 1024)
    } else if h.ram_mb != 0 && h.ram_mb < 24000 {
        format!("; with {} GB of RAM, close other apps while you play", (h.ram_mb + 512) / 1024)
    } else if h.storage == "hdd" {
        "; moving the game to an SSD will cut texture pop-in".to_owned()
    } else if textures > 0 {
        format!("; textures are one step lower{} to fit in memory", if textures > 1 { " again" } else { "" })
    } else {
        String::new()
    };
    let in_hdr = if hdr { " in HDR10" } else { "" };
    let sentence = format!("Your {}{memory} Delusion {how} and aims for {fps} FPS{in_hdr}{extra}.", h.gpu_short());
    (choice, sentence)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(gpu: &str, vendor: u32, vram_mb: u64, ram_mb: u64, threads: u32, display: (u32, u32, u32)) -> Hardware {
        Hardware {
            cpu: "cpu".into(),
            threads,
            ram_mb,
            gpu: gpu.into(),
            vendor,
            vram_mb,
            integrated: false,
            capable: true,
            display,
            laptop: gpu.contains("Laptop"),
            on_battery: false,
            storage: "nvme".into(),
            hdr: false,
        }
    }

    #[test]
    fn the_rtx_5060_laptop_on_1440p_gets_the_8gb_preset() {
        // i7-14650HX (24 threads), RTX 5060 Laptop GPU 8 GB, 16 GB RAM, 1440p display.
        let h = pc("NVIDIA GeForce RTX 5060 Laptop GPU", NVIDIA, 7899, 16087, 24, (2560, 1440, 165));
        let (c, sentence) = recommend(&h);
        assert_eq!(c.preset, "8 GB VRAM");
        assert!(c.series_s, "8 GB cards get the Series S profile");
        assert_eq!(c.output, (1920, 1080));
        assert_eq!(c.upscaler, Upscaler::Dlss);
        assert_eq!(MODES[c.mode].0, "quality");
        assert_eq!(c.render(), (1280, 720));
        assert_eq!(c.frame_rate, 60);
        assert_eq!(c.textures, 0);
        assert_eq!(
            sentence,
            "Your RTX 5060 Laptop GPU has 8 GB of video memory, so Delusion draws 1280×720 and upscales to 1920×1080 with DLSS Quality and aims for 60 FPS; with 16 GB of RAM, close other apps while you play."
        );
    }

    #[test]
    fn a_desktop_4090_on_4k_gets_ultra_with_dlss_quality() {
        let h = pc("NVIDIA GeForce RTX 4090", NVIDIA, 24564, 65000, 32, (3840, 2160, 144));
        let (c, s) = recommend(&h);
        assert_eq!(c.preset, "Ultra");
        assert_eq!(c.output, (3840, 2160));
        assert_eq!(MODES[c.mode].0, "quality");
        assert_eq!(c.frame_rate, 120);
        assert!(s.ends_with("aims for 120 FPS."), "{s}");
    }

    #[test]
    fn a_desktop_4070_on_1440p_gets_high() {
        let h = pc("NVIDIA GeForce RTX 4070", NVIDIA, 12282, 32000, 16, (2560, 1440, 144));
        let (c, _) = recommend(&h);
        assert_eq!(c.preset, "High");
        assert_eq!(c.output, (2560, 1440));
        assert_eq!(MODES[c.mode].0, "quality");
        assert_eq!(c.frame_rate, 60);
        assert!(!c.series_s, "12 GB cards keep Series X");
    }

    #[test]
    fn a_5090_gets_ultra_and_120() {
        let h = pc("NVIDIA GeForce RTX 5090", NVIDIA, 32607, 65000, 32, (2560, 1440, 240));
        let (c, _) = recommend(&h);
        assert_eq!(c.preset, "Ultra");
        assert_eq!(c.output, (2560, 1440));
        assert_eq!(MODES[c.mode].0, "native");
        assert_eq!(c.frame_rate, 120);
    }

    #[test]
    fn an_amd_card_gets_fsr() {
        let h = pc("AMD Radeon RX 7800 XT", AMD, 16368, 32000, 16, (2560, 1440, 144));
        let (c, s) = recommend(&h);
        assert_eq!(c.upscaler, Upscaler::Fsr);
        assert_eq!(c.output, (2560, 1440));
        assert_eq!(c.preset, "Very High");
        assert!(s.contains("with FSR"), "{s}");
    }

    #[test]
    fn a_weak_6gb_laptop_drops_textures_and_frame_rate() {
        let h = pc("NVIDIA GeForce RTX 3050 Laptop GPU", NVIDIA, 6144, 8192, 8, (1920, 1080, 60));
        let (c, s) = recommend(&h);
        assert_eq!(c.preset, "6 GB VRAM");
        assert_eq!(c.textures, 1);
        assert_eq!(c.frame_rate, 30);
        assert_eq!(MODES[c.mode].0, "performance");
        assert!(s.contains("8 GB of RAM the game may stutter"), "{s}");
    }

    #[test]
    fn integrated_graphics_use_the_games_own_upscaler_at_720p() {
        let mut h = pc("Intel(R) UHD Graphics", 0x8086, 2048, 16000, 12, (1920, 1080, 60));
        h.integrated = true;
        h.capable = false;
        let (c, s) = recommend(&h);
        assert_eq!(c.upscaler, Upscaler::Off);
        assert_eq!(c.output, (1280, 720));
        assert_eq!(c.frame_rate, 30);
        assert!(s.contains("game's own upscaling"), "{s}");
    }

    #[test]
    fn on_battery_says_so_and_caps_at_30() {
        let mut h = pc("NVIDIA GeForce RTX 4070 Laptop GPU", NVIDIA, 8188, 32000, 20, (2560, 1600, 240));
        h.on_battery = true;
        let (c, s) = recommend(&h);
        assert_eq!(c.frame_rate, 30);
        assert!(s.contains("plug your laptop in"), "{s}");
    }

    #[test]
    fn ultrawide_displays_get_the_ultrawide_output() {
        let h = pc("NVIDIA GeForce RTX 4080 SUPER", NVIDIA, 16376, 32000, 16, (3440, 1440, 175));
        let (c, _) = recommend(&h);
        assert_eq!(c.output, (3440, 1440));
    }

    #[test]
    fn sixteen_ten_panels_get_2560x1600_where_memory_allows() {
        // 12 GB laptop on a 2560x1600 panel: the native 16:10 output, not 16:9 with bars
        let h = pc("NVIDIA GeForce RTX 4080 Laptop GPU", NVIDIA, 12282, 32000, 24, (2560, 1600, 240));
        assert_eq!(recommend(&h).0.output, (2560, 1600));
        // 16 GB desktop, 16:10 2560x1600 monitor
        let h = pc("NVIDIA GeForce RTX 4080 SUPER", NVIDIA, 16376, 32000, 16, (2560, 1600, 165));
        assert_eq!(recommend(&h).0.output, (2560, 1600));
        // 8 GB keeps the 8 GB preset's 1920x1080
        let h = pc("NVIDIA GeForce RTX 5060 Laptop GPU", NVIDIA, 7899, 16087, 24, (2560, 1600, 165));
        assert_eq!(recommend(&h).0.output, (1920, 1080));
        // a 16:9 1440p display never gets 1600 lines
        let h = pc("NVIDIA GeForce RTX 4080 SUPER", NVIDIA, 16376, 32000, 16, (2560, 1440, 165));
        assert_eq!(recommend(&h).0.output, (2560, 1440));
    }

    #[test]
    fn hdr_follows_windows_hdr() {
        let mut h = pc("NVIDIA GeForce RTX 4080 SUPER", NVIDIA, 16376, 32000, 16, (2560, 1600, 165));
        assert!(!recommend(&h).0.hdr);
        h.hdr = true;
        let (c, s) = recommend(&h);
        assert!(c.hdr);
        assert!(s.contains("FPS in HDR10"), "{s}");
    }

    #[test]
    fn the_report_parses() {
        let h = Hardware::parse(
            "cpu.name = Intel(R) Core(TM) i7-14650HX\ncpu.threads = 24\nram.mb = 16087\ngpu.name = NVIDIA GeForce RTX 5060 Laptop GPU\ngpu.vendor = 0x10de\ngpu.vram_mb = 7899\ngpu.integrated = false\ngpu.capable = true\ndisplay.current = 1920x1080@120\npower.laptop = true\npower.on_battery = false\nstorage.game = nvme\n",
        );
        assert_eq!(h.vendor, NVIDIA);
        assert_eq!(h.display, (1920, 1080, 120));
        assert_eq!(h.threads, 24);
        assert!(h.laptop && h.capable && !h.integrated);
        assert_eq!(h.gpu_short(), "RTX 5060 Laptop GPU");
    }
}
