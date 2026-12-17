# Runtime defaults from LMB 0.6.3 e605cbd under GPL-3.0-or-later.
$runtimeDefaults = [ordered]@{
    LARP_RT_OWN_COMPACTION = '1'
    LARP_TABLE_MEMO = '1'
    LARP_BUDGET_ZERO_AT_CLOSE = '1'
    LARP_DEEP_BARRIERS = '0'
    LARP_DISCARD_ZERO = 'auto'
    LARP_GUEST_LARGE_PAGES = 'auto'
    LARP_PLANE_MAIN_HEAP = '1'
    LARP_W4_GUEST_READ_FAST = '1'
    LARP_W4_STAGE_ELIDE = '1'
    LARP_W4_PLACED_SRV_CACHE = '1'
    LARP_COPY_MEMO = '0'
    LARP_DESC_WAIT_ON_ADDR = '0'
    LARP_SENDPREP = '0'
    LARP_PACKFILE_CACHE = '1'
    LARP_CARD_CLOCK = '0'
    LARP_XMEM_LAZY_COMMIT = '1'
    LARP_DEFERRED_DRAIN = '1'
    LARP_PREWARM_TIER = 'full'
    LARP_KEEP_DRAWN_PIPELINES = '1'
    LARP_KEEP_LASTING_PIPELINES = '1'
    LARP_SHADER_DENSE_USER_DATA = '1'
    # Rust finds the optional JSON beside the game and enables compiled-in tuning when unset.
    LARP_SHADER_TUNE_JSON = $null
    LARP_S3_FAST_CLEAR = '1'
    LARP_V2_DESC_FAST = '1'
    LARP_V2_BIND_DEDUP = '1'
    LARP_V2_NARROW_RT_BARRIERS = '1'
    LARP_V2_ALLOC_RECYCLE = '1'
    LARP_JOINWAKE_5DF640 = '1'
    LARP_JOIN_WAKE = '1'
    LARP_MAIN_PRIO = '1'
    LARP_SMT_POLICY = 'prio'
    LARP_SUBRENDER_UNLOCK_WAKE = '1'
    LARP_BOOST_CAP = '1'
    LARP_PHASE_AWARE_SPIN = '1'
    LARP_SYSDEP_EXACT_WAKE = '1'
    LARP_SYSDEP_LINKED_RECHECK = '1'
    LARP_FIX_BOUND_SPLIT_RENDER_RES = '0'
    LARP_BUFFER_SEQ_ISOLATE = '1'
    LARP_TEXEVENTS_OURS_ASYNC = '1'
    LARP_MIPS_FAST_EMPTY_DRAIN = '1'
    LARP_GPU_UNTILE_SW4KB = '0'
    LARP_HOST_BOUNDED_REAP = '1'
    LARP_REGIONS_SEQLOCK = '1'
    LARP_WCDEMAND_FAST = '1'
    LARP_HOST_OFFLOCK_PREP = '0'
    LARP_SUBMIT_PHASE_CLOCKS = '0'
    LARP_RECOMP_TUPDATE_OPT = '0'
    LARP_TUPDATE_JOB_TRACE = '0'
    LARP_SLOW_SUBMIT_MS = $null
    LARP_CS_SPIN_FLOOR = $null
    LARP_SUBRENDER_WORKERS = $null
    LARP_RECORDER_WORKERS = $null
    LARP_SUBRENDER_CAP = $null
    LARP_DSTORAGE_FAST_EMPTY_PROBE = '1'
    LARP_DSTORAGE_SKIP_EMPTY_WAKE = '1'
    LARP_DRAW_BORROW_FED = '1'
    LARP_READONLY_EXTENT_CACHE = '0'
    LARP_DSTORAGE_LOW_IO_PRIO = '1'
    LARP_NATIVE_FENCE_WAIT = '0'
    LARP_FILL_AT_CLOSE = '0'
    LARP_PSO_IDLE_HYDRATE = '1'
    LARP_LIGHTING_SPLIT_4WAY = '1'
    LARP_INFLATE_CACHE_MB = $null
    LARP_SHED_DXIL = $null
    LARP_TEX_UPLOAD_BOUND_MB = $null
    LARP_COPY_SLABS_MB = $null
    LARP_WC_KEEP = $null
    LARP_ASYNC_RESIDENT = $null
    LARP_RAM_TRIM = $null
    LARP_STACKS_AT_KILL = $null
    LARP_TITLE_WATCHDOG = $null
    LARP_FIXUP_MISS_REPORT = $null
}
function Apply-MemoryRuntimeDefaults($Defaults, $Options, [int64]$RamMb) {
    if ($Options['low_memory'] -eq 'on') {
        $Defaults['LARP_PREWARM_TIER'] = 'essential'
        $Defaults['LARP_KEEP_DRAWN_PIPELINES'] = '1'
        $Defaults['LARP_KEEP_LASTING_PIPELINES'] = '0'
        $Defaults['LARP_SHED_DXIL'] = '1'
        $Defaults['LARP_INFLATE_CACHE_MB'] = '0'
        $Defaults['LARP_TEX_UPLOAD_BOUND_MB'] = '64'
        $Defaults['LARP_COPY_SLABS_MB'] = '64'
        $Defaults['LARP_WC_KEEP'] = '16'
        return
    }
    if (($RamMb -gt 0 -and $RamMb -le 32768) -or $Options['pipeline_hold'] -eq 'drawn') {
        $Defaults['LARP_KEEP_LASTING_PIPELINES'] = '0'
    }
    if ($RamMb -ge 22528 -and $RamMb -le 32768) {
        $Defaults['LARP_INFLATE_CACHE_MB'] = '192'
    }
}
