//! Small deterministic PRNG shared by the generators (SplitMix64): same seed, same stream.

#[derive(Debug, Clone)]
pub(crate) struct SplitMix64(u64);

impl SplitMix64 {
    pub(crate) fn new(seed: u64) -> Self {
        SplitMix64(seed)
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Value in `0..n` (`n > 0`).
    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// Index drawn with probability proportional to `weights`; panics if all weights are zero.
    pub(crate) fn weighted(&mut self, weights: &[u32]) -> usize {
        let total: u64 = weights.iter().map(|&w| u64::from(w)).sum();
        let mut r = self.next() % total;
        for (i, &w) in weights.iter().enumerate() {
            if r < u64::from(w) {
                return i;
            }
            r -= u64::from(w);
        }
        unreachable!("r < total")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_is_deterministic_and_matches_reference() {
        let mut a = SplitMix64::new(0);
        assert_eq!(a.next(), 0xE220_A839_7B1D_CDAF);
        let mut b = SplitMix64::new(7);
        let mut c = SplitMix64::new(7);
        assert!((0..10).all(|_| b.next() == c.next()));
    }

    #[test]
    fn weighted_skips_zero_weights() {
        let mut r = SplitMix64::new(1);
        for _ in 0..200 {
            assert_eq!(r.weighted(&[0, 0, 5, 0]), 2);
            assert!(r.below(3) < 3);
        }
    }
}
