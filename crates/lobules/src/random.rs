//! SplitMix64, the seeded generator of the lobules' jitter, as sbmlsim-c's tests have it.

/// SplitMix64 from the state it holds.
pub(crate) struct Random(pub(crate) u64);

impl Random {
    /// The next 64 bits.
    pub(crate) fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// The next uniform number of `[0, 1)`: the upper 53 bits of [`Random::next_u64`].
    pub(crate) fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A uniform displacement in a unit ball, keyed by signed lattice coordinates.
/// The same site is displaced identically when a stack grows or a ghost becomes tissue.
pub fn stack_offset(seed: u64, [x, y, k]: [i32; 3]) -> [f64; 3] {
    let bits = |n: i32| u64::from(n as u16);
    let mut random = Random(seed ^ bits(x) ^ (bits(y) << 16) ^ (bits(k) << 32));
    loop {
        let v = std::array::from_fn(|_| 2.0 * random.uniform() - 1.0);
        if crate::vector::dot(v, v) <= 1.0 {
            return v;
        }
    }
}
