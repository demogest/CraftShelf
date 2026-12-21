// Streaming legacy checksums for the two algorithms exposed by CurseForge.
// Keep at most one partial block, regardless of HTTP chunk boundaries.
pub(crate) struct LegacyDigest {
    sha1: bool,
    state: [u32; 5],
    tail: Vec<u8>,
    len: u64,
}
impl LegacyDigest {
    pub(crate) fn new(sha1: bool) -> Self {
        Self {
            sha1,
            state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0],
            tail: Vec::with_capacity(64),
            len: 0,
        }
    }
    pub(crate) fn update(&mut self, mut input: &[u8]) {
        self.len += input.len() as u64;
        if !self.tail.is_empty() {
            let n = (64 - self.tail.len()).min(input.len());
            self.tail.extend_from_slice(&input[..n]);
            if self.tail.len() < 64 {
                return;
            }
            Self::block(self.sha1, &mut self.state, &self.tail);
            self.tail.clear();
            input = &input[n..];
        }
        let mut chunks = input.chunks_exact(64);
        for chunk in &mut chunks {
            Self::block(self.sha1, &mut self.state, chunk);
        }
        self.tail.extend_from_slice(chunks.remainder());
    }
    pub(crate) fn finish(mut self) -> String {
        let bits = self.len * 8;
        let mut padding = [0u8; 128];
        padding[0] = 0x80;
        let n = if self.tail.len() < 56 { 56 } else { 120 } - self.tail.len();
        let length = if self.sha1 {
            bits.to_be_bytes()
        } else {
            bits.to_le_bytes()
        };
        padding[n..n + 8].copy_from_slice(&length);
        self.update(&padding[..n + 8]);
        if self.sha1 {
            hex::encode(
                self.state
                    .into_iter()
                    .flat_map(u32::to_be_bytes)
                    .collect::<Vec<_>>(),
            )
        } else {
            hex::encode(
                self.state
                    .into_iter()
                    .take(4)
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
        }
    }
    fn block(sha1: bool, state: &mut [u32; 5], chunk: &[u8]) {
        let [a0, b0, c0, d0, e0] = *state;
        if sha1 {
            let [mut a, mut b, mut c, mut d, mut e] = *state;
            let mut w = [0u32; 80];
            for (i, word) in chunk.chunks_exact(4).enumerate() {
                w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
            }
            for i in 16..80 {
                w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
            }
            for (i, word) in w.into_iter().enumerate() {
                let (f, k) = match i {
                    0..=19 => ((b & c) | (!b & d), 0x5a827999),
                    20..=39 => (b ^ c ^ d, 0x6ed9eba1),
                    40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdc),
                    _ => (b ^ c ^ d, 0xca62c1d6),
                };
                let t = a
                    .rotate_left(5)
                    .wrapping_add(f)
                    .wrapping_add(e)
                    .wrapping_add(word)
                    .wrapping_add(k);
                [a, b, c, d, e] = [t, a, b.rotate_left(30), c, d];
            }
            for (slot, value) in state.iter_mut().zip([a, b, c, d, e]) {
                *slot = slot.wrapping_add(value);
            }
            return;
        }
        const S: [u32; 64] = [
            7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20,
            5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
            6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
        ];
        const K: [u32; 64] = [
            0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
            0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
            0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
            0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
            0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
            0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
            0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
            0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
            0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
            0xeb86d391,
        ];

        let mut m = [0u32; 16];
        for (i, word) in m.iter_mut().enumerate() {
            let off = i * 4;
            *word =
                u32::from_le_bytes([chunk[off], chunk[off + 1], chunk[off + 2], chunk[off + 3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = if i < 16 {
                ((b & c) | ((!b) & d), i)
            } else if i < 32 {
                ((d & b) | ((!d) & c), (5 * i + 1) % 16)
            } else if i < 48 {
                (b ^ c ^ d, (3 * i + 5) % 16)
            } else {
                (c ^ (b | (!d)), (7 * i) % 16)
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }

        *state = [
            a0.wrapping_add(a),
            b0.wrapping_add(b),
            c0.wrapping_add(c),
            d0.wrapping_add(d),
            e0,
        ];
    }
}
