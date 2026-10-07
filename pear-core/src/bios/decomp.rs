//! The BIOS decompressors (LZ77, run-length, Huffman), written as push decoders: the caller
//! feeds source data as it arrives, a byte (or for Huffman's bitstream, a word) at a time, so
//! the same code serves the "ReadNormal" SWIs (fed from memory) and the "ReadByCallback" ones
//! (fed by the game's own callback functions, one call per unit).
//!
//! Output goes to memory through `Mem`, in 8-bit units ("Write8bit") or 16-bit units
//! ("Write16bit": a byte waits for its partner; an LZ77 back-reference reads the destination
//! memory, so the BIOS quirk with disp = 0 in 16-bit mode falls out naturally).
//!
//! Source: GBATEK "BIOS Decompression Functions".

/// Memory as the decompressors see it.
pub trait Mem {
    fn r8(&mut self, addr: u32) -> u8;
    fn w8(&mut self, addr: u32, v: u8);
    fn w16(&mut self, addr: u32, v: u16);
}

/// What a decoder wants next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum Need {
    Byte,
    Word,
    Done,
}

/// Destination writer (8- or 16-bit units).
#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Writer {
    pub addr: u32,
    pub wide: bool,
    pending: Option<u8>,
    pub written: u32,
}

impl Writer {
    pub fn new(addr: u32, wide: bool) -> Self {
        Writer { addr, wide, pending: None, written: 0 }
    }

    fn put(&mut self, m: &mut dyn Mem, v: u8) {
        if self.wide {
            match self.pending.take() {
                None => self.pending = Some(v),
                Some(lo) => {
                    m.w16(self.addr.wrapping_sub(1) & !1, lo as u16 | (v as u16) << 8);
                }
            }
        } else {
            m.w8(self.addr, v);
        }
        self.addr = self.addr.wrapping_add(1);
        self.written += 1;
    }

    /// Byte `back` bytes behind the write position, read from memory.
    fn history(&self, m: &mut dyn Mem, back: u32) -> u8 {
        m.r8(self.addr.wrapping_sub(back))
    }

    /// Flush a dangling low byte (odd output length in 16-bit mode).
    pub fn finish(&mut self, m: &mut dyn Mem) {
        if let Some(lo) = self.pending.take() {
            let hi = m.r8(self.addr | 1);
            m.w16(self.addr.wrapping_sub(1) & !1, lo as u16 | (hi as u16) << 8);
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum Decoder {
    Lz77(Lz77),
    Rle(Rle),
    Huff(Huff),
}

impl Decoder {
    /// A decoder for the header word (bits 4-7 = type), or None for a bad type.
    pub fn for_header(header: u32, expect_type: u32, out: Writer) -> Option<Decoder> {
        if (header >> 4) & 0xF != expect_type {
            return None;
        }
        let size = header >> 8;
        Some(match expect_type {
            1 => Decoder::Lz77(Lz77 { out, left: size, flags: 0, bits: 0, first: None }),
            3 => Decoder::Rle(Rle { out, left: size, run: None }),
            _ => Decoder::Huff(Huff {
                out,
                left: size,
                width: (header & 0xF).max(1),
                tree_len: None,
                tree: Vec::new(),
                node: 0,
                acc: 0,
                acc_bits: 0,
            }),
        })
    }

    pub fn need(&self) -> Need {
        match self {
            Decoder::Lz77(d) => if d.left == 0 { Need::Done } else { Need::Byte },
            Decoder::Rle(d) => if d.left == 0 { Need::Done } else { Need::Byte },
            Decoder::Huff(d) => d.need(),
        }
    }

    pub fn feed(&mut self, m: &mut dyn Mem, v: u32) {
        match self {
            Decoder::Lz77(d) => d.feed(m, v as u8),
            Decoder::Rle(d) => d.feed(m, v as u8),
            Decoder::Huff(d) => d.feed(m, v),
        }
    }

    pub fn writer(&mut self) -> &mut Writer {
        match self {
            Decoder::Lz77(d) => &mut d.out,
            Decoder::Rle(d) => &mut d.out,
            Decoder::Huff(d) => &mut d.out,
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Lz77 {
    out: Writer,
    left: u32,
    flags: u8,
    /// Blocks left under the current flag byte.
    bits: u8,
    /// First byte of a compressed block.
    first: Option<u8>,
}

impl Lz77 {
    fn feed(&mut self, m: &mut dyn Mem, b: u8) {
        if self.bits == 0 {
            self.flags = b;
            self.bits = 8;
            return;
        }
        if self.flags & 0x80 == 0 {
            self.out.put(m, b);
            self.left -= 1;
            self.next_block();
            return;
        }
        match self.first.take() {
            None => self.first = Some(b),
            Some(f) => {
                let len = (f >> 4) as u32 + 3;
                let disp = ((f as u32 & 0xF) << 8 | b as u32) + 1;
                for _ in 0..len.min(self.left) {
                    let v = self.out.history(m, disp);
                    self.out.put(m, v);
                }
                self.left -= len.min(self.left);
                self.next_block();
            }
        }
    }

    fn next_block(&mut self) {
        self.flags <<= 1;
        self.bits -= 1;
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Rle {
    out: Writer,
    left: u32,
    /// (compressed, count left) of the current run, after its flag byte.
    run: Option<(bool, u32)>,
}

impl Rle {
    fn feed(&mut self, m: &mut dyn Mem, b: u8) {
        match self.run {
            None => {
                let compressed = b & 0x80 != 0;
                let n = (b & 0x7F) as u32 + if compressed { 3 } else { 1 };
                self.run = Some((compressed, n));
            }
            Some((true, n)) => {
                for _ in 0..n.min(self.left) {
                    self.out.put(m, b);
                }
                self.left -= n.min(self.left);
                self.run = None;
            }
            Some((false, n)) => {
                self.out.put(m, b);
                self.left -= 1;
                self.run = if n > 1 && self.left > 0 { Some((false, n - 1)) } else { None };
            }
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Huff {
    out: Writer,
    left: u32,
    /// Data size in bits (4 or 8).
    width: u32,
    /// Tree table size in bytes ((n+1)*2), once the size byte arrived.
    tree_len: Option<usize>,
    /// Tree table, starting with the size byte at index 0 (offsets are relative to it).
    tree: Vec<u8>,
    /// Current node (index into `tree`).
    node: usize,
    /// Assembled output bits (`width`-bit units, LSB first) for the next 32-bit write.
    acc: u32,
    acc_bits: u32,
}

impl Huff {
    fn need(&self) -> Need {
        if self.left == 0 {
            Need::Done
        } else if self.tree_len.is_none_or(|n| self.tree.len() < n) {
            Need::Byte
        } else {
            Need::Word
        }
    }

    fn feed(&mut self, m: &mut dyn Mem, v: u32) {
        match self.tree_len {
            None => {
                self.tree_len = Some((v as usize & 0xFF) * 2 + 2);
                self.tree.push(v as u8);
                self.node = 1;
            }
            Some(n) if self.tree.len() < n => self.tree.push(v as u8),
            Some(_) => {
                for i in (0..32).rev() {
                    if self.left == 0 {
                        return;
                    }
                    let bit = (v >> i) & 1;
                    let cur = self.tree[self.node] as usize;
                    // child pair at (CurrentAddr AND NOT 1) + Offset*2 + 2
                    let child = (self.node & !1) + (cur & 0x3F) * 2 + 2 + bit as usize;
                    let is_data = cur & (0x80 >> bit) != 0;
                    if is_data {
                        let data = *self.tree.get(child).unwrap_or(&0) as u32;
                        self.acc |= (data & ((1 << self.width) - 1)) << self.acc_bits;
                        self.acc_bits += self.width;
                        self.node = 1;
                        if self.acc_bits == 32 {
                            let w = std::mem::take(&mut self.acc);
                            self.acc_bits = 0;
                            for k in 0..4 {
                                if self.left == 0 {
                                    break;
                                }
                                self.out.put(m, (w >> (8 * k)) as u8);
                                self.left -= 1;
                            }
                        }
                    } else {
                        self.node = child.min(self.tree.len().saturating_sub(1));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub struct Flat(pub Vec<u8>);

    impl Mem for Flat {
        fn r8(&mut self, a: u32) -> u8 {
            self.0[a as usize]
        }
        fn w8(&mut self, a: u32, v: u8) {
            self.0[a as usize] = v;
        }
        fn w16(&mut self, a: u32, v: u16) {
            self.0[a as usize] = v as u8;
            self.0[a as usize + 1] = (v >> 8) as u8;
        }
    }

    fn run(header: u32, kind: u32, body: &[u8], wide: bool, n: usize) -> Vec<u8> {
        let mut m = Flat(vec![0; 0x400]);
        let mut d = Decoder::for_header(header, kind, Writer::new(0x100, wide)).unwrap();
        let mut src = body.iter();
        loop {
            match d.need() {
                Need::Done => break,
                Need::Byte => d.feed(&mut m, *src.next().unwrap() as u32),
                Need::Word => {
                    let w: Vec<u8> = (0..4).map(|_| *src.next().unwrap()).collect();
                    d.feed(&mut m, u32::from_le_bytes(w.try_into().unwrap()));
                }
            }
        }
        d.writer().finish(&mut m);
        m.0[0x100..0x100 + n].to_vec()
    }

    #[test]
    fn lz77_literal_and_backref() {
        // "abcabcabca": 3 literals then copy 7 from disp 2 (3 back)
        let body = [0b0001_0000, b'a', b'b', b'c', 0x40, 0x02];
        assert_eq!(run(0x10 | (10 << 8), 1, &body, false, 10), b"abcabcabca");
        assert_eq!(run(0x10 | (10 << 8), 1, &body, true, 10), b"abcabcabca");
    }

    #[test]
    fn rle_runs() {
        // 2 literal bytes, then 'z' x 5
        let body = [0x01, b'x', b'y', 0x82, b'z'];
        assert_eq!(run(0x30 | (7 << 8), 3, &body, false, 7), b"xyzzzzz");
    }

    #[test]
    fn huffman_8bit() {
        // "Huff" from GBATEK's example: root.0 = data 'f', root.1 -> node {H, u}.
        // tree: [size=1 (2*1+2=4 bytes)] [root: node0 is data, offset 0] [ 'f' ] [child: both data, offset 0]...
        // Layout: idx0 size, idx1 root, idx2-3 root's children, idx4-5 grandchildren.
        // root (idx1): bit7 = node0 is data, offset 0 -> children at (1&!1)+0+2 = 2,3
        // idx2 = 'f' (data), idx3 = inner node: both data, offset 0 -> children at (3&!1)+0+2 = 4,5
        let tree = [2u8, 0x80, b'f', 0xC0, b'H', b'u'];
        // bits: H=10, u=11, f=0, f=0 -> 1011 00.. MSB first
        let stream = 0b1011_0000u32 << 24;
        let mut body = tree.to_vec();
        body.extend_from_slice(&stream.to_le_bytes());
        assert_eq!(run(0x28 | (4 << 8), 2, &body, false, 4), b"Huff");
    }
}
