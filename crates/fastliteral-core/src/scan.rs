const LOW_BITS: u64 = 0x0101_0101_0101_0101;
const HIGH_BITS: u64 = 0x8080_8080_8080_8080;

/// Returns the index of the first byte at or after `start` that is one of `needles`, or is
/// non-ASCII if `stop_at_non_ascii` is set. Returns `bytes.len()` if there is none.
#[inline(always)]
pub(crate) fn find_byte<const N: usize>(
    bytes: &[u8],
    start: usize,
    needles: [u8; N],
    stop_at_non_ascii: bool,
) -> usize {
    let is_hit = |b: u8| {
        needles.iter().fold(false, |hit, &n| hit | (b == n)) | (stop_at_non_ascii & !b.is_ascii())
    };
    // Sets the high bit of every matching byte. Borrows can also mark bytes after a match, so
    // only the lowest set bit is exact.
    let word_hits = |word: u64| {
        needles.iter().fold(
            if stop_at_non_ascii {
                word & HIGH_BITS
            } else {
                0
            },
            |hits, &n| {
                let diff = word ^ (LOW_BITS * u64::from(n));
                hits | (diff.wrapping_sub(LOW_BITS) & !diff & HIGH_BITS)
            },
        )
    };

    // Tiny gaps, as in `\x00\x01`, are cheapest to test one byte at a time.
    for pos in start..start + 3 {
        if pos >= bytes.len() || is_hit(bytes[pos]) {
            return pos.min(bytes.len());
        }
    }

    let mut pos = start + 3;
    let mut skipped_blocks = false;
    while let Some(word) = bytes[pos..].first_chunk::<8>() {
        let hits = word_hits(u64::from_le_bytes(*word));
        if hits != 0 {
            return pos + hits.trailing_zeros() as usize / 8;
        }
        pos += 8;
        // The first word covers short gaps. After it, skip long runs in larger blocks, tested
        // without an early exit so that they compile to vector compares.
        if !skipped_blocks {
            skipped_blocks = true;
            while let Some(block) = bytes[pos..].first_chunk::<32>() {
                if block.iter().fold(false, |hit, &b| hit | is_hit(b)) {
                    break;
                }
                pos += 32;
            }
        }
    }
    while pos < bytes.len() && !is_hit(bytes[pos]) {
        pos += 1;
    }
    pos
}
