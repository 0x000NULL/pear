//! The two DS screens on one picture: each layout places the top and bottom screens on a
//! canvas, which is then turned by whole quarter turns. The window shows that canvas like any
//! fruit's frame, and a mouse position on it maps back to a touch-screen pixel.
//!
//! - Vertical: top over bottom (the console held normally), 256 x 384, plus an optional gap.
//! - Horizontal: side by side, 512 x 192, plus the gap.
//! - Hybrid: one screen at 2x on the left, both screens at 1x in a column on the right,
//!   768 x 384. The large one is the top screen unless swapped.
//! - Single: one screen, 256 x 192: the top unless swapped.
//!
//! `swap` exchanges the screens' places; `rotation` turns the canvas clockwise (for books held
//! sideways, e.g. 1 = a quarter turn).

// The window uses it as the M4 frontend lands; until then only the tests do.
#![cfg_attr(not(test), allow(dead_code))]

pub const SW: usize = pear_core::SCREEN_W;
pub const SH: usize = pear_core::SCREEN_H;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    Vertical,
    Horizontal,
    Hybrid,
    Single,
}

impl Layout {
    pub const ALL: [Layout; 4] = [Layout::Vertical, Layout::Horizontal, Layout::Hybrid, Layout::Single];

    pub fn name(self) -> &'static str {
        match self {
            Layout::Vertical => "vertical",
            Layout::Horizontal => "horizontal",
            Layout::Hybrid => "hybrid",
            Layout::Single => "single",
        }
    }

    pub fn from_name(s: &str) -> Option<Layout> {
        Layout::ALL.into_iter().find(|l| l.name() == s)
    }

    pub fn next(self) -> Layout {
        let i = Layout::ALL.iter().position(|&l| l == self).unwrap_or(0);
        Layout::ALL[(i + 1) % Layout::ALL.len()]
    }
}

/// Which DS screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Top,
    Bottom,
}

/// One screen on the unrotated canvas: its top-left and whole-number scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub which: Which,
    pub x: usize,
    pub y: usize,
    pub scale: usize,
}

impl Place {
    fn contains(&self, x: usize, y: usize) -> bool {
        x >= self.x && y >= self.y && x < self.x + SW * self.scale && y < self.y + SH * self.scale
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct View {
    pub layout: Layout,
    pub swap: bool,
    /// Clockwise quarter turns, 0-3.
    pub rotation: u8,
    /// Gap between the screens in Vertical and Horizontal, in DS pixels.
    pub gap: usize,
}

impl View {
    fn first_second(&self) -> (Which, Which) {
        if self.swap { (Which::Bottom, Which::Top) } else { (Which::Top, Which::Bottom) }
    }

    /// The canvas before rotation.
    fn base_size(&self) -> (usize, usize) {
        match self.layout {
            Layout::Vertical => (SW, 2 * SH + self.gap),
            Layout::Horizontal => (2 * SW + self.gap, SH),
            Layout::Hybrid => (3 * SW, 2 * SH),
            Layout::Single => (SW, SH),
        }
    }

    /// The canvas as shown (after rotation).
    pub fn size(&self) -> (usize, usize) {
        let (w, h) = self.base_size();
        if self.rotation % 2 == 1 { (h, w) } else { (w, h) }
    }

    /// Where the screens go on the unrotated canvas, in drawing order.
    pub fn places(&self) -> Vec<Place> {
        let (a, b) = self.first_second();
        let p = |which, x, y, scale| Place { which, x, y, scale };
        match self.layout {
            Layout::Vertical => vec![p(a, 0, 0, 1), p(b, 0, SH + self.gap, 1)],
            Layout::Horizontal => vec![p(a, 0, 0, 1), p(b, SW + self.gap, 0, 1)],
            Layout::Hybrid => vec![p(a, 0, 0, 2), p(Which::Top, 2 * SW, 0, 1), p(Which::Bottom, 2 * SW, SH, 1)],
            Layout::Single => vec![p(a, 0, 0, 1)],
        }
    }

    /// Draws both screens (0RGB, 256 x 192 each) onto `out` at [`View::size`]; `scratch` holds
    /// the unrotated canvas when the view is turned. The gap is `bg`.
    pub fn compose(&self, top: &[u32], bottom: &[u32], bg: u32, out: &mut Vec<u32>, scratch: &mut Vec<u32>) {
        let (bw, bh) = self.base_size();
        let target: &mut Vec<u32> = if self.rotation.is_multiple_of(4) { &mut *out } else { &mut *scratch };
        target.clear();
        target.resize(bw * bh, bg);
        for pl in self.places() {
            let src = if pl.which == Which::Top { top } else { bottom };
            for y in 0..SH * pl.scale {
                let row = &src[(y / pl.scale) * SW..(y / pl.scale + 1) * SW];
                let d = (pl.y + y) * bw + pl.x;
                if pl.scale == 1 {
                    target[d..d + SW].copy_from_slice(row);
                } else {
                    for x in 0..SW * pl.scale {
                        target[d + x] = row[x / pl.scale];
                    }
                }
            }
        }
        if !self.rotation.is_multiple_of(4) {
            rotate(scratch, bw, bh, self.rotation, out);
        }
    }

    /// A point on the shown canvas -> the unrotated canvas.
    fn unrotate(&self, x: usize, y: usize) -> (usize, usize) {
        let (bw, bh) = self.base_size();
        match self.rotation % 4 {
            0 => (x, y),
            1 => (y, bh - 1 - x),
            2 => (bw - 1 - x, bh - 1 - y),
            _ => (bw - 1 - y, x),
        }
    }

    /// The touch-screen pixel under a point of the shown canvas, if that point is on the bottom
    /// screen (either of its places in Hybrid).
    pub fn touch_at(&self, x: usize, y: usize) -> Option<(u8, u8)> {
        let (w, h) = self.size();
        if x >= w || y >= h {
            return None;
        }
        let (ux, uy) = self.unrotate(x, y);
        self.places()
            .into_iter()
            .find(|p| p.which == Which::Bottom && p.contains(ux, uy))
            .map(|p| (((ux - p.x) / p.scale) as u8, ((uy - p.y) / p.scale) as u8))
    }
}

/// Turns a `w` x `h` image clockwise by `quarters` quarter turns into `out`.
pub fn rotate(src: &[u32], w: usize, h: usize, quarters: u8, out: &mut Vec<u32>) {
    out.clear();
    out.resize(w * h, 0);
    match quarters % 4 {
        0 => out.copy_from_slice(src),
        // (x, y) -> (h-1-y, x) on an h x w image
        1 => {
            for y in 0..h {
                for x in 0..w {
                    out[x * h + (h - 1 - y)] = src[y * w + x];
                }
            }
        }
        2 => {
            for (i, &p) in src.iter().enumerate() {
                out[w * h - 1 - i] = p;
            }
        }
        // (x, y) -> (y, w-1-x)
        _ => {
            for y in 0..h {
                for x in 0..w {
                    out[(w - 1 - x) * h + y] = src[y * w + x];
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Screens whose every pixel says where it came from: top = 1yyxx, bottom = 2yyxx.
    fn screens() -> (Vec<u32>, Vec<u32>) {
        let px = |s: u32| (0..SW * SH).map(move |i| s << 20 | ((i / SW) as u32) << 10 | (i % SW) as u32).collect::<Vec<_>>();
        (px(1), px(2))
    }

    fn compose(v: View) -> Vec<u32> {
        let (t, b) = screens();
        let (mut out, mut scratch) = (Vec::new(), Vec::new());
        v.compose(&t, &b, 0xDEAD, &mut out, &mut scratch);
        let (w, h) = v.size();
        assert_eq!(out.len(), w * h);
        out
    }

    fn at(out: &[u32], v: View, x: usize, y: usize) -> u32 {
        out[y * v.size().0 + x]
    }

    const fn top(x: u32, y: u32) -> u32 {
        1 << 20 | y << 10 | x
    }
    const fn bot(x: u32, y: u32) -> u32 {
        2 << 20 | y << 10 | x
    }

    #[test]
    fn sizes() {
        let v = |layout, rotation, gap| View { layout, swap: false, rotation, gap }.size();
        assert_eq!(v(Layout::Vertical, 0, 0), (256, 384));
        assert_eq!(v(Layout::Vertical, 0, 16), (256, 400));
        assert_eq!(v(Layout::Vertical, 1, 0), (384, 256));
        assert_eq!(v(Layout::Horizontal, 0, 0), (512, 192));
        assert_eq!(v(Layout::Hybrid, 0, 0), (768, 384));
        assert_eq!(v(Layout::Single, 3, 0), (192, 256));
    }

    #[test]
    fn vertical_and_swap() {
        let v = View::default();
        let o = compose(v);
        assert_eq!(at(&o, v, 0, 0), top(0, 0));
        assert_eq!(at(&o, v, 255, 191), top(255, 191));
        assert_eq!(at(&o, v, 10, 192 + 5), bot(10, 5));
        let s = View { swap: true, gap: 8, ..v };
        let o = compose(s);
        assert_eq!(at(&o, s, 0, 0), bot(0, 0));
        assert_eq!(at(&o, s, 3, 193), 0xDEAD, "the gap");
        assert_eq!(at(&o, s, 3, 200), top(3, 0));
    }

    #[test]
    fn horizontal_hybrid_single() {
        let h = View { layout: Layout::Horizontal, ..View::default() };
        let o = compose(h);
        assert_eq!(at(&o, h, 256 + 7, 9), bot(7, 9));
        let y = View { layout: Layout::Hybrid, ..View::default() };
        let o = compose(y);
        assert_eq!((at(&o, y, 0, 0), at(&o, y, 1, 1), at(&o, y, 2, 2)), (top(0, 0), top(0, 0), top(1, 1)), "2x");
        assert_eq!(at(&o, y, 512 + 4, 4), top(4, 4));
        assert_eq!(at(&o, y, 512 + 4, 192 + 4), bot(4, 4));
        let one = View { layout: Layout::Single, swap: true, ..View::default() };
        assert_eq!(at(&compose(one), one, 5, 6), bot(5, 6));
    }

    #[test]
    fn rotations_turn_clockwise() {
        for r in 0..4u8 {
            let v = View { rotation: r, ..View::default() };
            let o = compose(v);
            let (w, h) = v.size();
            // where the top screen's top-left pixel lands
            let corner = match r {
                0 => (0, 0),
                1 => (w - 1, 0),
                2 => (w - 1, h - 1),
                _ => (0, h - 1),
            };
            assert_eq!(at(&o, v, corner.0, corner.1), top(0, 0), "rotation {r}");
        }
    }

    #[test]
    fn touch_maps_back_through_every_view() {
        for layout in Layout::ALL {
            for swap in [false, true] {
                for rotation in 0..4u8 {
                    let v = View { layout, swap, rotation, gap: 4 };
                    let o = compose(v);
                    let (w, h) = v.size();
                    for y in (0..h).step_by(7) {
                        for x in (0..w).step_by(5) {
                            let p = at(&o, v, x, y);
                            let want = (p >> 20 == 2).then_some(((p & 0x3FF) as u8, ((p >> 10) & 0x3FF) as u8));
                            assert_eq!(v.touch_at(x, y), want, "{v:?} at ({x}, {y})");
                        }
                    }
                    assert_eq!(v.touch_at(w, 0), None);
                }
            }
        }
    }

    #[test]
    fn layout_names_round_trip() {
        for l in Layout::ALL {
            assert_eq!(Layout::from_name(l.name()), Some(l));
        }
        assert_eq!(Layout::Single.next(), Layout::Vertical);
    }
}
