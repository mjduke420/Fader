//! Recording from the default audio input (a microphone or an interface)
//! into a WAV file in the sample library's Recordings folder.

#[cfg(target_os = "linux")]
use crate::inputs::PipeInput;
use crate::inputs::{self, InputChoice};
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
    _stream: InputStream,
    incoming: Consumer<f32>,
    overflowed: Arc<AtomicBool>,
    channels: usize,
    pub rate: u32,
    pub device: String,
    /// What has been recorded so far, as interleaved stereo.
    take: Vec<f32>,
    level: f32,
    /// Whether anything at all has been heard: a muted or stuck microphone
    /// gives exact silence, which a live one never does.
    heard: bool,
}

/// An open audio input, delivering interleaved samples.
pub struct Input {
    pub stream: InputStream,
    pub incoming: Consumer<f32>,
    pub overflowed: Arc<AtomicBool>,
    pub channels: usize,
    pub rate: u32,
    pub device: String,
}

/// What keeps an input running; dropping it closes the input.
pub enum InputStream {
    Default(#[allow(dead_code, reason = "held, never read")] cpal::Stream),
    #[cfg(target_os = "linux")]
    Chosen(#[allow(dead_code, reason = "held, never read")] PipeInput),
}

impl InputStream {
    /// True once a chosen input gives nothing any more. The system's
    /// default is moved to another input by the system itself.
    pub fn is_lost(&self) -> bool {
        match self {
            InputStream::Default(_) => false,
            #[cfg(target_os = "linux")]
            InputStream::Chosen(input) => input.is_lost(),
        }
    }
}

/// Opens and starts an audio input, the system's default unless `choice` is
/// another one that is plugged in, with a buffer of `buffer` frames if given.
pub fn open_input(choice: Option<&InputChoice>, buffer: Option<u32>) -> Result<Input, String> {
    let Some(choice) = choice else {
        return open_default(buffer);
    };
    if inputs::list().iter().any(|found| found.id == choice.id) {
        return open_chosen(choice, buffer);
    }
    let mut input = open_default(buffer)?;
    input.device = format!("the default input ({} is not plugged in)", choice.name);
    Ok(input)
}

/// Opens exactly this input, or says that it is not there.
pub fn open_exact(choice: &InputChoice, buffer: Option<u32>) -> Result<Input, String> {
    if !inputs::list().iter().any(|found| found.id == choice.id) {
        return Err(format!("{} is not plugged in", choice.name));
    }
    open_chosen(choice, buffer)
}

#[cfg(target_os = "linux")]
fn open_chosen(choice: &InputChoice, buffer: Option<u32>) -> Result<Input, String> {
    const RATE: u32 = 48_000;
    const CHANNELS: usize = 2;
    const DEFAULT_FRAMES: u32 = 4_800;
    let (producer, incoming) = RingBuffer::new(RATE as usize * CHANNELS * RING_SECONDS);
    let overflowed = Arc::new(AtomicBool::new(false));
    let stream = PipeInput::open(
        &choice.id,
        CHANNELS as u32,
        RATE,
        buffer.unwrap_or(DEFAULT_FRAMES),
        producer,
        Arc::clone(&overflowed),
    )?;
    Ok(Input {
        stream: InputStream::Chosen(stream),
        incoming,
        overflowed,
        channels: CHANNELS,
        rate: RATE,
        device: choice.name.clone(),
    })
}

#[cfg(not(target_os = "linux"))]
fn open_chosen(choice: &InputChoice, buffer: Option<u32>) -> Result<Input, String> {
    let device = cpal::default_host()
        .input_devices()
        .map_err(|e| format!("could not list the audio inputs: {e}"))?
        .find(|d| d.name().is_ok_and(|name| name == choice.id))
        .ok_or("the chosen audio input is not there")?;
    open_device(&device, buffer)
}

fn open_default(buffer: Option<u32>) -> Result<Input, String> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or("no microphone or audio input found")?;
    let mut input = open_device(&device, buffer)?;
    // Linux only calls it "default".
    if input.device == "default" {
        input.device = "the system's default input".into();
    }
    Ok(input)
}

fn open_device(device: &cpal::Device, buffer: Option<u32>) -> Result<Input, String> {
    let config = device
        .default_input_config()
        .map_err(|e| format!("the audio input has no usable format: {e}"))?;
    let device_name = device.name().unwrap_or_else(|_| "Audio input".into());
    let rate = config.sample_rate().0;
    let channels = usize::from(config.channels()).max(1);
    let (producer, incoming) = RingBuffer::new(rate as usize * channels * RING_SECONDS);
    let overflowed = Arc::new(AtomicBool::new(false));
    let format = config.sample_format();
    let mut stream_config: cpal::StreamConfig = config.into();
    if let Some(frames) = buffer {
        stream_config.buffer_size = cpal::BufferSize::Fixed(frames);
    }
    let flag = Arc::clone(&overflowed);
    let stream = match format {
        SampleFormat::F32 => build::<f32>(device, &stream_config, producer, flag),
        SampleFormat::I16 => build::<i16>(device, &stream_config, producer, flag),
        SampleFormat::U16 => build::<u16>(device, &stream_config, producer, flag),
        SampleFormat::I32 => build::<i32>(device, &stream_config, producer, flag),
        other => Err(format!("unsupported input sample format {other:?}")),
    }?;
    stream
        .play()
        .map_err(|e| format!("could not start recording: {e}"))?;
    Ok(Input {
        stream: InputStream::Default(stream),
        incoming,
        overflowed,
        channels,
        rate,
        device: device_name,
    })
}

impl Recorder {
    /// Starts recording from the chosen input, or the default one.
    pub fn start(choice: Option<&InputChoice>) -> Result<Recorder, String> {
        let input = open_input(choice, None)?;
        Ok(Recorder {
            _stream: input.stream,
            incoming: input.incoming,
            overflowed: input.overflowed,
            channels: input.channels,
            rate: input.rate,
            device: input.device,
            take: Vec::new(),
            level: 0.0,
            heard: false,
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
        self.heard |= peak > 0.0;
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

    /// True if not a single sound arrived, not even background noise.
    pub fn heard_nothing(&self) -> bool {
        !self.heard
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
        let path = next_free_path(folder, "Take");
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

/// The first `<name> NNN.wav` in `folder` that does not exist yet.
pub fn next_free_path(folder: &Path, name: &str) -> PathBuf {
    (1..)
        .map(|n| folder.join(format!("{name} {n:03}.wav")))
        .find(|path| !path.exists())
        .unwrap_or_else(|| folder.join(format!("{name}.wav")))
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
        let mut recorder = Recorder::start(None).expect("an input device");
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
        assert_eq!(next_free_path(&dir, "Take"), dir.join("Take 001.wav"));
        std::fs::write(dir.join("Take 001.wav"), b"").expect("write");
        assert_eq!(next_free_path(&dir, "Take"), dir.join("Take 002.wav"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
