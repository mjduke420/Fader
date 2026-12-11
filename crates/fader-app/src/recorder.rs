//! Recording from the default audio input (a microphone or an interface)
//! into a WAV file in the sample library's Recordings folder.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use rtrb::{Consumer, Producer, RingBuffer};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Seconds of input the ring buffer holds between two UI frames.
const RING_SECONDS: usize = 2;
/// Longest take, in seconds, so a forgotten recording cannot eat all memory.
pub const MAX_TAKE_SECONDS: usize = 600;
/// How fast the level meter falls, per UI poll.
const METER_FALL: f32 = 0.85;

/// A recording in progress. Dropping it stops the input.
pub struct Recorder {
    _stream: cpal::Stream,
    incoming: Consumer<f32>,
    overflowed: Arc<AtomicBool>,
    channels: usize,
    pub rate: u32,
    pub device: String,
    /// What has been recorded so far, as interleaved stereo.
    take: Vec<f32>,
    level: f32,
}

impl Recorder {
    /// Starts recording from the default input device.
    pub fn start() -> Result<Recorder, String> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or("no microphone or audio input found")?;
        let config = device
            .default_input_config()
            .map_err(|e| format!("the audio input has no usable format: {e}"))?;
        let device_name = device.name().unwrap_or_else(|_| "Audio input".into());
        let rate = config.sample_rate().0;
        let channels = usize::from(config.channels()).max(1);
        let (producer, incoming) = RingBuffer::new(rate as usize * channels * RING_SECONDS);
        let overflowed = Arc::new(AtomicBool::new(false));
        let format = config.sample_format();
        let stream_config: cpal::StreamConfig = config.into();
        let flag = Arc::clone(&overflowed);
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, &stream_config, producer, flag),
            SampleFormat::I16 => build::<i16>(&device, &stream_config, producer, flag),
            SampleFormat::U16 => build::<u16>(&device, &stream_config, producer, flag),
            SampleFormat::I32 => build::<i32>(&device, &stream_config, producer, flag),
            other => Err(format!("unsupported input sample format {other:?}")),
        }?;
        stream
            .play()
            .map_err(|e| format!("could not start recording: {e}"))?;
        Ok(Recorder {
            _stream: stream,
            incoming,
            overflowed,
            channels,
            rate,
            device: device_name,
            take: Vec::new(),
            level: 0.0,
        })
    }

    /// Moves newly recorded audio into the take. Call every UI frame.
    /// Returns false once the take has reached its longest length.
    pub fn poll(&mut self) -> bool {
        let available = self.incoming.slots();
        let Ok(chunk) = self.incoming.read_chunk(available) else {
            return true;
        };
        let (first, second) = chunk.as_slices();
        let raw: Vec<f32> = first.iter().chain(second).copied().collect();
        chunk.commit_all();
        let stereo = to_stereo(&raw, self.channels);
        let peak = stereo.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        self.level = peak.max(self.level * METER_FALL);
        let room = (MAX_TAKE_SECONDS * self.rate as usize * 2).saturating_sub(self.take.len());
        self.take
            .extend_from_slice(&stereo[..stereo.len().min(room)]);
        room > stereo.len()
    }

    pub fn seconds(&self) -> f32 {
        self.take.len() as f32 / 2.0 / self.rate as f32
    }

    /// The input level, 0..1, for a meter.
    pub fn level(&self) -> f32 {
        self.level
    }

    /// True if the app fell behind and some input was lost.
    pub fn dropped_audio(&self) -> bool {
        self.overflowed.load(Ordering::Relaxed)
    }

    /// Stops and saves the take as the next free `Take NNN.wav` in `folder`.
    pub fn finish(mut self, folder: &Path) -> Result<PathBuf, String> {
        self.poll();
        if self.take.is_empty() {
            return Err("nothing was recorded".into());
        }
        std::fs::create_dir_all(folder)
            .map_err(|e| format!("could not create {}: {e}", folder.display()))?;
        let path = next_take_path(folder);
        fader_engine::write_wav(&path, &self.take, self.rate)?;
        Ok(path)
    }
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut producer: Producer<f32>,
    overflowed: Arc<AtomicBool>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    device
        .build_input_stream(
            config,
            // Runs on the audio thread: no allocation and no locks, just
            // copy into the ring buffer and note if it ever overflows.
            move |data: &[T], _| {
                for &sample in data {
                    if producer.push(f32::from_sample_(sample)).is_err() {
                        overflowed.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            },
            |error| eprintln!("audio input error: {error}"),
            None,
        )
        .map_err(|e| format!("could not open the audio input: {e}"))
}

/// Interleaved audio with `channels` channels as interleaved stereo: mono
/// goes to both sides, extra channels are dropped.
pub fn to_stereo(raw: &[f32], channels: usize) -> Vec<f32> {
    match channels {
        0 => Vec::new(),
        1 => raw.iter().flat_map(|&s| [s, s]).collect(),
        _ => raw
            .chunks_exact(channels)
            .flat_map(|frame| [frame[0], frame[1]])
            .collect(),
    }
}

/// The first `Take NNN.wav` in `folder` that does not exist yet.
pub fn next_take_path(folder: &Path) -> PathBuf {
    (1..)
        .map(|n| folder.join(format!("Take {n:03}.wav")))
        .find(|path| !path.exists())
        .unwrap_or_else(|| folder.join("Take.wav"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_input_goes_to_both_sides_and_extra_channels_are_dropped() {
        assert_eq!(to_stereo(&[0.1, 0.2], 1), vec![0.1, 0.1, 0.2, 0.2]);
        assert_eq!(
            to_stereo(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 3),
            vec![1.0, 2.0, 4.0, 5.0]
        );
        assert!(to_stereo(&[1.0], 0).is_empty());
    }

    /// Needs a microphone: `cargo test -p fader-app -- --ignored mic`.
    /// Records one second into memory; nothing is saved.
    #[test]
    #[ignore = "needs an audio input device"]
    fn the_default_mic_delivers_audio() {
        let mut recorder = Recorder::start().expect("an input device");
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(recorder.poll());
        }
        println!(
            "{}: {:.2} s, level {:.4}",
            recorder.device,
            recorder.seconds(),
            recorder.level()
        );
        assert!(
            recorder.seconds() > 0.5,
            "only {} s arrived",
            recorder.seconds()
        );
    }

    #[test]
    fn takes_are_numbered_after_the_ones_already_there() {
        let dir = std::env::temp_dir().join(format!("fader-takes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        assert_eq!(next_take_path(&dir), dir.join("Take 001.wav"));
        std::fs::write(dir.join("Take 001.wav"), b"").expect("write");
        assert_eq!(next_take_path(&dir), dir.join("Take 002.wav"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
