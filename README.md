<p align="center">
  <img src="docs/logo.svg" alt="Silverwing" width="640">
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-2021-b7410e?logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-2e426c" alt="Windows">
  <img src="https://img.shields.io/badge/ROM-not%20included-8a93a8" alt="ROM not included">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-2e426c" alt="MIT license"></a>
</p>

A Nintendo DS emulator and reverse engineering toolkit written from scratch in
Rust, built for one game: Pokémon SoulSilver (US English, game code `IPGE`).
Your team, your badges and more sit beside the two screens while you play.

This project is not affiliated with or endorsed by Nintendo, Game Freak or
The Pokémon Company. **No game data is included.** You need a ROM dumped from a
copy you own.

![Your team on one side of the screens and your badges on the other](docs/team-and-badges.png)

<sub>Screenshots show the game running from the player's own ROM. The game's
graphics belong to their owners.</sub>

## What it does

| | |
|---|---|
| 🎮 **Plays the game** | Both screens, mouse as the stylus, full screen, saving |
| 🧢 **Your team at a glance** | Level, health, status, stats and moves, read live |
| 🏅 **Your badges** | Johto and Kanto, lighting up as you win them |
| 🔍 **Wild Pokémon details** | IVs, nature, ability and shininess before you catch it |
| ✨ **Cheats and events** | Action Replay codes and Mystery Gift events |
| 🛠️ **Debugger** | Registers, disassembly, breakpoints and memory viewer |

![Three big cards on each side of the screens](docs/big-team.png)

## Quick start

On Windows you need [Rust](https://rust-lang.org), [Git](https://git-scm.com) and
your own `.nds` file (for a MacBook, see below).

```powershell
git clone https://github.com/pllinasv/silverwing.git
cd silverwing
```

Copy your `.nds` file into that `silverwing` folder, then:

```powershell
cargo run --release -p silverwing
```

The first build takes a few minutes.

### On a MacBook

Install [Rust](https://rust-lang.org/tools/install) and Apple's command line
tools (`xcode-select --install`), copy your `.nds` file into the `silverwing`
folder, then:

```sh
sh scripts/make-mac-app.sh
```

This makes `Silverwing.app` in that folder, with your game's icon. To bring your
progress from another computer, copy its `saves` folder there too. The Mac build
has not been tried yet.

### Your ROM

Silverwing does not download games. Dump the cartridge you own, with a modded DS
or 3DS and a homebrew dumper. To check that the file is the right version
(game code `IPGE`), put its name in place of `game.nds`:

```powershell
cargo run --release -p ds-tool -- info game.nds
```

## Status

Early work in progress.

- Works: the intro, the title screen, starting a game, walking, battles, saving
  and continuing.
- Sound plays through your speakers (Mute and a volume slider are in the toolbar). The two sound capture units are not made yet.
- 3D fog and edge marking are made; anti-aliasing and shadow polygons are not.
- Wireless is only a stand-in: the game can start it, but nothing connects.
- No Nintendo BIOS or firmware files are needed.

## Controls

| DS | Keyboard (default) |
|---|---|
| D-pad | W, A, S, D |
| A, B | L, K |
| X, Y | I, J |
| L, R | Q, E |
| Start, Select | Enter, Backspace |
| Touch screen | Mouse on the bottom screen |
| Change view | F2 |
| Full screen, leave it | F11, Esc |

The **Keys** button changes any of them, or switches to the arrow keys (with Z, X,
A, S, Q and W for the buttons). Your choice is kept in `saves/`.

## Views

**F2**, or the **View** button, switches between four (team and badges need the
US version):

- **Badges**: Johto on one side, Kanto on the other, with your name and money.
- **Team and badges** (the first one): your six Pokémon with level and health on
  one side; click one for its stats and moves. Badges on the other side, both
  regions or just one, and you choose which side the team is on.
- **Big team**: three on each side with stats, moves and held item.
- **Just the game**.

The team is drawn like the game's own team screen. The pictures and names are
read from your own ROM when the app starts, and so is the window's icon.

## Saves

Your save is kept in `saves/`, next to the game, as a raw 512 KB `.sav` file.
The one from before you started the app is kept beside it as `.sav.bak`. Let the
game finish saving before you close the window.

## Debug mode

Tick **Debug mode** for cheats, registers, disassembly, breakpoints and a memory
viewer.

**Show wild Pokémon details** tells you about a wild Pokémon while you battle it,
before you catch it: its IVs, nature, ability, Hidden Power, held item, moves and
whether it is shiny (US version). Trainers' Pokémon are left alone.

At the top of the **Cheats** tab, **Choose a wild Pokémon** takes a Pokédex number
and makes that one appear in the grass, caves, water or when fishing, at the level
and nature you pick, shiny or with perfect IVs if you like.

The **Cheats** tab has ready made Action Replay codes and event gifts for the US
version, grouped by topic: faster walking and text, more experience, battle and
world codes, items, Pokédex and rebattling the legendaries. It also takes your own, which are kept in `saves/`. Codes can damage a save,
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

## Contributing

Bug reports and pull requests are welcome: see
[CONTRIBUTING.md](CONTRIBUTING.md). No game data, please.

## License

The code is under the [MIT license](LICENSE). The ready made cheat codes are
under [CC BY-SA 4.0](crates/app/codes/README.md). Neither covers the game: its
name, graphics and data belong to their owners, also where they appear in the
screenshots.
