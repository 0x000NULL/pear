//! The IPC FIFOs: one 16-word FIFO in each direction, with IPCFIFOCNT per CPU.
//!
//! Source: GBATEK "DS Inter Process Communication (IPC)" (the status/enable bits, the error bit
//! on reading empty / writing full, disabled-FIFO behaviour, edge-triggered IRQs 17 and 18).

use std::collections::VecDeque;

pub const IRQ_SEND_EMPTY: u32 = 1 << 17;
pub const IRQ_RECV_NOT_EMPTY: u32 = 1 << 18;

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Debug, Default)]
pub struct IpcFifo {
    /// Words sent by the ARM9 (received by the ARM7), and the reverse.
    pub to7: VecDeque<u32>,
    pub to9: VecDeque<u32>,
    /// IPCFIFOCNT writable bits (2, 10, 14, 15) per CPU: [ARM9, ARM7].
    pub cnt: [u16; 2],
    /// The most recently received word per CPU (read again when empty).
    pub last: [u32; 2],
}

impl IpcFifo {
    /// (send, receive) queues of `cpu` (0 = ARM9, 1 = ARM7).
    fn queues(&self, cpu: usize) -> (&VecDeque<u32>, &VecDeque<u32>) {
        if cpu == 0 { (&self.to7, &self.to9) } else { (&self.to9, &self.to7) }
    }

    fn send_queue(&mut self, cpu: usize) -> &mut VecDeque<u32> {
        if cpu == 0 { &mut self.to7 } else { &mut self.to9 }
    }

    fn recv_queue(&mut self, cpu: usize) -> &mut VecDeque<u32> {
        if cpu == 0 { &mut self.to9 } else { &mut self.to7 }
    }

    pub fn read_cnt(&self, cpu: usize) -> u16 {
        let (send, recv) = self.queues(cpu);
        let mut v = self.cnt[cpu] & 0xC404;
        v |= send.is_empty() as u16;
        v |= ((send.len() == 16) as u16) << 1;
        v |= (recv.is_empty() as u16) << 8;
        v |= ((recv.len() == 16) as u16) << 9;
        v
    }

    /// IRQ conditions (IF.17 / IF.18) for `cpu`.
    fn conditions(&self, cpu: usize) -> u32 {
        let c = self.read_cnt(cpu);
        let mut v = 0;
        if c & 0x0004 != 0 && c & 0x0001 != 0 {
            v |= IRQ_SEND_EMPTY;
        }
        if c & 0x0400 != 0 && c & 0x0100 == 0 {
            v |= IRQ_RECV_NOT_EMPTY;
        }
        v
    }

    /// Both CPUs' IRQ conditions, taken before a change.
    pub fn snapshot(&self) -> [u32; 2] {
        [self.conditions(0), self.conditions(1)]
    }

    /// IF bits to raise per CPU: conditions that went from 0 to 1 since `before`.
    pub fn edges(&self, before: [u32; 2]) -> [u32; 2] {
        let now = self.snapshot();
        [now[0] & !before[0], now[1] & !before[1]]
    }

    pub fn write_cnt(&mut self, cpu: usize, v: u16, mask: u16) {
        let w = mask & 0x8404;
        self.cnt[cpu] = (self.cnt[cpu] & !w) | (v & w);
        if mask & 0x4000 != 0 && v & 0x4000 != 0 {
            self.cnt[cpu] &= !0x4000; // acknowledge the error
        }
        if mask & 0x0008 != 0 && v & 0x0008 != 0 {
            self.send_queue(cpu).clear();
        }
    }

    pub fn send(&mut self, cpu: usize, v: u32) {
        if self.cnt[cpu] & 0x8000 == 0 {
            return;
        }
        if self.send_queue(cpu).len() == 16 {
            self.cnt[cpu] |= 0x4000;
        } else {
            self.send_queue(cpu).push_back(v);
        }
    }

    pub fn receive(&mut self, cpu: usize) -> u32 {
        let enabled = self.cnt[cpu] & 0x8000 != 0;
        match self.recv_queue(cpu).front().copied() {
            None => {
                self.cnt[cpu] |= 0x4000;
                self.last[cpu]
            }
            Some(v) if !enabled => v,
            Some(v) => {
                self.recv_queue(cpu).pop_front();
                self.last[cpu] = v;
                v
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_receive_and_status() {
        let mut f = IpcFifo::default();
        f.write_cnt(0, 0x8000, 0xFFFF);
        f.write_cnt(1, 0x8000, 0xFFFF);
        assert_eq!(f.read_cnt(0) & 0x0303, 0x0101);
        f.send(0, 0x1234);
        assert_eq!(f.read_cnt(0) & 1, 0, "ARM9 send FIFO not empty");
        assert_eq!(f.read_cnt(1) & 0x100, 0, "ARM7 receive FIFO not empty");
        assert_eq!(f.receive(1), 0x1234);
        // empty read: error bit, last value
        assert_eq!(f.receive(1), 0x1234);
        assert_ne!(f.read_cnt(1) & 0x4000, 0);
        f.write_cnt(1, 0xC000, 0xFFFF);
        assert_eq!(f.read_cnt(1) & 0x4000, 0);
        for i in 0..17 {
            f.send(0, i);
        }
        assert_eq!(f.read_cnt(0) & 0x4002, 0x4002, "full + error");
    }

    #[test]
    fn irq_edges() {
        let mut f = IpcFifo::default();
        f.write_cnt(0, 0x8000, 0xFFFF);
        f.write_cnt(1, 0x8400, 0xFFFF); // ARM7: recv-not-empty IRQ
        let b = f.snapshot();
        f.send(0, 1);
        assert_eq!(f.edges(b), [0, IRQ_RECV_NOT_EMPTY]);
        let b = f.snapshot();
        f.send(0, 2);
        assert_eq!(f.edges(b), [0, 0], "still not empty: no new edge");
    }
}
