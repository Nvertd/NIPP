//! A checksum of a file, to compare a copy with its original: XXH64, which
//! is quick enough to keep up with any drive. <https://xxhash.com>

const P1: u64 = 0x9e37_79b1_85eb_ca87;
const P2: u64 = 0xc2b2_ae3d_27d4_eb4f;
const P3: u64 = 0x1656_67b1_9e37_79f9;
const P4: u64 = 0x85eb_ca77_c2b2_ae63;
const P5: u64 = 0x27d4_eb2f_1656_67c5;

#[derive(Clone)]
pub struct Checksum {
    lanes: [u64; 4],
    len: u64,
    /// What did not fill a block of 32 bytes yet.
    rest: [u8; 32],
    held: usize,
}

impl Default for Checksum {
    fn default() -> Self {
        let lanes = [P1.wrapping_add(P2), P2, 0, 0u64.wrapping_sub(P1)];
        Checksum { lanes, len: 0, rest: [0; 32], held: 0 }
    }
}

fn number(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().expect("8 bytes"))
}

fn round(lane: u64, input: u64) -> u64 {
    lane.wrapping_add(input.wrapping_mul(P2)).rotate_left(31).wrapping_mul(P1)
}

impl Checksum {
    pub fn add(&mut self, mut bytes: &[u8]) {
        self.len += bytes.len() as u64;
        if self.held > 0 {
            let part = bytes.len().min(32 - self.held);
            self.rest[self.held..self.held + part].copy_from_slice(&bytes[..part]);
            self.held += part;
            bytes = &bytes[part..];
            if self.held < 32 {
                return;
            }
            let block = self.rest;
            self.block(&block);
            self.held = 0;
        }
        let mut blocks = bytes.chunks_exact(32);
        for block in &mut blocks {
            self.block(block);
        }
        let rest = blocks.remainder();
        self.rest[..rest.len()].copy_from_slice(rest);
        self.held = rest.len();
    }

    #[inline(always)]
    fn block(&mut self, block: &[u8]) {
        for (lane, part) in self.lanes.iter_mut().zip(block.chunks_exact(8)) {
            *lane = round(*lane, number(part));
        }
    }

    pub fn finish(&self) -> u64 {
        let [a, b, c, d] = self.lanes;
        let mut h = if self.len >= 32 {
            let mut h = a.rotate_left(1);
            h = h.wrapping_add(b.rotate_left(7)).wrapping_add(c.rotate_left(12)).wrapping_add(d.rotate_left(18));
            for lane in self.lanes {
                h = (h ^ round(0, lane)).wrapping_mul(P1).wrapping_add(P4);
            }
            h
        } else {
            P5
        };
        h = h.wrapping_add(self.len);
        let rest = &self.rest[..self.held];
        let mut words = rest.chunks_exact(8);
        for word in &mut words {
            h = (h ^ round(0, number(word))).rotate_left(27).wrapping_mul(P1).wrapping_add(P4);
        }
        let mut rest = words.remainder();
        if rest.len() >= 4 {
            let word = u32::from_le_bytes(rest[..4].try_into().expect("4 bytes")) as u64;
            h = (h ^ word.wrapping_mul(P1)).rotate_left(23).wrapping_mul(P2).wrapping_add(P3);
            rest = &rest[4..];
        }
        for byte in rest {
            h = (h ^ (*byte as u64).wrapping_mul(P5)).rotate_left(11).wrapping_mul(P1);
        }
        h = (h ^ (h >> 33)).wrapping_mul(P2);
        h = (h ^ (h >> 29)).wrapping_mul(P3);
        h ^ (h >> 32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_are_those_of_others() {
        let of = |bytes: &[u8]| {
            let mut sum = Checksum::default();
            sum.add(bytes);
            sum.finish()
        };
        // from the reference
        assert_eq!(of(b""), 0xef46_db37_51d8_e999);
        assert_eq!(of(b"a"), 0xd24e_c4f1_a98c_6e5b);
        assert_eq!(of(b"abc"), 0x44bc_2cf5_ad77_0999);
        assert_eq!(of(b"Nobody inspects the spammish repetition"), 0xfbce_a83c_8a37_8bf1);
        // the same in parts of any size
        let bytes: Vec<u8> = (0..1000u32).map(|i| (i * 7 % 251) as u8).collect();
        for size in [1, 5, 31, 32, 33, 100] {
            let mut sum = Checksum::default();
            bytes.chunks(size).for_each(|part| sum.add(part));
            assert_eq!(sum.finish(), of(&bytes));
        }
    }
}
