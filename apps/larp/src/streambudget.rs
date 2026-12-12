//! The title's budget for streamed memory (texture levels and geometry), `larp run
//! --stream-budget auto|title|<MB>`; auto by default.
//!
//! The title sets the budget for the console it sees (6,236 MB as a Series X, 3,977 as a
//! Series S) and asks the system nothing: on a console that is a share of some 13.5 GB the CPU
//! and the GPU share. On a PC it all lies on the card, beside the title's render targets,
//! DLSS, ray tracing and the layer's own copies. On the test laptop's 8 GB card (a budget of
//! about 7.0 GB) the world filled the card within a minute of loading and, as the rest grew,
//! passed the budget: the system then moved card memory to the PC's and the game fell to
//! 6 fps and stayed there (AI_HANDOFF E26-E27).
//!
//! Auto: the card's budget as the system reports it at the start, less [`RESERVE_MB`] for
//! everything that is not streamed, when that is below the title's own; else the title's stays.
//! The title then streams to that budget with its own level choice (`larp_gpu::pager`
//! `lower_budget`): a 16 GB card keeps the console's budget, an 8 GB one streams coarser levels
//! of its least important textures rather than overflowing.

use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIFactory6,
};

/// What the launch asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamBudget {
    /// Sized to the card ([`auto_mb`]).
    Auto,
    /// The title's own, for the console it sees.
    Title,
    /// This many MB (lower only: one at or above the title's leaves the title's).
    Mb(u64),
}

/// `--stream-budget`'s value: `auto`, `title` (or `default`), or a number of MB.
pub fn parse(s: &str) -> Result<StreamBudget, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok(StreamBudget::Auto),
        "title" | "default" => Ok(StreamBudget::Title),
        t => match t.parse::<u64>() {
            Ok(0) => Ok(StreamBudget::Title),
            Ok(mb) => Ok(StreamBudget::Mb(mb)),
            Err(_) => Err(format!("{s}: auto, title, or a number of MB")),
        },
    }
}

/// What the title's render targets, DLSS, ray tracing, the layer's copies and the driver take
/// beside streamed memory, kept free of the card's budget.
pub const RESERVE_MB: u64 = 2048;
/// The least auto asks for: under it the title thins its textures too far.
pub const LEAST_MB: u64 = 2048;
/// The title's own budgets (MB), as a Series X and as a Series S: auto at or above the one of
/// the console it sees changes nothing.
pub const TITLE_SERIES_X_MB: u64 = 6236;
pub const TITLE_SERIES_S_MB: u64 = 3977;

/// The budget auto asks for on a card whose budget is `card_mb`, for a title whose own is
/// `title_mb`: `None` leaves the title's.
pub fn auto_mb(card_mb: u64, title_mb: u64) -> Option<u64> {
    let mb = card_mb.saturating_sub(RESERVE_MB).max(LEAST_MB) / 128 * 128;
    (mb < title_mb).then_some(mb)
}

/// The card's budget the system reports now (MB): the adapter Windows ranks first for high
/// performance, as the layer's device will be.
fn card_budget_mb() -> Option<u64> {
    // SAFETY: plain factory creation and queries filling our structures.
    unsafe {
        let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
        for i in 0.. {
            let adapter: IDXGIAdapter3 = factory.EnumAdapterByGpuPreference(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE).ok()?;
            let Ok(desc) = adapter.GetDesc1() else { continue };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info).ok()?;
            return (info.Budget > 0).then_some(info.Budget >> 20);
        }
        None
    }
}

/// The budget in MB to give the title (`None`: its own), said in the log. `card_flag` is
/// `--card-budget`, which counts where it is lower than the system's.
pub fn resolve(asked: StreamBudget, card_flag: Option<u64>, title_mb: u64) -> Option<u64> {
    match asked {
        StreamBudget::Title => {
            println!("stream budget  the title's own (--stream-budget title)");
            None
        }
        StreamBudget::Mb(mb) => {
            println!("stream budget  {mb} MB (--stream-budget)");
            Some(mb)
        }
        StreamBudget::Auto => {
            let Some(card) = [card_budget_mb(), card_flag].into_iter().flatten().min() else {
                println!("stream budget  auto: the card's budget can't be read here, the title's own stays");
                return None;
            };
            match auto_mb(card, title_mb) {
                Some(mb) => {
                    println!(
                        "stream budget  auto: {mb} MB for a card budget of {card} MB ({RESERVE_MB} MB kept for the rest; \
                         `stream_budget = title` in options.ini keeps the console's)"
                    );
                    Some(mb)
                }
                None => {
                    println!("stream budget  auto: the card's budget of {card} MB holds the title's own ({title_mb} MB for the console it sees); it stays");
                    None
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_gb_cards_get_less_and_large_ones_keep_the_titles() {
        // The test laptop's 8 GB card: a budget of about 7.0 GB.
        let x = TITLE_SERIES_X_MB;
        assert_eq!(auto_mb(7131, x), Some(4992));
        assert_eq!(auto_mb(6000, x), Some(3840));
        // 10 GB and up: the title's own.
        assert_eq!(auto_mb(9300, x), None);
        assert_eq!(auto_mb(15000, x), None);
        // Small cards: not below the least.
        assert_eq!(auto_mb(3000, x), Some(2048));
        // As a Series S the title's own already fits an 8 GB card.
        assert_eq!(auto_mb(7131, TITLE_SERIES_S_MB), None);
        assert_eq!(auto_mb(6000, TITLE_SERIES_S_MB), Some(3840));
    }

    #[test]
    fn the_flag_takes_words_and_numbers() {
        assert_eq!(parse("auto"), Ok(StreamBudget::Auto));
        assert_eq!(parse("Title"), Ok(StreamBudget::Title));
        assert_eq!(parse("default"), Ok(StreamBudget::Title));
        assert_eq!(parse("0"), Ok(StreamBudget::Title));
        assert_eq!(parse("4500"), Ok(StreamBudget::Mb(4500)));
        assert!(parse("lots").is_err());
    }
}
