//! Pear's C ABI for the Fruit Basket mobile apps: CORE-ABI v1.0 + v1.1 + the additive v1.2
//! (stacked 256x384 framebuffer, `fb_pear_screens`, `fb_pear_set_touch`, `fb_pear_set_lid`).
//! The surface is filled in from M4; v1.2 is agreed with the iOS app before it is frozen.
//! Never add frontend dependencies here: the crate must build for aarch64-apple-ios(-sim) and
//! aarch64-linux-android.

/// The minor CORE-ABI version Pear implements (v1.2).
pub const ABI_MINOR: u32 = 2;

/// The core's version string, for the apps' about screens.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Bytes of one stacked frame: 256x384 RGBA, the top screen in rows 0-191.
pub const FRAME_BYTES: usize = pear_core::SCREEN_W * pear_core::SCREEN_H * 2 * 4;
