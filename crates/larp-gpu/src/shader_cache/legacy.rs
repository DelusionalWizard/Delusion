use blake3::{
    CHUNK_LEN, Hasher,
    hazmat::{HasherExt, Mode, merge_subtrees_non_root, merge_subtrees_root},
};

// Unkeyed BLAKE3 subtree hashes and the final partial chunk of the original
// compiler prefix, including the package version. These come from the
// source lists and cache encoder at 7e56b0d and de5cd94 respectively.
const BEFORE_BOUNDS: &[u8] = include_bytes!("pre-bounds.prefix");
const AFTER_BOUNDS: &[u8] = include_bytes!("bounds.prefix");

pub(super) fn keys(compiler: [u8; 32], settings: &[u8]) -> Option<[[u8; 32]; 2]> {
    // A later change to shared code generation must not reuse either epoch.
    if compiler != include!("migration_baseline.rs") {
        return None;
    }
    Some([
        extend(BEFORE_BOUNDS, settings)?,
        extend(AFTER_BOUNDS, settings)?,
    ])
}

/// Continue an ordinary BLAKE3 hash at a complete-chunk boundary.
fn extend(prefix: &[u8], suffix: &[u8]) -> Option<[u8; 32]> {
    let (chunks, data) = prefix.split_first_chunk::<8>()?;
    let mut chunks = u64::from_le_bytes(*chunks);
    let split = chunks.count_ones() as usize * 32;
    let (nodes, tail) = data.split_at_checked(split)?;
    if chunks == 0 || tail.len() >= CHUNK_LEN {
        return None;
    }
    let mut stack: Vec<[u8; 32]> = nodes.as_chunks::<32>().0.to_vec();
    let bytes = [tail, suffix].concat();
    if bytes.is_empty() {
        return None;
    }
    let mut remaining = bytes.chunks(CHUNK_LEN).peekable();
    let mut right = loop {
        let chunk = remaining.next()?;
        let mut value = Hasher::new()
            .set_input_offset(chunks * CHUNK_LEN as u64)
            .update(chunk)
            .finalize_non_root();
        if remaining.peek().is_none() {
            break value;
        }
        chunks += 1;
        for _ in 0..chunks.trailing_zeros() {
            let left = stack.pop()?;
            value = merge_subtrees_non_root(&left, &value, Mode::Hash);
        }
        stack.push(value);
    };
    while let Some(left) = stack.pop() {
        if stack.is_empty() {
            return Some(*merge_subtrees_root(&left, &right, Mode::Hash).as_bytes());
        }
        right = merge_subtrees_non_root(&left, &right, Mode::Hash);
    }
    None
}

#[cfg(test)]
#[test]
fn legacy_prefix_continuation_matches_the_regular_hash_across_chunk_boundaries() {
    for n in [1024, 1167, 2048, 2390, 4096, 5000, 8704] {
        let prefix: Vec<u8> = (0..n).map(|i| (i % 191) as u8).collect();
        let chunks = n / CHUNK_LEN;
        let mut serialized = (chunks as u64).to_le_bytes().to_vec();
        let mut offset = 0;
        for shift in (0..usize::BITS).rev() {
            let width = 1usize << shift;
            if chunks & width != 0 {
                let begin = offset * CHUNK_LEN;
                offset += width;
                serialized.extend(
                    Hasher::new()
                        .set_input_offset(begin as u64)
                        .update(&prefix[begin..offset * CHUNK_LEN])
                        .finalize_non_root(),
                );
            }
        }
        serialized.extend_from_slice(&prefix[offset * CHUNK_LEN..]);
        for n in [1, 12, 1024, 1025, 2000, 8192] {
            let suffix = vec![0xe3; n];
            assert_eq!(
                extend(&serialized, &suffix),
                Some(*blake3::hash(&[prefix.as_slice(), &suffix].concat()).as_bytes())
            );
        }
    }
}

pub(super) fn bounded_implementation_matches() -> bool {
    larp_shader::emit::scalar_lowering_key() == include!("migration_bounds.rs")
}

#[cfg(test)]
#[test]
fn reproduces_the_pre_bounds_key_from_a_real_precompile_stamp() {
    let mut settings = Vec::new();
    for word in [1u32 << 20, 999_999, 606_782] {
        settings.extend(word.to_le_bytes());
    }
    settings.extend([1, 1]); // 32-lane NVIDIA host.
    for name in larp_shader::SWITCHES {
        settings.extend(name.as_bytes());
        settings.extend([b'=', 0]); // Default translation switches.
    }
    settings.extend(127u32.to_le_bytes());
    let digest = blake3::Hash::from_bytes(extend(BEFORE_BOUNDS, &settings).unwrap()).to_hex();
    assert_eq!(&digest[..16], "a5d4c106161a2459");
}
