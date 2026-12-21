//! Reads the structure of a gzip file, to say which single flipped bits do
//! not change what it decompresses to.
//!
//! A match in DEFLATE (RFC 1951) is "copy `length` bytes from `distance` bytes
//! back". Inside a run of equal bytes, such as the zeros that fill a database
//! page, many distances copy the very same bytes. A flip that turns one of
//! them into another leaves the decompressed data, and so its checksum, as it
//! was. Apart from that only the unused bits that fill the last byte do not
//! matter. Every other bit is a block header, a code table, a literal, a
//! length, the checksum or the size.

use std::collections::{HashMap, HashSet};

const HEADER_BYTES: usize = 10;
const LENGTH_BASE: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// `(bits, code)` to symbol.
type Codes = HashMap<(u32, u32), usize>;

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    /// Read this bit the other way round.
    flipped: Option<usize>,
}

impl Bits<'_> {
    fn bit(&mut self) -> u32 {
        let bit = u32::from(self.data[self.pos / 8] >> (self.pos % 8) & 1);
        let bit = bit ^ u32::from(self.flipped == Some(self.pos));
        self.pos += 1;
        bit
    }

    fn take(&mut self, n: u32) -> usize {
        (0..n).fold(0, |v, i| v | (self.bit() as usize) << i)
    }

    fn symbol(&mut self, codes: &Codes) -> Option<usize> {
        let mut code = 0;
        for bits in 1..=15 {
            code = code << 1 | self.bit();
            if let Some(s) = codes.get(&(bits, code)) {
                return Some(*s);
            }
        }
        None
    }

    /// A distance code and its extra bits.
    fn distance(&mut self, codes: &Codes) -> Option<usize> {
        let symbol = self.symbol(codes).filter(|s| *s < 30)?;
        if symbol < 4 {
            return Some(symbol + 1);
        }
        let extra = symbol as u32 / 2 - 1;
        Some(((2 + symbol % 2) << extra) + 1 + self.take(extra))
    }
}

fn codes(lengths: &[usize]) -> Codes {
    let mut out = Codes::new();
    let mut code = 0;
    for bits in 1..=15 {
        for (symbol, _) in lengths.iter().enumerate().filter(|(_, l)| **l == bits) {
            out.insert((bits as u32, code), symbol);
            code += 1;
        }
        code <<= 1;
    }
    out
}

/// The literal/length codes and the distance codes of a block.
fn tables(bits: &mut Bits<'_>, fixed: bool) -> (Codes, Codes) {
    if fixed {
        let lengths = [vec![8; 144], vec![9; 112], vec![7; 24], vec![8; 8]].concat();
        return (codes(&lengths), codes(&[5; 30]));
    }
    let literals = bits.take(5) + 257;
    let all = literals + bits.take(5) + 1;
    let used = bits.take(4) + 4;
    let mut code_lengths = [0; 19];
    for at in &CODE_LENGTH_ORDER[..used] {
        code_lengths[*at] = bits.take(3);
    }
    let code_lengths = codes(&code_lengths);
    let mut lengths = Vec::new();
    while lengths.len() < all {
        let (value, times) = match bits.symbol(&code_lengths).unwrap() {
            16 => (*lengths.last().unwrap(), 3 + bits.take(2)),
            17 => (0, 3 + bits.take(3)),
            18 => (0, 11 + bits.take(7)),
            length => (length, 1),
        };
        lengths.extend(vec![value; times]);
    }
    (codes(&lengths[..literals]), codes(&lengths[literals..]))
}

/// Every bit of `gzip` (counted from the start of the file, lowest bit of each
/// byte first) that can be flipped without changing what it decompresses to.
/// `plain` is what it decompresses to. The header is not looked at.
pub fn bits_that_do_not_matter(gzip: &[u8], plain: &[u8]) -> HashSet<usize> {
    let mut bits = Bits {
        data: gzip,
        pos: HEADER_BYTES * 8,
        flipped: None,
    };
    let mut found = HashSet::new();
    let mut out = 0;
    loop {
        let last = bits.bit() == 1;
        let kind = bits.take(2);
        if kind == 0 {
            // Stored: the rest of this byte is unused.
            let start = bits.pos.next_multiple_of(8);
            found.extend(bits.pos..start);
            bits.pos = start;
            let size = bits.take(16);
            bits.pos += 16 + size * 8;
            out += size;
        } else {
            let (literals, distances) = tables(&mut bits, kind == 1);
            loop {
                let symbol = bits.symbol(&literals).unwrap();
                match symbol {
                    0..=255 => out += 1,
                    256 => break,
                    _ => {
                        let length =
                            LENGTH_BASE[symbol - 257] + bits.take(LENGTH_EXTRA[symbol - 257]);
                        let start = bits.pos;
                        let distance = bits.distance(&distances).unwrap();
                        let copied = &plain[out..out + length];
                        assert!(copies(plain, out, distance, copied), "a wrong reading");
                        for flipped in start..bits.pos {
                            let mut other = Bits {
                                data: gzip,
                                pos: start,
                                flipped: Some(flipped),
                            };
                            if let Some(distance) = other.distance(&distances)
                                && other.pos == bits.pos
                                && copies(plain, out, distance, copied)
                            {
                                found.insert(flipped);
                            }
                        }
                        out += length;
                    }
                }
            }
        }
        if last {
            break;
        }
    }
    assert_eq!(out, plain.len(), "a wrong reading");
    let end = bits.pos.next_multiple_of(8);
    found.extend(bits.pos..end);
    assert_eq!(
        end / 8 + 8,
        gzip.len(),
        "only the checksum and the size follow"
    );
    found
}

/// Whether copying from `distance` back at `at` gives `expected`.
fn copies(plain: &[u8], at: usize, distance: usize, expected: &[u8]) -> bool {
    distance <= at
        && (0..expected.len()).all(|i| plain[at - distance + i % distance] == expected[i])
}
