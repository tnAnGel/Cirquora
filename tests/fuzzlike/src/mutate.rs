//! Byte-level mutation engine (libFuzzer-style operators) for the rand-driven runner.

use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::Rng;

const INTERESTING: &[u8] = &[
    0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x7f, 0x80, 0xff, b'\r', b'\n', b' ', b'\t', b':', b'[',
    b']', b'/', b'.', b'\\', b'"', b'{', b'}', 0xc0, 0xc1, 0xf5, 0xed,
];

/// Apply 1..=4 random mutations. `dict` tokens are spliced in; `other` is a splice donor.
pub fn mutate(rng: &mut StdRng, data: &mut Vec<u8>, dict: &[&[u8]], other: Option<&[u8]>) {
    let n = rng.gen_range(1..=4);
    for _ in 0..n {
        one(rng, data, dict, other);
    }
    if data.len() > 4 * 1024 * 1024 {
        data.truncate(4 * 1024 * 1024);
    }
}

fn one(rng: &mut StdRng, d: &mut Vec<u8>, dict: &[&[u8]], other: Option<&[u8]>) {
    let len = d.len();
    match rng.gen_range(0..13) {
        0 if len > 0 => {
            let i = rng.gen_range(0..len);
            d[i] ^= 1 << rng.gen_range(0..8);
        }
        1 if len > 0 => {
            let i = rng.gen_range(0..len);
            d[i] = *INTERESTING.choose(rng).unwrap();
        }
        2 if len > 0 => {
            let i = rng.gen_range(0..len);
            d[i] = rng.gen();
        }
        3 => {
            let i = rng.gen_range(0..=len);
            let k = rng.gen_range(1..=8);
            let ins: Vec<u8> = (0..k).map(|_| rng.gen()).collect();
            d.splice(i..i, ins);
        }
        4 if len > 0 => {
            let a = rng.gen_range(0..len);
            let b = (a + rng.gen_range(1..=16)).min(len);
            d.drain(a..b);
        }
        5 if len > 0 => {
            // duplicate a range
            let a = rng.gen_range(0..len);
            let b = (a + rng.gen_range(1..=64)).min(len);
            let chunk = d[a..b].to_vec();
            let at = rng.gen_range(0..=d.len());
            d.splice(at..at, chunk);
        }
        6 if len > 0 => {
            // truncate
            d.truncate(rng.gen_range(0..len));
        }
        7 if !dict.is_empty() => {
            let t = *dict.choose(rng).unwrap();
            let at = rng.gen_range(0..=len);
            if rng.gen_bool(0.5) && len > 0 {
                let end = (at + t.len()).min(len);
                d.splice(at.min(len)..end, t.iter().copied());
            } else {
                d.splice(at..at, t.iter().copied());
            }
        }
        8 => {
            // repeat a byte many times (oversize / long-run probes)
            let at = rng.gen_range(0..=len);
            let b = if rng.gen_bool(0.5) {
                *INTERESTING.choose(rng).unwrap()
            } else {
                b'a'
            };
            let k = *[
                2usize, 63, 64, 255, 256, 1023, 1024, 8189, 8192, 8193, 20_000, 70_000,
            ]
            .choose(rng)
            .unwrap();
            d.splice(at..at, std::iter::repeat(b).take(k));
        }
        9 if len > 1 => {
            let a = rng.gen_range(0..len);
            let b = rng.gen_range(0..len);
            d.swap(a, b);
        }
        10 => {
            if let Some(o) = other.filter(|o| !o.is_empty()) {
                let a = rng.gen_range(0..o.len());
                let b = (a + rng.gen_range(1..=o.len() - a)).min(o.len());
                let at = rng.gen_range(0..=len);
                d.splice(at..at, o[a..b].iter().copied());
            }
        }
        11 if len > 0 => {
            // overwrite a u16/u32 with an interesting integer (length fields!)
            let i = rng.gen_range(0..len);
            let v: u32 = *[
                0u32,
                1,
                0xff,
                0x100,
                0x7fff,
                0x8000,
                0xffff,
                0x7fff_ffff,
                u32::MAX,
            ]
            .choose(rng)
            .unwrap();
            let bytes = v.to_be_bytes();
            let k = if rng.gen_bool(0.5) { 1 } else { 2 };
            for (j, b) in bytes[4 - k..].iter().enumerate() {
                if i + j < d.len() {
                    d[i + j] = *b;
                }
            }
        }
        _ => {
            let at = rng.gen_range(0..=len);
            d.insert(at, rng.gen());
        }
    }
}
