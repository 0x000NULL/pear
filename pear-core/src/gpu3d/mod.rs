//! The 3D engine (GBATEK "DS 3D Video"): the geometry command FIFO, the geometry engine
//! (`geometry.rs`) and the rendering engine (`render.rs`).
//!
//! Commands reach the FIFO packed through GXFIFO (4000400h-43Fh) or one per write through the
//! command ports (4000440h-5FFh). The engine takes them at once (no command timing yet), except
//! after SWAP_BUFFERS: it then halts until VBlank, the queue fills up (GXSTAT shows it busy and
//! the FIFO count), and at line 192 the polygon lists swap and the queue drains. The swapped
//! list is drawn at line 214, as on hardware (rendering starts 48 lines before display), so
//! changes the VBlank handler makes to the rendering registers apply; BG0 shows the result
//! during the next frame.

pub mod geometry;
pub mod render;

use geometry::{Geometry, Polygon, param_count, valid};
use std::collections::VecDeque;

pub use render::{H, W};

/// The FIFO's 256 entries plus the 4-entry pipe.
const FIFO_SIZE: usize = 256;

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Gpu3d {
    pub geo: Geometry,
    fifo: VecDeque<(u8, u32)>,
    /// The command collecting parameters, and those collected.
    cur: Option<(u8, Vec<u32>)>,
    /// Packed commands from the last GXFIFO command word still waiting for parameters.
    packed: VecDeque<u8>,
    packed_got: usize,
    /// SWAP_BUFFERS executed: its parameter; the engine waits for VBlank.
    swap_pending: Option<u32>,
    /// The SWAP_BUFFERS bits that apply to the polygons being defined (the previous swap's).
    geo_bits: u32,
    pub render_polys: Vec<Polygon>,
    render_bits: u32,
    /// The picture drawn at line 214, shown as BG0 during the next frame (render::pack).
    pub frame: Vec<u32>,
    /// The low half of a 16-bit write to a command port, waiting for the high half.
    half: u16,
    /// The texture regions as the renderer reads them, taken at each render (buffers reused).
    #[cfg_attr(feature = "savestate", serde(skip))]
    tex: Vec<u8>,
    #[cfg_attr(feature = "savestate", serde(skip))]
    tpal: Vec<u8>,
    /// A parameter buffer kept for the next command (no allocation per command).
    #[cfg_attr(feature = "savestate", serde(skip))]
    spare: Vec<u32>,
    /// The renderer's depth and attribute buffers, kept between frames.
    #[cfg_attr(feature = "savestate", serde(skip))]
    depth: Vec<u32>,
    #[cfg_attr(feature = "savestate", serde(skip))]
    attr: Vec<u32>,
    #[cfg_attr(feature = "savestate", serde(skip))]
    below: Vec<(u32, u32)>,
    /// The frame being drawn on another thread since line 214 (`render`), holding the buffers
    /// and the polygons until `sync` takes them back.
    #[cfg_attr(feature = "savestate", serde(skip))]
    job: Option<std::thread::JoinHandle<Job>>,
}

/// What a render job owns: the polygons, the texture snapshots and the picture's buffers.
struct Job {
    polys: Vec<Polygon>,
    tex: Vec<u8>,
    tpal: Vec<u8>,
    frame: Vec<u32>,
    depth: Vec<u32>,
    attr: Vec<u32>,
    /// Behind anti-aliased edges (render::Renderer::below).
    below: Vec<(u32, u32)>,
}

impl Default for Gpu3d {
    fn default() -> Self {
        Gpu3d {
            geo: Geometry::default(),
            fifo: VecDeque::new(),
            cur: None,
            packed: VecDeque::new(),
            packed_got: 0,
            swap_pending: None,
            geo_bits: 0,
            render_polys: Vec::new(),
            render_bits: 0,
            frame: vec![0; W * H],
            half: 0,
            tex: Vec::new(),
            tpal: Vec::new(),
            spare: Vec::new(),
            depth: Vec::new(),
            attr: Vec::new(),
            below: Vec::new(),
            job: None,
        }
    }
}

/// Draw a job's polygons into its picture: chunks of `CHUNK` rows dealt round-robin to the
/// threads (polygons cluster on the screen, so this balances them), each chunk drawn on its own;
/// a pixel depends only on the ordered polygons, so this gives the same pixels as one pass
/// (render::Renderer::new).
fn draw(j: &mut Job, regs: &render::Regs3d, wbuffer: bool, manual: bool) {
    const CHUNK: usize = 8;
    j.frame.resize(W * H, 0);
    j.depth.resize(W * H, 0);
    j.attr.resize(W * H, 0);
    j.below.resize(W * H, (0, 0));
    let order = render::Renderer::order(&j.polys, manual, regs.dispcnt);
    let threads = render_threads();
    let (tex, tpal) = (&j.tex[..], &j.tpal[..]);
    let mut work: Vec<Vec<_>> = (0..threads).map(|_| Vec::new()).collect();
    let chunks = j
        .frame
        .chunks_mut(CHUNK * W)
        .zip(j.depth.chunks_mut(CHUNK * W))
        .zip(j.attr.chunks_mut(CHUNK * W))
        .zip(j.below.chunks_mut(CHUNK * W));
    for (k, (((color, depth), attr), below)) in chunks.enumerate() {
        work[k % threads].push((k * CHUNK, color, depth, attr, below));
    }
    let order = &order;
    #[allow(clippy::type_complexity)]
    let run = move |list: Vec<(usize, &mut [u32], &mut [u32], &mut [u32], &mut [(u32, u32)])>| {
        for (y0, color, depth, attr, below) in list {
            let mut r = render::Renderer::new(tex, tpal, regs, y0, color, depth, attr, below, wbuffer);
            r.clear();
            r.draw(order);
        }
    };
    std::thread::scope(|sc| {
        let mut work = work.into_iter();
        let first = work.next();
        for list in work {
            sc.spawn(move || {
                performance_cores();
                run(list)
            });
        }
        if let Some(list) = first {
            run(list);
        }
    });
    // edge marking needs the neighbouring rows, so it runs once every chunk is drawn
    if regs.dispcnt & (1 << 5) != 0 {
        render::edge_mark(&mut j.frame, &j.depth, &mut j.attr, regs);
    }
    if regs.dispcnt & (1 << 7) != 0 {
        render::fog(&mut j.frame, &j.depth, &j.attr, regs);
    }
    if regs.dispcnt & (1 << 4) != 0 {
        render::aa_resolve(&mut j.frame, &j.below, &j.attr);
    }
}

/// Apple platforms: ask for the performance cores on a render thread, as the frontends do for
/// the emulation thread (QoS user-interactive). The frame waits for these threads at its end, so
/// at the default QoS an efficiency core or a preemption would stall the emulation. Elsewhere,
/// nothing.
fn performance_cores() {
    #[cfg(target_vendor = "apple")]
    {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
        }
        const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
        // SAFETY: plain FFI call on the current thread with constant arguments; a failure only
        // leaves the default QoS.
        let _ = unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
    }
}

/// Threads the 3D renderer uses (bands of rows): up to 4, fewer on smaller machines.
fn render_threads() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4))
}

impl Gpu3d {
    /// A 32-bit write to 4000400h-40005FFh (`off` from 4000000h).
    pub fn write(&mut self, off: u32, v: u32) {
        if off < 0x440 {
            self.write_gxfifo(v);
        } else {
            let cmd = ((off - 0x400) >> 2) as u8;
            if valid(cmd) {
                self.fifo.push_back((cmd, v));
            }
        }
        self.run();
    }

    /// A 16-bit write: the halves are combined, the high half completes the word.
    pub fn write16(&mut self, off: u32, v: u16) {
        if off & 2 == 0 {
            self.half = v;
        } else {
            self.write(off & !3, self.half as u32 | (v as u32) << 16);
        }
    }

    fn write_gxfifo(&mut self, v: u32) {
        if self.packed.is_empty() {
            if v == 0 {
                return; // NOPs only
            }
            self.packed.extend(v.to_le_bytes());
            self.packed_got = 0;
            self.packed_no_params();
        } else {
            let cmd = self.packed[0];
            self.fifo.push_back((cmd, v));
            self.packed_got += 1;
            if self.packed_got == param_count(cmd) {
                self.packed.pop_front();
                self.packed_got = 0;
                self.packed_no_params();
            }
        }
    }

    /// Queue the packed commands without parameters, up to the next one that has some.
    fn packed_no_params(&mut self) {
        while let Some(&c) = self.packed.front() {
            if param_count(c) != 0 {
                break;
            }
            self.packed.pop_front();
            if c != 0 && valid(c) {
                self.fifo.push_back((c, 0));
            }
        }
        // only trailing NOPs left: the word is done
        if self.packed.iter().all(|&c| c == 0) {
            self.packed.clear();
        }
    }

    /// Execute queued commands until the queue is empty or a swap halts the engine.
    pub fn run(&mut self) {
        while self.swap_pending.is_none() {
            let Some((cmd, p)) = self.fifo.pop_front() else { break };
            let need = param_count(cmd);
            if need == 0 {
                self.execute(cmd, &[]);
                continue;
            }
            let spare = &mut self.spare;
            let (c, params) = self.cur.get_or_insert_with(|| {
                let mut v = std::mem::take(spare);
                v.clear();
                (cmd, v)
            });
            if *c != cmd {
                *c = cmd;
                params.clear();
            }
            params.push(p);
            if params.len() == need {
                let (c, params) = self.cur.take().unwrap();
                self.execute(c, &params);
                self.spare = params;
            }
        }
    }

    fn execute(&mut self, cmd: u8, p: &[u32]) {
        if cmd == 0x50 {
            self.swap_pending = Some(p[0] & 3);
        } else {
            self.geo.execute(cmd, p);
        }
    }

    /// Line 192: a pending swap hands the polygons to the rendering engine; the engine resumes.
    pub fn vblank(&mut self) {
        self.sync();
        if let Some(bits) = self.swap_pending.take() {
            self.render_polys = self.geo.take_polys();
            self.render_bits = self.geo_bits;
            self.geo_bits = bits;
            self.run();
        }
    }

    /// Line 214: draw the swapped polygons. The picture is drawn on another thread from the
    /// polygons, the texture memory and the rendering registers as they are now (the result
    /// does not depend on when it is computed); `sync` waits for it, which `Nds::run_frame`
    /// does at the end of every frame, before anything reads it.
    pub fn render(&mut self, vram: &crate::vram::Vram, io: &crate::io::Io) {
        use crate::vram::Region;
        self.sync();
        vram.snapshot(Region::TexImage, &mut self.tex);
        vram.snapshot(Region::TexPalette, &mut self.tpal);
        let mut job = Job {
            polys: std::mem::take(&mut self.render_polys),
            tex: std::mem::take(&mut self.tex),
            tpal: std::mem::take(&mut self.tpal),
            frame: std::mem::take(&mut self.frame),
            depth: std::mem::take(&mut self.depth),
            attr: std::mem::take(&mut self.attr),
            below: std::mem::take(&mut self.below),
        };
        let regs = render::Regs3d::from_io(io);
        let (wbuffer, manual) = (self.render_bits & 2 != 0, self.render_bits & 1 != 0);
        self.job = Some(std::thread::spawn(move || {
            performance_cores();
            draw(&mut job, &regs, wbuffer, manual);
            job
        }));
    }

    /// Wait for the frame being drawn (if any) and take its buffers back.
    pub fn sync(&mut self) {
        if let Some(h) = self.job.take() {
            let j = h.join().expect("3D render thread");
            self.render_polys = j.polys;
            self.tex = j.tex;
            self.tpal = j.tpal;
            self.frame = j.frame;
            self.depth = j.depth;
            self.attr = j.attr;
            self.below = j.below;
        }
    }

    pub fn fifo_len(&self) -> usize {
        self.fifo.len()
    }

    /// GXSTAT without the IRQ bits (30-31, kept by the register store).
    pub fn gxstat(&self) -> u32 {
        let g = &self.geo;
        let n = self.fifo.len().min(FIFO_SIZE) as u32;
        let busy = self.swap_pending.is_some() || !self.fifo.is_empty();
        (g.box_result as u32) << 1
            | ((g.pos_sp & 31) as u32) << 8
            | (g.proj_sp as u32 & 1) << 13
            | (g.stack_error as u32) << 15
            | n << 16
            | ((n < 128) as u32) << 25
            | ((n == 0) as u32) << 26
            | (busy as u32) << 27
    }

    /// GXSTAT bit 15 written as 1: acknowledge the stack error, reset the projection (and
    /// texture) stack pointers.
    pub fn ack_stack_error(&mut self) {
        self.geo.stack_error = false;
        self.geo.proj_sp = 0;
        self.geo.tex_sp = 0;
    }

    /// The read-only result registers 4000604h-40006A3h (`off` from 4000000h, word aligned).
    pub fn read_result(&self, off: u32) -> u32 {
        let g = &self.geo;
        match off {
            0x604 => g.polys.len() as u32 | (g.vert_count as u32) << 16,
            0x620..=0x62F => g.pos_result[((off - 0x620) / 4) as usize] as u32,
            0x630 => g.vec_result[0] as u16 as u32 | (g.vec_result[1] as u16 as u32) << 16,
            0x634 => g.vec_result[2] as u16 as u32,
            0x640..=0x67F => g.clip[((off - 0x640) / 4) as usize] as u32,
            0x680..=0x6A3 => {
                let i = ((off - 0x680) / 4) as usize;
                g.vec[(i / 3) * 4 + i % 3] as u32
            }
            _ => 0,
        }
    }

    /// The 3D picture's line `y` (render::pack pixels). Not while a frame is being drawn.
    pub fn line(&self, y: usize) -> &[u32] {
        debug_assert!(self.job.is_none(), "3D picture read while it is being drawn");
        &self.frame[y * W..(y + 1) * W]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_commands_unpack_with_their_parameters() {
        let mut g = Gpu3d::default();
        // MTX_MODE(1), MTX_IDENTITY, MTX_TRANS(x, y, z) packed: 10h, 15h, 1Ch
        g.write(0x400, 0x001C_1510);
        g.write(0x400, 1);
        g.write(0x400, 0x3000);
        g.write(0x400, 0);
        g.write(0x400, 0);
        assert_eq!(g.geo.mode, 1);
        assert_eq!(g.geo.pos[12], 0x3000);
        assert_eq!(g.fifo_len(), 0);
    }

    #[test]
    fn a_swap_halts_the_engine_until_vblank() {
        let mut g = Gpu3d::default();
        g.write(0x540, 0); // SWAP_BUFFERS
        g.write(0x440, 1); // MTX_MODE 1: waits
        assert_eq!(g.geo.mode, 0);
        assert_eq!(g.gxstat() >> 16 & 0x1FF, 1);
        assert!(g.gxstat() & (1 << 27) != 0);
        g.vblank();
        assert_eq!(g.geo.mode, 1);
        assert!(g.gxstat() & (1 << 27) == 0);
    }
}
