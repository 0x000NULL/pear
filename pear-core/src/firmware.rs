//! Synthesized firmware: a 256 KB SPI FLASH image built from scratch, never a dump.
//!
//! Layout from GBATEK "DS Firmware Header", "DS Firmware Wifi Calibration Data", "DS Firmware
//! Wifi Internet Access Points" and "DS Firmware User Settings". There is no boot code in it:
//! Pear boots cartridges directly, so the code/data parts (part1-part5) are absent and their
//! pointers are zero. What games read is here: the header fields, the wifi calibration block
//! (with its CRC), three unconfigured access points, and two user-settings areas.

use crate::crc16::crc16;

/// FLASH size of a DS (256 KB).
pub const FIRMWARE_SIZE: usize = 0x4_0000;
/// User settings area 0 (area 1 follows at +100h).
pub const USER_SETTINGS: usize = 0x3_FE00;
/// Bytes of the user settings the firmware copies to RAM at 27FFC80h.
pub const USER_SETTINGS_RAM_LEN: usize = 0x70;

/// What the player would have entered in the DS settings menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSettings {
    /// Up to 10 UTF-16 characters.
    pub nickname: String,
    /// Up to 26 UTF-16 characters.
    pub message: String,
    /// 0..15 (0 = gray).
    pub favorite_color: u8,
    pub birthday_month: u8,
    pub birthday_day: u8,
    /// 0 Japanese, 1 English, 2 French, 3 German, 4 Italian, 5 Spanish.
    pub language: u8,
}

impl Default for UserSettings {
    fn default() -> Self {
        UserSettings {
            nickname: "Pear".into(),
            message: String::new(),
            favorite_color: 11, // green
            birthday_month: 10,
            birthday_day: 6,
            language: 1,
        }
    }
}

/// Touch-screen calibration stored in the user settings: two points, 12-bit ADC and 8-bit
/// pixel positions. Ours is the exact linear map `adc = pixel * 16`, which the TSC model uses
/// in reverse, so a touch at pixel (x, y) reads back as (x, y) through the game's own maths.
pub const CAL_SCR1: (u8, u8) = (0x20, 0x20);
pub const CAL_SCR2: (u8, u8) = (0xE0, 0xA0);
pub const CAL_ADC_PER_PIXEL: u16 = 16;

fn put16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}

/// The 70h-byte user settings record (also the RAM copy at 27FFC80h).
pub fn user_settings_record(s: &UserSettings) -> [u8; USER_SETTINGS_RAM_LEN] {
    let mut r = [0u8; USER_SETTINGS_RAM_LEN];
    put16(&mut r, 0x00, 5); // version, always 5
    r[0x02] = s.favorite_color & 15;
    r[0x03] = s.birthday_month.clamp(1, 12);
    r[0x04] = s.birthday_day.clamp(1, 31);
    let nick: Vec<u16> = s.nickname.encode_utf16().take(10).collect();
    for (i, c) in nick.iter().enumerate() {
        put16(&mut r, 0x06 + 2 * i, *c);
    }
    put16(&mut r, 0x1A, nick.len() as u16);
    let msg: Vec<u16> = s.message.encode_utf16().take(26).collect();
    for (i, c) in msg.iter().enumerate() {
        put16(&mut r, 0x1C + 2 * i, *c);
    }
    put16(&mut r, 0x50, msg.len() as u16);
    // alarm 00:00, disabled
    let adc = |p: u8| p as u16 * CAL_ADC_PER_PIXEL;
    put16(&mut r, 0x58, adc(CAL_SCR1.0));
    put16(&mut r, 0x5A, adc(CAL_SCR1.1));
    r[0x5C] = CAL_SCR1.0;
    r[0x5D] = CAL_SCR1.1;
    put16(&mut r, 0x5E, adc(CAL_SCR2.0));
    put16(&mut r, 0x60, adc(CAL_SCR2.1));
    r[0x62] = CAL_SCR2.0;
    r[0x63] = CAL_SCR2.1;
    // Language and flags: language, autostart (bit 6), the "settings okay" bits 10, 11, 13, 14,
    // 15 (so nothing prompts for user info), backlight max (bits 4-5).
    let flags: u16 = (s.language.min(5) as u16) | 0x30 | 0x40 | 0x0400 | 0x0800 | 0x2000 | 0x4000 | 0x8000;
    put16(&mut r, 0x64, flags);
    r[0x66] = 26; // year 2026, as if the date had been set in the menu
    // 068h RTC offset 0; 06Ch not used (FFh-filled)
    r[0x6C..0x70].fill(0xFF);
    r
}

/// Build the whole FLASH image.
pub fn build(s: &UserSettings) -> Vec<u8> {
    let mut f = vec![0xFFu8; FIRMWARE_SIZE];

    // ---- header (000h-029h)
    f[0x00..0x08].fill(0); // part3/part4 addresses and CRCs: no GUI or wifi code
    f[0x08..0x0C].copy_from_slice(b"MACP");
    f[0x0C..0x18].fill(0); // part1/part2 (boot code) absent; chip size field 0 = 256K
    put16(&mut f, 0x14, 2 << 12); // shift amounts 0, firmware_chipsize/128K = 2
    f[0x18..0x1D].copy_from_slice(&[0x00, 0x12, 0x06, 0x10, 0x26]); // build time, BCD
    f[0x1D] = 0xFF; // console type: Nintendo DS
    put16(&mut f, 0x20, (USER_SETTINGS / 8) as u16);
    put16(&mut f, 0x22, 0x7EC0);
    put16(&mut f, 0x24, 0x7E40);
    put16(&mut f, 0x26, 0); // part5 CRC: no part5

    // ---- wifi calibration (02Ah-1FFh)
    let config_len = 0x138usize;
    put16(&mut f, 0x2C, config_len as u16);
    f[0x2E] = 0;
    f[0x2F] = 0; // version v1-v4
    f[0x30..0x36].fill(0);
    f[0x36..0x3C].copy_from_slice(&[0x00, 0x09, 0xBF, 0x50, 0x45, 0x41]); // MAC
    put16(&mut f, 0x3C, 0x3FFE); // channels 1..13
    put16(&mut f, 0x3E, 0xFFFF);
    f[0x40] = 0x02; // RF chip type 2
    f[0x41] = 0x18; // 24-bit RF entries
    f[0x42] = 0x0C; // 12 entries
    f[0x43] = 0x01;
    f[0x44..0x64].fill(0); // W_CONFIG initial values
    f[0x64..0xCD].fill(0); // BB initial values
    f[0xCD] = 0;
    f[0xCE..0x162].fill(0); // RF initial and per-channel values
    f[0x146..0x154].fill(0xB4); // BB[1Eh] per channel
    f[0x154..0x162].fill(0x10); // RF[9] per channel
    f[0x162] = 0x1A;
    f[0x163] = 0xFF;
    let crc = crc16(0, &f[0x2C..0x2C + config_len]);
    put16(&mut f, 0x2A, crc);

    // ---- firmware code/data (200h-3F9FFh): absent, FFh-filled

    // ---- three unconfigured access points
    for i in 0..3 {
        let base = USER_SETTINGS - 0x400 + i * 0x100;
        let ap = &mut f[base..base + 0x100];
        ap.fill(0);
        ap[0xE7] = 0xFF; // status: not configured
        let crc = crc16(0, &ap[..0xFE]);
        put16(ap, 0xFE, crc);
    }
    f[USER_SETTINGS - 0x100..USER_SETTINGS].fill(0xFF); // 3FD00h not used

    // ---- two user settings areas: area 1 is the newer (count 1 = count 0 + 1)
    let rec = user_settings_record(s);
    for (area, count) in [(0usize, 0u16), (1, 1)] {
        let base = USER_SETTINGS + area * 0x100;
        f[base..base + 0x100].fill(0xFF);
        f[base..base + USER_SETTINGS_RAM_LEN].copy_from_slice(&rec);
        put16(&mut f, base + 0x70, count);
        let crc = crc16(0xFFFF, &f[base..base + 0x70]);
        put16(&mut f, base + 0x72, crc);
    }
    f
}

/// The current user settings area's offset: of the two areas with a valid CRC, the newer by
/// their update counts (GBATEK "DS Firmware User Settings": the count at 70h, modulo 80h, and the
/// newer area's is one more). With one valid area, that one; with none, area 1 (as `build`
/// makes it the newer).
pub fn newest_user_settings(fw: &[u8]) -> usize {
    let area = |n: usize| USER_SETTINGS + n * 0x100;
    let rd = |o: usize| u16::from_le_bytes([fw[o], fw[o + 1]]);
    let valid = |n: usize| {
        let b = area(n);
        fw.len() >= b + 0x74 && rd(b + 0x72) == crc16(0xFFFF, &fw[b..b + 0x70])
    };
    match (valid(0), valid(1)) {
        (true, true) => {
            let (c0, c1) = (rd(area(0) + 0x70), rd(area(1) + 0x70));
            if c0.wrapping_sub(c1) & 0x7F == 1 { area(0) } else { area(1) }
        }
        (true, false) => area(0),
        _ => area(1),
    }
}

/// Whether `img` can stand in for the synthesized firmware: a whole 256K FLASH with at least
/// one valid user settings area. (A host restoring a kept image checks this first.)
pub fn usable(img: &[u8]) -> bool {
    img.len() == FIRMWARE_SIZE && (0..2).any(|n| {
        let b = USER_SETTINGS + n * 0x100;
        u16::from_le_bytes([img[b + 0x72], img[b + 0x73]]) == crc16(0xFFFF, &img[b..b + 0x70])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cart::header::rd16;

    #[test]
    fn newest_user_settings_by_count_and_crc() {
        let mut f = build(&UserSettings::default());
        let (a0, a1) = (USER_SETTINGS, USER_SETTINGS + 0x100);
        assert_eq!(newest_user_settings(&f), a1, "build makes area 1 the newer");
        assert!(usable(&f));
        // area 0 rewritten with count 2 (one more than area 1's): it is the newer
        put16(&mut f, a0 + 0x70, 2);
        let crc = crc16(0xFFFF, &f[a0..a0 + 0x70]);
        put16(&mut f, a0 + 0x72, crc);
        assert_eq!(newest_user_settings(&f), a0);
        // the counts wrap at 80h: area 1 at 0, area 0 at 7Fh, so area 1 is the newer
        put16(&mut f, a0 + 0x70, 0x7F);
        let crc = crc16(0xFFFF, &f[a0..a0 + 0x70]);
        put16(&mut f, a0 + 0x72, crc);
        put16(&mut f, a1 + 0x70, 0);
        let crc = crc16(0xFFFF, &f[a1..a1 + 0x70]);
        put16(&mut f, a1 + 0x72, crc);
        assert_eq!(newest_user_settings(&f), a1);
        // a bad CRC drops an area; with neither valid the image is not usable
        f[a1 + 0x72] ^= 1;
        assert_eq!(newest_user_settings(&f), a0);
        f[a0 + 0x72] ^= 1;
        assert!(!usable(&f));
        assert!(!usable(&f[..0x1000]));
    }

    #[test]
    fn user_settings_have_valid_crcs_and_newest_area() {
        let f = build(&UserSettings::default());
        assert_eq!(f.len(), FIRMWARE_SIZE);
        assert_eq!(rd16(&f, 0x20) as usize * 8, USER_SETTINGS);
        for area in 0..2 {
            let b = USER_SETTINGS + area * 0x100;
            assert_eq!(rd16(&f, b + 0x72), crc16(0xFFFF, &f[b..b + 0x70]), "area {area} CRC");
            assert_eq!(rd16(&f, b), 5, "version");
        }
        let c0 = rd16(&f, USER_SETTINGS + 0x70);
        let c1 = rd16(&f, USER_SETTINGS + 0x170);
        assert_eq!(c1, (c0 + 1) & 0x7F, "area 1 is the newer");
    }

    #[test]
    fn nickname_language_and_calibration() {
        let r = user_settings_record(&UserSettings::default());
        assert_eq!(rd16(&r, 0x1A), 4);
        let nick: Vec<u16> = (0..4).map(|i| rd16(&r, 6 + 2 * i)).collect();
        assert_eq!(String::from_utf16(&nick).unwrap(), "Pear");
        assert_eq!(rd16(&r, 0x64) & 7, 1, "English");
        // Every "settings okay" bit set, "settings lost" clear: no prompt on boot.
        assert_eq!(rd16(&r, 0x64) & 0xEC00, 0xEC00);
        assert_eq!(rd16(&r, 0x64) & 0x0200, 0);
        // Calibration is linear: adc = pixel * 16.
        assert_eq!(rd16(&r, 0x58), r[0x5C] as u16 * 16);
        assert_eq!(rd16(&r, 0x60), r[0x63] as u16 * 16);
    }

    #[test]
    fn wifi_block_and_access_points_crc() {
        let f = build(&UserSettings::default());
        let len = rd16(&f, 0x2C) as usize;
        assert_eq!(rd16(&f, 0x2A), crc16(0, &f[0x2C..0x2C + len]));
        for i in 0..3 {
            let b = USER_SETTINGS - 0x400 + i * 0x100;
            assert_eq!(f[b + 0xE7], 0xFF);
            assert_eq!(rd16(&f, b + 0xFE), crc16(0, &f[b..b + 0xFE]));
        }
    }
}
