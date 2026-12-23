//! Audio output through the system's default device (ALSA/PipeWire on
//! Linux, WASAPI on Windows).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use fader_engine::{Engine, EngineHandle, Shared};
use std::sync::Arc;

/// Frames rendered per engine call inside one device callback.
const SCRATCH_FRAMES: usize = 1024;
const FALLBACK_RATE: u32 = 48_000;
/// Frames of sound queued ahead, about 23 ms. Left to itself the audio
/// library queues 100 ms, too late to sing or play along with.
const BUFFER_FRAMES: u32 = 1024;
/// The queue the audio library uses when it does not take a size, in seconds.
const DEFAULT_BUFFER: f32 = 0.1;

/// A running output stream. Dropping it stops audio.
pub struct AudioOut {
    _stream: cpal::Stream,
    pub rate: u32,
    pub device: String,
    /// Seconds of sound queued ahead of the speakers.
    pub delay: f32,
}

/// Starts the engine on the default output device. If there is no usable
/// device the engine handle still works, there is just no sound; the error
/// says why.
pub fn start(shared: Arc<Shared>) -> (Result<AudioOut, String>, EngineHandle) {
    let opened = open_device();
    let rate = opened
        .as_ref()
        .map_or(FALLBACK_RATE, |(_, config)| config.sample_rate().0);
    let (engine, handle) = Engine::new(rate, shared);
    let out = opened.and_then(|(device, config)| run(device, config, engine));
    (out, handle)
}

fn open_device() -> Result<(cpal::Device, cpal::SupportedStreamConfig), String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no audio output device found")?;
    let config = device
        .default_output_config()
        .map_err(|e| format!("audio device has no usable format: {e}"))?;
    Ok((device, config))
}

fn run(
    device: cpal::Device,
    config: cpal::SupportedStreamConfig,
    engine: Engine,
) -> Result<AudioOut, String> {
    let name = device.name().unwrap_or_else(|_| "Audio output".to_string());
    let rate = config.sample_rate().0;
    let format = config.sample_format();
    let mut stream_config: cpal::StreamConfig = config.into();
    let mut delay = DEFAULT_BUFFER;
    if takes_buffer(&device, &stream_config, format, BUFFER_FRAMES) {
        stream_config.buffer_size = cpal::BufferSize::Fixed(BUFFER_FRAMES);
        delay = BUFFER_FRAMES as f32 / rate as f32;
    }
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, &stream_config, engine),
        SampleFormat::I16 => build::<i16>(&device, &stream_config, engine),
        SampleFormat::U16 => build::<u16>(&device, &stream_config, engine),
        other => Err(format!("unsupported audio sample format {other:?}")),
    }?;
    stream
        .play()
        .map_err(|e| format!("could not start audio: {e}"))?;
    Ok(AudioOut {
        _stream: stream,
        rate,
        device: name,
        delay,
    })
}

/// Whether the device opens with a buffer of `frames`. Tried with a silent
/// stream first, as the engine can only be handed over once.
fn takes_buffer(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    format: SampleFormat,
    frames: u32,
) -> bool {
    let config = cpal::StreamConfig {
        buffer_size: cpal::BufferSize::Fixed(frames),
        ..config.clone()
    };
    device
        .build_output_stream_raw(&config, format, |_, _| {}, |_| {}, None)
        .is_ok()
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut engine: Engine,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let mut scratch = vec![0.0f32; SCRATCH_FRAMES * 2];
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| fill(data, channels, &mut engine, &mut scratch),
            |error| eprintln!("audio stream error: {error}"),
            None,
        )
        .map_err(|e| format!("could not open the audio device: {e}"))
}

/// Renders stereo from the engine and spreads it over the device's channels.
fn fill<T>(data: &mut [T], channels: usize, engine: &mut Engine, scratch: &mut [f32])
where
    T: SizedSample + FromSample<f32>,
{
    let silence = T::from_sample(0.0f32);
    for chunk in data.chunks_mut(SCRATCH_FRAMES * channels.max(1)) {
        let frames = chunk.len() / channels.max(1);
        let stereo = &mut scratch[..frames * 2];
        engine.process(stereo);
        for (out, src) in chunk
            .chunks_mut(channels.max(1))
            .zip(stereo.chunks_exact(2))
        {
            match out {
                [mono] => *mono = T::from_sample((src[0] + src[1]) * 0.5),
                [left, right, rest @ ..] => {
                    *left = T::from_sample(src[0]);
                    *right = T::from_sample(src[1]);
                    rest.fill(silence);
                }
                [] => {}
            }
        }
    }
}
