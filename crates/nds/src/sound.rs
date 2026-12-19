//! The sound hardware: sixteen channels, mixed into a left and a right output
//! 32768 times a second. Registers follow GBATEK "DS Sound".
//!
//! Only the ARM7 reaches these registers, at 0x04000400 for the channels and
//! 0x04000500 for the mixer. The capture units are not made.

use crate::{Shared, ARM7};

/// Samples a second that come out of the mixer.
pub const SAMPLE_RATE: u32 = 32_768;
/// The clock the whole machine counts in, and half of it, which is the one the
/// channels' timers count in.
const SYSTEM_CLOCK: u64 = 33_513_982;
const TIMER_CLOCK: u64 = SYSTEM_CLOCK / 2;
const CHANNELS: usize = 16;

// Where the registers are, as offsets from 0x04000000.
const FIRST: usize = 0x400;
const MIXER: usize = 0x500;
const BIAS: usize = 0x504;

/// More than this many seconds of output that nobody took is thrown away.
const KEPT_SECONDS: usize = 2;

const INDEX_CHANGE: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Format {
    Pcm8,
    Pcm16,
    Adpcm,
    /// Square waves on channels 8 to 13, noise on 14 and 15.
    Tone,
}

#[derive(Clone)]
struct Channel {
    /// Playing; the busy bit of its control register.
    on: bool,
    /// Finished with the "hold" bit set: the last sample stays.
    held: bool,
    format: Format,
    /// Looping forever; otherwise it plays once.
    repeat: bool,
    hold: bool,
    duty: u8,
    source: u32,
    /// Timer ticks to each sample.
    period: u32,
    /// Where the loop starts and where the sound ends, in words.
    loop_start: u32,
    end: u32,
    /// The next sample to play, counted from the start of the sound.
    at: u32,
    /// Timer ticks gone by, in 1/32768ths of a tick.
    phase: u64,
    sample: i32,
    /// Decoder: the last sample and the place in the step table.
    adpcm: (i32, i32),
    /// The decoder as it was when the loop began.
    adpcm_loop: Option<(i32, i32)>,
    wave: u8,
    noise: u16,
}

impl Default for Channel {
    fn default() -> Channel {
        Channel {
            on: false,
            held: false,
            format: Format::Pcm8,
            repeat: false,
            hold: false,
            duty: 0,
            source: 0,
            period: 0x1_0000,
            loop_start: 0,
            end: 0,
            at: 0,
            phase: 0,
            sample: 0,
            adpcm: (0, 0),
            adpcm_loop: None,
            wave: 0,
            noise: 0x7FFF,
        }
    }
}

impl Channel {
    /// Samples in a word of the sound's data.
    fn per_word(&self) -> u32 {
        match self.format {
            Format::Pcm8 => 4,
            Format::Pcm16 => 2,
            _ => 8,
        }
    }

    fn finish(&mut self) {
        self.on = false;
        self.held = self.hold;
        if !self.hold {
            self.sample = 0;
        }
    }

    /// Play the next sample.
    fn step(&mut self, mem: &mut Shared, number: usize) {
        match self.format {
            Format::Tone if number >= 14 => {
                // Fifteen bits shifted along, mixed with a tap.
                let carry = self.noise & 1;
                self.noise >>= 1;
                self.sample = if carry != 0 {
                    self.noise ^= 0x6000;
                    -0x7FFF
                } else {
                    0x7FFF
                };
            }
            Format::Tone if number >= 8 => {
                // Eight steps, high for the last few: 12.5% to 87.5%.
                self.sample = if self.duty < 7 && self.wave >= 7 - self.duty {
                    0x7FFF
                } else {
                    -0x7FFF
                };
                self.wave = (self.wave + 1) & 7;
            }
            Format::Tone => self.sample = 0,
            _ => self.step_data(mem),
        }
    }

    fn step_data(&mut self, mem: &mut Shared) {
        let (loop_at, total) = (
            self.loop_start * self.per_word(),
            self.end * self.per_word(),
        );
        if self.at >= total {
            if self.repeat && total > 0 {
                self.at = loop_at;
                if let Some(state) = self.adpcm_loop {
                    self.adpcm = state;
                }
            } else {
                self.finish();
                return;
            }
        }
        if self.format == Format::Adpcm && self.at == loop_at && self.adpcm_loop.is_none() {
            self.adpcm_loop = Some(self.adpcm);
        }
        let at = self.at;
        self.sample = match self.format {
            Format::Pcm8 => i32::from(mem.read8(ARM7, self.source.wrapping_add(at)) as i8) << 8,
            Format::Pcm16 => i32::from(mem.read16(ARM7, self.source.wrapping_add(at * 2)) as i16),
            _ => {
                let byte = mem.read8(ARM7, self.source.wrapping_add(at / 2));
                self.decode(if at.is_multiple_of(2) {
                    byte & 15
                } else {
                    byte >> 4
                })
            }
        };
        self.at += 1;
    }

    /// One 4 bit step of the compression.
    fn decode(&mut self, code: u8) -> i32 {
        let (sample, index) = self.adpcm;
        let step = STEPS[index as usize];
        let mut change = step >> 3;
        for (bit, part) in [(1, step >> 2), (2, step >> 1), (4, step)] {
            if code & bit != 0 {
                change += part;
            }
        }
        if code & 8 != 0 {
            change = -change;
        }
        let sample = (sample + change).clamp(-0x7FFF, 0x7FFF);
        let index = (index + INDEX_CHANGE[usize::from(code & 7)]).clamp(0, 88);
        self.adpcm = (sample, index);
        sample
    }
}

/// What the channels are doing, and what has come out of the mixer.
pub struct Sound {
    channels: [Channel; CHANNELS],
    /// System clock cycles gone by, times the sample rate.
    clock: u64,
    /// Interleaved left and right samples nobody has taken yet.
    out: Vec<i16>,
}

impl Default for Sound {
    fn default() -> Sound {
        Sound {
            channels: std::array::from_fn(|_| Channel::default()),
            clock: 0,
            out: Vec::new(),
        }
    }
}

impl Sound {
    /// Whether the channel's busy bit is set.
    pub(crate) fn busy(&self, n: usize) -> bool {
        self.channels[n].on
    }

    pub(crate) fn stop(&mut self, n: usize) {
        let channel = &mut self.channels[n];
        channel.on = false;
        channel.held = false;
    }

    /// Take what has been mixed since the last call: left and right samples
    /// one after the other, at [`SAMPLE_RATE`].
    pub fn take(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.out)
    }
}

impl Shared {
    /// Start channel `n` from its registers.
    pub(crate) fn start_channel(&mut self, n: usize) {
        let at = FIRST + n * 16;
        let control = self.reg32(at);
        let timing = self.reg32(at + 8);
        let format = match control >> 29 & 3 {
            0 => Format::Pcm8,
            1 => Format::Pcm16,
            2 => Format::Adpcm,
            _ => Format::Tone,
        };
        let loop_start = timing >> 16;
        let mut channel = Channel {
            on: true,
            format,
            repeat: control >> 27 & 3 == 1,
            hold: control & 1 << 15 != 0,
            duty: (control >> 24 & 7) as u8,
            source: self.reg32(at + 4) & 0x07FF_FFFC,
            period: 0x1_0000 - (timing & 0xFFFF),
            loop_start,
            end: loop_start + (self.reg32(at + 12) & 0x3F_FFFF),
            ..Channel::default()
        };
        if format == Format::Adpcm {
            // The first word holds the first sample and a place in the table.
            let header = self.read32(ARM7, channel.source);
            channel.adpcm = (
                i32::from(header as i16),
                ((header >> 16) as i32 & 0x7F).min(88),
            );
            channel.at = 8;
        }
        self.sound.channels[n] = channel;
    }

    /// Let `cycles` of the system clock go by.
    pub(crate) fn run_sound(&mut self, cycles: u32) {
        self.sound.clock += u64::from(cycles) * u64::from(SAMPLE_RATE);
        if self.sound.clock < SYSTEM_CLOCK {
            return;
        }
        let mut sound = std::mem::take(&mut self.sound);
        while sound.clock >= SYSTEM_CLOCK {
            sound.clock -= SYSTEM_CLOCK;
            self.mix_sample(&mut sound);
        }
        self.sound = sound;
    }

    /// One sample for each output.
    fn mix_sample(&mut self, sound: &mut Sound) {
        let (mut left, mut right) = (0i32, 0i32);
        // Channels 1 and 3 can also go to an output on their own.
        let mut alone = [0i32; 2];
        let control = self.reg32(MIXER);
        for (n, channel) in sound.channels.iter_mut().enumerate() {
            if channel.on {
                channel.phase += TIMER_CLOCK;
                let period = u64::from(channel.period) * u64::from(SAMPLE_RATE);
                while channel.on && channel.phase >= period {
                    channel.phase -= period;
                    channel.step(self, n);
                }
            }
            if !(channel.on || channel.held) {
                continue;
            }
            let setting = self.reg32(FIRST + n * 16);
            let shift = [0, 1, 2, 4][(setting >> 8 & 3) as usize];
            let level = ((channel.sample * (setting & 0x7F) as i32) >> 7) >> shift;
            let pan = (setting >> 16 & 0x7F) as i32;
            let pan = if pan == 127 { 128 } else { pan };
            let apart = match n {
                1 => Some((0, 12)),
                3 => Some((1, 13)),
                _ => None,
            };
            if let Some((place, bit)) = apart {
                alone[place] = level;
                if control & 1 << bit != 0 {
                    continue;
                }
            }
            left += (level * (128 - pan)) >> 7;
            right += (level * pan) >> 7;
        }

        let choose = |bits: u32, mixed: i32| match bits {
            0 => mixed,
            1 => alone[0],
            2 => alone[1],
            _ => alone[0] + alone[1],
        };
        let bias = (self.reg32(BIAS) & 0x3FF) as i32;
        let on = control & 1 << 15 != 0;
        let master = (control & 0x7F) as i32;
        for (bits, mixed) in [(control >> 8 & 3, left), (control >> 10 & 3, right)] {
            let level = if on {
                (choose(bits, mixed) * master) >> 7
            } else {
                0
            };
            // The converter has 10 bits, and cuts off what does not fit.
            let converted = ((level >> 6) + bias).clamp(0, 0x3FF);
            sound.out.push(((converted - 0x200) << 6) as i16);
        }
        let kept = KEPT_SECONDS * SAMPLE_RATE as usize * 2;
        if sound.out.len() > kept {
            let extra = sound.out.len() - kept;
            sound.out.drain(..extra);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Nds, ARM7};

    fn machine() -> Nds {
        Nds::boot(&crate::demo::rom()).unwrap()
    }

    /// Set up channel `n` to play `words` at `at`, at full volume in the
    /// middle, and the mixer at full volume. `repeat` is 1 to loop, 2 for once.
    fn play(nds: &mut Nds, n: usize, format: u32, repeat: u32, at: u32, period: u32, words: u32) {
        let base = 0x0400_0400 + n as u32 * 16;
        let mem = &mut nds.mem;
        mem.write32(ARM7, 0x0400_0500, 0x807F);
        mem.write32(ARM7, base + 4, at);
        mem.write32(ARM7, base + 8, 0x1_0000 - period);
        mem.write32(ARM7, base + 12, words);
        mem.write32(
            ARM7,
            base,
            1 << 31 | format << 29 | repeat << 27 | 64 << 16 | 127,
        );
    }

    fn run(nds: &mut Nds, samples: u64) -> Vec<i16> {
        nds.mem
            .run_sound((samples * SYSTEM_CLOCK / u64::from(SAMPLE_RATE) + 1) as u32);
        nds.mem.sound.take()
    }

    #[test]
    fn a_steady_sound_comes_out_at_the_right_level() {
        let mut nds = machine();
        for i in 0..8 {
            nds.mem.write16(ARM7, 0x0220_0000 + i * 2, 16384);
        }
        play(&mut nds, 0, 1, 1, 0x0220_0000, 512, 4);
        let out = run(&mut nds, 100);
        assert_eq!(out.len() % 2, 0);
        // 16384 at 127/128, half to each side, at master 127/128, in 10 bits.
        let last = out[out.len() - 2..].to_vec();
        assert_eq!(last[0], last[1]);
        assert!((i32::from(last[0]) - 8064).abs() <= 64, "{last:?}");
        assert!(nds.mem.sound.busy(0));
    }

    #[test]
    fn a_sound_that_plays_once_stops() {
        let mut nds = machine();
        nds.mem.write32(ARM7, 0x0220_0000, 0x4040_4040);
        play(&mut nds, 2, 0, 2, 0x0220_0000, 1024, 1);
        assert!(nds.mem.sound.busy(2));
        run(&mut nds, 20);
        assert!(!nds.mem.sound.busy(2));
        assert_eq!(nds.mem.io_read(ARM7, 0x0400_0420, !0) >> 31, 0);
    }

    #[test]
    fn compressed_sound_follows_the_table() {
        let mut channel = Channel {
            adpcm: (0, 0),
            ..Channel::default()
        };
        // Steps of 7 and then 9.
        assert_eq!(channel.decode(4), 7);
        assert_eq!(channel.decode(4), 17);
        assert_eq!(channel.adpcm.1, 4);
        assert_eq!(channel.decode(0xC), 17 - ((STEPS[4] >> 3) + STEPS[4]));
    }

    #[test]
    fn square_waves_are_high_for_their_share() {
        let mut nds = machine();
        for (duty, high) in [(0, 1), (3, 4), (6, 7), (7, 0)] {
            let mut channel = Channel {
                format: Format::Tone,
                duty,
                ..Channel::default()
            };
            let highs = (0..8)
                .filter(|_| {
                    channel.step(&mut nds.mem, 9);
                    channel.sample > 0
                })
                .count();
            assert_eq!(highs, high, "duty {duty}");
        }
    }

    #[test]
    fn noise_comes_from_a_shift_register() {
        let mut nds = machine();
        let mut channel = Channel {
            format: Format::Tone,
            ..Channel::default()
        };
        let first: Vec<i32> = (0..40)
            .map(|_| {
                channel.step(&mut nds.mem, 14);
                channel.sample
            })
            .collect();
        // It starts full of ones, so the first outputs are low.
        assert_eq!(first[0], -0x7FFF);
        assert!(first.iter().any(|&s| s > 0));
    }

    #[test]
    fn silent_when_the_mixer_is_off() {
        let mut nds = machine();
        nds.mem.write16(ARM7, 0x0220_0000, 16384);
        play(&mut nds, 0, 1, 1, 0x0220_0000, 512, 1);
        nds.mem.write32(ARM7, 0x0400_0500, 0x007F);
        let out = run(&mut nds, 50);
        assert!(out.iter().all(|&s| s == 0));
    }
}
