# Contributing to Silverwing

Help is welcome: bug reports, fixes and new features.

## Never add game data

Do not commit or attach ROMs, save files, BIOS or firmware files, or anything
extracted from a game, and do not ask where to download them. Do not copy code
or data from a decompilation or from another emulator. Hardware behaviour comes
from public documentation such as
[GBATEK](https://problemkaputt.de/gbatek.htm).

## Build and test

You need the latest stable [Rust](https://rust-lang.org).

```sh
cargo run --release -p silverwing
cargo test --release
cargo fmt
cargo clippy --all-targets -- -D warnings
```

The tests pass without a ROM. A few check more when your own `.nds` file is in
the project folder.

## Pull requests

- Keep each one to a single change.
- Start commit messages with `feat:`, `fix:`, `docs:` or `chore:`.
- Say how you tried it: which game version, and what you did.
- Add a test where you can, built on made-up data.

## Where help is most wanted

- Sound, which is not there yet.
- The 3D effects still missing, such as fog and edge marking.
- Speed.
- Trying the app on macOS and Linux.
- Other versions of the game: the game features only know the US one.

By contributing you agree that your work is shared under the project's license
([MIT](LICENSE); the cheat codes are [CC BY-SA 4.0](crates/app/codes/README.md)).
