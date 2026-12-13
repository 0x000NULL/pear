# Pear

Pear is a Nintendo DS emulator for Windows, macOS and Linux, part of Fruit Basket: 15 console emulators and one launcher; no BIOS or firmware needed.

<img src="docs/media/hero.gif" alt="Pear running New Super Mario Bros." width="320">

[![Download the Fruit Basket launcher](https://img.shields.io/badge/download-Fruit%20Basket%20launcher-c0392b)](https://projects.ethanaldrich.net/fruit-basket/launcher/) [![Latest release](https://img.shields.io/github/v/release/0x000NULL/pear?label=release)](https://github.com/0x000NULL/pear/releases/latest) [![GitHub downloads](https://img.shields.io/github/downloads/0x000NULL/pear/total?label=GitHub%20downloads)](https://github.com/0x000NULL/pear/releases) [![License: MIT](https://img.shields.io/github/license/0x000NULL/pear)](LICENSE)

Or download Pear alone: https://projects.ethanaldrich.net/fruit-basket/pear/ · Compatibility list: https://projects.ethanaldrich.net/fruit-basket/pear/compat.txt.html

A Nintendo DS emulator, Fruit Basket No. 10. Written from scratch in Rust from public
documentation; it needs only a cartridge image (no BIOS, no firmware).

**Status:** v1.0.0. 2D games, sound, saves and touch work, and the 3D has edge marking, fog
and anti-aliasing. Of 11 DS titles checked, 8 reach gameplay, Mario Kart DS among them.
`QUICKSTART.md` covers running it, `CHANGELOG.md` what
changed, `docs/COMPAT.md` every game and test checked, and `CONTRIBUTING.md` building,
testing and the project's rules.

```
pear "Some Game (USA).nds"                 # play
pear --headless --frames 60 --dump-top top.png --dump-bottom bottom.png game.nds
pear --bench 1200 game.nds                 # speed, in one line
```

Building from source: `cargo build --release -p pear-frontend` (the binary is `pear`).

MIT licensed (see `LICENSE`). The Fruit Basket and Pear names, marks and icons are not covered by
the MIT License; see `NOTICE`. Nintendo DS is a trademark of Nintendo; Pear is not affiliated
with Nintendo.
