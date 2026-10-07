//! CORE-ABI conformance for pear-ffi. Filled in with the surface (M4); for now the constants.

#[test]
fn stacked_frame_is_256x384_rgba() {
    assert_eq!(pear_ffi::FRAME_BYTES, 256 * 384 * 4);
    assert_eq!(pear_ffi::ABI_MINOR, 2);
}
