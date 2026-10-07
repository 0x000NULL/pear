//! Timers 0-3 of one CPU (both CPUs' timers count at 33.513982 MHz).
//!
//! A running non-cascade timer's counter is derived from the time: it holds `counter` at
//! `start` and ticks every `prescale` cycles after it. Its overflow time is reported to the
//! scheduler (`next_overflow`); cascade (count-up) timers tick on the previous timer's overflow.
//!
//! Source: GBATEK "GBA Timers" ("DS Timers: same as GBA, except F = 33.513982 MHz").

pub const PRESCALE: [u64; 4] = [1, 64, 256, 1024];

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Timer {
    /// TMxCNT_L as written.
    pub reload: u16,
    /// TMxCNT_H.
    pub control: u16,
    /// Counter value at `start` (running, not cascade) or the current value.
    pub counter: u16,
    /// Time (ARM7 cycles) at which `counter` was valid.
    pub start: u64,
}

impl Timer {
    #[inline]
    pub fn enabled(&self) -> bool {
        self.control & 0x80 != 0
    }

    #[inline]
    fn cascade(&self, n: usize) -> bool {
        n > 0 && self.control & 0x04 != 0
    }

    #[inline]
    fn prescale(&self) -> u64 {
        PRESCALE[(self.control & 3) as usize]
    }
}

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Debug, Default)]
pub struct Timers {
    pub t: [Timer; 4],
}

impl Timers {
    /// Counter of timer `n` at `now`.
    pub fn counter(&self, n: usize, now: u64) -> u16 {
        let t = &self.t[n];
        if !t.enabled() || t.cascade(n) {
            return t.counter;
        }
        let ticks = now.saturating_sub(t.start) / t.prescale();
        (t.counter as u64 + ticks) as u16
    }

    /// Bring a running timer's counter up to `now` (keeping its prescaler phase).
    fn settle(&mut self, n: usize, now: u64) {
        let t = &mut self.t[n];
        if t.enabled() && !t.cascade(n) {
            let p = t.prescale();
            let ticks = now.saturating_sub(t.start) / p;
            t.counter = (t.counter as u64 + ticks) as u16;
            t.start += ticks * p;
        }
    }

    pub fn write_reload(&mut self, n: usize, v: u16) {
        self.t[n].reload = v;
    }

    pub fn write_control(&mut self, n: usize, v: u16, now: u64) {
        self.settle(n, now);
        let t = &mut self.t[n];
        let was = t.enabled();
        t.control = v & 0x00C7;
        if !was && t.enabled() {
            t.counter = t.reload;
            t.start = now;
        }
    }

    /// Time of the next overflow of a running, non-cascade timer.
    pub fn next_overflow(&self, n: usize) -> Option<u64> {
        let t = &self.t[n];
        if !t.enabled() || t.cascade(n) {
            return None;
        }
        Some(t.start + (0x1_0000 - t.counter as u64) * t.prescale())
    }

    /// Process every overflow due at or before `now`. Returns the IF bits to raise (timer n =
    /// bit 3+n).
    pub fn run_until(&mut self, now: u64) -> u32 {
        let mut irq = 0;
        loop {
            // The earliest due overflow among the free-running timers.
            let due = (0..4).filter_map(|n| self.next_overflow(n).map(|at| (at, n))).filter(|&(at, _)| at <= now).min();
            let Some((at, n)) = due else { break };
            irq |= self.overflow(n, at);
        }
        irq
    }

    /// Timer `n` overflows at `at`: reload, IRQ, and cascade into the next timer.
    fn overflow(&mut self, n: usize, at: u64) -> u32 {
        let mut irq = 0;
        let t = &mut self.t[n];
        t.counter = t.reload;
        t.start = at;
        if t.control & 0x40 != 0 {
            irq |= 1 << (3 + n);
        }
        if n < 3 {
            let next = &mut self.t[n + 1];
            if next.enabled() && next.cascade(n + 1) {
                let (v, carry) = next.counter.overflowing_add(1);
                next.counter = v;
                if carry {
                    irq |= self.overflow(n + 1, at);
                }
            }
        }
        irq
    }

    /// The earliest overflow among all timers.
    pub fn next_event(&self) -> Option<u64> {
        (0..4).filter_map(|n| self.next_overflow(n)).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_overflows_with_irq() {
        let mut t = Timers::default();
        t.write_reload(0, 0xFFF0);
        t.write_control(0, 0xC0, 100); // enable, IRQ, prescale 1
        assert_eq!(t.counter(0, 105), 0xFFF5);
        assert_eq!(t.next_overflow(0), Some(116));
        assert_eq!(t.run_until(115), 0);
        assert_eq!(t.run_until(116), 1 << 3);
        assert_eq!(t.counter(0, 116), 0xFFF0);
        assert_eq!(t.next_overflow(0), Some(132));
    }

    #[test]
    fn prescaler_and_cascade() {
        let mut t = Timers::default();
        t.write_reload(0, 0xFFFF);
        t.write_control(0, 0x81, 0); // /64
        t.write_reload(1, 0xFFFE);
        t.write_control(1, 0xC4, 0); // cascade, IRQ
        assert_eq!(t.run_until(63), 0);
        assert_eq!(t.run_until(64), 0);
        assert_eq!(t.counter(1, 64), 0xFFFF);
        assert_eq!(t.run_until(128), 1 << 4);
        assert_eq!(t.counter(1, 128), 0xFFFE);
    }

    #[test]
    fn stopping_freezes_the_counter() {
        let mut t = Timers::default();
        t.write_control(0, 0x80, 0);
        t.write_control(0, 0x00, 50);
        assert_eq!(t.counter(0, 1000), 50);
        assert_eq!(t.next_overflow(0), None);
    }
}
