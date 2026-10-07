# Pear

A Nintendo DS emulator, Fruit Basket No. 10. Written from scratch in Rust from public
documentation; it needs only a cartridge image (no BIOS, no firmware).

**Status:** v0.1.0. 2D games, sound, saves and touch work; 3D renders recognizably, without
edge marking, fog or anti-aliasing yet. `QUICKSTART.md` covers running it, `CHANGELOG.md` what
changed, `docs/COMPAT.md` every game and test checked, and `PROGRESS.md` the work in progress.

```
pear "Some Game (USA).nds"                 # play
pear --headless --frames 60 --dump-top top.png --dump-bottom bottom.png game.nds
pear --bench 1200 game.nds                 # speed, in one line
```

Building from source: `cargo build --release -p pear-frontend` (the binary is `pear`).

MIT licensed. Nintendo DS is a trademark of Nintendo; Pear is not affiliated with Nintendo.
