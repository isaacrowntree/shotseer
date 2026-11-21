//! Lossless JPEG (SOF3), as DNG stores raw sensor tiles. Any number of components,
//! predictors 1–7, no restart intervals (what Adobe DNG Converter writes).

/// Decoded tile: `width * components` samples per row.
pub struct Decoded {
    pub width: usize,
    pub height: usize,
    pub components: usize,
    pub data: Vec<u16>,
}

const FAST: u32 = 12;

struct Huff {
    /// Indexed by the next 12 bits: (code length << 8) | symbol; 0 = longer code (slow path).
    lut: [u16; 1 << FAST],
    /// Canonical decoding for longer codes: per length, the largest code (or -1) and the
    /// offset from code to symbol index.
    maxcode: [i32; 17],
    valoff: [i32; 17],
    symbols: Vec<u8>,
}

impl Huff {
    /// `None` for an impossible (over-full) table, as a damaged file might carry.
    fn new(counts: &[u8; 16], symbols: &[u8]) -> Option<Huff> {
        let mut lut = [0u16; 1 << FAST];
        let mut maxcode = [-1i32; 17];
        let mut valoff = [0i32; 17];
        let mut code: i32 = 0;
        let mut k = 0usize;
        for len in 1..=16usize {
            let n = counts[len - 1] as usize;
            valoff[len] = k as i32 - code;
            for _ in 0..n {
                if code >= 1 << len {
                    return None; // more codes of this length than can exist
                }
                if let Some(&sym) = symbols.get(k)
                    && len as u32 <= FAST
                {
                    let shift = FAST - len as u32;
                    let start = (code as usize) << shift;
                    lut[start..start + (1 << shift)].fill(((len as u16) << 8) | sym as u16);
                }
                k += 1;
                code += 1;
            }
            if n > 0 {
                maxcode[len] = code - 1;
            }
            code <<= 1;
        }
        if symbols.iter().any(|&s| s > 16) {
            return None; // lossless JPEG difference categories are 0..=16
        }
        Some(Huff { lut, maxcode, valoff, symbols: symbols.to_vec() })
    }
    /// (length, symbol) of the code at the front of `bits16` (the next 16 bits).
    #[inline]
    fn lookup(&self, bits16: u32) -> Option<(u32, u32)> {
        let e = self.lut[(bits16 >> (16 - FAST)) as usize];
        if e != 0 {
            return Some(((e >> 8) as u32, (e & 0xFF) as u32));
        }
        for len in FAST as usize + 1..=16 {
            let c = (bits16 >> (16 - len)) as i32;
            if c <= self.maxcode[len] {
                let sym = *self.symbols.get((c + self.valoff[len]) as usize)?;
                return Some((len as u32, sym as u32));
            }
        }
        None
    }
}

struct Bits<'a> {
    b: &'a [u8],
    pos: usize,
    acc: u64,
    n: u32,
}

impl Bits<'_> {
    #[inline]
    fn fill(&mut self) {
        while self.n <= 56 {
            let byte = if self.pos < self.b.len() {
                let v = self.b[self.pos];
                self.pos += 1;
                v
            } else {
                0
            };
            self.acc |= (byte as u64) << (56 - self.n);
            self.n += 8;
        }
    }
    #[inline]
    fn peek16(&mut self) -> u32 {
        if self.n < 16 {
            self.fill();
        }
        (self.acc >> 48) as u32
    }
    #[inline]
    fn skip(&mut self, k: u32) {
        self.acc <<= k;
        self.n -= k;
    }
    #[inline]
    fn get(&mut self, k: u32) -> u32 {
        if k == 0 {
            return 0;
        }
        if self.n < k {
            self.fill();
        }
        let v = (self.acc >> (64 - k)) as u32;
        self.skip(k);
        v
    }
}

/// Remove byte stuffing (FF 00 → FF) from entropy-coded data, stopping at the next marker.
fn unstuff(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let v = b[i];
        if v == 0xFF {
            match b.get(i + 1) {
                Some(0x00) => {
                    out.push(0xFF);
                    i += 2;
                    continue;
                }
                Some(0xFF) => {
                    i += 1;
                    continue;
                }
                _ => break,
            }
        }
        out.push(v);
        i += 1;
    }
    out
}

pub fn decode(b: &[u8]) -> Option<Decoded> {
    decode_limited(b, 1 << 26)
}

/// Like [`decode`], refusing images of more than `max_samples` samples (a damaged or hostile
/// header could claim gigabytes).
pub fn decode_limited(b: &[u8], max_samples: usize) -> Option<Decoded> {
    if b.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut i = 2;
    let mut tables: [Option<Huff>; 4] = [None, None, None, None];
    let (mut precision, mut width, mut height) = (0u32, 0usize, 0usize);
    loop {
        while *b.get(i)? == 0xFF && *b.get(i + 1)? == 0xFF {
            i += 1;
        }
        if *b.get(i)? != 0xFF {
            return None;
        }
        let m = *b.get(i + 1)?;
        let len = u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]) as usize;
        let seg = b.get(i + 4..i + 2 + len)?;
        match m {
            0xC3 => {
                if seg.len() < 6 {
                    return None;
                }
                precision = seg[0] as u32;
                if !(2..=16).contains(&precision) {
                    return None;
                }
                height = u16::from_be_bytes([seg[1], seg[2]]) as usize;
                width = u16::from_be_bytes([seg[3], seg[4]]) as usize;
            }
            0xC0..=0xC2 | 0xC5..=0xCF if m != 0xC4 && m != 0xC8 && m != 0xCC => return None, // not lossless
            0xC4 => {
                let mut p = 0;
                while p + 17 <= seg.len() {
                    let id = (seg[p] & 3) as usize;
                    let counts: [u8; 16] = seg[p + 1..p + 17].try_into().ok()?;
                    let n: usize = counts.iter().map(|&c| c as usize).sum();
                    let syms = seg.get(p + 17..p + 17 + n)?;
                    tables[id] = Some(Huff::new(&counts, syms)?);
                    p += 17 + n;
                }
            }
            0xDD => {
                if seg.len() < 2 || u16::from_be_bytes([seg[0], seg[1]]) != 0 {
                    return None; // restart intervals: not written by DNG converters
                }
            }
            0xDA => {
                let ns = *seg.first()? as usize;
                if !(1..=4).contains(&ns) || seg.len() < 4 + 2 * ns {
                    return None;
                }
                let sel: Vec<usize> = (0..ns).map(|k| (seg[2 + k * 2] >> 4) as usize & 3).collect();
                let predictor = seg[1 + ns * 2];
                let pt = (seg[3 + ns * 2] & 15) as u32;
                if pt >= precision || width == 0 || height == 0 || width.checked_mul(height)?.checked_mul(ns)? > max_samples {
                    return None;
                }
                let data = unstuff(&b[i + 2 + len..]);
                return scan(&data, &tables, &sel, precision, width, height, predictor, pt);
            }
            0xD9 => return None,
            _ => {}
        }
        i += 2 + len;
    }
}

#[allow(clippy::too_many_arguments)]
fn scan(
    data: &[u8],
    tables: &[Option<Huff>; 4],
    sel: &[usize],
    precision: u32,
    width: usize,
    height: usize,
    predictor: u8,
    pt: u32,
) -> Option<Decoded> {
    let nc = sel.len();
    let hts: Vec<&Huff> = sel.iter().map(|&t| tables[t].as_ref()).collect::<Option<_>>()?;
    let row = width * nc;
    let mut out = vec![0u16; row * height];
    let mut bits = Bits { b: data, pos: 0, acc: 0, n: 0 };
    let init = 1i32 << (precision - pt - 1);
    for y in 0..height {
        let (prev_rows, cur_rows) = out.split_at_mut(y * row);
        let cur = &mut cur_rows[..row];
        let above: Option<&[u16]> = if y > 0 { Some(&prev_rows[(y - 1) * row..]) } else { None };
        for x in 0..width {
            #[allow(clippy::needless_range_loop)] // c indexes the tables, the output and the predictor alike
            for c in 0..nc {
                let (len, s) = hts[c].lookup(bits.peek16())?;
                bits.skip(len);
                let diff: i32 = match s {
                    0 => 0,
                    16 => -32768,
                    _ => {
                        let v = bits.get(s) as i32;
                        if v < (1 << (s - 1)) { v - (1 << s) + 1 } else { v }
                    }
                };
                let k = x * nc + c;
                let pred: i32 = match above {
                    None => {
                        if x == 0 {
                            init
                        } else {
                            cur[k - nc] as i32
                        }
                    }
                    Some(a) => {
                        let rb = a[k] as i32;
                        if x == 0 {
                            rb
                        } else {
                            let ra = cur[k - nc] as i32;
                            let rc = a[k - nc] as i32;
                            match predictor {
                                1 => ra,
                                2 => rb,
                                3 => rc,
                                4 => ra + rb - rc,
                                5 => ra + ((rb - rc) >> 1),
                                6 => rb + ((ra - rc) >> 1),
                                7 => (ra + rb) >> 1,
                                _ => ra,
                            }
                        }
                    }
                };
                cur[k] = ((pred + diff) as u32 & 0xFFFF) as u16;
            }
        }
    }
    if pt > 0 {
        out.iter_mut().for_each(|v| *v <<= pt);
    }
    Some(Decoded { width, height, components: nc, data: out })
}

#[cfg(test)]
mod tests {
    /// A tiny lossless-JPEG encoder (predictor 1–7, fixed 5-bit codes) to round-trip the decoder.
    fn encode(data: &[u16], width: usize, height: usize, nc: usize, precision: u8, predictor: u8) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        let mut sof = vec![
            0xFF,
            0xC3,
            0,
            (8 + 3 * nc) as u8,
            precision,
            (height >> 8) as u8,
            height as u8,
            (width >> 8) as u8,
            width as u8,
            nc as u8,
        ];
        for c in 0..nc {
            sof.extend([c as u8 + 1, 0x11, 0]);
        }
        out.extend(sof);
        // DHT: 17 symbols (0..=16), all 5-bit codes.
        let mut counts = [0u8; 16];
        counts[4] = 17;
        let mut dht = vec![0xFF, 0xC4, 0, (2 + 1 + 16 + 17) as u8, 0x00];
        dht.extend(counts);
        dht.extend(0..=16u8);
        out.extend(dht);
        let mut sos = vec![0xFF, 0xDA, 0, (6 + 2 * nc) as u8, nc as u8];
        for c in 0..nc {
            sos.extend([c as u8 + 1, 0x00]);
        }
        sos.extend([predictor, 0, 0]);
        out.extend(sos);
        let (mut acc, mut n) = (0u64, 0u32);
        let mut bytes = vec![];
        let mut put = |v: u32, k: u32, bytes: &mut Vec<u8>| {
            acc = (acc << k) | v as u64;
            n += k;
            while n >= 8 {
                let b = (acc >> (n - 8)) as u8;
                bytes.push(b);
                if b == 0xFF {
                    bytes.push(0);
                }
                n -= 8;
            }
        };
        let row = width * nc;
        for y in 0..height {
            for x in 0..width {
                for c in 0..nc {
                    let k = y * row + x * nc + c;
                    let pred: i32 = if y == 0 && x == 0 {
                        1 << (precision - 1)
                    } else if y == 0 {
                        data[k - nc] as i32
                    } else if x == 0 {
                        data[k - row] as i32
                    } else {
                        let (ra, rb, rc) = (data[k - nc] as i32, data[k - row] as i32, data[k - row - nc] as i32);
                        match predictor {
                            1 => ra,
                            2 => rb,
                            3 => rc,
                            4 => ra + rb - rc,
                            5 => ra + ((rb - rc) >> 1),
                            6 => rb + ((ra - rc) >> 1),
                            _ => (ra + rb) >> 1,
                        }
                    };
                    let diff = ((data[k] as i32 - pred) as i16) as i32;
                    let s = if diff == 0 { 0 } else { 32 - diff.unsigned_abs().leading_zeros() };
                    put(s, 5, &mut bytes);
                    if s > 0 && s < 16 {
                        let bits = if diff < 0 { (diff - 1) as u32 & ((1 << s) - 1) } else { diff as u32 };
                        put(bits, s, &mut bytes);
                    }
                }
            }
        }
        put(0x7F, 7, &mut bytes); // pad with ones
        out.extend(bytes);
        out.extend([0xFF, 0xD9]);
        out
    }

    #[test]
    fn round_trips_every_predictor_with_two_components() {
        let (w, h, nc) = (37, 11, 2);
        let mut seed = 12345u32;
        let data: Vec<u16> = (0..w * h * nc)
            .map(|i| {
                seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                (((i * 37) % 9000) as u32 + (seed >> 20) % 900) as u16
            })
            .collect();
        for p in 1..=7 {
            let enc = encode(&data, w, h, nc, 14, p);
            let d = super::decode(&enc).unwrap_or_else(|| panic!("predictor {p} failed"));
            assert_eq!((d.width, d.height, d.components), (w, h, nc));
            assert_eq!(d.data, data, "predictor {p}");
        }
    }
}
