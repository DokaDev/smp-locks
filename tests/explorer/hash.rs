// SPDX-License-Identifier: GPL-2.0-or-later
//! 128 bits for a state. Two different states with the same ones would hide a part of the search. With
//! ten million states the chance is about 1 in 10^24, if the function mixes as well as it should.

use std::hash::BuildHasherDefault;

const KEYS: [u64; 4] = [
    0x9e37_79b9_7f4a_7c15,
    0xd1b5_4a32_d192_ed03,
    0xa076_1d64_78bd_642f,
    0xe703_7ed1_a0b4_28db,
];

pub struct Hasher([u64; 2]);

fn mix(a: u64, b: u64) -> u64 {
    let product = u128::from(a) * u128::from(b);
    product as u64 ^ (product >> 64) as u64
}

impl Hasher {
    pub fn new() -> Self {
        Self([KEYS[0], KEYS[1]])
    }

    fn pair(&mut self, a: u64, b: u64) {
        let [x, y] = self.0;
        self.0 = [
            mix(x ^ a, KEYS[2] ^ b).wrapping_add(y),
            mix(y ^ b.rotate_left(32), KEYS[3] ^ a.rotate_left(17)).wrapping_add(x),
        ];
    }

    pub fn word(&mut self, word: u64) {
        self.pair(word, 1);
    }

    pub fn words(&mut self, words: &[u64]) {
        let (pairs, rest) = words.as_chunks::<2>();
        for [a, b] in pairs {
            self.pair(*a, *b);
        }
        for word in rest {
            self.word(*word);
        }
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            self.word(u64::from_le_bytes(*word));
        }
        let mut last = [0; 8];
        last[..rest.len()].copy_from_slice(rest);
        self.word(u64::from_le_bytes(last));
    }

    pub fn finish(&self) -> u128 {
        let [x, y] = self.0;
        u128::from(mix(x, KEYS[0] ^ y)) << 64 | u128::from(mix(y, KEYS[1] ^ x.rotate_left(29)))
    }
}

/// For tables whose keys are such numbers already.
#[derive(Default)]
pub struct AsItIs(u64);

pub type BuildAsItIs = BuildHasherDefault<AsItIs>;

impl std::hash::Hasher for AsItIs {
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u64(u64::from(*byte));
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = self.0.rotate_left(8) ^ value;
    }

    fn write_u128(&mut self, value: u128) {
        self.0 = value as u64;
    }

    fn finish(&self) -> u64 {
        self.0
    }
}
