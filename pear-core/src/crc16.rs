//! CRC-16 as the DS BIOS computes it (GBATEK "BIOS Misc Functions", GetCRC16): reflected,
//! polynomial A001h, caller-chosen initial value, no final XOR.

pub fn crc16(init: u16, data: &[u8]) -> u16 {
    let mut crc = init;
    for &b in data {
        crc ^= b as u16;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::crc16;

    #[test]
    fn known_vectors() {
        // CRC-16/MODBUS check value (init FFFFh, same polynomial and reflection).
        assert_eq!(crc16(0xFFFF, b"123456789"), 0x4B37);
        // CRC-16/ARC check value (init 0).
        assert_eq!(crc16(0, b"123456789"), 0xBB3D);
    }
}
