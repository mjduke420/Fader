//! The audio inputs to choose from, and opening one that is not the
//! system's default.
//!
//! On Linux the audio library only sees raw sound cards, which the sound
//! server (PipeWire) keeps to itself while it uses them. So there the list
//! comes from PipeWire, and a chosen input is opened through it by name.

use serde::{Deserialize, Serialize};

/// An input picked by the user, by the name the system knows it by.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputChoice {
    pub id: String,
    pub name: String,
}

/// Every input that can be picked. Empty when they cannot be listed, which
/// leaves the system's default.
#[cfg(target_os = "linux")]
pub fn list() -> Vec<InputChoice> {
    std::process::Command::new("pw-dump")
        .output()
        .ok()
        .and_then(|out| serde_json::from_slice(&out.stdout).ok())
        .map(|dump| sources(&dump))
        .unwrap_or_default()
}

#[cfg(not(target_os = "linux"))]
pub fn list() -> Vec<InputChoice> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let Ok(devices) = cpal::default_host().input_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|d| d.name().ok())
        .map(|name| InputChoice {
            id: name.clone(),
            name,
        })
        .collect()
}

/// The guitar amp among the inputs, if one is plugged in, preferring the
/// amp's finished sound to the dry guitar ("DI") some send beside it.
pub fn find_amp(inputs: &[InputChoice]) -> Option<&InputChoice> {
    const AMPS: [&str; 2] = ["katana", "guitar"];
    let is_amp = |input: &&InputChoice| {
        let name = input.name.to_lowercase();
        AMPS.iter().any(|amp| name.contains(amp))
    };
    let is_dry = |input: &InputChoice| input.name.split_whitespace().any(|word| word == "DI");
    inputs.iter().filter(is_amp).min_by_key(|i| is_dry(i))
}

/// The inputs in PipeWire's description of itself.
#[cfg(target_os = "linux")]
fn sources(dump: &serde_json::Value) -> Vec<InputChoice> {
    let text = |props: &serde_json::Value, key: &str| {
        props.get(key).and_then(|v| v.as_str()).map(str::to_owned)
    };
    dump.as_array()
        .into_iter()
        .flatten()
        .filter_map(|object| object.pointer("/info/props"))
        // Not "Audio/Duplex": the sound server does not record from those.
        // Nor "Internal": the raw side of a device it splits into parts.
        .filter(|props| {
            text(props, "media.class").is_some_and(|class| {
                class.starts_with("Audio/Source") && !class.ends_with("/Internal")
            })
        })
        .filter_map(|props| {
            let id = text(props, "node.name")?;
            let name = text(props, "node.description").unwrap_or_else(|| id.clone());
            Some(InputChoice { id, name })
        })
        .collect()
}

#[cfg(target_os = "linux")]
pub use linux::PipeInput;

#[cfg(target_os = "linux")]
mod linux {
    use alsa::pcm::{Access, Format, HwParams, PCM};
    use alsa::{Direction, ValueOr};
    use rtrb::Producer;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread::JoinHandle;

    /// How long the reader waits for sound before checking whether to stop.
    const WAIT_MS: u32 = 50;
    /// Errors in a row before giving up on the input (it was unplugged).
    const MAX_ERRORS: u32 = 20;
    /// Waits in a row without a sample, not even silence, before the input
    /// counts as gone: a second and a half.
    const MAX_WAITS: u32 = 30;

    /// An input being read from PipeWire. Dropping it closes it.
    pub struct PipeInput {
        stop: Arc<AtomicBool>,
        /// Nothing comes in any more.
        dry: Arc<AtomicBool>,
        reader: Option<JoinHandle<()>>,
    }

    impl PipeInput {
        /// Opens the input PipeWire calls `node`, with a buffer of `frames`,
        /// and starts putting its samples in `producer`.
        pub fn open(
            node: &str,
            channels: u32,
            rate: u32,
            frames: u32,
            producer: Producer<f32>,
            overflowed: Arc<AtomicBool>,
        ) -> Result<PipeInput, String> {
            // The name goes inside quotes in the device's address.
            if node.contains(['"', '\\', '\0']) {
                return Err("the input has a name that cannot be used".into());
            }
            let fail = |e: alsa::Error| format!("could not open the audio input: {e}");
            let address = format!("pipewire:NODE=\"{node}\"");
            let pcm = PCM::new(&address, Direction::Capture, true).map_err(fail)?;
            let period = set_up(&pcm, channels, rate, frames).map_err(fail)?;
            let stop = Arc::new(AtomicBool::new(false));
            let stopped = Arc::clone(&stop);
            let dry = Arc::new(AtomicBool::new(false));
            let ran_dry = Arc::clone(&dry);
            let buffer = vec![0.0f32; period * channels as usize];
            let reader = std::thread::Builder::new()
                .name("fader-input".into())
                .spawn(move || {
                    read(
                        &pcm,
                        channels as usize,
                        buffer,
                        producer,
                        &stopped,
                        &overflowed,
                        &ran_dry,
                    )
                })
                .map_err(|e| format!("could not start reading the audio input: {e}"))?;
            Ok(PipeInput {
                stop,
                dry,
                reader: Some(reader),
            })
        }

        pub fn is_lost(&self) -> bool {
            self.dry.load(Ordering::Relaxed) || self.reader.as_ref().is_none_or(|r| r.is_finished())
        }
    }

    impl Drop for PipeInput {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
        }
    }

    /// Sets the format; returns how many frames arrive at a time.
    fn set_up(pcm: &PCM, channels: u32, rate: u32, frames: u32) -> Result<usize, alsa::Error> {
        let params = HwParams::any(pcm)?;
        params.set_access(Access::RWInterleaved)?;
        params.set_format(Format::float())?;
        params.set_channels(channels)?;
        params.set_rate(rate, ValueOr::Nearest)?;
        let frames = frames as alsa::pcm::Frames;
        let period = params.set_period_size_near(frames / 4, ValueOr::Nearest)?;
        params.set_buffer_size_near(frames)?;
        pcm.hw_params(&params)?;
        pcm.prepare()?;
        pcm.start()?;
        Ok(period.max(1) as usize)
    }

    fn read(
        pcm: &PCM,
        channels: usize,
        mut buffer: Vec<f32>,
        mut producer: Producer<f32>,
        stop: &AtomicBool,
        overflowed: &AtomicBool,
        dry: &AtomicBool,
    ) {
        let Ok(io) = pcm.io_f32() else {
            return;
        };
        let mut errors = 0;
        let mut waits = 0;
        while !stop.load(Ordering::Relaxed) && errors < MAX_ERRORS {
            let got = match pcm.wait(Some(WAIT_MS)) {
                Ok(false) => {
                    waits += 1;
                    dry.store(waits > MAX_WAITS, Ordering::Relaxed);
                    continue;
                }
                Ok(true) => io.readi(&mut buffer),
                Err(e) => Err(e),
            };
            match got {
                Ok(frames) => {
                    errors = 0;
                    waits = 0;
                    dry.store(false, Ordering::Relaxed);
                    for &sample in &buffer[..frames * channels] {
                        if producer.push(sample).is_err() {
                            overflowed.store(true, Ordering::Relaxed);
                            break;
                        }
                    }
                }
                Err(e) => {
                    errors += 1;
                    if pcm.try_recover(e, true).is_err() || pcm.start().is_err() {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                }
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn the_amps_finished_sound_is_picked_over_the_dry_one_and_never_a_mic() {
        let input = |name: &str| InputChoice {
            id: name.to_lowercase(),
            name: name.into(),
        };
        let mic = input("Elgato Wave 3 Mono");
        let dry = input("KATANA DI Capture");
        let amp = input("KATANA Processed Signal");
        let all = [mic.clone(), dry.clone(), amp.clone()];
        assert_eq!(find_amp(&all), Some(&amp));
        assert_eq!(find_amp(&[mic.clone(), dry.clone()]), Some(&dry));
        assert_eq!(find_amp(&[mic]), None);
    }

    #[test]
    fn only_inputs_are_listed_by_the_name_people_know() {
        let dump = serde_json::json!([
            {"type": "PipeWire:Interface:Core", "info": {}},
            {"info": {"props": {"media.class": "Audio/Sink", "node.name": "out"}}},
            {"info": {"props": {"media.class": "Audio/Source", "node.name": "usb-mic",
                "node.description": "Wave 3"}}},
            {"info": {"props": {"media.class": "Audio/Source/Internal", "node.name": "raw"}}},
            {"info": {"props": {"media.class": "Audio/Source/Virtual", "node.name": "clean"}}},
            {"info": {"props": {"media.class": "Stream/Input/Audio", "node.name": "firefox"}}}
        ]);
        let choice = |id: &str, name: &str| InputChoice {
            id: id.into(),
            name: name.into(),
        };
        assert_eq!(
            sources(&dump),
            vec![choice("usb-mic", "Wave 3"), choice("clean", "clean")]
        );
        assert!(sources(&serde_json::Value::Null).is_empty());
    }
}
