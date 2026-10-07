//! The real-time clock (Seiko S-35180) behind the ARM7's bit-banged register 4000138h.
//!
//! Time comes from `base` (Unix seconds at power-on, settable by the frontend; fixed by default
//! so runs are reproducible) plus the emulated time since power-on, so a headless run sees the
//! clock advance exactly with the emulation. A date/time write moves `base`. The alarm and
//! frequency interrupts (through the SIO's SI line) are not modelled.
//!
//! Source: GBATEK "DS Real-Time Clock (RTC)" (register bits, serial protocol: commands and
//! parameters LSB first, data output after the falling clock edge; both command bit orders).

/// The default clock at power-on: 2026-01-01 00:00:00 (a Thursday).
pub const DEFAULT_BASE: i64 = 1_767_225_600;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Rtc {
    /// Unix seconds at power-on (emulated time 0).
    pub base: i64,
    /// Output lines as last written (bit 0 SIO, 1 /SCK, 2 CS) and the direction bits (4-6).
    reg: u16,
    /// Bits shifted in (writes) or left to shift out (reads) for the current byte.
    shift: u8,
    bits: u8,
    /// The command byte (normalised to LSB-first order), once received.
    cmd: Option<u8>,
    /// Parameter bytes received (writes) or still to send (reads).
    params: Vec<u8>,
    /// Index of the next parameter byte.
    pos: usize,
    stat1: u8,
    stat2: u8,
    adjust: u8,
    free: u8,
    alarm1: [u8; 3],
    alarm2: [u8; 3],
}

impl Default for Rtc {
    fn default() -> Self {
        Rtc {
            base: DEFAULT_BASE,
            reg: 0,
            shift: 0,
            bits: 0,
            cmd: None,
            params: Vec::new(),
            pos: 0,
            stat1: 0x02, // 24-hour mode
            stat2: 0,
            adjust: 0,
            free: 0,
            alarm1: [0; 3],
            alarm2: [0; 3],
        }
    }
}

fn bcd(v: u32) -> u8 {
    ((v / 10) << 4 | (v % 10)) as u8
}

fn from_bcd(v: u8) -> u32 {
    (v >> 4) as u32 * 10 + (v & 0xF) as u32
}

/// Days since 1970-01-01 to (year, month 1-12, day 1-31), proleptic Gregorian.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

/// (year, month, day) to days since 1970-01-01.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

impl Rtc {
    /// Read 4000138h: the output latches, with SIO replaced by the chip's data bit while reading.
    pub fn read(&self) -> u16 {
        let mut v = self.reg;
        if self.reg & 0x10 == 0 {
            v = (v & !1) | (self.shift & 1) as u16;
        }
        v
    }

    /// Write 4000138h at emulated time `secs` (seconds since power-on).
    pub fn write(&mut self, v: u16, secs: u64) {
        let old = self.reg;
        self.reg = v & 0x0FFF;
        let cs = v & 4 != 0;
        let sck = v & 2 != 0;
        let was_cs = old & 4 != 0;
        let was_sck = old & 2 != 0;
        if !cs {
            if was_cs {
                self.end(secs);
            }
            return;
        }
        if !was_cs {
            self.cmd = None;
            self.bits = 0;
            self.shift = 0;
            return;
        }
        let reading = self.cmd.is_some_and(|c| c & 0x80 != 0);
        if was_sck && !sck && reading {
            // Falling edge: the chip outputs its next bit (a new parameter byte every 8).
            if self.bits == 0 {
                self.shift = self.params.get(self.pos).copied().unwrap_or(0);
                self.pos += 1;
            } else {
                self.shift >>= 1;
            }
        }
        if !was_sck && sck {
            // Rising edge: the bit is taken.
            if reading {
                self.bits = (self.bits + 1) % 8;
            } else {
                self.shift = (self.shift >> 1) | ((v as u8 & 1) << 7);
                self.bits += 1;
                if self.bits == 8 {
                    self.bits = 0;
                    let b = self.shift;
                    self.byte(b, secs);
                }
            }
        }
    }

    /// A whole byte arrived from the CPU.
    fn byte(&mut self, b: u8, secs: u64) {
        match self.cmd {
            None => {
                // LSB-first commands have 0110b in bits 0-3; MSB-first ones arrive reversed.
                let c = if b & 0x0F == 0x06 { b } else { b.reverse_bits() };
                if c & 0x0F != 0x06 {
                    return; // not a command: ignore until the next chip select
                }
                self.cmd = Some(c);
                self.params.clear();
                self.pos = 0;
                if c & 0x80 != 0 {
                    self.params = self.read_regs((c >> 4) & 7, secs);
                    self.shift = 0;
                }
            }
            Some(c) if c & 0x80 == 0 => self.params.push(b),
            Some(_) => {}
        }
    }

    /// Chip select released: apply a write command.
    fn end(&mut self, secs: u64) {
        if let Some(c) = self.cmd.take()
            && c & 0x80 == 0
        {
            let p = std::mem::take(&mut self.params);
            self.write_regs((c >> 4) & 7, &p, secs);
        }
        self.bits = 0;
    }

    /// Current (year, month, day, day_of_week, h, m, s), year 2000-based.
    fn now(&self, secs: u64) -> [u32; 7] {
        let t = self.base + secs as i64;
        let days = t.div_euclid(86_400);
        let sod = t.rem_euclid(86_400) as u32;
        let (y, mo, d) = civil(days);
        // 1970-01-01 was a Thursday; day of week 0 = Monday.
        let dow = (days + 3).rem_euclid(7) as u32;
        [(y - 2000).rem_euclid(100) as u32, mo, d, dow, sod / 3600, sod / 60 % 60, sod % 60]
    }

    fn hour_reg(&self, h: u32) -> u8 {
        let pm = ((h >= 12) as u8) << 6;
        if self.stat1 & 2 != 0 { bcd(h) | pm } else { bcd(h % 12) | pm }
    }

    fn read_regs(&mut self, reg: u8, secs: u64) -> Vec<u8> {
        let [y, mo, d, dow, h, mi, s] = self.now(secs);
        match reg {
            0 => {
                let v = self.stat1;
                self.stat1 &= 0x0F; // flags clear on read
                vec![v]
            }
            4 => vec![self.stat2],
            2 => vec![bcd(y), bcd(mo), bcd(d), dow as u8, self.hour_reg(h), bcd(mi), bcd(s)],
            6 => vec![self.hour_reg(h), bcd(mi), bcd(s)],
            1 => self.alarm1.to_vec(),
            5 => self.alarm2.to_vec(),
            3 => vec![self.adjust],
            _ => vec![self.free],
        }
    }

    fn write_regs(&mut self, reg: u8, p: &[u8], secs: u64) {
        let Some(&first) = p.first() else { return };
        match reg {
            0 => {
                if first & 1 != 0 {
                    // Reset: registers to zero, the clock to 2000-01-01 00:00:00.
                    *self = Rtc { base: 946_684_800 - secs as i64, stat1: 0, ..Rtc::default() };
                } else {
                    self.stat1 = (self.stat1 & !0x0E) | (first & 0x0E);
                }
            }
            4 => self.stat2 = first,
            2 | 6 => {
                let [y, mo, d, _, h, mi, s] = self.now(secs);
                let (date, time) = if reg == 2 { p.split_at(p.len().min(4)) } else { (&[][..], p) };
                let get = |a: &[u8], i: usize, mask: u8, cur: u32| a.get(i).map_or(cur, |&v| from_bcd(v & mask));
                let ny = get(date, 0, 0xFF, y);
                let nmo = get(date, 1, 0x1F, mo).clamp(1, 12);
                let nd = get(date, 2, 0x3F, d).clamp(1, 31);
                let mut nh = get(time, 0, 0x3F, h);
                if self.stat1 & 2 == 0 && time.first().is_some_and(|&v| v & 0x40 != 0) {
                    nh += 12;
                }
                let nmi = get(time, 1, 0x7F, mi);
                let ns = get(time, 2, 0x7F, s);
                let days = days_from_civil(2000 + ny as i64, nmo, nd);
                let t = days * 86_400 + (nh * 3600 + nmi * 60 + ns) as i64;
                self.base = t - secs as i64;
            }
            1 => {
                let n = p.len().min(3);
                self.alarm1[..n].copy_from_slice(&p[..n]);
            }
            5 => {
                let n = p.len().min(3);
                self.alarm2[..n].copy_from_slice(&p[..n]);
            }
            3 => self.adjust = first,
            _ => self.free = first,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drive the bus like a program: CS high, then 8 bits per byte LSB first.
    fn transact(rtc: &mut Rtc, cmd: u8, write: &[u8], read: usize, secs: u64) -> Vec<u8> {
        let w = |rtc: &mut Rtc, v: u16| rtc.write(v, secs);
        w(rtc, 0x0060 | 2); // CS low, SCK high
        w(rtc, 0x0060 | 2 | 4); // CS high
        let send = |rtc: &mut Rtc, b: u8| {
            for i in 0..8 {
                let bit = ((b >> i) & 1) as u16;
                w(rtc, 0x0070 | 4 | bit); // SCK low, data out
                w(rtc, 0x0070 | 4 | 2 | bit); // SCK high
            }
        };
        send(rtc, cmd);
        for &b in write {
            send(rtc, b);
        }
        let mut out = Vec::new();
        for _ in 0..read {
            let mut v = 0u8;
            for i in 0..8 {
                w(rtc, 0x0060 | 4); // SCK low, SIO input
                w(rtc, 0x0060 | 4 | 2);
                v |= ((rtc.read() & 1) as u8) << i;
            }
            out.push(v);
        }
        w(rtc, 0x0060 | 2); // CS low
        out
    }

    #[test]
    fn reads_the_default_date() {
        let mut r = Rtc::default();
        // 2026-01-01 00:00:00 + 1h 2m 3s
        let t = transact(&mut r, 0x26 | 0x80, &[], 7, 3723);
        assert_eq!(t, vec![0x26, 0x01, 0x01, 3, 0x01, 0x02, 0x03]);
    }

    #[test]
    fn msb_first_commands_work_too() {
        let mut r = Rtc::default();
        let t = transact(&mut r, (0x66u8 | 0x80).reverse_bits(), &[], 3, 0);
        assert_eq!(t, vec![0x00, 0x00, 0x00]);
    }

    #[test]
    fn writing_the_date_moves_the_clock() {
        let mut r = Rtc::default();
        transact(&mut r, 0x26, &[0x09, 0x12, 0x31, 0, 0x23, 0x59, 0x58], 0, 100);
        let t = transact(&mut r, 0x26 | 0x80, &[], 7, 103);
        assert_eq!(t, vec![0x10, 0x01, 0x01, 4, 0x00, 0x00, 0x01]);
    }

    #[test]
    fn civil_round_trip() {
        for days in [-1, 0, 10_957, 20_454, 30_000] {
            let (y, m, d) = civil(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(civil(20_454), (2026, 1, 1));
    }
}
