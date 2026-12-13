//! The team the player is carrying, read from the game's memory while it runs.
//! The addresses are those of the US version.

use crate::art;
use crate::trainer::SAVE_POINTER;

// Offsets from the address of the save data.
const COUNT: u32 = 0xD084;
const FIRST: u32 = 0xD088;

/// Bytes one member takes: a header, four blocks and the battle numbers.
const SIZE: u32 = 236;
const BLOCKS: usize = 128;
const BATTLE: usize = 100;

#[derive(Clone, PartialEq, Debug)]
pub struct Member {
    pub species: u16,
    pub egg: bool,
    pub nickname: String,
    pub level: u8,
    pub hp: u16,
    pub max_hp: u16,
    pub status: u32,
    pub attack: u16,
    pub defense: u16,
    pub sp_attack: u16,
    pub sp_defense: u16,
    pub speed: u16,
    /// Number, points left and times the maximum was raised.
    pub moves: Vec<(u16, u8, u8)>,
    pub item: u16,
    pub ability: u8,
    pub nature: u8,
    /// Whether it is female, for those that are one or the other.
    pub female: Option<bool>,
    /// The hidden numbers it was born with, 0 to 31: HP, attack, defense,
    /// special attack, special defense and speed.
    pub ivs: [u8; 6],
    pub shiny: bool,
}

impl Member {
    /// The short name of what is wrong with it, if anything.
    pub fn condition(&self) -> Option<&'static str> {
        if self.hp == 0 && !self.egg {
            return Some("FNT");
        }
        [
            (7, "SLP"),
            (0x88, "PSN"),
            (0x10, "BRN"),
            (0x20, "FRZ"),
            (0x40, "PAR"),
        ]
        .iter()
        .find(|(bits, _)| self.status & bits != 0)
        .map(|&(_, name)| name)
    }
}

/// The game hides these bytes by mixing them with a stream of numbers.
fn uncover(data: &mut [u8], mut seed: u32) {
    for pair in data.as_chunks_mut::<2>().0 {
        seed = seed.wrapping_mul(0x41C6_4E6D).wrapping_add(0x6073);
        pair[0] ^= (seed >> 16) as u8;
        pair[1] ^= (seed >> 24) as u8;
    }
}

/// Which of the four blocks is stored in each place: all the orders there are,
/// counted like words in a dictionary.
fn order(n: usize) -> [usize; 4] {
    let mut left = vec![0, 1, 2, 3];
    let (first, rest) = (n / 6, n % 6);
    let a = left.remove(first);
    let b = left.remove(rest / 2);
    let c = left.remove(rest % 2);
    [a, b, c, left[0]]
}

/// `None` if these bytes are not a member, such as while the game is writing it.
fn decode(data: &[u8]) -> Option<Member> {
    let half = |d: &[u8], at: usize| u16::from_le_bytes([d[at], d[at + 1]]);
    let word = |d: &[u8], at: usize| u32::from(half(d, at)) | u32::from(half(d, at + 2)) << 16;
    let id = word(data, 0);
    // The game leaves the data uncovered while it is working on it.
    let flags = half(data, 4);
    let check = half(data, 6);
    let mut blocks = data[8..8 + BLOCKS].to_vec();
    if flags & 2 == 0 {
        uncover(&mut blocks, check.into());
    }
    let sum = (0..BLOCKS / 2).fold(0u16, |sum, i| sum.wrapping_add(half(&blocks, i * 2)));
    if sum != check {
        return None;
    }
    let mut battle = data[8 + BLOCKS..8 + BLOCKS + BATTLE].to_vec();
    if flags & 1 == 0 {
        uncover(&mut battle, id);
    }

    let places = order(((id >> 13 & 31) % 24) as usize);
    let block = |which: usize| {
        let at = places.iter().position(|&b| b == which).unwrap_or(0) * 32;
        &blocks[at..at + 32]
    };
    let (growth, attacks, names) = (block(0), block(1), block(2));
    let species = half(growth, 0);
    let level = battle[4];
    if !(1..=493).contains(&species) || !(1..=100).contains(&level) {
        return None;
    }
    let nickname = (0..11)
        .map(|i| half(names, i * 2))
        .take_while(|&code| code != 0xFFFF && code != 0)
        .map(art::char_of)
        .collect();
    let moves = (0..4)
        .map(|i| (half(attacks, i * 2), attacks[8 + i], attacks[12 + i]))
        .filter(|&(number, _, _)| number != 0)
        .collect();
    let born = word(attacks, 16);
    let iv = |n: u32| (born >> (n * 5) & 31) as u8;
    let owner = word(growth, 4);
    let luck = (owner ^ owner >> 16 ^ id ^ id >> 16) as u16;
    Some(Member {
        species,
        egg: born & (1 << 30) != 0,
        nickname,
        level,
        hp: half(&battle, 6),
        max_hp: half(&battle, 8),
        status: word(&battle, 0),
        attack: half(&battle, 10),
        defense: half(&battle, 12),
        speed: half(&battle, 14),
        sp_attack: half(&battle, 16),
        sp_defense: half(&battle, 18),
        moves,
        item: half(growth, 2),
        ability: growth[13],
        nature: (id % 25) as u8,
        female: (attacks[24] & 4 == 0).then_some(attacks[24] & 2 != 0),
        // Stored with speed before the special two.
        ivs: [0, 1, 2, 4, 5, 3].map(iv),
        shiny: luck < 8,
    })
}

/// The members in order. `None` if there is no saved game to read them from, or
/// one of them cannot be read right now.
pub fn read(mut byte: impl FnMut(u32) -> u8) -> Option<Vec<Member>> {
    let mut bytes = |at: u32, length: u32| (0..length).map(|i| byte(at + i)).collect::<Vec<u8>>();
    let base = u32::from_le_bytes(bytes(SAVE_POINTER, 4).try_into().ok()?);
    if !(0x0200_0000..0x023F_0000).contains(&base) {
        return None;
    }
    let count = u32::from_le_bytes(bytes(base + COUNT, 4).try_into().ok()?);
    if count > 6 {
        return None;
    }
    read_members(&mut byte, base + FIRST, count)
}

/// `count` members stored one after another from `at`.
pub fn read_members(byte: &mut impl FnMut(u32) -> u8, at: u32, count: u32) -> Option<Vec<Member>> {
    (0..count)
        .map(|n| {
            let from = at + n * SIZE;
            decode(&(0..SIZE).map(|i| byte(from + i)).collect::<Vec<u8>>())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_order_of_the_blocks_is_different() {
        let mut orders: Vec<_> = (0..24).map(order).collect();
        assert_eq!(orders[0], [0, 1, 2, 3]);
        assert_eq!(orders[23], [3, 2, 1, 0]);
        orders.dedup();
        assert_eq!(orders.len(), 24);
    }

    #[test]
    fn reads_a_member_hidden_the_way_the_game_hides_it() {
        const BASE: u32 = 0x0220_0000;
        // With this number the blocks are stored in the order A, C, B, D.
        let id: u32 = 2 << 13;
        let mut blocks = [0u8; BLOCKS];
        blocks[0..2].copy_from_slice(&152u16.to_le_bytes());
        blocks[64..66].copy_from_slice(&33u16.to_le_bytes()); // first move
        blocks[72] = 35;
        blocks[32..38].copy_from_slice(&[0x2B, 0x01, 0x2C, 0x01, 0xFF, 0xFF]); // AB
        let check = blocks.as_chunks::<2>().0.iter().fold(0u16, |sum, &pair| {
            sum.wrapping_add(u16::from_le_bytes(pair))
        });
        let mut battle = [0u8; BATTLE];
        battle[4] = 5;
        battle[6] = 17;
        battle[8] = 19;
        uncover(&mut blocks, check.into());
        uncover(&mut battle, id);

        let mut memory = std::collections::HashMap::new();
        let mut put = |at: u32, bytes: &[u8]| {
            for (i, &b) in bytes.iter().enumerate() {
                memory.insert(at + i as u32, b);
            }
        };
        put(SAVE_POINTER, &BASE.to_le_bytes());
        put(BASE + COUNT, &1u32.to_le_bytes());
        put(BASE + FIRST, &id.to_le_bytes());
        put(BASE + FIRST + 6, &check.to_le_bytes());
        put(BASE + FIRST + 8, &blocks);
        put(BASE + FIRST + 136, &battle);

        let team = read(|at| memory.get(&at).copied().unwrap_or(0)).unwrap();
        let first = &team[0];
        assert_eq!(
            (first.species, first.level, first.hp, first.max_hp),
            (152, 5, 17, 19)
        );
        assert_eq!(first.nickname, "AB");
        assert_eq!(first.moves, [(33, 35, 0)]);
        // Half written data is refused.
        memory.insert(BASE + FIRST + 20, 0);
        memory.insert(BASE + FIRST + 21, 0);
        assert_eq!(read(|at| memory.get(&at).copied().unwrap_or(0)), None);
    }
}
