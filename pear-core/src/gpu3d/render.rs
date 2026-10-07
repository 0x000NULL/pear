//! The rendering engine (GBATEK "DS 3D Texture Formats", "Texture Blending", "Toon, Edge, Fog,
//! Alpha-Blending, Anti-Aliasing", "Rear-Plane", "Polygon Attributes"), for M7's "renders
//! recognizably": the rear plane (colour or bitmap), perspective-correct colours and texture
//! coordinates, the z- or w-buffer with Less / Equal (+-200h) tests, the seven texture
//! formats, modulation / decal / toon / highlight, the alpha test, alpha blending with the
//! translucent same-polygon-ID rule, translucent polygons after opaque ones (sorted by Y unless
//! manual), shadow volumes (mask, then draw where the mask is clear), wire-frames, lines and
//! dots.
//!
//! Not yet (M8): edge marking, fog, anti-aliasing, the hardware's exact interpolation, edge
//! and fill rules (pixel centres in [left, right) here) and the 1-dot depth details.
//!
//! The picture is kept as 6-bit RGB plus 5-bit alpha per pixel.

use super::geometry::{Polygon, Vertex};

/// A 5-bit colour component to 6 bits.
fn six(c: u32) -> u32 {
    super::geometry::six(c) as u32
}
use crate::io::Io;

pub const W: usize = 256;
pub const H: usize = 192;

/// A pixel: R, G, B (6 bits each) and alpha (5 bits) as r | g << 6 | b << 12 | a << 18.
pub fn pack(c: [u32; 3], a: u32) -> u32 {
    c[0] | c[1] << 6 | c[2] << 12 | a << 18
}

pub fn alpha(p: u32) -> u32 {
    (p >> 18) & 31
}

fn rgb(p: u32) -> [u32; 3] {
    [p & 63, (p >> 6) & 63, (p >> 12) & 63]
}

const ATTR_TRANSLUCENT: u32 = 1 << 6;
const ATTR_STENCIL: u32 = 1 << 15;

pub struct Renderer<'a> {
    /// Snapshots of the texture image (512K) and texture palette (96K) regions (Vram::snapshot).
    tex: &'a [u8],
    tpal: &'a [u8],
    io: &'a Io,
    pub color: &'a mut [u32],
    depth: Vec<u32>,
    /// Bits 0-5 the opaque polygon ID, 6 translucent written, 8-13 its polygon ID, 15 stencil.
    attr: Vec<u32>,
    wbuffer: bool,
    dispcnt: u32,
    /// The alpha-test reference (0 when the test is off).
    aref: u32,
    /// The toon table (6-bit RGB per entry).
    toon: [[u32; 3]; 32],
}

#[derive(Clone, Copy, Default)]
struct Interp {
    inv_w: f64,
    depth: f64,
    c: [f64; 3],
    st: [f64; 2],
}

impl Interp {
    fn at(v: &Vertex) -> Interp {
        let iw = 1.0 / v.w as f64;
        Interp {
            inv_w: iw,
            depth: v.z as f64,
            c: v.color.map(|c| c as f64 * iw),
            st: v.st.map(|c| c as f64 * iw),
        }
    }

    /// `b - a` per component, for `step`.
    fn diff(a: &Interp, b: &Interp) -> Interp {
        Interp {
            inv_w: b.inv_w - a.inv_w,
            depth: b.depth - a.depth,
            c: std::array::from_fn(|k| b.c[k] - a.c[k]),
            st: std::array::from_fn(|k| b.st[k] - a.st[k]),
        }
    }

    /// `lerp(a, b, t)` with `d = diff(a, b)`: the same values, the differences taken once.
    #[inline]
    fn step(a: &Interp, d: &Interp, t: f64) -> Interp {
        Interp {
            inv_w: a.inv_w + d.inv_w * t,
            depth: a.depth + d.depth * t,
            c: std::array::from_fn(|k| a.c[k] + d.c[k] * t),
            st: std::array::from_fn(|k| a.st[k] + d.st[k] * t),
        }
    }

    fn lerp(a: &Interp, b: &Interp, t: f64) -> Interp {
        let l = |x: f64, y: f64| x + (y - x) * t;
        Interp {
            inv_w: l(a.inv_w, b.inv_w),
            depth: l(a.depth, b.depth),
            c: std::array::from_fn(|k| l(a.c[k], b.c[k])),
            st: std::array::from_fn(|k| l(a.st[k], b.st[k])),
        }
    }
}

impl<'a> Renderer<'a> {
    pub fn new(tex: &'a [u8], tpal: &'a [u8], io: &'a Io, color: &'a mut [u32], wbuffer: bool) -> Self {
        Renderer {
            tex,
            tpal,
            io,
            color,
            depth: vec![0; W * H],
            attr: vec![0; W * H],
            wbuffer,
            dispcnt: io.store16(0x60) as u32,
            aref: if io.store16(0x60) & 4 != 0 { (io.store16(0x340) & 31) as u32 } else { 0 },
            toon: std::array::from_fn(|i| {
                let t = io.store16(0x380 + 2 * i as u32) as u32;
                [six(t), six(t >> 5), six(t >> 10)]
            }),
        }
    }

    fn reg(&self, off: u32) -> u16 {
        self.io.store16(off)
    }

    /// The rear plane: CLEAR_COLOR / CLEAR_DEPTH, or the bitmaps in texture slots 2 and 3.
    pub fn clear(&mut self) {
        let cc = self.reg(0x350) as u32 | (self.reg(0x352) as u32) << 16;
        let id = (cc >> 24) & 63;
        let expand = |d: u32| (d & 0x7FFF) * 0x200 + ((d & 0x7FFF) + 1) / 0x8000 * 0x1FF;
        if self.dispcnt & (1 << 14) != 0 {
            let ofs = self.reg(0x356) as usize;
            let (ox, oy) = (ofs & 0xFF, (ofs >> 8) & 0xFF);
            for y in 0..H {
                for x in 0..W {
                    let o = (((y + oy) & 0xFF) * 256 + ((x + ox) & 0xFF)) * 2;
                    let c = self.tex16(0x4_0000 + o) as u32;
                    let d = self.tex16(0x6_0000 + o) as u32;
                    let i = y * W + x;
                    self.color[i] = pack([six(c), six(c >> 5), six(c >> 10)], if c & 0x8000 != 0 { 31 } else { 0 });
                    self.depth[i] = expand(d);
                    self.attr[i] = id;
                }
            }
        } else {
            let c = pack([six(cc), six(cc >> 5), six(cc >> 10)], (cc >> 16) & 31);
            let d = expand(self.reg(0x354) as u32);
            self.color.fill(c);
            self.depth.fill(d);
            self.attr.fill(id);
        }
    }

    fn translucent(&self, p: &Polygon) -> bool {
        let a = (p.attr >> 16) & 31;
        let fmt = (p.tex >> 26) & 7;
        (1..=30).contains(&a) || (self.dispcnt & 1 != 0 && (fmt == 1 || fmt == 6))
    }

    /// Draw a frame's polygons: opaque ones in order, then translucent ones (sorted by their top
    /// unless `manual`).
    pub fn draw(&mut self, polys: &[Polygon], manual: bool) {
        let (mut opaque, mut trans): (Vec<&Polygon>, Vec<&Polygon>) = polys.iter().partition(|p| !self.translucent(p));
        let key = |p: &&Polygon| {
            let ys = p.verts[..p.n as usize].iter().map(|v| v.y);
            (ys.clone().max().unwrap_or(0), ys.min().unwrap_or(0))
        };
        opaque.sort_by_key(key);
        if !manual {
            trans.sort_by_key(key);
        }
        for p in opaque.into_iter().chain(trans) {
            self.polygon(p);
        }
    }

    fn polygon(&mut self, p: &Polygon) {
        let n = p.n as usize;
        if n < 2 {
            if n == 1 {
                self.line(p, &p.verts[0], &p.verts[0]);
            }
            return;
        }
        let v = &p.verts[..n];
        let alpha = (p.attr >> 16) & 31;
        let drawn = if alpha == 0 { 0 } else { self.fill(p, v) };
        if alpha == 0 || drawn == 0 {
            // wire-frames, and polygons too thin to cover a pixel centre: their edges
            for i in 0..n {
                self.line(p, &v[i], &v[(i + 1) % n]);
            }
        }
    }

    /// Scanline fill of a convex polygon; returns the pixels covered.
    fn fill(&mut self, p: &Polygon, v: &[Vertex]) -> usize {
        let ymin = v.iter().map(|v| v.y).min().unwrap().max(0);
        let ymax = v.iter().map(|v| v.y).max().unwrap().min(H as i32);
        let mut ia = [Interp::default(); 10];
        for (d, s) in ia.iter_mut().zip(v) {
            *d = Interp::at(s);
        }
        let mut covered = 0;
        for y in ymin..ymax {
            let yc = y as f64 + 0.5;
            let mut left: Option<(f64, Interp)> = None;
            let mut right: Option<(f64, Interp)> = None;
            for i in 0..v.len() {
                let (a, b) = (&v[i], &v[(i + 1) % v.len()]);
                let (ya, yb) = (a.y as f64, b.y as f64);
                if (yc < ya.min(yb)) || (yc >= ya.max(yb)) || ya == yb {
                    continue;
                }
                let t = (yc - ya) / (yb - ya);
                let x = a.x as f64 + (b.x as f64 - a.x as f64) * t;
                let at = Interp::lerp(&ia[i], &ia[(i + 1) % v.len()], t);
                if left.as_ref().is_none_or(|l| x < l.0) {
                    left = Some((x, at));
                }
                if right.as_ref().is_none_or(|r| x > r.0) {
                    right = Some((x, at));
                }
            }
            let (Some((xl, al)), Some((xr, ar))) = (left, right) else { continue };
            if xr <= xl {
                continue;
            }
            let x0 = ((xl - 0.5).ceil() as i32).max(0);
            let x1 = ((xr - 0.5).ceil() as i32).min(W as i32);
            let d = Interp::diff(&al, &ar);
            for x in x0..x1 {
                let t = (x as f64 + 0.5 - xl) / (xr - xl);
                let at = Interp::step(&al, &d, t);
                self.pixel(p, x as usize, y as usize, &at, false);
                covered += 1;
            }
        }
        covered
    }

    /// An edge, endpoints included.
    fn line(&mut self, p: &Polygon, a: &Vertex, b: &Vertex) {
        let (ia, ib) = (Interp::at(a), Interp::at(b));
        let steps = (b.x - a.x).abs().max((b.y - a.y).abs());
        for k in 0..=steps {
            let t = if steps == 0 { 0.0 } else { k as f64 / steps as f64 };
            let x = a.x + ((b.x - a.x) as f64 * t).round() as i32;
            let y = a.y + ((b.y - a.y) as f64 * t).round() as i32;
            if (0..W as i32).contains(&x) && (0..H as i32).contains(&y) {
                let at = Interp::lerp(&ia, &ib, t);
                self.pixel(p, x as usize, y as usize, &at, true);
            }
        }
    }

    fn pixel(&mut self, p: &Polygon, x: usize, y: usize, at: &Interp, edge: bool) {
        let i = y * W + x;
        let w = if self.wbuffer { 1.0 / at.inv_w } else { 0.0 };
        let depth = if self.wbuffer { (w.clamp(0.0, 16_777_215.0)) as u32 } else { at.depth.clamp(0.0, 16_777_215.0) as u32 };
        let old = self.depth[i];
        let pass = if p.attr & (1 << 14) != 0 { depth.abs_diff(old) <= 0x200 } else { depth < old };
        let mode = (p.attr >> 4) & 3;
        let id = (p.attr >> 24) & 63;
        let poly_alpha = (p.attr >> 16) & 31;

        if mode == 3 && id == 0 {
            // shadow volume mask: mark where it is in front of what was drawn
            if pass {
                self.attr[i] |= ATTR_STENCIL;
            }
            return;
        }
        if !pass {
            return;
        }
        if mode == 3 {
            // shadow: drawn where the mask is clear, and not on its own polygon ID
            let a = self.attr[i];
            self.attr[i] &= !ATTR_STENCIL;
            if a & ATTR_STENCIL != 0 || a & 63 == id {
                return;
            }
        }

        let w = if self.wbuffer { w } else { 1.0 / at.inv_w };
        let vc = at.c.map(|c| (c * w).round().clamp(0.0, 63.0) as u32);
        let st = at.st.map(|c| (c * w).floor() as i32);
        let va = if poly_alpha == 0 || edge && poly_alpha == 0 { 31 } else { poly_alpha };
        let (c, a) = self.shade(p, mode, vc, if poly_alpha == 0 { 31 } else { va }, st);
        // alpha test, and totally transparent pixels are never drawn
        if a <= self.aref || a == 0 {
            return;
        }
        if a == 31 {
            self.color[i] = pack(c, 31);
            self.depth[i] = depth;
            self.attr[i] = id;
        } else {
            let at_ = self.attr[i];
            if at_ & ATTR_TRANSLUCENT != 0 && (at_ >> 8) & 63 == id {
                return;
            }
            let old = self.color[i];
            let oa = alpha(old);
            self.color[i] = if self.dispcnt & 8 == 0 || oa == 0 {
                pack(c, a)
            } else {
                let oc = rgb(old);
                let mix = |n: u32, o: u32| (n * (a + 1) + o * (31 - a)) / 32;
                pack([mix(c[0], oc[0]), mix(c[1], oc[1]), mix(c[2], oc[2])], a.max(oa))
            };
            if p.attr & (1 << 11) != 0 {
                self.depth[i] = depth;
            }
            self.attr[i] = (at_ & 63) | ATTR_TRANSLUCENT | id << 8;
        }
    }

    /// Texture and blending mode: (6-bit RGB, 5-bit alpha).
    fn shade(&self, p: &Polygon, mode: u32, v: [u32; 3], va: u32, st: [i32; 2]) -> ([u32; 3], u32) {
        let tex = if self.dispcnt & 1 != 0 && mode != 3 { self.texel(p, st) } else { None };
        let toon = |r: u32| self.toon[(r >> 1) as usize];
        let modulate = |a: u32, b: u32| ((a + 1) * (b + 1) - 1) / 64;
        let alpha_mod = |at: u32| ((at + 1) * (va + 1) - 1) / 32;
        match (mode, tex) {
            (1, Some((t, at))) => {
                let c = std::array::from_fn(|k| match at {
                    0 => v[k],
                    31 => t[k],
                    _ => (t[k] * (at * 2 + 1) + v[k] * (63 - (at * 2 + 1))) / 64,
                });
                (c, va)
            }
            (1, None) | (3, _) => (v, va),
            (2, t) => {
                let s = toon(v[0]);
                let (tc, at) = t.unwrap_or(([63; 3], 31));
                let highlight = self.dispcnt & 2 != 0;
                let c = std::array::from_fn(|k| {
                    let m = modulate(tc[k], s[k]);
                    if highlight { (m + s[k]).min(63) } else { m }
                });
                (c, alpha_mod(at))
            }
            (_, Some((t, at))) => (std::array::from_fn(|k| modulate(t[k], v[k])), alpha_mod(at)),
            (_, None) => (v, va),
        }
    }

    fn tex16(&self, addr: usize) -> u16 {
        let o = addr & 0x7_FFFE;
        u16::from_le_bytes([self.tex[o], self.tex[o + 1]])
    }

    fn pal(&self, addr: usize) -> [u32; 3] {
        let o = addr & !1;
        let o = if o < self.tpal.len() { o } else { o % self.tpal.len() };
        let c = u16::from_le_bytes([self.tpal[o], self.tpal[o + 1]]) as u32;
        [six(c), six(c >> 5), six(c >> 10)]
    }

    /// The texel at integer coordinates `st`, or None without a texture.
    fn texel(&self, p: &Polygon, st: [i32; 2]) -> Option<([u32; 3], u32)> {
        let tex = p.tex;
        let fmt = (tex >> 26) & 7;
        if fmt == 0 {
            return None;
        }
        let base = (tex as usize & 0xFFFF) * 8;
        let size = [8i32 << ((tex >> 20) & 7), 8i32 << ((tex >> 23) & 7)];
        let coord = |k: usize| -> i32 {
            let (c, n) = (st[k] >> 4, size[k]);
            let repeat = tex & (1 << (16 + k)) != 0;
            let flip = tex & (1 << (18 + k)) != 0;
            if !repeat {
                c.clamp(0, n - 1)
            } else if flip && c.div_euclid(n) & 1 != 0 {
                n - 1 - c.rem_euclid(n)
            } else {
                c.rem_euclid(n)
            }
        };
        let (s, t) = (coord(0) as usize, coord(1) as usize);
        let idx = t * size[0] as usize + s;
        let byte = |o: usize| self.tex[(base + o) & 0x7_FFFF] as usize;
        let transparent0 = tex & (1 << 29) != 0;
        let pal16 = p.pltt as usize * 16;
        let palette = |i: usize, base: usize| -> Option<([u32; 3], u32)> {
            if i == 0 && transparent0 {
                Some(([0; 3], 0))
            } else {
                Some((self.pal(base + i * 2), 31))
            }
        };
        match fmt {
            1 => {
                let b = byte(idx);
                let a3 = (b >> 5) as u32;
                Some((self.pal(pal16 + (b & 31) * 2), a3 * 4 + a3 / 2))
            }
            2 => palette((byte(idx / 4) >> ((idx & 3) * 2)) & 3, p.pltt as usize * 8),
            3 => palette((byte(idx / 2) >> ((idx & 1) * 4)) & 15, pal16),
            4 => palette(byte(idx), pal16),
            5 => {
                let block = (t / 4) * (size[0] as usize / 4) + s / 4;
                let addr = (base + block * 4) & 0x7_FFFF;
                let word = self.tex16(addr) as u32 | (self.tex16(addr + 2) as u32) << 16;
                let texel = (word >> ((t & 3) * 8 + (s & 3) * 2)) & 3;
                let slot = addr / 0x2_0000;
                let pi_addr = 0x2_0000 + (addr & 0x1_FFFF) / 2 + if slot == 2 { 0x1_0000 } else { 0 };
                let pi = self.tex16(pi_addr) as usize;
                let pbase = pal16 + (pi & 0x3FFF) * 4;
                let c = |k: usize| self.pal(pbase + k * 2);
                let mixc = |a: [u32; 3], b: [u32; 3], wa: u32, wb: u32| std::array::from_fn(|k| (a[k] * wa + b[k] * wb) / (wa + wb));
                match (pi >> 14, texel) {
                    (_, 0) => Some((c(0), 31)),
                    (_, 1) => Some((c(1), 31)),
                    (0 | 2, 2) => Some((c(2), 31)),
                    (1, 2) => Some((mixc(c(0), c(1), 1, 1), 31)),
                    (3, 2) => Some((mixc(c(0), c(1), 5, 3), 31)),
                    (2, 3) => Some((c(3), 31)),
                    (3, 3) => Some((mixc(c(0), c(1), 3, 5), 31)),
                    _ => Some(([0; 3], 0)),
                }
            }
            6 => {
                let b = byte(idx);
                Some((self.pal(pal16 + (b & 7) * 2), (b >> 3) as u32))
            }
            _ => {
                let c = self.tex16((base + idx * 2) & 0x7_FFFF) as u32;
                Some(([six(c), six(c >> 5), six(c >> 10)], if c & 0x8000 != 0 { 31 } else { 0 }))
            }
        }
    }
}
