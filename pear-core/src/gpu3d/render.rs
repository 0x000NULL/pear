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

/// The rendering registers the engine reads, captured when a frame is rendered (line 214), so
/// the picture can be drawn away from the live register file.
#[derive(Clone, Copy)]
pub struct Regs3d {
    /// DISP3DCNT (4000060h).
    pub dispcnt: u32,
    /// ALPHA_TEST_REF (4000340h).
    pub alpha_ref: u16,
    /// CLEAR_COLOR (4000350h), CLEAR_DEPTH (4000354h), CLRIMAGE_OFFSET (4000356h).
    pub clear_color: u32,
    pub clear_depth: u16,
    pub clear_ofs: u16,
    /// TOON_TABLE (4000380h-40003BFh).
    pub toon: [u16; 32],
    /// EDGE_COLOR (4000330h-400033Fh).
    pub edge_color: [u16; 8],
    /// FOG_COLOR (4000358h), FOG_OFFSET (400035Ch), FOG_TABLE (4000360h-400037Fh).
    pub fog_color: u32,
    pub fog_offset: u16,
    pub fog_table: [u8; 32],
}

impl Regs3d {
    pub fn from_io(io: &Io) -> Regs3d {
        Regs3d {
            dispcnt: io.store16(0x60) as u32,
            alpha_ref: io.store16(0x340),
            clear_color: io.store16(0x350) as u32 | (io.store16(0x352) as u32) << 16,
            clear_depth: io.store16(0x354),
            clear_ofs: io.store16(0x356),
            toon: std::array::from_fn(|i| io.store16(0x380 + 2 * i as u32)),
            edge_color: std::array::from_fn(|i| io.store16(0x330 + 2 * i as u32)),
            fog_color: io.store16(0x358) as u32 | (io.store16(0x35A) as u32) << 16,
            fog_offset: io.store16(0x35C),
            fog_table: std::array::from_fn(|i| (io.store16(0x360 + (i as u32 & !1)) >> ((i & 1) * 8)) as u8),
        }
    }
}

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

/// `x.round().clamp(0.0, 63.0) as u32`, exactly (half away from zero, NaN to 0). On x86_64 without
/// SSE4.1 `f64::round` is a library call; elsewhere the standard library's is one instruction.
#[inline]
fn round_63(x: f64) -> u32 {
    #[cfg(target_arch = "x86_64")]
    {
        if !(x > 0.0) {
            return 0;
        }
        if x >= 63.0 {
            return 63;
        }
        // 0 < x < 63: the fraction x - trunc(x) is exact
        let i = x as u32;
        if x - i as f64 >= 0.5 { i + 1 } else { i }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        x.round().clamp(0.0, 63.0) as u32
    }
}

/// `x.floor() as i32`, exactly (saturating, NaN to 0); see `round_63`.
#[inline]
fn floor_i32(x: f64) -> i32 {
    #[cfg(target_arch = "x86_64")]
    {
        let i = x as i32;
        // a truncation that rounded up (negative fractions) steps down; saturated values and NaN
        // fail the comparison and stay as the cast left them
        if (i as f64) > x && i != i32::MIN { i - 1 } else { i }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        x.floor() as i32
    }
}

/// A row's span (`span`): left and right crossings, pixel range, crossed edges.
type Span = (f64, f64, i32, i32, (usize, f64), (usize, f64));

/// Row `y` of a convex polygon: the left and right edge crossings at the row's centre (x, and
/// the crossed edge with its parameter) and the pixel range [x0, x1) whose centres lie in
/// [left, right), clipped to the screen; None when the row is not crossed. That is a "small"
/// polygon (GBATEK "Polygon Size"), its lower and right edges excluded. A `full` one also gets
/// its bottom vertex's row, crossed on the vertex line itself, and the pixel each sloped right
/// edge passes through (vertical right edges stay excluded); see `full_size`.
fn span(v: &[Vertex], y: i32, full: bool) -> Option<Span> {
    let bottom = full && v.iter().map(|v| v.y).max() == Some(y);
    let yc = if bottom { y as f64 } else { y as f64 + 0.5 };
    let mut left: Option<(f64, (usize, f64))> = None;
    let mut right: Option<(f64, (usize, f64))> = None;
    for i in 0..v.len() {
        let (a, b) = (&v[i], &v[(i + 1) % v.len()]);
        let (ya, yb) = (a.y as f64, b.y as f64);
        let below = if bottom { yc > ya.max(yb) } else { yc >= ya.max(yb) };
        if (yc < ya.min(yb)) || below || ya == yb {
            continue;
        }
        let t = (yc - ya) / (yb - ya);
        let x = a.x as f64 + (b.x as f64 - a.x as f64) * t;
        if left.as_ref().is_none_or(|l| x < l.0) {
            left = Some((x, (i, t)));
        }
        if right.as_ref().is_none_or(|r| x > r.0) {
            right = Some((x, (i, t)));
        }
    }
    let (Some((xl, il)), Some((xr, ir))) = (left, right) else { return None };
    if xr < xl || (xr == xl && !full) {
        return None;
    }
    let (a, b) = (&v[ir.0], &v[(ir.0 + 1) % v.len()]);
    let x0 = ((xl - 0.5).ceil() as i32).max(0);
    let x1 = if full && a.x != b.x { xr.floor() as i32 + 1 } else { (xr - 0.5).ceil() as i32 };
    Some((xl, xr, x0, x1.min(W as i32), il, ir))
}

/// The last row (exclusive) a polygon's fill reaches: a full-size polygon also covers its
/// bottom vertex's row.
fn fill_end(v: &[Vertex], full: bool) -> i32 {
    v.iter().map(|v| v.y).max().unwrap() + full as i32
}

/// GBATEK "Polygon Size": opaque polygons are drawn small (lower and right edges excluded)
/// unless edge marking or anti-aliasing is on; translucent ones are drawn full size unless alpha
/// blending is off. GBATEK gives no rule for which pixels the extra edges cover; Pear's reading
/// is in `span`.
fn full_size(p: &Polygon, dispcnt: u32) -> bool {
    if translucent(p, dispcnt) {
        dispcnt & (1 << 3) != 0
    } else {
        dispcnt & (3 << 4) != 0
    }
}

/// Whether the fill covers a pixel centre in rows [ya, yb).
fn covers_any(v: &[Vertex], ya: usize, yb: usize, full: bool) -> bool {
    let ymin = v.iter().map(|v| v.y).min().unwrap().max(ya as i32);
    let ymax = fill_end(v, full).min(yb as i32);
    (ymin..ymax).any(|y| span(v, y, full).is_some_and(|(_, _, x0, x1, _, _)| x1 > x0))
}

/// A polygon in drawing order, with the rows its vertices span (inclusive).
pub struct Ordered<'p> {
    pub p: &'p Polygon,
    ymin: i32,
    ymax: i32,
}

/// A polygon's attributes and texture parameters, decoded once for all its pixels.
struct Ctx {
    mode: u32,
    id: u32,
    poly_alpha: u32,
    /// The vertex alpha the blending modes use (31 for a wire-frame).
    va: u32,
    depth_equal: bool,
    /// Translucent pixels update the depth buffer.
    depth_update: bool,
    /// Edge marking is on and the polygon is opaque: its outline pixels are flagged.
    edge_mark: bool,
    /// Drawn at full size, lower and sloped right edges included (`full_size`).
    full: bool,
    /// Anti-aliasing is on and the polygon is opaque and filled: its outline pixels get a
    /// coverage (`aa_coverage`).
    aa: bool,
    /// POLYGON_ATTR.15 as an attribute-buffer bit (ATTR_FOG or 0).
    fog: u32,
    /// Texture mapping is on and the polygon has a texture.
    textured: bool,
    fmt: u32,
    base: usize,
    size: [i32; 2],
    shift: [u32; 2],
    repeat: [bool; 2],
    flip: [bool; 2],
    transparent0: bool,
    pal16: usize,
    pal8: usize,
}

impl Ctx {
    fn new(p: &Polygon, dispcnt: u32) -> Ctx {
        let (attr, tex) = (p.attr, p.tex);
        let mode = (attr >> 4) & 3;
        let poly_alpha = (attr >> 16) & 31;
        let fmt = (tex >> 26) & 7;
        let shift = [3 + ((tex >> 20) & 7), 3 + ((tex >> 23) & 7)];
        Ctx {
            mode,
            id: (attr >> 24) & 63,
            poly_alpha,
            va: if poly_alpha == 0 { 31 } else { poly_alpha },
            depth_equal: attr & (1 << 14) != 0,
            depth_update: attr & (1 << 11) != 0,
            edge_mark: dispcnt & (1 << 5) != 0 && !translucent(p, dispcnt),
            full: full_size(p, dispcnt),
            aa: dispcnt & (1 << 4) != 0 && !translucent(p, dispcnt) && poly_alpha != 0,
            fog: if attr & (1 << 15) != 0 { ATTR_FOG } else { 0 },
            textured: dispcnt & 1 != 0 && mode != 3 && fmt != 0,
            fmt,
            base: (tex as usize & 0xFFFF) * 8,
            size: [1i32 << shift[0], 1i32 << shift[1]],
            shift,
            repeat: [tex & (1 << 16) != 0, tex & (1 << 17) != 0],
            flip: [tex & (1 << 18) != 0, tex & (1 << 19) != 0],
            transparent0: tex & (1 << 29) != 0,
            pal16: p.pltt as usize * 16,
            pal8: p.pltt as usize * 8,
        }
    }
}

const ATTR_TRANSLUCENT: u32 = 1 << 6;
const ATTR_STENCIL: u32 = 1 << 15;
/// An opaque polygon's outline pixel, for edge marking.
const ATTR_EDGE: u32 = 1 << 16;
/// The pixel's fog flag: the rear plane's, replaced by an opaque polygon's (POLYGON_ATTR.15),
/// ANDed with a translucent one's.
const ATTR_FOG: u32 = 1 << 17;
/// An anti-aliased edge pixel: its coverage (0-30) in bits 18-22, resolved against the pixel
/// behind it (`Renderer::below`) by `aa_resolve`.
const ATTR_AA: u32 = 1 << 23;
const ATTR_COV_SHIFT: u32 = 18;
const ATTR_COV: u32 = 31 << ATTR_COV_SHIFT;
/// A pixel edge marking coloured (anti-aliasing then uses `aa_marked_coverage`).
const ATTR_MARKED: u32 = 1 << 24;

/// Anti-aliasing: how much of the pixel centred at (px, py) a polygon covers, 0-31. GBATEK
/// gives no formula; this is Pear's approximation (no hardware reference), derived from each
/// edge's slope. For an edge A->B of (dx, dy), the pixel centre's signed distance inside,
/// measured along the edge's minor axis, is s = cross(B - A, P - A) / (|dx| + |dy|) (the L1
/// form: exact for horizontal and vertical edges), and the edge's half-plane covers about
/// 0.5 + s of the unit pixel. The pixel's coverage is the least over the two edges that bound
/// its row (`bounds`: the left and right crossings, as the fill uses them, so a concave
/// polygon's reflex corner does not cut into it) and the polygon's bounding box (whose top and
/// bottom are its flat edges there, never row crossings; a full-size polygon's bottom row and
/// the pixels round its corners lie beyond it). `orient` is the sign of the polygon's winding.
/// The model is this function, `aa_reach` and `aa_marked_coverage`: swap them to change it.
/// The fill evaluates it a row at a time, through `AaRow`.
#[cfg(test)]
fn aa_coverage(v: &[Vertex], bounds: [usize; 2], shape: &AaShape, px: f64, py: f64) -> u32 {
    AaRow::new(v, bounds, shape, py).coverage(px)
}

/// `aa_coverage` along one row (pixel centre y `py`): the terms that do not depend on x worked
/// out once. The arithmetic is the same, operation for operation, so the result is identical.
struct AaRow {
    /// Per bounding edge: whether it counts, dx * (py - a.y), dy, a.x, |dx| + |dy|.
    edges: [(bool, f64, f64, f64, f64); 2],
    orient: f64,
    /// The least of 1 and the bounding box's top and bottom terms.
    cov_y: f64,
    x0: f64,
    /// The bounding box's right side, when it is not the screen's border.
    x1: Option<f64>,
}

impl AaRow {
    fn new(v: &[Vertex], bounds: [usize; 2], shape: &AaShape, py: f64) -> AaRow {
        // an edge on the screen's right or bottom border is where clipping cut the polygon, not
        // one of its edges: it is not anti-aliased (the top and left borders cover their pixels
        // anyway)
        let (right, bottom) = (W as i32 - 1, H as i32 - 1);
        let edges = bounds.map(|i| {
            let (a, b) = (&v[i], &v[(i + 1) % v.len()]);
            let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
            let l1 = dx.abs() + dy.abs();
            let on = !(l1 == 0.0 || (a.x >= right && b.x >= right));
            (on, dx * (py - a.y as f64), dy, a.x as f64, l1)
        });
        let [x0, x1, y0, y1] = shape.bbox;
        // min is exact, so taking these first gives the same least
        let mut cov_y = 1.0f64.min(0.5 + (py - y0));
        if y1 < bottom as f64 {
            cov_y = cov_y.min(0.5 + (y1 - py));
        }
        AaRow { edges, orient: shape.orient, cov_y, x0, x1: (x1 < right as f64).then_some(x1) }
    }

    #[inline]
    fn coverage(&self, px: f64) -> u32 {
        let mut cov = self.cov_y;
        for &(on, k, dy, ax, l1) in &self.edges {
            if on {
                // the signed distance inside: cross(B - A, P - A) * orient / l1
                let inside = (k - dy * (px - ax)) * self.orient / l1;
                cov = cov.min(0.5 + inside);
            }
        }
        cov = cov.min(0.5 + (px - self.x0));
        if let Some(x1) = self.x1 {
            cov = cov.min(0.5 + (x1 - px));
        }
        // round_63 is `round()` exactly, without x86_64's library call (the value is at most 31)
        round_63(cov.clamp(0.0, 1.0) * 31.0)
    }
}

/// An edge-marked pixel's coverage while anti-aliasing is on. GBATEK: anti-aliasing is not
/// applied to edge-marked edges, but "accidently" makes them translucent "with alpha=16 or so".
/// Pear takes that number literally, a fixed 16 for every marked pixel (uniform, so no outline
/// fades on a shallow slope). The other reading, the pixel's own coverage, is `cov`: return it
/// here to switch (COMPAT records both).
fn aa_marked_coverage(_cov: u32) -> u32 {
    16
}

/// How far past an edge's row crossing (horizontally, in pixels) `aa_coverage` still gives
/// some coverage: half a pixel along the edge's minor axis, 0.5 * (|dx| + |dy|) / |dy|. Part of
/// the same model: change both together.
fn aa_reach(a: &Vertex, b: &Vertex) -> f64 {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    if dy == 0.0 { 0.5 } else { 0.5 * (dx.abs() + dy.abs()) / dy.abs() }
}

/// What `aa_coverage` needs of a whole polygon, worked out once per polygon: the sign of its
/// winding (so it knows the inside) and its bounding box (x0, x1, y0, y1).
struct AaShape {
    orient: f64,
    bbox: [f64; 4],
}

impl AaShape {
    fn new(v: &[Vertex]) -> AaShape {
        let (xs, ys) = (v.iter().map(|v| v.x as f64), v.iter().map(|v| v.y as f64));
        let (x0, x1) = (xs.clone().fold(f64::MAX, f64::min), xs.fold(f64::MIN, f64::max));
        let (y0, y1) = (ys.clone().fold(f64::MAX, f64::min), ys.fold(f64::MIN, f64::max));
        AaShape { orient: winding(v), bbox: [x0, x1, y0, y1] }
    }
}

/// The sign of a polygon's winding (shoelace), so that `aa_coverage` knows its inside.
fn winding(v: &[Vertex]) -> f64 {
    let twice_area: i64 = (0..v.len())
        .map(|i| {
            let (a, b) = (&v[i], &v[(i + 1) % v.len()]);
            a.x as i64 * b.y as i64 - b.x as i64 * a.y as i64
        })
        .sum();
    if twice_area < 0 { -1.0 } else { 1.0 }
}

/// Anti-aliasing's last step, after edge marking and fog: each anti-aliased edge pixel mixes
/// with what lies behind it by its coverage, colour and alpha alike (as translucency mixes).
/// An edge-marked edge goes through it too, which is GBATEK's "anti-aliasing makes the edges of
/// edge-marked polygons translucent".
pub fn aa_resolve(color: &mut [u32], below: &[(u32, u32)], attr: &[u32]) {
    for i in 0..color.len() {
        if attr[i] & ATTR_AA == 0 {
            continue;
        }
        let cov = (attr[i] & ATTR_COV) >> ATTR_COV_SHIFT;
        let cov = if attr[i] & ATTR_MARKED != 0 { aa_marked_coverage(cov) } else { cov };
        let (n, o) = (color[i], below[i].0);
        let mix = |n: u32, o: u32| (n * (cov + 1) + o * (31 - cov)) / 32;
        let (nc, oc) = (rgb(n), rgb(o));
        color[i] = pack([mix(nc[0], oc[0]), mix(nc[1], oc[1]), mix(nc[2], oc[2])], mix(alpha(n), alpha(o)));
    }
}

/// A translucent polygon (drawn after the opaque ones): alpha 1-30, or a translucent texture
/// format (A3I5, A5I3) with texturing on.
fn translucent(p: &Polygon, dispcnt: u32) -> bool {
    let a = (p.attr >> 16) & 31;
    let fmt = (p.tex >> 26) & 7;
    (1..=30).contains(&a) || (dispcnt & 1 != 0 && (fmt == 1 || fmt == 6))
}

/// The rear plane's depth for a CLEAR_DEPTH value (GBATEK "DS 3D Rear-Plane").
fn expand_depth(d: u32) -> u32 {
    (d & 0x7FFF) * 0x200 + ((d & 0x7FFF) + 1) / 0x8000 * 0x1FF
}

/// Fog (GBATEK "DS 3D Toon, Edge, Fog, Alpha-Blending, Anti-Aliasing"), after edge marking:
/// pixels whose fog flag is set blend towards FOG_COLOR by the density at their depth. The 32
/// density boundaries are FOG_OFFSET + FOG_STEP * (n + 1) in 15-bit depth units (the depth
/// buffer's top 15 bits), FOG_STEP = 400h >> DISP3DCNT.8-11. Closer than the first boundary:
/// density 0's value; beyond the last: density 31's; between two: linear, as
/// D[n] + (D[n+1] - D[n]) * (depth - B[n]) / FOG_STEP (GBATEK says only "linear interpolated";
/// the integer form is this implementation's). Density 127 counts as 128. DISP3DCNT.6 blends
/// the alpha only. Up to the first boundary the fog alpha counts as 31 (GBATEK's "fog glitch").
pub fn fog(color: &mut [u32], depth: &[u32], attr: &[u32], regs: &Regs3d) {
    let shift = (regs.dispcnt >> 8) & 15;
    let step = 0x400u32 >> shift;
    let offset = (regs.fog_offset & 0x7FFF) as u32;
    let boundary = |n: u32| offset + step * (n + 1);
    let dens = |n: usize| -> u32 {
        let d = (regs.fog_table[n] & 0x7F) as u32;
        if d == 127 { 128 } else { d }
    };
    let fc = regs.fog_color;
    let frgb = [six(fc), six(fc >> 5), six(fc >> 10)];
    let falpha = (fc >> 16) & 31;
    let alpha_only = regs.dispcnt & (1 << 6) != 0;
    for i in 0..W * H {
        if attr[i] & ATTR_FOG == 0 {
            continue;
        }
        let z = depth[i] >> 9;
        let (density, fa) = if z < boundary(0) {
            (dens(0), 31)
        } else if z >= boundary(31) || step == 0 {
            (dens(31), falpha)
        } else {
            let n = (z - offset) / step - 1;
            let n = n.min(30) as usize;
            let (d0, d1) = (dens(n) as i32, dens(n + 1) as i32);
            let into = (z - boundary(n as u32)) as i32;
            ((d0 + (d1 - d0) * into / step as i32) as u32, falpha)
        };
        let old = color[i];
        let mix = |f: u32, o: u32| (f * density + o * (128 - density)) / 128;
        let a = mix(fa, alpha(old));
        color[i] = if alpha_only {
            (old & !(31 << 18)) | a << 18
        } else {
            let oc = rgb(old);
            pack([mix(frgb[0], oc[0]), mix(frgb[1], oc[1]), mix(frgb[2], oc[2])], a)
        };
    }
}

/// Edge marking (GBATEK "DS 3D Toon, Edge, Fog, Alpha-Blending, Anti-Aliasing"), after every
/// polygon is drawn: a flagged outline pixel takes EDGE_COLOR[id / 8] when one of its four
/// neighbours has another polygon ID and the edge is nearer (depth less) than that neighbour.
/// Outside the screen the neighbour is the rear plane (its polygon ID and depth). The colour
/// replaces the pixel's (also over translucent pixels drawn later); its alpha stays.
pub fn edge_mark(color: &mut [u32], depth: &[u32], attr: &mut [u32], regs: &Regs3d) {
    let rear_id = (regs.clear_color >> 24) & 63;
    let rear_depth = expand_depth(regs.clear_depth as u32);
    let at = |x: i32, y: i32| -> (u32, u32) {
        if (0..W as i32).contains(&x) && (0..H as i32).contains(&y) {
            let i = y as usize * W + x as usize;
            (attr[i] & 63, depth[i])
        } else {
            (rear_id, rear_depth)
        }
    };
    let mut marked_at = Vec::new();
    for y in 0..H as i32 {
        for x in 0..W as i32 {
            let i = y as usize * W + x as usize;
            if attr[i] & ATTR_EDGE == 0 {
                continue;
            }
            let (id, d) = (attr[i] & 63, depth[i]);
            let marked = [(0, -1), (0, 1), (-1, 0), (1, 0)].iter().any(|&(dx, dy)| {
                let (nid, nd) = at(x + dx, y + dy);
                nid != id && d < nd
            });
            if marked {
                let e = regs.edge_color[(id >> 3) as usize] as u32;
                color[i] = pack([six(e), six(e >> 5), six(e >> 10)], alpha(color[i]));
                marked_at.push(i);
            }
        }
    }
    // flagged afterwards: the neighbours read above are the polygon IDs alone
    for i in marked_at {
        attr[i] |= ATTR_MARKED;
    }
}

pub struct Renderer<'a> {
    /// Snapshots of the texture image (512K) and texture palette (96K) regions (Vram::snapshot).
    tex: &'a [u8],
    tpal: &'a [u8],
    regs: &'a Regs3d,
    /// The rows this renderer draws, [y0, y1); `color`, `depth` and `attr` hold just those rows.
    y0: usize,
    y1: usize,
    pub color: &'a mut [u32],
    depth: &'a mut [u32],
    /// Bits 0-5 the opaque polygon ID, 6 translucent written, 8-13 its polygon ID, 15 stencil,
    /// 16 an edge-marking outline pixel, 17 fog, 18-22 and 23 an anti-aliased edge's coverage.
    attr: &'a mut [u32],
    /// Behind an anti-aliased edge pixel: the nearest opaque colour and its depth.
    below: &'a mut [(u32, u32)],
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

    /// `b - a` per component: `a + d * t` is `lerp(a, b, t)` with the differences taken once.
    fn diff(a: &Interp, b: &Interp) -> Interp {
        Interp {
            inv_w: b.inv_w - a.inv_w,
            depth: b.depth - a.depth,
            c: std::array::from_fn(|k| b.c[k] - a.c[k]),
            st: std::array::from_fn(|k| b.st[k] - a.st[k]),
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
    /// A renderer for rows `y0..y0 + color.len() / W`: `color`, `depth` and `attr` are those rows
    /// (the rear plane overwrites them, `clear`). Bands render independently and give the same
    /// pixels as one renderer for the whole picture: a pixel depends only on the polygons, in
    /// their order.
    #[allow(clippy::too_many_arguments)]
    pub fn new(tex: &'a [u8], tpal: &'a [u8], regs: &'a Regs3d, y0: usize, color: &'a mut [u32], depth: &'a mut [u32], attr: &'a mut [u32], below: &'a mut [(u32, u32)], wbuffer: bool) -> Self {
        let y1 = y0 + color.len() / W;
        Renderer {
            tex,
            tpal,
            regs,
            y0,
            y1,
            color,
            depth,
            attr,
            below,
            wbuffer,
            dispcnt: regs.dispcnt,
            aref: if regs.dispcnt & 4 != 0 { (regs.alpha_ref & 31) as u32 } else { 0 },
            toon: regs.toon.map(|t| [six(t as u32), six(t as u32 >> 5), six(t as u32 >> 10)]),
        }
    }

    /// The rear plane: CLEAR_COLOR / CLEAR_DEPTH, or the bitmaps in texture slots 2 and 3.
    pub fn clear(&mut self) {
        let cc = self.regs.clear_color;
        let id = (cc >> 24) & 63;
        let expand = expand_depth;
        if self.dispcnt & (1 << 14) != 0 {
            let ofs = self.regs.clear_ofs as usize;
            let (ox, oy) = (ofs & 0xFF, (ofs >> 8) & 0xFF);
            for y in self.y0..self.y1 {
                for x in 0..W {
                    let o = (((y + oy) & 0xFF) * 256 + ((x + ox) & 0xFF)) * 2;
                    let c = self.tex16(0x4_0000 + o) as u32;
                    let d = self.tex16(0x6_0000 + o) as u32;
                    let i = (y - self.y0) * W + x;
                    self.color[i] = pack([six(c), six(c >> 5), six(c >> 10)], if c & 0x8000 != 0 { 31 } else { 0 });
                    self.depth[i] = expand(d);
                    self.attr[i] = id | if d & 0x8000 != 0 { ATTR_FOG } else { 0 };
                }
            }
        } else {
            let c = pack([six(cc), six(cc >> 5), six(cc >> 10)], (cc >> 16) & 31);
            let d = expand(self.regs.clear_depth as u32);
            self.color.fill(c);
            self.depth.fill(d);
            self.attr.fill(id | if cc & 0x8000 != 0 { ATTR_FOG } else { 0 });
        }
    }

    /// The order polygons are drawn in: opaque ones in order, then translucent ones (sorted by
    /// their top unless `manual`).
    pub fn order<'p>(polys: &'p [Polygon], manual: bool, dispcnt: u32) -> Vec<Ordered<'p>> {
        let (mut opaque, mut trans): (Vec<&Polygon>, Vec<&Polygon>) = polys.iter().partition(|p| !translucent(p, dispcnt));
        let key = |p: &&Polygon| {
            let ys = p.verts[..p.n as usize].iter().map(|v| v.y);
            (ys.clone().max().unwrap_or(0), ys.min().unwrap_or(0))
        };
        opaque.sort_by_key(key);
        if !manual {
            trans.sort_by_key(key);
        }
        opaque.extend(trans);
        opaque
            .into_iter()
            .map(|p| {
                let ys = p.verts[..p.n as usize].iter().map(|v| v.y);
                Ordered { p, ymin: ys.clone().min().unwrap_or(0), ymax: ys.max().unwrap_or(-1) }
            })
            .collect()
    }

    /// Draw the polygons in `order` (`Renderer::order`) into this renderer's rows; a polygon
    /// (its fill and its edges) only reaches the rows between its top and bottom vertices.
    pub fn draw(&mut self, order: &[Ordered]) {
        for o in order {
            if o.ymax >= self.y0 as i32 && o.ymin < self.y1 as i32 {
                self.polygon(o.p);
            }
        }
    }

    fn polygon(&mut self, p: &Polygon) {
        let n = p.n as usize;
        let ctx = Ctx::new(p, self.dispcnt);
        if n < 2 {
            if n == 1 {
                self.line(&ctx, &p.verts[0], &p.verts[0]);
            }
            return;
        }
        let v = &p.verts[..n];
        // the edges are drawn instead when the fill covers no pixel centre anywhere (not just
        // in this band)
        let drawn = ctx.poly_alpha != 0 && (self.fill(&ctx, v) > 0 || covers_any(v, 0, self.y0, ctx.full) || covers_any(v, self.y1, H, ctx.full));
        if ctx.poly_alpha == 0 || !drawn {
            // wire-frames, and polygons too thin to cover a pixel centre: their edges
            for i in 0..n {
                self.line(&ctx, &v[i], &v[(i + 1) % n]);
            }
        }
    }

    /// Scanline fill of a convex polygon over this renderer's rows; returns the pixels covered.
    fn fill(&mut self, ctx: &Ctx, v: &[Vertex]) -> usize {
        let ymin = v.iter().map(|v| v.y).min().unwrap().max(self.y0 as i32);
        let ymax = fill_end(v, ctx.full).min(self.y1 as i32);
        let mut ia = [Interp::default(); 10];
        for (d, s) in ia.iter_mut().zip(v) {
            *d = Interp::at(s);
        }
        let mut covered = 0;
        let shape = if ctx.aa { AaShape::new(v) } else { AaShape { orient: 1.0, bbox: [0.0; 4] } };
        let outlined = ctx.edge_mark || ctx.aa;
        // each row's span, and (for the outline) the rows above and below it, computed once
        let mut prev = if outlined { span(v, ymin - 1, ctx.full) } else { None };
        let mut cur = span(v, ymin, ctx.full);
        for y in ymin..ymax {
            let next = if outlined || y + 1 < ymax { span(v, y + 1, ctx.full) } else { None };
            let (up, here) = (prev, cur);
            (prev, cur) = (here, next);
            let Some((xl, xr, x0, x1, il, ir)) = here else { continue };
            let lerp = |(i, t): (usize, f64)| Interp::lerp(&ia[i], &ia[(i + 1) % v.len()], t);
            let (al, ar) = (lerp(il), lerp(ir));
            let d = Interp::diff(&al, &ar);
            let row = (y as usize - self.y0) * W;
            // the outline: a span's ends, and pixels the row above or below does not cover
            let near = |s: Option<Span>| s.map_or((0, 0), |s| (s.2, s.3));
            let (above, below) = if outlined { (near(up), near(next)) } else { ((0, 0), (0, 0)) };
            // anti-aliasing: every pixel the coverage model reaches past each end, so that
            // polygons sharing an edge both visit its pixels (the one behind fills `below`)
            let aa_row = ctx.aa.then(|| AaRow::new(v, [il.0, ir.0], &shape, y as f64 + 0.5));
            let (xa, xb) = if ctx.aa {
                let reach = |i: usize| aa_reach(&v[i], &v[(i + 1) % v.len()]);
                let xa = (xl - reach(il.0) - 0.5).ceil() as i32;
                let xb = (xr + reach(ir.0) - 0.5).ceil() as i32;
                (xa.clamp(0, x0), xb.clamp(x1, W as i32))
            } else {
                (x0, x1)
            };
            for x in xa..xb {
                // full size: a tip row can be zero wide, and a pixel centre can lie past the
                // crossing; both take the crossing's attributes (no-ops for small polygons). The
                // pixels anti-aliasing visits beyond the span extrapolate instead, so a texture
                // runs on there as it would on the polygon (not smeared from its edge texel)
                let beyond = x < x0 || x >= x1;
                let t = if xr <= xl {
                    0.0
                } else if beyond {
                    (x as f64 + 0.5 - xl) / (xr - xl)
                } else {
                    ((x as f64 + 0.5 - xl) / (xr - xl)).clamp(0.0, 1.0)
                };
                if beyond && al.inv_w + d.inv_w * t <= 0.0 {
                    continue;
                }
                let outline = outlined
                    && (x <= x0 || x >= x1 - 1 || !(above.0..above.1).contains(&x) || !(below.0..below.1).contains(&x));
                let cov = match &aa_row {
                    Some(r) if outline => r.coverage(x as f64 + 0.5),
                    _ => 31,
                };
                // an uncovered pixel matters only as the colour behind an anti-aliased edge
                // (`pixel`), so where there is none it is skipped before any sampling
                if cov == 0 && ctx.mode != 3 && self.attr[row + x as usize] & ATTR_AA == 0 {
                    continue;
                }
                self.pixel(ctx, row + x as usize, &al, &d, t, ctx.edge_mark && outline, cov);
            }
            covered += (x1 - x0).max(0) as usize;
        }
        covered
    }

    /// An edge, endpoints included.
    fn line(&mut self, ctx: &Ctx, a: &Vertex, b: &Vertex) {
        let (ia, ib) = (Interp::at(a), Interp::at(b));
        let d = Interp::diff(&ia, &ib);
        let steps = (b.x - a.x).abs().max((b.y - a.y).abs());
        for k in 0..=steps {
            let t = if steps == 0 { 0.0 } else { k as f64 / steps as f64 };
            let x = a.x + ((b.x - a.x) as f64 * t).round() as i32;
            let y = a.y + ((b.y - a.y) as f64 * t).round() as i32;
            if (0..W as i32).contains(&x) && (self.y0 as i32..self.y1 as i32).contains(&y) {
                self.pixel(ctx, (y as usize - self.y0) * W + x as usize, &ia, &d, t, ctx.edge_mark, 31);
            }
        }
    }

    /// The pixel at index `i`, its attributes at `a + d * t` (each computed only when needed).
    #[inline]
    fn pixel(&mut self, ctx: &Ctx, i: usize, a: &Interp, d: &Interp, t: f64, edge: bool, cov: u32) {
        let inv_w = a.inv_w + d.inv_w * t;
        let depth = if self.wbuffer {
            ((1.0 / inv_w).clamp(0.0, 16_777_215.0)) as u32
        } else {
            (a.depth + d.depth * t).clamp(0.0, 16_777_215.0) as u32
        };
        let old = self.depth[i];
        let pass = if ctx.depth_equal { depth.abs_diff(old) <= 0x200 } else { depth < old };
        let (mode, id) = (ctx.mode, ctx.id);

        if mode == 3 && id == 0 {
            // shadow volume mask: mark where it is in front of what was drawn
            if pass {
                self.attr[i] |= ATTR_STENCIL;
            }
            return;
        }
        if !pass {
            // behind an anti-aliased edge: the nearest opaque pixel there is what the edge's
            // uncovered part shows
            if self.attr[i] & ATTR_AA != 0 && mode != 3 && depth < self.below[i].1 {
                let (c, a) = self.sample(ctx, a, d, t, inv_w);
                if a == 31 {
                    self.below[i] = (pack(c, 31), depth);
                }
            }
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

        let (c, a) = self.sample(ctx, a, d, t, inv_w);
        // alpha test, and totally transparent pixels are never drawn
        if a <= self.aref || a == 0 {
            return;
        }
        if a == 31 {
            let aa = if cov < 31 || (ctx.aa && edge) {
                // an anti-aliased edge: keep what it covers, for aa_resolve
                if cov == 0 {
                    // too little to draw, but it is still what an edge there would show
                    if self.attr[i] & ATTR_AA != 0 && depth <= self.below[i].1 {
                        self.below[i] = (pack(c, 31), depth);
                    }
                    return;
                }
                self.below[i] = (self.color[i], self.depth[i]);
                ATTR_AA | cov << ATTR_COV_SHIFT
            } else {
                0
            };
            self.color[i] = pack(c, 31);
            self.depth[i] = depth;
            self.attr[i] = id | if edge { ATTR_EDGE } else { 0 } | ctx.fog | aa;
        } else {
            let at_ = self.attr[i];
            if at_ & ATTR_TRANSLUCENT != 0 && (at_ >> 8) & 63 == id {
                return;
            }
            let blending = self.dispcnt & 8 != 0;
            let over = |old: u32| {
                let oa = alpha(old);
                if !blending || oa == 0 {
                    pack(c, a)
                } else {
                    let oc = rgb(old);
                    let mix = |n: u32, o: u32| (n * (a + 1) + o * (31 - a)) / 32;
                    pack([mix(c[0], oc[0]), mix(c[1], oc[1]), mix(c[2], oc[2])], a.max(oa))
                }
            };
            self.color[i] = over(self.color[i]);
            if at_ & ATTR_AA != 0 {
                // in front of an anti-aliased edge, so in front of what the edge covers too
                self.below[i].0 = over(self.below[i].0);
            }
            if ctx.depth_update {
                self.depth[i] = depth;
            }
            self.attr[i] = (at_ & (63 | ATTR_EDGE | ATTR_AA | ATTR_COV)) | (at_ & ctx.fog) | ATTR_TRANSLUCENT | id << 8;
        }
    }

    /// The pixel's colour and alpha at `a + d * t` (perspective-correct, shaded).
    #[inline]
    fn sample(&self, ctx: &Ctx, a: &Interp, d: &Interp, t: f64, inv_w: f64) -> ([u32; 3], u32) {
        let w = 1.0 / inv_w;
        let vc: [u32; 3] = std::array::from_fn(|k| round_63((a.c[k] + d.c[k] * t) * w));
        let st: [i32; 2] = std::array::from_fn(|k| floor_i32((a.st[k] + d.st[k] * t) * w));
        self.shade(ctx, vc, st)
    }

    /// Texture and blending mode: (6-bit RGB, 5-bit alpha).
    #[inline]
    fn shade(&self, ctx: &Ctx, v: [u32; 3], st: [i32; 2]) -> ([u32; 3], u32) {
        let (mode, va) = (ctx.mode, ctx.va);
        let tex = if ctx.textured { self.texel(ctx, st) } else { None };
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

    /// The texel at integer coordinates `st` (the polygon is textured).
    #[inline]
    fn texel(&self, ctx: &Ctx, st: [i32; 2]) -> Option<([u32; 3], u32)> {
        let (fmt, base, size) = (ctx.fmt, ctx.base, ctx.size);
        // sizes are powers of two: rem_euclid is a mask, div_euclid an arithmetic shift
        let coord = |k: usize| -> i32 {
            let (c, n) = (st[k] >> 4, size[k]);
            if !ctx.repeat[k] {
                c.clamp(0, n - 1)
            } else if ctx.flip[k] && (c >> ctx.shift[k]) & 1 != 0 {
                n - 1 - (c & (n - 1))
            } else {
                c & (n - 1)
            }
        };
        let (s, t) = (coord(0) as usize, coord(1) as usize);
        let idx = t * size[0] as usize + s;
        let byte = |o: usize| self.tex[(base + o) & 0x7_FFFF] as usize;
        let transparent0 = ctx.transparent0;
        let pal16 = ctx.pal16;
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
            2 => palette((byte(idx / 4) >> ((idx & 3) * 2)) & 3, ctx.pal8),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aa_coverage_model() {
        let at = |x, y| Vertex { x, y, ..Default::default() };
        // an axis-aligned square: exact half-pixel coverage at its edges, full inside
        // the coverage a polygon's fill gives a pixel, from its row's bounding edges
        let cov = |v: &[Vertex], px: f64, py: f64| {
            let (_, _, _, _, il, ir) = span(v, py as i32, true).unwrap();
            aa_coverage(v, [il.0, ir.0], &AaShape::new(v), px, py)
        };
        let sq = [at(10, 10), at(10, 20), at(20, 20), at(20, 10)];
        assert_eq!(cov(&sq, 15.5, 15.5), 31);
        assert_eq!(cov(&sq, 10.5, 15.5), 31, "a pixel inside a vertical edge");
        assert_eq!(cov(&sq, 9.5, 15.5), 0, "a pixel outside it");
        assert_eq!(cov(&sq, 15.5, 10.5), 31, "a pixel inside the top edge");
        assert_eq!(cov(&sq, 15.5, 20.5), 0, "the full-size bottom row, half a pixel below its edge");
        // gx3d's square: past its bottom-left corner, beside the diagonal's extended line
        let t2 = [at(170, 149), at(170, 185), at(130, 185)];
        assert_eq!(cov(&t2, 129.5, 185.5), 0, "outside a corner");
        // clipped at the screen's bottom and right borders: those cuts are not anti-aliased
        let clipped = [at(200, 150), at(200, 191), at(255, 191), at(255, 150)];
        assert_eq!(cov(&clipped, 230.5, 191.5), 31, "the bottom row");
        assert_eq!(cov(&clipped, 255.5, 170.5), 31, "the right column");
        // either winding gives the same coverage
        let rev: Vec<Vertex> = sq.iter().rev().copied().collect();
        assert_eq!(cov(&rev, 10.5, 15.5), 31);
        // two triangles sharing a sloped edge: their coverages of a pixel on it add up to the pixel
        let t1 = [at(130, 149), at(170, 149), at(130, 185)];
        let t2 = [at(170, 149), at(170, 185), at(130, 185)];
        for (px, py) in [(134.5, 180.5), (150.5, 167.5), (151.5, 166.5)] {
            let (c1, c2) = (cov(&t1, px, py), cov(&t2, px, py));
            assert!((30..=32).contains(&(c1 + c2)), "{px},{py}: {c1} + {c2}");
        }
        // a concave quad (NSMB's world map): a pixel just inside it, beside the reflex corner at
        // (165, 72), is covered (the reflex edges' lines are not its row's bounds)
        let q = [at(204, 93), at(160, 47), at(165, 72), at(187, 82)];
        assert_eq!(cov(&q, 165.5, 70.5), 31);
        // the reach: half a pixel for a vertical edge, wider for shallower ones
        assert_eq!(aa_reach(&at(0, 0), &at(0, 10)), 0.5);
        assert_eq!(aa_reach(&at(0, 0), &at(10, 10)), 1.0);
    }

    #[test]
    fn polygon_size_small_and_full() {
        let at = |x, y| Vertex { x, y, ..Default::default() };
        // a diamond: tip rows, sloped right edges
        let d = [at(160, 99), at(130, 129), at(160, 159), at(190, 129)];
        let row = |y, full| span(&d, y, full).map(|s| (s.2, s.3));
        assert_eq!(row(159, false), None);
        assert_eq!(row(159, true), Some((160, 161)), "the bottom vertex's row");
        assert_eq!(row(129, false), Some((130, 189)));
        assert_eq!(row(129, true), Some((130, 190)), "the sloped right edge's pixel");
        assert_eq!(fill_end(&d, false), 159);
        assert_eq!(fill_end(&d, true), 160);
        // a square: the bottom row comes back, the vertical right edge stays out
        let s = [at(40, 40), at(40, 48), at(48, 48), at(48, 40)];
        assert_eq!(span(&s, 48, false).map(|s| (s.2, s.3)), None);
        assert_eq!(span(&s, 48, true).map(|s| (s.2, s.3)), Some((40, 48)));
        assert_eq!(span(&s, 44, true).map(|s| (s.2, s.3)), Some((40, 48)));
    }

    #[test]
    fn round_and_floor_match_the_standard_library() {
        let mut xs = vec![
            0.0, -0.0, 0.5, -0.5, 0.49999999999999994, 1.5, 2.5, 62.5, 62.49999999999999, 63.0, 63.5, 64.0, -1e9,
            1e300, -1e300, 2147483647.5, -2147483648.5, -2147483649.0, 2147483648.0, f64::NAN, f64::INFINITY,
            f64::NEG_INFINITY, f64::MIN_POSITIVE, -f64::MIN_POSITIVE,
        ];
        let mut r = 0x1234_5678_9ABC_DEF0u64;
        for _ in 0..200_000 {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            xs.push((r >> 11) as f64 / (1u64 << 53) as f64 * 200.0 - 70.0);
            xs.push(f64::from_bits(r));
        }
        for x in xs {
            assert_eq!(round_63(x), x.round().clamp(0.0, 63.0) as u32, "round {x:e}");
            assert_eq!(floor_i32(x), x.floor() as i32, "floor {x:e}");
        }
    }
}
