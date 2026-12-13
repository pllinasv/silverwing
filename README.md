# Silverwing

A Nintendo DS emulator and reverse engineering toolkit written from scratch in
Rust, built for one game: Pokémon SoulSilver (US English, game code `IPGE`).

This project is not affiliated with or endorsed by Nintendo, Game Freak or
The Pokémon Company. **No game data is included.** You need a ROM dumped from a
copy you own.

## Status

Early work in progress.

- Works: the intro, the title screen, starting a game, saving and continuing.
- Not yet: sound, and some 3D effects such as fog and edge marking.
- Wireless is only a stand-in: the game can start it, but nothing connects.
- No Nintendo BIOS or firmware files are needed.

## Run

On Windows, with [Rust](https://rust-lang.org) installed, put your `.nds` file in
the project folder, then:

```powershell
cargo run --release -p silverwing
```

| DS | Keyboard |
|---|---|
| A, B | X, Z |
| X, Y | S, A |
| L, R | Q, W |
| Start, Select | Enter, Backspace |
| D-pad | Arrow keys |
| Touch screen | Mouse on the bottom screen |

Your save is kept in `saves/`, next to the game, as a raw 512 KB `.sav` file.
The one from before you started the app is kept beside it as `.sav.bak`.

The window shows your game's own menu icon, read from the ROM.

Your badges and team show beside the screens (US version). **F2**, or the
**View** button, switches between four views:

- **Badges**: Johto on one side, Kanto on the other, with your name and money.
- **Team and badges** (the first one): your six Pokémon with level and health on
  one side; click one for its stats and moves. Badges on the other side, both
  regions or just one, and you choose which side the team is on.
- **Big team**: three on each side with stats, moves and held item.
- **Just the game**.

The team is drawn like the game's own team screen. The pictures and names are read from your own ROM when the app starts. **F11**
switches full screen, and **Esc** leaves it.

Tick **Debug mode** for cheats, registers, disassembly, breakpoints and a memory
viewer.

In Debug mode, **Show wild Pokémon details** tells you about a wild Pokémon
while you battle it, before you catch it: its IVs, nature, ability, Hidden Power,
held item, moves and whether it is shiny (US version). Trainers' Pokémon are left
alone.

The **Cheats** tab has ready made Action Replay codes and event gifts for the US
version, and takes your own, which are kept in `saves/`. Codes can damage a save,
so a copy named `.sav.before-cheats` is made before the first one is used. The
ready made codes come from the
[libretro database](https://github.com/libretro/libretro-database) and are
licensed CC BY-SA 4.0.

## Layout

| Crate | Contents |
|---|---|
| `crates/rom` | ROM header, file system, overlays, decompression, archives |
| `crates/arm` | ARM7 and ARM9 interpreter and disassembler |
| `crates/nds` | The DS hardware, 2D and 3D graphics |
| `crates/tool` | Command line reverse engineering tool (`ds-tool`) |
| `crates/app` | The Silverwing app |

Hardware behaviour follows the public
[GBATEK](https://problemkaputt.de/gbatek.htm) documentation.
