//! What the game knows about the player, read from its memory while it runs.
//! The addresses are those of the US version.

use std::fs;
use std::path::{Path, PathBuf};

use crate::art;

/// Where the game keeps the address of the save data it has loaded.
pub const SAVE_POINTER: u32 = 0x0211_186C;
// Offsets from that address.
const NAME: u32 = 0xD054;
const ID: u32 = 0xD064;
const MONEY: u32 = 0xD068;
const JOHTO: u32 = 0xD06E;
const KANTO: u32 = 0xD073;
const HOURS: u32 = 0xD076;
const MINUTES: u32 = 0xD078;

#[derive(Clone, PartialEq, Debug)]
pub struct Trainer {
    pub name: String,
    id: u32,
    pub money: u32,
    /// One bit per badge: Johto in the low byte, Kanto in the high byte.
    pub badges: u16,
    pub hours: u16,
    pub minutes: u8,
}

/// `None` until the game has a player: before a new game or a loaded save.
pub fn read(mut byte: impl FnMut(u32) -> u8) -> Option<Trainer> {
    let mut number = |at: u32, length: u32| {
        (0..length).fold(0u32, |all, i| all | u32::from(byte(at + i)) << (8 * i))
    };
    let base = number(SAVE_POINTER, 4);
    if !(0x0200_0000..0x023F_0000).contains(&base) {
        return None;
    }
    let mut name = String::new();
    for i in 0..8 {
        match number(base + NAME + i * 2, 2) as u16 {
            0 | 0xFFFF => break,
            code => name.push(art::char_of(code)),
        }
    }
    let money = number(base + MONEY, 4);
    let minutes = number(base + MINUTES, 1) as u8;
    // The game never goes past these, so anything else is not a save.
    if name.is_empty() || money > 999_999 || minutes > 59 {
        return None;
    }
    Some(Trainer {
        name,
        id: number(base + ID, 4),
        money,
        badges: number(base + JOHTO, 1) as u16 | (number(base + KANTO, 1) as u16) << 8,
        hours: number(base + HOURS, 2) as u16,
        minutes,
    })
}

/// Follows the badges, and remembers when each was won.
#[derive(Default)]
pub struct Badges {
    pub trainer: Option<Trainer>,
    /// Play time at which each badge was won while this app was watching.
    pub won_at: [Option<(u16, u8)>; 16],
    file: Option<PathBuf>,
    /// Readings in a row that found no player.
    missed: u32,
}

/// The game drops the address of its save data for a few frames at a time while
/// it starts. The player is only gone after this many readings without one.
const PATIENCE: u32 = 120;

impl Badges {
    pub fn open(game: &Path) -> Badges {
        let file = crate::save::SaveFile::path_for(game).with_extension("badges.txt");
        let mut badges = Badges::default();
        for line in fs::read_to_string(&file).unwrap_or_default().lines() {
            let mut words = line.split_whitespace().map(str::parse::<u16>);
            if let (Some(Ok(n @ 0..16)), Some(Ok(hours)), Some(Ok(minutes))) =
                (words.next(), words.next(), words.next())
            {
                badges.won_at[usize::from(n)] = Some((hours, minutes as u8));
            }
        }
        badges.file = Some(file);
        badges
    }

    /// Take the latest reading. Returns the badges that have just been won.
    pub fn update(&mut self, now: Option<Trainer>) -> Vec<usize> {
        if now.is_none() && self.missed < PATIENCE {
            self.missed += 1;
            return Vec::new();
        }
        self.missed = 0;
        // Only a change for the same player counts: loading a save does not.
        let new = match (&self.trainer, &now) {
            (Some(old), Some(new)) if old.id == new.id && old.name == new.name => {
                new.badges & !old.badges
            }
            _ => 0,
        };
        self.trainer = now;
        let won: Vec<usize> = (0..16).filter(|n| new & (1 << n) != 0).collect();
        if let (false, Some(trainer)) = (won.is_empty(), &self.trainer) {
            for &n in &won {
                self.won_at[n] = Some((trainer.hours, trainer.minutes));
            }
            self.store();
        }
        won
    }

    fn store(&self) {
        let Some(file) = &self.file else { return };
        let text: String = self
            .won_at
            .iter()
            .enumerate()
            .filter_map(|(n, at)| at.map(|(h, m)| format!("{n} {h} {m}\n")))
            .collect();
        // Only a record for looking back at; the save holds the badges.
        if let Some(folder) = file.parent() {
            let _ = fs::create_dir_all(folder);
        }
        let _ = fs::write(file, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_player_and_notices_a_new_badge() {
        const BASE: u32 = 0x0220_0000;
        let mut memory = std::collections::HashMap::new();
        let mut put = |at: u32, bytes: &[u8]| {
            for (i, &b) in bytes.iter().enumerate() {
                memory.insert(at + i as u32, b);
            }
        };
        put(SAVE_POINTER, &BASE.to_le_bytes());
        put(BASE + NAME, &[0x31, 0x01, 0x30, 0x01, 0xFF, 0xFF]); // GF
        put(BASE + MONEY, &3000u32.to_le_bytes());
        put(BASE + JOHTO, &[0b1]);
        put(BASE + HOURS, &[2, 0, 30]);
        let read =
            |m: &std::collections::HashMap<u32, u8>| read(|at| m.get(&at).copied().unwrap_or(0));
        let first = read(&memory).unwrap();
        assert_eq!(
            (first.name.as_str(), first.money, first.badges),
            ("GF", 3000, 1)
        );
        assert_eq!((first.hours, first.minutes), (2, 30));

        let mut badges = Badges::default();
        assert!(
            badges.update(Some(first)).is_empty(),
            "loading is not winning"
        );
        memory.insert(BASE + KANTO, 0b10);
        assert_eq!(badges.update(read(&memory)), [9]);
        assert_eq!(badges.won_at[9], Some((2, 30)));
        memory.clear();
        assert_eq!(read(&memory), None);
        for _ in 0..PATIENCE {
            badges.update(None);
        }
        assert!(badges.trainer.is_some(), "a short gap changes nothing");
        badges.update(None);
        assert!(badges.trainer.is_none());
    }
}
