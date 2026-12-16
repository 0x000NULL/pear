# Pear

Pear is a Nintendo DS emulator for Windows, macOS and Linux. It's part of Fruit Basket, 15 console emulators and one launcher. No BIOS or firmware needed.

<img src="docs/media/hero.gif" alt="Pear running New Super Mario Bros." width="320">

[![Download the Fruit Basket launcher](https://img.shields.io/badge/download-Fruit%20Basket%20launcher-c0392b)](https://projects.ethanaldrich.net/fruit-basket/launcher/) [![Latest release](https://img.shields.io/github/v/release/0x000NULL/pear?label=release)](https://github.com/0x000NULL/pear/releases/latest) [![GitHub downloads](https://img.shields.io/github/downloads/0x000NULL/pear/total?label=GitHub%20downloads)](https://github.com/0x000NULL/pear/releases) [![License: MIT](https://img.shields.io/github/license/0x000NULL/pear)](LICENSE)

Or download Pear alone: https://projects.ethanaldrich.net/fruit-basket/pear/ · Compatibility list: https://projects.ethanaldrich.net/fruit-basket/pear/compat.txt.html

Pear is Fruit Basket No. 10. It's a Nintendo DS emulator in Rust. It's written from scratch from public documentation.
All it needs is a cartridge image. There's no BIOS and no firmware.

It's at v1.0.0. 2D games, sound, saves and touch work. The 3D has edge marking, fog and anti-aliasing. Of 11 DS
titles checked, 8 reach gameplay. Mario Kart DS is one of them.

`QUICKSTART.md` covers running it. `CHANGELOG.md` has what changed. `docs/COMPAT.md` has every game and test that
was checked. `CONTRIBUTING.md` has building, testing and the project's rules.

```
pear "Some Game (USA).nds"                 # play
pear --headless --frames 60 --dump-top top.png --dump-bottom bottom.png game.nds
pear --bench 1200 game.nds                 # speed, in one line
```

Building from source: `cargo build --release -p pear-frontend` (the binary is `pear`).

## How it's built

Most of this code is written by an AI coding agent. I set the rules it works under and the
documents it can use. I write some of the code myself and review the rest. I test the builds by
hand and decide what ships. `docs/SOURCES.md` lists what it's written from, and
`docs/COMPAT.md` lists what was tested.

## Licence

MIT licensed (see `LICENSE`). The Fruit Basket and Pear names, marks and icons are not covered by
the MIT License. See `NOTICE`. Nintendo DS is a trademark of Nintendo. Pear is not affiliated
with Nintendo.
