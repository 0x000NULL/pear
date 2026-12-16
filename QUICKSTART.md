# Pear: quick start

Pear is a Nintendo DS emulator, Fruit Basket No. 10. It has its own library, a pause panel and
save-state slots. It also has rewind, fast-forward and resume where you left off. It plays cartridge
images (`.nds`, or a `.zip` holding one). You don't need BIOS or firmware files. Pear boots the
cartridge directly and makes its own firmware settings.

## Run it

- Windows: unzip, then double-click `pear.exe` or run it from a terminal.
- macOS (x64 and arm64): run `tar xzf pear-*.tar.gz`, then `./pear`.
  - The binary isn't notarised, so the first launch may need *System Settings › Privacy &
    Security › Open Anyway*.
- Linux: run `tar xzf pear-*.tar.gz`, then `./pear`. It needs ALSA (`libasound2`) and an X11 or
  XWayland display.

Run it with no arguments and the library opens. Add your game folder in *Settings › System*,
or give it on the command line:

```
pear --library "D:\Games\DS"
pear "D:\Games\DS\Some Game (USA).nds"     # play straight away (.nds, or a .zip)
pear --scale 2 "Some Game.nds"             # a fixed 2x picture in a window that size
pear --slot 2 "Some Game.nds"              # start from save-state slot 2 (1-8)
pear --no-resume "Some Game.nds"           # start fresh, without the resume point
pear --fullscreen --exit-on-quit "Some Game.nds"   # for launchers and the couch
```

`--fullscreen` is for that run only (nothing is saved). With `--exit-on-quit`, Quit in the pause
panel closes the program. Without it, Quit opens the library.

## The two screens

The mouse on the bottom screen is the stylus. P cycles the layouts (vertical, horizontal,
hybrid, one screen). F8 swaps the screens and F9 turns them. F3 closes or opens the lid.

## Keys (defaults, rebindable in Settings)

| DS | Keyboard | Gamepad |
|---|---|---|
| D-pad | arrows | D-pad |
| A / B / X / Y | X / Z / S / A | East / South / North / West |
| L / R | Q / W | triggers |
| Select / Start | Right Shift / Enter | Select / Start |

- Esc: pause
- Tab: fast-forward
- Backspace (held): rewind
- N: frame step (paused)
- F5: save state
- F7: load state
- F2: the states screen
- F6: write the `.sav`
- F4: reset
- F11: full screen
- F12: screenshot

## Files

Battery saves are `<game>.sav` beside the game. Save states are `<game>.s<N>.state` with a
picture next to each. Slot 9 is the resume point.

## What runs

2D games, sound, saves and touch work. 3D is new in this release and "renders recognizably". It
has no edge marking, fog or anti-aliasing yet, so 3D edges look jagged. `docs/COMPAT.md` lists
every game and test checked.

Not supported:

- DSi-only games and the DSi-only parts of other games
- Wi-Fi (it reports an idle chip)
- cartridges whose secure area is still encrypted
- the GBA slot (it reads as empty)
