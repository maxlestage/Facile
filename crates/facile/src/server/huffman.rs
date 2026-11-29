//! The Huffman code of HPACK and QPACK (RFC 7541, appendix B): header
//! names and values travel in it, about a quarter shorter.

use std::sync::OnceLock;

/// The code of each byte and its length in bits. The 257th symbol, the end
/// of a text, is thirty bits set: its beginning is what fills a last byte.
#[rustfmt::skip]
const CODES: [(u32, u8); 256] = [
    (0x1ff8, 13), (0x7fffd8, 23), (0xfffffe2, 28), (0xfffffe3, 28), (0xfffffe4, 28), (0xfffffe5, 28), (0xfffffe6, 28), (0xfffffe7, 28),
    (0xfffffe8, 28), (0xffffea, 24), (0x3ffffffc, 30), (0xfffffe9, 28), (0xfffffea, 28), (0x3ffffffd, 30), (0xfffffeb, 28),
    (0xfffffec, 28), (0xfffffed, 28), (0xfffffee, 28), (0xfffffef, 28), (0xffffff0, 28), (0xffffff1, 28), (0xffffff2, 28),
    (0x3ffffffe, 30), (0xffffff3, 28), (0xffffff4, 28), (0xffffff5, 28), (0xffffff6, 28), (0xffffff7, 28), (0xffffff8, 28),
    (0xffffff9, 28), (0xffffffa, 28), (0xffffffb, 28), (0x14, 6), (0x3f8, 10), (0x3f9, 10), (0xffa, 12), (0x1ff9, 13), (0x15, 6),
    (0xf8, 8), (0x7fa, 11), (0x3fa, 10), (0x3fb, 10), (0xf9, 8), (0x7fb, 11), (0xfa, 8), (0x16, 6), (0x17, 6), (0x18, 6), (0x0, 5),
    (0x1, 5), (0x2, 5), (0x19, 6), (0x1a, 6), (0x1b, 6), (0x1c, 6), (0x1d, 6), (0x1e, 6), (0x1f, 6), (0x5c, 7), (0xfb, 8), (0x7ffc, 15),
    (0x20, 6), (0xffb, 12), (0x3fc, 10), (0x1ffa, 13), (0x21, 6), (0x5d, 7), (0x5e, 7), (0x5f, 7), (0x60, 7), (0x61, 7), (0x62, 7),
    (0x63, 7), (0x64, 7), (0x65, 7), (0x66, 7), (0x67, 7), (0x68, 7), (0x69, 7), (0x6a, 7), (0x6b, 7), (0x6c, 7), (0x6d, 7), (0x6e, 7),
    (0x6f, 7), (0x70, 7), (0x71, 7), (0x72, 7), (0xfc, 8), (0x73, 7), (0xfd, 8), (0x1ffb, 13), (0x7fff0, 19), (0x1ffc, 13),
    (0x3ffc, 14), (0x22, 6), (0x7ffd, 15), (0x3, 5), (0x23, 6), (0x4, 5), (0x24, 6), (0x5, 5), (0x25, 6), (0x26, 6), (0x27, 6),
    (0x6, 5), (0x74, 7), (0x75, 7), (0x28, 6), (0x29, 6), (0x2a, 6), (0x7, 5), (0x2b, 6), (0x76, 7), (0x2c, 6), (0x8, 5), (0x9, 5),
    (0x2d, 6), (0x77, 7), (0x78, 7), (0x79, 7), (0x7a, 7), (0x7b, 7), (0x7ffe, 15), (0x7fc, 11), (0x3ffd, 14), (0x1ffd, 13),
    (0xffffffc, 28), (0xfffe6, 20), (0x3fffd2, 22), (0xfffe7, 20), (0xfffe8, 20), (0x3fffd3, 22), (0x3fffd4, 22), (0x3fffd5, 22),
    (0x7fffd9, 23), (0x3fffd6, 22), (0x7fffda, 23), (0x7fffdb, 23), (0x7fffdc, 23), (0x7fffdd, 23), (0x7fffde, 23), (0xffffeb, 24),
    (0x7fffdf, 23), (0xffffec, 24), (0xffffed, 24), (0x3fffd7, 22), (0x7fffe0, 23), (0xffffee, 24), (0x7fffe1, 23), (0x7fffe2, 23),
    (0x7fffe3, 23), (0x7fffe4, 23), (0x1fffdc, 21), (0x3fffd8, 22), (0x7fffe5, 23), (0x3fffd9, 22), (0x7fffe6, 23), (0x7fffe7, 23),
    (0xffffef, 24), (0x3fffda, 22), (0x1fffdd, 21), (0xfffe9, 20), (0x3fffdb, 22), (0x3fffdc, 22), (0x7fffe8, 23), (0x7fffe9, 23),
    (0x1fffde, 21), (0x7fffea, 23), (0x3fffdd, 22), (0x3fffde, 22), (0xfffff0, 24), (0x1fffdf, 21), (0x3fffdf, 22), (0x7fffeb, 23),
    (0x7fffec, 23), (0x1fffe0, 21), (0x1fffe1, 21), (0x3fffe0, 22), (0x1fffe2, 21), (0x7fffed, 23), (0x3fffe1, 22), (0x7fffee, 23),
    (0x7fffef, 23), (0xfffea, 20), (0x3fffe2, 22), (0x3fffe3, 22), (0x3fffe4, 22), (0x7ffff0, 23), (0x3fffe5, 22), (0x3fffe6, 22),
    (0x7ffff1, 23), (0x3ffffe0, 26), (0x3ffffe1, 26), (0xfffeb, 20), (0x7fff1, 19), (0x3fffe7, 22), (0x7ffff2, 23), (0x3fffe8, 22),
    (0x1ffffec, 25), (0x3ffffe2, 26), (0x3ffffe3, 26), (0x3ffffe4, 26), (0x7ffffde, 27), (0x7ffffdf, 27), (0x3ffffe5, 26),
    (0xfffff1, 24), (0x1ffffed, 25), (0x7fff2, 19), (0x1fffe3, 21), (0x3ffffe6, 26), (0x7ffffe0, 27), (0x7ffffe1, 27), (0x3ffffe7, 26),
    (0x7ffffe2, 27), (0xfffff2, 24), (0x1fffe4, 21), (0x1fffe5, 21), (0x3ffffe8, 26), (0x3ffffe9, 26), (0xffffffd, 28), (0x7ffffe3, 27),
    (0x7ffffe4, 27), (0x7ffffe5, 27), (0xfffec, 20), (0xfffff3, 24), (0xfffed, 20), (0x1fffe6, 21), (0x3fffe9, 22), (0x1fffe7, 21),
    (0x1fffe8, 21), (0x7ffff3, 23), (0x3fffea, 22), (0x3fffeb, 22), (0x1ffffee, 25), (0x1ffffef, 25), (0xfffff4, 24), (0xfffff5, 24),
    (0x3ffffea, 26), (0x7ffff4, 23), (0x3ffffeb, 26), (0x7ffffe6, 27), (0x3ffffec, 26), (0x3ffffed, 26), (0x7ffffe7, 27),
    (0x7ffffe8, 27), (0x7ffffe9, 27), (0x7ffffea, 27), (0x7ffffeb, 27), (0xffffffe, 28), (0x7ffffec, 27), (0x7ffffed, 27),
    (0x7ffffee, 27), (0x7ffffef, 27), (0x7fffff0, 27), (0x3ffffee, 26),
];

/// What reading four more bits does: the next state, and the byte they ended.
#[derive(Clone, Copy, Default)]
struct Step {
    next: u16,
    byte: u8,
    /// A byte was ended by these bits.
    emits: bool,
    /// These bits belong to no code a text may hold (the end symbol, written out).
    fails: bool,
}

struct Machine {
    /// For each state (a place in the tree of the codes) and each four bits.
    steps: Vec<[Step; 16]>,
    /// The states a text may end in: the bits read since the last byte are
    /// fewer than eight, and all set.
    ends: Vec<bool>,
}

fn machine() -> &'static Machine {
    static MACHINE: OnceLock<Machine> = OnceLock::new();
    MACHINE.get_or_init(|| {
        // The tree of the codes: a node is its two children; a leaf is told by its byte.
        const LEAF: u16 = 0x8000;
        const END: u16 = 0x8100;
        let mut tree: Vec<[u16; 2]> = vec![[0, 0]];
        let mut plant = |code: u32, len: u8, leaf: u16| {
            let mut at = 0usize;
            for i in (0..len).rev() {
                let bit = (code >> i & 1) as usize;
                if i == 0 {
                    tree[at][bit] = leaf;
                } else {
                    if tree[at][bit] == 0 {
                        tree.push([0, 0]);
                        tree[at][bit] = (tree.len() - 1) as u16;
                    }
                    at = tree[at][bit] as usize;
                }
            }
        };
        for (byte, (code, len)) in CODES.iter().enumerate() {
            plant(*code, *len, LEAF | byte as u16);
        }
        plant(0x3fff_ffff, 30, END);
        let mut steps = vec![[Step::default(); 16]; tree.len()];
        for (state, row) in steps.iter_mut().enumerate() {
            for (bits, step) in row.iter_mut().enumerate() {
                let mut at = state as u16;
                for i in (0..4).rev() {
                    let to = tree[at as usize][bits >> i & 1];
                    if to == END {
                        step.fails = true;
                        at = 0;
                    } else if to & LEAF != 0 {
                        // The shortest code is five bits long: four bits end one byte at most.
                        step.emits = true;
                        step.byte = to as u8;
                        at = 0;
                    } else {
                        at = to;
                    }
                }
                step.next = at;
            }
        }
        // The path of set bits from the root, seven bits deep at most.
        let mut ends = vec![false; tree.len()];
        let mut at = 0u16;
        for _ in 0..8 {
            ends[at as usize] = true;
            at = tree[at as usize][1];
            if at & LEAF != 0 {
                break;
            }
        }
        Machine { steps, ends }
    })
}

/// Decodes `src` at the end of `out`. False for bytes that are no text in this code.
pub fn decode(src: &[u8], out: &mut Vec<u8>) -> bool {
    let m = machine();
    let mut state = 0usize;
    out.reserve(src.len() * 8 / 5 + 1);
    for &b in src {
        for bits in [b >> 4, b & 15] {
            let step = m.steps[state][bits as usize];
            if step.fails {
                return false;
            }
            if step.emits {
                out.push(step.byte);
            }
            state = step.next as usize;
        }
    }
    m.ends[state]
}

/// How many bytes `src` takes in this code.
pub fn encoded_len(src: &[u8]) -> usize {
    src.iter().map(|b| CODES[*b as usize].1 as usize).sum::<usize>().div_ceil(8)
}

/// Writes `src` in this code at the end of `out`.
pub fn encode(src: &[u8], out: &mut Vec<u8>) {
    let (mut bits, mut n) = (0u64, 0u32);
    for &b in src {
        let (code, len) = CODES[b as usize];
        bits = bits << len | code as u64;
        n += len as u32;
        while n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    if n > 0 {
        // The last byte is filled with the beginning of the end symbol.
        out.push((bits << (8 - n)) as u8 | (0xff >> n));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn the_examples_of_the_rfc() {
        // RFC 7541, appendix C.4 and C.6.
        for (text, code) in [
            ("www.example.com", "f1e3c2e5f23a6ba0ab90f4ff"),
            ("no-cache", "a8eb10649cbf"),
            ("custom-key", "25a849e95ba97d7f"),
            ("custom-value", "25a849e95bb8e8b4bf"),
            ("302", "6402"),
            ("private", "aec3771a4b"),
            ("Mon, 21 Oct 2013 20:13:21 GMT", "d07abe941054d444a8200595040b8166e082a62d1bff"),
            ("https://www.example.com", "9d29ad171863c78f0b97c8e9ae82ae43d3"),
            (
                "foo=ASDJKHQKBZXOQWEOPIUAXQWEOIU; max-age=3600; version=1",
                "94e7821dd7f2e6c7b335dfdfcd5b3960d5af27087f3672c1ab270fb5291f9587316065c003ed4ee5b1063d5007",
            ),
        ] {
            let mut out = Vec::new();
            encode(text.as_bytes(), &mut out);
            assert_eq!(out, hex(code), "{text}");
            assert_eq!(encoded_len(text.as_bytes()), out.len());
            let mut back = Vec::new();
            assert!(decode(&out, &mut back), "{text}");
            assert_eq!(back, text.as_bytes());
        }
    }

    #[test]
    fn every_byte_comes_back() {
        let all: Vec<u8> = (0..=255u8).chain((0..=255u8).rev()).collect();
        for text in [&all[..], &all[..1], &all[200..260], b"", b"a"] {
            let mut code = Vec::new();
            encode(text, &mut code);
            let mut back = Vec::new();
            assert!(decode(&code, &mut back));
            assert_eq!(back, text);
        }
    }

    #[test]
    fn what_is_not_a_text() {
        let mut out = Vec::new();
        // The end symbol written out, a last byte filled with something else
        // than set bits, and more than seven bits of filling.
        assert!(!decode(&[0xff, 0xff, 0xff, 0xff], &mut out));
        assert!(!decode(&hex("a8eb10649cbe"), &mut out));
        assert!(!decode(&hex("a8eb10649cbfff"), &mut out));
        // A code cut before its end.
        assert!(!decode(&[0xfe], &mut out));
    }
}
