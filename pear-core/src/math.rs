//! The ARM9 maths unit: DIVCNT / DIV_NUMER / DIV_DENOM / DIV_RESULT / DIVREM_RESULT and SQRTCNT /
//! SQRT_PARAM / SQRT_RESULT. Results are computed when a parameter or control register is
//! written; the busy flag reads 0 (the 18-34 / 13 cycle latencies are not modelled yet).
//!
//! Source: GBATEK "DS Maths" (modes, the DIV0 and -MAX/-1 overflow results, the inverted upper
//! half of 32-bit results on overflow).

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Debug, Default)]
pub struct MathUnit {
    pub divcnt: u16,
    pub numer: u64,
    pub denom: u64,
    pub result: u64,
    pub remainder: u64,
    pub sqrtcnt: u16,
    pub sqrt_param: u64,
    pub sqrt_result: u32,
}

impl MathUnit {
    pub fn divide(&mut self) {
        let mode = self.divcnt & 3;
        self.divcnt &= !0xC000;
        if self.denom == 0 {
            self.divcnt |= 0x4000;
        }
        match mode {
            0 => {
                let n = self.numer as i32;
                let d = self.denom as i32;
                let (q, r, overflow) = if d == 0 {
                    (if n < 0 { 1 } else { -1 }, n, true)
                } else if n == i32::MIN && d == -1 {
                    (i32::MIN, 0, true)
                } else {
                    (n / d, n % d, false)
                };
                let mut q64 = q as i64 as u64;
                if overflow {
                    q64 ^= 0xFFFF_FFFF_0000_0000;
                }
                self.result = q64;
                self.remainder = r as i64 as u64;
            }
            _ => {
                let n = self.numer as i64;
                let d = if mode == 2 { self.denom as i64 } else { self.denom as i32 as i64 };
                let (q, r) = if d == 0 {
                    (if n < 0 { 1 } else { -1 }, n)
                } else if n == i64::MIN && d == -1 {
                    (i64::MIN, 0)
                } else {
                    (n / d, n % d)
                };
                self.result = q as u64;
                self.remainder = r as u64;
            }
        }
    }

    pub fn sqrt(&mut self) {
        let v = if self.sqrtcnt & 1 != 0 { self.sqrt_param } else { self.sqrt_param & 0xFFFF_FFFF };
        self.sqrt_result = isqrt64(v) as u32;
    }
}

/// floor(sqrt(v)).
pub fn isqrt64(v: u64) -> u64 {
    if v < 2 {
        return v;
    }
    let mut x = (v as f64).sqrt() as u64;
    while x.checked_mul(x).is_none_or(|sq| sq > v) {
        x -= 1;
    }
    while (x + 1).checked_mul(x + 1).is_some_and(|sq| sq <= v) {
        x += 1;
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    fn div(mode: u16, n: u64, d: u64) -> (u64, u64, bool) {
        let mut m = MathUnit { divcnt: mode, numer: n, denom: d, ..Default::default() };
        m.divide();
        (m.result, m.remainder, m.divcnt & 0x4000 != 0)
    }

    #[test]
    fn divisions_and_overflows() {
        assert_eq!(div(0, (-1234i32) as u32 as u64, 10), ((-123i64) as u64, (-4i64) as u64, false));
        // DIV0, 32-bit: result -1 (sign opposite of NUMER), upper half inverted; remainder = numer
        assert_eq!(div(0, 5, 0), (0x0000_0000_FFFF_FFFF, 5, true));
        // -MAX/-1, 32-bit: -MAX with the upper half inverted, i.e. +MAX as a 64-bit value
        assert_eq!(div(0, 0x8000_0000, 0xFFFF_FFFF), (0x0000_0000_8000_0000, 0, false));
        // 64/32 and 64/64
        assert_eq!(div(1, 1 << 40, 3).0, (1u64 << 40) / 3);
        assert_eq!(div(2, 1 << 40, 1 << 33).0, 128);
        assert_eq!(div(2, (-7i64) as u64, 0), (1, (-7i64) as u64, true));
    }

    #[test]
    fn square_roots() {
        let mut m = MathUnit { sqrt_param: 0x1_0000_0001, ..Default::default() };
        m.sqrt();
        assert_eq!(m.sqrt_result, 1, "32-bit mode uses the low word");
        m.sqrtcnt = 1;
        m.sqrt();
        assert_eq!(m.sqrt_result, 0x1_0000);
        assert_eq!(isqrt64(u64::MAX), 0xFFFF_FFFF);
    }
}
