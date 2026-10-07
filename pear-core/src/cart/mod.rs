//! The game card: the ROM image, its header, the command protocol after boot (`bus`) and the
//! save chip on AUXSPI (`backup`).

pub mod backup;
pub mod bus;
pub mod header;

pub use header::{BootBinary, Header, HeaderError, SecureArea};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CartError {
    Header(HeaderError),
    /// The secure area is KEY1-encrypted; decrypting it needs BIOS-derived keys.
    EncryptedSecureArea { gamecode: String },
    /// A DSi-only cartridge (unit code 03h). DSi mode is not implemented.
    DsiOnly { gamecode: String },
}

impl std::fmt::Display for CartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CartError::Header(e) => write!(f, "{e}"),
            CartError::EncryptedSecureArea { gamecode } => write!(
                f,
                "{gamecode}: the secure area is encrypted. Pear needs a dump with a decrypted secure \
                 area (decrypting it takes keys from the DS BIOS, which Pear never uses)"
            ),
            CartError::DsiOnly { gamecode } => {
                write!(f, "{gamecode}: a DSi-only cartridge; Pear runs DS mode only")
            }
        }
    }
}

impl std::error::Error for CartError {}

impl From<HeaderError> for CartError {
    fn from(e: HeaderError) -> Self {
        CartError::Header(e)
    }
}

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Cart {
    /// The image: not part of a save state (the live machine keeps its own).
    #[cfg_attr(feature = "savestate", serde(skip))]
    pub rom: Vec<u8>,
    pub header: Header,
    pub secure: SecureArea,
    /// The 32-bit chip ID the cart answers to "Get ROM Chip ID" (stored at 27FF800h on boot).
    pub chip_id: u32,
}

impl Cart {
    /// Parse and check a ROM image. Refuses encrypted secure areas and DSi-only carts.
    pub fn load(rom: Vec<u8>) -> Result<Cart, CartError> {
        let header = Header::parse(&rom)?;
        if header.is_dsi_only() {
            return Err(CartError::DsiOnly { gamecode: header.gamecode_str() });
        }
        let secure = header.secure_area(&rom);
        if secure == SecureArea::Encrypted {
            return Err(CartError::EncryptedSecureArea { gamecode: header.gamecode_str() });
        }
        let chip_id = chip_id_for((rom.len() as u64).max(header.chip_size()));
        Ok(Cart { rom, header, secure, chip_id })
    }
}

/// A chip ID for a ROM of `len` bytes (GBATEK "Get ROM Chip ID"): manufacturer C2h (Macronix),
/// size byte (N+1) MB up to 128 MB, else (100h-N)*256 MB; bit31 (4th byte bit7) marks the newer
/// protocol used by 128 MB and bigger chips.
pub fn chip_id_for(len: u64) -> u32 {
    let mb = len.div_ceil(1 << 20).max(1);
    let size = if mb <= 128 { (mb.next_power_of_two() - 1) as u32 } else { 0x100 - (mb.div_ceil(256) as u32) };
    let flags: u32 = if mb >= 128 { 0x80 } else { 0 };
    0xC2 | (size & 0xFF) << 8 | flags << 24
}
