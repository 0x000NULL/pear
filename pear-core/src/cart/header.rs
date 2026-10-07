//! The DS cartridge header (GBATEK "DS Cartridge Header") and the secure-area check
//! (GBATEK "DS Cartridge Secure Area").

use crate::crc16::crc16;

/// Bytes of the header the firmware copies to main RAM at 27FFE00h.
pub const HEADER_RAM_LEN: usize = 0x170;

/// One boot binary (the ARM9 or ARM7 program loaded by the firmware).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct BootBinary {
    pub rom_offset: u32,
    pub entry: u32,
    pub ram_addr: u32,
    pub size: u32,
}

/// What the first 2K of the secure area holds, which decides whether direct boot can run the
/// ARM9 binary without the BIOS-derived KEY1 tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum SecureArea {
    /// ARM9 rom_offset >= 8000h: the cartridge has no secure area.
    None,
    /// The ID reads "encryObj": a decrypted dump. Boot replaces the ID with E7FFDEFFh x2.
    Decrypted,
    /// The ID already reads E7FFDEFFh x2 (decrypted, ID destroyed as after a real boot).
    DecryptedDestroyed,
    /// The first 2K are zero (Nintendo's devkit way of avoiding encryption). The real BIOS fails
    /// the ID check and overwrites those 2K with E7FFDEFFh; boot does the same.
    Blank,
    /// A homebrew image (no game/maker code) whose ARM9 code starts in 4000h..7FFFh unencrypted;
    /// it boots as is, the way flash-cart loaders run it.
    Homebrew,
    /// Anything else: KEY1-encrypted. Decrypting it needs the key table from the ARM7 BIOS, which
    /// Pear never uses, so the cartridge is refused.
    Encrypted,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Header {
    pub title: String,
    pub gamecode: [u8; 4],
    pub makercode: [u8; 2],
    pub unitcode: u8,
    /// Chip size = 128 KB << capacity.
    pub capacity: u8,
    pub region: u8,
    pub version: u8,
    pub arm9: BootBinary,
    pub arm7: BootBinary,
    pub fnt_offset: u32,
    pub fnt_size: u32,
    pub fat_offset: u32,
    pub fat_size: u32,
    pub icon_offset: u32,
    pub secure_area_crc: u16,
    pub rom_used: u32,
    pub header_size: u32,
    pub logo_crc: u16,
    pub header_crc: u16,
    /// CRC-16 of 000h..15Dh as computed here (equal to `header_crc` on a good dump).
    pub header_crc_calc: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderError {
    TooSmall(usize),
    Arm9OutOfRom,
    Arm7OutOfRom,
    BadHeaderCrc { stored: u16, calc: u16 },
}

impl std::fmt::Display for HeaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HeaderError::TooSmall(n) => write!(f, "file too small for a DS header ({n} bytes)"),
            HeaderError::Arm9OutOfRom => write!(f, "ARM9 binary is empty or lies outside the ROM image"),
            HeaderError::Arm7OutOfRom => write!(f, "ARM7 binary is empty or lies outside the ROM image"),
            HeaderError::BadHeaderCrc { stored, calc } => {
                write!(f, "header CRC {stored:04X}h does not match the header ({calc:04X}h): not a DS ROM image")
            }
        }
    }
}

impl std::error::Error for HeaderError {}

#[inline]
pub(crate) fn rd32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

#[inline]
pub(crate) fn rd16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

impl Header {
    pub fn parse(rom: &[u8]) -> Result<Header, HeaderError> {
        if rom.len() < 0x200 {
            return Err(HeaderError::TooSmall(rom.len()));
        }
        let bin = |o: usize| BootBinary {
            rom_offset: rd32(rom, o),
            entry: rd32(rom, o + 4),
            ram_addr: rd32(rom, o + 8),
            size: rd32(rom, o + 12),
        };
        let title = rom[0..12]
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| if c.is_ascii_graphic() || c == b' ' { c as char } else { '?' })
            .collect();
        let h = Header {
            title,
            gamecode: rom[0x0C..0x10].try_into().unwrap(),
            makercode: rom[0x10..0x12].try_into().unwrap(),
            unitcode: rom[0x12],
            capacity: rom[0x14],
            region: rom[0x1D],
            version: rom[0x1E],
            arm9: bin(0x20),
            arm7: bin(0x30),
            fnt_offset: rd32(rom, 0x40),
            fnt_size: rd32(rom, 0x44),
            fat_offset: rd32(rom, 0x48),
            fat_size: rd32(rom, 0x4C),
            icon_offset: rd32(rom, 0x68),
            secure_area_crc: rd16(rom, 0x6C),
            rom_used: rd32(rom, 0x80),
            header_size: rd32(rom, 0x84),
            logo_crc: rd16(rom, 0x15C),
            header_crc: rd16(rom, 0x15E),
            header_crc_calc: crc16(0xFFFF, &rom[..0x15E]),
        };
        // A real image (retail or homebrew) carries the header CRC at 15Eh; junk does not.
        if h.header_crc != h.header_crc_calc {
            return Err(HeaderError::BadHeaderCrc { stored: h.header_crc, calc: h.header_crc_calc });
        }
        // each binary is non-empty, after the 200h-byte header and inside the file
        let fits = |b: &BootBinary| {
            b.size != 0 && b.rom_offset >= 0x200 && (b.rom_offset as u64 + b.size as u64) <= rom.len() as u64
        };
        if !fits(&h.arm9) {
            return Err(HeaderError::Arm9OutOfRom);
        }
        if !fits(&h.arm7) {
            return Err(HeaderError::Arm7OutOfRom);
        }
        Ok(h)
    }

    pub fn gamecode_str(&self) -> String {
        self.gamecode.iter().map(|&c| if c.is_ascii_graphic() { c as char } else { '.' }).collect()
    }

    /// No game code and no maker code (or ndstool's "####" placeholder): a homebrew image.
    pub fn is_homebrew(&self) -> bool {
        let blank = |b: &[u8]| b.iter().all(|&c| c == 0 || c == b'#');
        blank(&self.gamecode) || self.makercode == [0, 0]
    }

    /// The DSi-only unit code (03h). DSi-enhanced carts (02h) run in DS mode.
    pub fn is_dsi_only(&self) -> bool {
        self.unitcode == 0x03
    }

    /// Chip size in bytes (128 KB << capacity), saturated for absurd values.
    pub fn chip_size(&self) -> u64 {
        (128u64 * 1024) << self.capacity.min(20)
    }

    /// Classify the secure area of `rom` (GBATEK "Secure Area ID").
    pub fn secure_area(&self, rom: &[u8]) -> SecureArea {
        let src = self.arm9.rom_offset as usize;
        if !(0x4000..0x8000).contains(&src) {
            return SecureArea::None;
        }
        let id = &rom[src..src + 8];
        if id == b"encryObj" {
            return SecureArea::Decrypted;
        }
        if rd32(id, 0) == 0xE7FF_DEFF && rd32(id, 4) == 0xE7FF_DEFF {
            return SecureArea::DecryptedDestroyed;
        }
        let end = (src + 0x800).min(rom.len());
        if rom[src..end].iter().all(|&b| b == 0) {
            return SecureArea::Blank;
        }
        if self.is_homebrew() {
            return SecureArea::Homebrew;
        }
        SecureArea::Encrypted
    }
}
