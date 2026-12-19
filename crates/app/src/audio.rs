//! Playing the emulator's sound through the computer's speakers.
//!
//! The emulator makes samples at 32768 a second as it runs; the sound card asks
//! for them at its own pace. A short queue sits between the two, and the
//! sound card's side stretches or shrinks the samples to its own rate.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

/// More than this much sound waiting (in seconds) is thrown away, so that the
/// sound never falls far behind the picture.
const MAX_QUEUE: f64 = 0.15;

#[derive(Default)]
struct Queue {
    /// Left and right samples one after the other, as the emulator made them.
    samples: VecDeque<i16>,
    /// Position between two samples, for the stretching.
    at: f64,
    last: [f32; 2],
}

pub struct Audio {
    queue: Arc<Mutex<Queue>>,
    /// Kept so the sound card keeps playing.
    _stream: cpal::Stream,
    pub volume: f32,
    pub muted: bool,
    level: Arc<Mutex<f32>>,
}

impl Audio {
    /// Open the default speakers, or say why not.
    pub fn open() -> Result<Audio, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("no sound device found")?;
        let config = device
            .default_output_config()
            .map_err(|e| format!("cannot use the sound device: {e}"))?;
        let queue = Arc::new(Mutex::new(Queue::default()));
        let level = Arc::new(Mutex::new(0.5f32));
        let stream = match config.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, &config, &queue, &level),
            SampleFormat::I16 => build::<i16>(&device, &config, &queue, &level),
            SampleFormat::U16 => build::<u16>(&device, &config, &queue, &level),
            SampleFormat::I32 => build::<i32>(&device, &config, &queue, &level),
            other => Err(format!("sound format {other} is not supported")),
        }?;
        stream
            .play()
            .map_err(|e| format!("cannot start the sound: {e}"))?;
        Ok(Audio {
            queue,
            _stream: stream,
            volume: 0.5,
            muted: false,
            level,
        })
    }

    /// Hand over what the emulator made.
    pub fn push(&self, samples: Vec<i16>) {
        let Ok(mut queue) = self.queue.lock() else {
            return;
        };
        queue.samples.extend(samples);
        let most = (MAX_QUEUE * f64::from(ds_nds::SAMPLE_RATE)) as usize * 2;
        if queue.samples.len() > most {
            let extra = queue.samples.len() - most;
            queue.samples.drain(..extra & !1);
        }
    }

    /// Forget what is waiting, for a pause or a restart.
    pub fn clear(&self) {
        if let Ok(mut queue) = self.queue.lock() {
            queue.samples.clear();
        }
    }

    /// Apply the volume and mute choices.
    pub fn update(&self) {
        if let Ok(mut level) = self.level.lock() {
            *level = if self.muted { 0.0 } else { self.volume };
        }
    }
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    queue: &Arc<Mutex<Queue>>,
    level: &Arc<Mutex<f32>>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels());
    let step = f64::from(ds_nds::SAMPLE_RATE) / f64::from(config.sample_rate());
    let (queue, level) = (Arc::clone(queue), Arc::clone(level));
    device
        .build_output_stream(
            config.config(),
            move |data: &mut [T], _| {
                let volume = level.lock().map(|l| *l).unwrap_or(0.0);
                let Ok(mut q) = queue.lock() else { return };
                for frame in data.chunks_mut(channels) {
                    // Stretch with a straight line between neighbours.
                    let pair = |q: &Queue, i: usize| -> Option<[f32; 2]> {
                        let l = *q.samples.get(i * 2)?;
                        let r = *q.samples.get(i * 2 + 1)?;
                        Some([f32::from(l) / 32768.0, f32::from(r) / 32768.0])
                    };
                    let out = match (pair(&q, 0), pair(&q, 1)) {
                        (Some(a), Some(b)) => {
                            let t = q.at as f32;
                            let mixed = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                            q.at += step;
                            while q.at >= 1.0 && q.samples.len() >= 4 {
                                q.at -= 1.0;
                                q.samples.drain(..2);
                            }
                            q.last = mixed;
                            mixed
                        }
                        // Nothing left: fade to quiet rather than click.
                        _ => {
                            q.last = [q.last[0] * 0.995, q.last[1] * 0.995];
                            q.last
                        }
                    };
                    for (i, slot) in frame.iter_mut().enumerate() {
                        let side = if channels == 1 {
                            (out[0] + out[1]) / 2.0
                        } else {
                            out[i.min(1)]
                        };
                        *slot = T::from_sample((side * volume).clamp(-1.0, 1.0));
                    }
                }
            },
            |error| eprintln!("sound: {error}"),
            None,
        )
        .map_err(|e| format!("cannot open the sound: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn too_much_waiting_sound_is_dropped_from_the_front() {
        // Without a sound device, check only the queue arithmetic.
        let mut queue = Queue::default();
        queue.samples.extend(0..100i16);
        let most = 40;
        let extra = queue.samples.len() - most;
        queue.samples.drain(..extra & !1);
        assert_eq!(queue.samples.len(), 40);
        assert_eq!(queue.samples[0] % 2, 0, "left stays left");
    }
}
