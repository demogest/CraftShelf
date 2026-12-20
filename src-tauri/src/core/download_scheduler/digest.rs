use serde::{Deserialize, Serialize};

/// Expected cryptographic digest for strict download verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "algorithm", content = "value", rename_all = "lowercase")]
pub enum ExpectedHash {
    Sha1(String),
    Md5(String),
    Sha256(String),
    Sha512(String),
}

impl ExpectedHash {
    pub fn matches(&self, sha256_hex: &str, sha512_hex: &str) -> bool {
        matches!(self, Self::Sha256(_) | Self::Sha512(_))
            && self.matches_all("", "", sha256_hex, sha512_hex)
    }

    pub fn matches_all(&self, sha1: &str, md5: &str, sha256_hex: &str, sha512_hex: &str) -> bool {
        match self {
            Self::Sha1(expected) => expected.trim().eq_ignore_ascii_case(sha1),
            Self::Md5(expected) => expected.trim().eq_ignore_ascii_case(md5),
            Self::Sha256(expected) => expected.trim().eq_ignore_ascii_case(sha256_hex),
            Self::Sha512(expected) => expected.trim().eq_ignore_ascii_case(sha512_hex),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Sha1(_) => "SHA-1",
            Self::Md5(_) => "MD5",
            Self::Sha256(_) => "SHA-256",
            Self::Sha512(_) => "SHA-512",
        }
    }
}

// SHA-1 and MD5 are legacy file checksums supplied by upstream catalogs.
// Both consume 512-bit blocks and append the original bit count modulo 2^64.
struct Blocks {
    bytes: u64,
    tail: [u8; 64],
}

impl Blocks {
    fn new() -> Self {
        Self {
            bytes: 0,
            tail: [0; 64],
        }
    }

    fn update(&mut self, mut input: &[u8], mut compress: impl FnMut(&[u8; 64])) {
        let used = (self.bytes % 64) as usize;
        self.bytes = self.bytes.wrapping_add(input.len() as u64);
        if used != 0 {
            let n = input.len().min(64 - used);
            self.tail[used..used + n].copy_from_slice(&input[..n]);
            if used + n < 64 {
                return;
            }
            compress(&self.tail);
            input = &input[n..];
        }
        let (blocks, rest) = input.as_chunks::<64>();
        for block in blocks {
            compress(block);
        }
        self.tail[..rest.len()].copy_from_slice(rest);
    }

    fn finish(mut self, length: [u8; 8], mut compress: impl FnMut(&[u8; 64])) {
        let used = (self.bytes % 64) as usize;
        self.tail[used] = 0x80;
        self.tail[used + 1..].fill(0);
        if used >= 56 {
            compress(&self.tail);
            self.tail.fill(0);
        }
        self.tail[56..].copy_from_slice(&length);
        compress(&self.tail);
    }
}

/// Streaming SHA-1 per RFC 3174, sections 4–6.
pub struct Sha1Hasher {
    state: [u32; 5],
    blocks: Blocks,
}

impl Default for Sha1Hasher {
    fn default() -> Self {
        Self::new()
    }
}
impl Sha1Hasher {
    pub fn new() -> Self {
        Self {
            state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0],
            blocks: Blocks::new(),
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.blocks
            .update(data, |block| Self::compress(&mut self.state, block));
    }

    pub fn finalize(mut self) -> [u8; 20] {
        let bits = self.blocks.bytes.wrapping_mul(8).to_be_bytes();
        self.blocks
            .finish(bits, |block| Self::compress(&mut self.state, block));
        let mut out = [0; 20];
        for (dest, word) in out.chunks_exact_mut(4).zip(self.state) {
            dest.copy_from_slice(&word.to_be_bytes());
        }
        out
    }

    fn compress(state: &mut [u32; 5], block: &[u8; 64]) {
        let mut w = [0u32; 80];
        for (word, chunk) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*chunk);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = *state;
        for (i, x) in w.into_iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5a827999),
                20..=39 => (b ^ c ^ d, 0x6ed9eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdc),
                _ => (b ^ c ^ d, 0xca62c1d6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(x);
            (a, b, c, d, e) = (next, a, b.rotate_left(30), c, d);
        }
        for (s, v) in state.iter_mut().zip([a, b, c, d, e]) {
            *s = s.wrapping_add(v);
        }
    }
}

/// Streaming MD5 per RFC 1321, section 3.
pub struct Md5Hasher {
    state: [u32; 4],
    blocks: Blocks,
}
impl Default for Md5Hasher {
    fn default() -> Self {
        Self::new()
    }
}
impl Md5Hasher {
    pub fn new() -> Self {
        Self {
            state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476],
            blocks: Blocks::new(),
        }
    }
    pub fn update(&mut self, data: &[u8]) {
        self.blocks
            .update(data, |block| Self::compress(&mut self.state, block));
    }
    pub fn finalize(mut self) -> [u8; 16] {
        let bits = self.blocks.bytes.wrapping_mul(8).to_le_bytes();
        self.blocks
            .finish(bits, |block| Self::compress(&mut self.state, block));
        let mut out = [0; 16];
        for (dest, word) in out.chunks_exact_mut(4).zip(self.state) {
            dest.copy_from_slice(&word.to_le_bytes());
        }
        out
    }
    fn compress(state: &mut [u32; 4], block: &[u8; 64]) {
        const S: [[u32; 4]; 4] = [
            [7, 12, 17, 22],
            [5, 9, 14, 20],
            [4, 11, 16, 23],
            [6, 10, 15, 21],
        ];
        const T: [u32; 64] = [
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
        let mut x = [0u32; 16];
        for (word, chunk) in x.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*chunk);
        }
        let [mut a, mut b, mut c, mut d] = *state;
        for (i, k) in T.into_iter().enumerate() {
            let (f, g) = match i {
                0..=15 => ((b & c) | (!b & d), i),
                16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let t = a.wrapping_add(f).wrapping_add(x[g]).wrapping_add(k);
            (a, b, c, d) = (d, b.wrapping_add(t.rotate_left(S[i / 16][i % 4])), b, c);
        }
        for (s, v) in state.iter_mut().zip([a, b, c, d]) {
            *s = s.wrapping_add(v);
        }
    }
}
