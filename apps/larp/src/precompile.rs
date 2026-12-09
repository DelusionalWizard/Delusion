//! `larp precompile`: the pipelines earlier runs listed, made before play into the caches the
//! game reads (`larp_gpu::pipeline::precompile`). The caches are the run's
//! (`LARP_CACHE_DIR`), and the translator switches must be the run's too (`launch.ps1` runs it
//! with the game's environment): a translation key it prints that differs from the game's fills
//! a cache the game never reads.

use anyhow::Result;
use larp_hle::modules::d3d12x::{precompile, shader_replace};

pub fn run(if_needed: bool, jobs: Option<usize>) -> Result<()> {
    let cfg = larp_core::Config::load()?;
    larp_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders")?);
    // As the game does: the replaced programs' pipelines are of our code.
    shader_replace::open().map_err(anyhow::Error::msg)?;
    let jobs = jobs.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()));
    let done = precompile::pipelines(if_needed, jobs).map_err(anyhow::Error::msg)?;
    if done.no_list {
        println!("precompile: no pipeline list yet (the first session writes it); nothing to do");
    } else if done.up_to_date {
        println!("precompile: up to date (nothing changed since the last precompile)");
    } else {
        println!(
            "precompile: {} pipelines in {:.0} s: {} compiled, {} already cached",
            done.pipelines, done.seconds, done.compiled, done.cached
        );
    }
    Ok(())
}
