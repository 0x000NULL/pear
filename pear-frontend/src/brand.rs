//! The Pear mark, name and icons (`docs/branding/`), and the DS-shaped line drawings
//! (`docs/gui/drawings/`: the open console of the Library, the lower half's face of Settings ›
//! Controls, the grease-pencil ring sized for a 256x192 frame). The mark is a `ui::mark` sprite;
//! the icons are embedded for the window (`icon::install`) and the exe (`build.rs`).
//!
//! The mark shows only where no game is (the empty library); never over a game picture.

#![allow(dead_code)]

pub use crate::ui::mark::{parse_mark, Sprite, SPRITE};
use std::sync::OnceLock;

pub const NAME: &str = "Pear";
pub const WORDMARK: &str = "PEAR";
pub const SERIES: &str = "Fruit Basket · No. 10";
/// The number in the pause panel's head (Silkscreen there).
pub const NUMBER: &str = "No.10";

pub const MARK_SVG: &str = include_str!("../../docs/branding/logo/pear-mark.svg");
pub const MARK_NIGHT_SVG: &str = include_str!("../../docs/branding/logo/pear-mark-night.svg");
/// `pear.ico`: 16 to 256 px entries.
pub const ICO: &[u8] = include_bytes!("../../docs/branding/icons/pear.ico");
pub const ICON_48_PNG: &[u8] = include_bytes!("../../docs/branding/icons/png/pear-icon-48.png");
pub const ICON_128_PNG: &[u8] = include_bytes!("../../docs/branding/icons/png/pear-icon-128.png");

/// The window icon (`icon::install`).
pub const ICON: crate::icon::Icon = crate::icon::Icon { ico: ICO, ico_name: "pear.ico", pngs: &[ICON_48_PNG, ICON_128_PNG], sprite: mark };

/// The console's lower half for the Settings Controls page, and the Library's open console.
pub const CONTROLLER_CONTROLS: &str = include_str!("../../docs/gui/drawings/controller-controls.svg");
pub const HANDHELD_LIBRARY: &str = include_str!("../../docs/gui/drawings/handheld-library.svg");
/// The Save states selection ring for a 256x192 frame, and its centre.
pub const PENCIL_RING: &str = include_str!("../../docs/gui/drawings/pencil-ring-ds.svg");
pub const PENCIL_RING_CENTRE: (f32, f32) = (160.0, 142.0);

/// Where the Library's console shows the picture (the top screen) and takes the cartridge.
pub const HANDHELD_PICTURE: (f32, f32) = (90.0, 72.0);
pub const HANDHELD_CART: (f32, f32) = (143.0, 0.0);
/// Where the Library's console puts the A button's and the B button's keycaps.
pub const HANDHELD_KEYS: [(f32, f32); 2] = [(362.0, 311.0), (362.0, 335.0)];

/// The paper mark, parsed once.
pub fn mark() -> &'static Sprite {
    static MARK: OnceLock<Sprite> = OnceLock::new();
    MARK.get_or_init(|| parse_mark(MARK_SVG))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::drawings::{self, Geometry};
    use crate::ui::mark::Px;
    use crate::ui::tokens::{hex, PAPER};

    #[test]
    fn the_sprite_png_is_the_parsed_mark() {
        let png = include_bytes!("../../docs/branding/logo/png/pear-sprite-16.png");
        let (w, h, argb) = crate::icon::decode_argb(png).expect("16 px sprite");
        assert_eq!((w, h), (16, 16));
        let want = mark().argb_paper();
        for i in 0..256 {
            if want[i] >> 24 == 0 {
                assert_eq!(argb[i] >> 24, 0, "cell {i} clear");
            } else {
                assert_eq!(argb[i], want[i], "cell {i}");
            }
        }
        assert!(mark().count(Px::Red) > 0, "the seed");
        assert!(mark().count(Px::Ink) > 0);
    }

    #[test]
    fn night_mark_keeps_the_seeds() {
        let day = mark();
        let night = parse_mark(MARK_NIGHT_SVG);
        for i in 0..SPRITE * SPRITE {
            if day.px[i] == Px::Red {
                assert_eq!(night.px[i], Px::Red, "cell {i}");
            }
        }
        let tex = crate::pixels::mark_night(day);
        assert_eq!(tex.iter().filter(|t| **t == crate::pixels::RED).count(), day.count(Px::Red));
    }

    #[test]
    fn icon_bytes_are_an_ico_of_pngs() {
        assert_eq!(&ICO[0..4], &[0, 0, 1, 0]);
        let n = u16::from_le_bytes([ICO[4], ICO[5]]) as usize;
        assert!(n >= 4, "{n} entries");
        assert_eq!(&ICON_48_PNG[..4], b"\x89PNG");
        assert_eq!(&ICON_128_PNG[..4], b"\x89PNG");
        let buf = crate::icon::net_wm_icon(&ICON);
        assert_eq!((buf[0], buf[1]), (48, 48));
        let next = 2 + 48 * 48;
        assert_eq!((buf[next], buf[next + 1]), (128, 128));
    }

    #[test]
    fn controller_drawing_parses() {
        let d = drawings::parse(CONTROLLER_CONTROLS);
        assert_eq!((d.width, d.height), (504.0, 280.0));
        let dots: Vec<_> = d.shapes.iter().filter(|s| s.fill == Some(hex(0xC8322A))).collect();
        assert_eq!(dots.len(), 9, "one callout per button group");
        assert!(dots.iter().all(|s| s.stroke.is_none()));
        assert_eq!(d.shapes.iter().filter(|s| s.stroke_width == 1.0).count(), 9, "nine leaders");
        assert_eq!(d.shapes[0].fill, Some(PAPER.bg), "the body is paper");
    }

    #[test]
    fn handheld_drawing_parses_and_holds_the_picture() {
        let d = drawings::parse(HANDHELD_LIBRARY);
        assert_eq!((d.width, d.height), (436.0, 360.0));
        let ring = d.shapes.iter().find(|s| s.stroke == Some(hex(0xC8322A))).expect("the selection ring");
        assert_eq!(ring.stroke_width, 3.0);
        // the bezel surrounds the 256x192 picture, the upper shell hides the cartridge below y=56
        let Geometry::Rect { x, y, w, h, .. } = d.shapes[1].geom else { panic!("bezel") };
        let (px, py) = HANDHELD_PICTURE;
        assert!(x < px && y < py && x + w > px + 256.0 && y + h > py + 192.0);
        let Geometry::Rect { x: bx, y: by, w: bw, .. } = d.shapes[0].geom else { panic!("upper shell") };
        let (cx, _) = HANDHELD_CART;
        assert!(by == 56.0 && bx < cx && bx + bw > cx + 150.0);
        let r = drawings::parse(PENCIL_RING);
        assert_eq!(r.shapes.len(), 1);
        assert_eq!(r.shapes[0].stroke_width, 3.5);
    }

    #[test]
    fn drawings_render() {
        use crate::ui::{Canvas, Fonts};
        let mut c = Canvas::new(520, 380, Fonts::new());
        c.clear(PAPER.bg);
        for svg in [CONTROLLER_CONTROLS, HANDHELD_LIBRARY, PENCIL_RING] {
            c.drawing(&drawings::parse(svg), 0.0, 0.0);
        }
        let ink = (0..520).flat_map(|x| (0..380).map(move |y| (x, y))).filter(|&(x, y)| c.pixel(x, y) != PAPER.bg).count();
        assert!(ink > 1000);
    }
}
