//! VRAM banks A-I and their mapping (VRAMCNT_A..I), in 16K pages.
//!
//! The banks live in one 656K array in LCDC order (A at 0, B at 20000h, ... I at A0000h). Each
//! CPU-visible region (Engine A BG / OBJ, Engine B BG / OBJ, LCDC, ARM7) is a table of 16K pages,
//! each holding the set of banks mapped there; overlapping banks read as the OR of their data and
//! a write goes to all of them. Extended palettes and texture slots are tables of the same kind,
//! used only by the display engines.
//!
//! Source: GBATEK "DS Memory Control - VRAM" (the MST/OFS table, 8-bit writes ignored except
//! for the ARM7's WRAM mode).

pub const PAGE: usize = 16 << 10;

/// (offset in the VRAM array, size) of banks A-I.
pub const BANKS: [(usize, usize); 9] = [
    (0x00000, 0x20000),
    (0x20000, 0x20000),
    (0x40000, 0x20000),
    (0x60000, 0x20000),
    (0x80000, 0x10000),
    (0x90000, 0x04000),
    (0x94000, 0x04000),
    (0x98000, 0x08000),
    (0xA0000, 0x04000),
];

/// CPU-visible VRAM regions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum Region {
    /// 6000000h, up to 512K.
    BgA,
    /// 6200000h, up to 128K.
    BgB,
    /// 6400000h, up to 256K.
    ObjA,
    /// 6600000h, up to 128K.
    ObjB,
    /// 6800000h, 656K.
    Lcdc,
    /// ARM7 6000000h, 256K (banks C/D as work RAM).
    Arm7,
    /// Engine A BG extended palettes (4 slots of 8K = 32K).
    BgExtPalA,
    /// Engine A OBJ extended palette (8K).
    ObjExtPalA,
    /// Engine B BG extended palettes.
    BgExtPalB,
    /// Engine B OBJ extended palette.
    ObjExtPalB,
    /// 3D texture image slots 0-3 (512K).
    TexImage,
    /// 3D texture palette slots 0-5 (16K each, 96K).
    TexPalette,
}

const REGIONS: usize = 12;

/// Size in 16K pages of each region's table (the CPU address window mirrors over it).
const fn region_pages(r: Region) -> usize {
    match r {
        Region::BgA => 32,
        Region::BgB => 8,
        Region::ObjA => 16,
        Region::ObjB => 8,
        Region::Lcdc => 41,
        Region::Arm7 => 16,
        Region::BgExtPalA | Region::BgExtPalB => 2,
        Region::ObjExtPalA | Region::ObjExtPalB => 1,
        Region::TexImage => 32,
        Region::TexPalette => 6,
    }
}

#[derive(Clone, Copy, Default, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
struct Page {
    /// Banks mapped here (bit n = bank n).
    mask: u16,
    /// With exactly one bank: its byte offset in the VRAM array for this page.
    direct: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
struct Mapping {
    region: Region,
    /// First 16K page in the region.
    page: usize,
}

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Vram {
    pub data: Vec<u8>,
    /// VRAMCNT_A..I as written.
    pub cnt: [u8; 9],
    tables: [Vec<Page>; REGIONS],
    /// Where each bank is mapped (None when disabled or not CPU/engine visible).
    mapping: [Option<Mapping>; 9],
}

impl Default for Vram {
    fn default() -> Self {
        Self::new()
    }
}

impl Vram {
    pub fn new() -> Self {
        let mut v = Vram {
            data: vec![0; crate::mem::VRAM_SIZE],
            cnt: [0; 9],
            tables: std::array::from_fn(|i| vec![Page::default(); region_pages(Self::region_of(i))]),
            mapping: [None; 9],
        };
        v.remap();
        v
    }

    fn region_of(i: usize) -> Region {
        [
            Region::BgA,
            Region::BgB,
            Region::ObjA,
            Region::ObjB,
            Region::Lcdc,
            Region::Arm7,
            Region::BgExtPalA,
            Region::ObjExtPalA,
            Region::BgExtPalB,
            Region::ObjExtPalB,
            Region::TexImage,
            Region::TexPalette,
        ][i]
    }

    fn index(r: Region) -> usize {
        r as usize
    }

    /// Write VRAMCNT for `bank` (0 = A .. 8 = I).
    pub fn set_cnt(&mut self, bank: usize, v: u8) {
        if self.cnt[bank] != v {
            self.cnt[bank] = v;
            self.remap();
        }
    }

    /// VRAMSTAT (ARM7 4000240h): bit 0 = C, bit 1 = D mapped to the ARM7.
    pub fn stat(&self) -> u8 {
        let arm7 = |b: usize| matches!(self.mapping[b], Some(Mapping { region: Region::Arm7, .. }));
        arm7(2) as u8 | (arm7(3) as u8) << 1
    }

    /// Where bank `b` goes for its MST/OFS (GBATEK's table), as (region, first page).
    fn place(b: usize, cnt: u8) -> Option<Mapping> {
        if cnt & 0x80 == 0 {
            return None;
        }
        let mst = cnt & 7;
        let ofs = ((cnt >> 3) & 3) as usize;
        let m = |region, page| Some(Mapping { region, page });
        let fg_ofs = (ofs & 1) + 4 * (ofs >> 1); // F/G: 4000h*OFS.0 + 10000h*OFS.1 in 16K pages
        match (b, mst) {
            (_, 0) => m(Region::Lcdc, BANKS[b].0 / PAGE),
            (0..=3, 1) => m(Region::BgA, 8 * ofs),
            (4, 1) => m(Region::BgA, 0),
            (5 | 6, 1) => m(Region::BgA, fg_ofs),
            (0 | 1, 2) => m(Region::ObjA, 8 * (ofs & 1)),
            (4, 2) => m(Region::ObjA, 0),
            (5 | 6, 2) => m(Region::ObjA, fg_ofs),
            (0..=3, 3) => m(Region::TexImage, 8 * ofs),
            (4, 3) => m(Region::TexPalette, 0),
            (5 | 6, 3) => m(Region::TexPalette, (ofs & 1) + 4 * (ofs >> 1)),
            (2, 4) => m(Region::BgB, 0),
            (3, 4) => m(Region::ObjB, 0),
            (4, 4) => m(Region::BgExtPalA, 0),
            (5 | 6, 4) => m(Region::BgExtPalA, ofs & 1),
            (5 | 6, 5) => m(Region::ObjExtPalA, 0),
            (2 | 3, 2) => m(Region::Arm7, 8 * (ofs & 1)),
            (7, 1) => m(Region::BgB, 0),
            (8, 1) => m(Region::BgB, 2),
            (8, 2) => m(Region::ObjB, 0),
            (7, 2) => m(Region::BgExtPalB, 0),
            (8, 3) => m(Region::ObjExtPalB, 0),
            _ => None,
        }
    }

    fn remap(&mut self) {
        for t in self.tables.iter_mut() {
            t.fill(Page::default());
        }
        for (b, &(_, bank_size)) in BANKS.iter().enumerate() {
            let map = Self::place(b, self.cnt[b]);
            self.mapping[b] = map;
            let Some(Mapping { region, page }) = map else { continue };
            let table = &mut self.tables[Self::index(region)];
            // Extended palette slots use only part of a bank: E (64K) covers all 32K of BG
            // slots 0-3; F/G (16K) cover two 8K slots each, which are one 16K page here.
            let pages = (bank_size / PAGE).min(table.len().saturating_sub(page)).max(1);
            for i in 0..pages {
                let Some(p) = table.get_mut(page + i) else { break };
                p.mask |= 1 << b;
            }
        }
        // Direct offsets for pages with exactly one bank.
        for (ri, table) in self.tables.iter_mut().enumerate() {
            for (pi, p) in table.iter_mut().enumerate() {
                p.direct = if p.mask.count_ones() == 1 {
                    let b = p.mask.trailing_zeros() as usize;
                    let start = self.mapping[b].map_or(0, |m| m.page);
                    let _ = ri;
                    Some(BANKS[b].0 + ((pi - start) * PAGE) % BANKS[b].1)
                } else {
                    None
                };
            }
        }
    }

    /// Byte offsets (in `data`) backing `offset` within `region`, for every mapped bank.
    #[inline(always)]
    fn locate(&self, region: Region, offset: usize, mut f: impl FnMut(usize)) {
        let table = &self.tables[Self::index(region)];
        // a page past the region wraps; inside it (nearly always), no division
        let pi = offset / PAGE;
        let pi = if pi < table.len() { pi } else { pi % table.len() };
        let p = table[pi];
        let within = offset % PAGE;
        if let Some(d) = p.direct {
            f(d + within);
            return;
        }
        let mut mask = p.mask;
        while mask != 0 {
            let b = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let start = self.mapping[b].map_or(0, |m| m.page);
            f(BANKS[b].0 + ((pi - start) * PAGE) % BANKS[b].1 + within);
        }
    }

    /// The whole of `region` as it reads (unmapped pages 0, overlapping banks ORed), page by page
    /// into `dst` (resized to the region's size). The 3D renderer reads textures from it.
    pub fn snapshot(&self, region: Region, dst: &mut Vec<u8>) {
        let table = &self.tables[Self::index(region)];
        dst.resize(table.len() * PAGE, 0);
        for (pi, (p, out)) in table.iter().zip(dst.chunks_exact_mut(PAGE)).enumerate() {
            if let Some(d) = p.direct {
                out.copy_from_slice(&self.data[d..d + PAGE]);
                continue;
            }
            out.fill(0);
            let mut mask = p.mask;
            while mask != 0 {
                let b = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let start = self.mapping[b].map_or(0, |m| m.page);
                let o = BANKS[b].0 + ((pi - start) * PAGE) % BANKS[b].1;
                for (x, y) in out.iter_mut().zip(&self.data[o..o + PAGE]) {
                    *x |= y;
                }
            }
        }
    }

    /// Whether anything is mapped at `offset` in `region`.
    pub fn mapped(&self, region: Region, offset: usize) -> bool {
        let table = &self.tables[Self::index(region)];
        table[(offset / PAGE) % table.len()].mask != 0
    }

    #[inline(always)]
    pub fn read8(&self, region: Region, offset: usize) -> u8 {
        let mut v = 0;
        self.locate(region, offset, |o| v |= self.data[o]);
        v
    }

    #[inline(always)]
    pub fn read16(&self, region: Region, offset: usize) -> u16 {
        let offset = offset & !1;
        let mut v = 0;
        self.locate(region, offset, |o| v |= u16::from_le_bytes([self.data[o], self.data[o + 1]]));
        v
    }

    #[inline]
    pub fn read32(&self, region: Region, offset: usize) -> u32 {
        self.read16(region, offset & !3) as u32 | (self.read16(region, (offset & !3) + 2) as u32) << 16
    }

    pub fn write8(&mut self, region: Region, offset: usize, v: u8) {
        let mut targets = [0usize; 9];
        let mut n = 0;
        self.locate(region, offset, |o| {
            targets[n] = o;
            n += 1;
        });
        for &o in &targets[..n] {
            self.data[o] = v;
        }
    }

    pub fn write16(&mut self, region: Region, offset: usize, v: u16) {
        let offset = offset & !1;
        self.write8(region, offset, v as u8);
        self.write8(region, offset + 1, (v >> 8) as u8);
    }

    pub fn write32(&mut self, region: Region, offset: usize, v: u32) {
        self.write16(region, offset & !3, v as u16);
        self.write16(region, (offset & !3) + 2, (v >> 16) as u16);
    }

    /// The ARM9 region and offset for an address in 6000000h-6FFFFFFh.
    pub fn arm9_region(addr: u32) -> (Region, usize) {
        let off = (addr & 0x1F_FFFF) as usize;
        match (addr >> 21) & 7 {
            0 => (Region::BgA, off),
            1 => (Region::BgB, off),
            2 => (Region::ObjA, off),
            3 => (Region::ObjB, off),
            _ => (Region::Lcdc, (addr & 0xF_FFFF) as usize),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lcdc_and_bg_mapping() {
        let mut v = Vram::new();
        assert!(!v.mapped(Region::Lcdc, 0));
        v.set_cnt(0, 0x80); // A -> LCDC
        v.write16(Region::Lcdc, 0x10, 0x1234);
        assert_eq!(v.data[0x10], 0x34);
        v.set_cnt(0, 0x81 | (2 << 3)); // A -> BG-A, OFS 2 (6040000h)
        assert!(!v.mapped(Region::Lcdc, 0));
        assert_eq!(v.read16(Region::BgA, 0x40010), 0x1234);
        assert!(!v.mapped(Region::BgA, 0));
        // 512K BG-A window mirrors over 2 MB
        assert_eq!(v.read16(Region::BgA, 0x80000 + 0x40010), 0x1234);
    }

    #[test]
    fn overlapping_banks_or_reads_and_write_both() {
        let mut v = Vram::new();
        v.set_cnt(5, 0x81); // F -> BG-A 0
        v.set_cnt(6, 0x81); // G -> BG-A 0
        v.write16(Region::BgA, 0, 0x00F0);
        assert_eq!(v.data[BANKS[5].0], 0xF0);
        assert_eq!(v.data[BANKS[6].0], 0xF0);
        v.data[BANKS[6].0] = 0x0F;
        assert_eq!(v.read8(Region::BgA, 0), 0xFF);
    }

    #[test]
    fn arm7_wram_and_vramstat() {
        let mut v = Vram::new();
        v.set_cnt(2, 0x82); // C -> ARM7 0
        v.set_cnt(3, 0x8A); // D -> ARM7 OFS 1 (6020000h)
        assert_eq!(v.stat(), 3);
        v.write32(Region::Arm7, 0x20004, 0xDEAD_BEEF);
        assert_eq!(v.read32(Region::Lcdc, 0x60004), 0); // D is not in LCDC now
        assert_eq!(&v.data[BANKS[3].0 + 4..BANKS[3].0 + 8], &0xDEAD_BEEFu32.to_le_bytes());
    }

    #[test]
    fn engine_b_banks() {
        let mut v = Vram::new();
        v.set_cnt(7, 0x81); // H -> BG-B 0
        v.set_cnt(8, 0x81); // I -> BG-B 8000h
        v.write16(Region::BgB, 0x8002, 0xBEEF);
        assert_eq!(v.read16(Region::Lcdc, 0xA0002), 0); // I not in LCDC
        assert_eq!(u16::from_le_bytes([v.data[BANKS[8].0 + 2], v.data[BANKS[8].0 + 3]]), 0xBEEF);
        // H is 32K: BG-B 0..7FFFh, mirrored over 128K? No: the table has 8 pages; only 2 are H.
        assert!(v.mapped(Region::BgB, 0x4000));
        assert!(!v.mapped(Region::BgB, 0xC000));
    }
}
