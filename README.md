# Pear

A Nintendo DS emulator, Fruit Basket No. 10. Written from scratch in Rust from public
documentation; it needs only a cartridge image (no BIOS, no firmware).

**Status:** in development (M0: the machine boots a cartridge to its entry points; nothing is
drawn yet). See `PROGRESS.md`.

```
cargo run --release -p pear-frontend -- --headless --frames 60 --dump-top top.png --dump-bottom bottom.png game.nds
```

MIT licensed. Nintendo DS is a trademark of Nintendo; Pear is not affiliated with Nintendo.
