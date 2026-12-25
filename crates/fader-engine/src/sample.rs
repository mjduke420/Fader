//! Decoding audio files into memory, and writing WAV files.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Longest sample kept in memory: ten minutes at 48 kHz.
const MAX_FRAMES: usize = 48_000 * 600;
/// Largest audio file that will be read into memory.
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

/// A fully decoded sample: interleaved stereo.
#[derive(Debug)]
pub struct Sample {
    pub data: Vec<f32>,
    pub rate: u32,
    /// How many times as long as the recording it is: 1 unless stretched.
    pub stretch: f64,
}

impl Sample {
    pub fn frames(&self) -> usize {
        self.data.len() / 2
    }

    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.rate.max(1))
    }

    /// Decodes a WAV, FLAC, OGG or MP3 file. Mono is duplicated to both
    /// channels; extra channels are dropped.
    pub fn load(path: &Path) -> Result<Sample, String> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // A decoder bug on a malformed file must not take the whole app down.
        std::panic::catch_unwind(|| decode(path))
            .unwrap_or_else(|_| Err("the file is damaged".to_string()))
            .map_err(|e| format!("could not load {name}: {e}"))
    }
}

/// WAV format tags for Ogg Vorbis audio inside a WAV file (modes 1 to 3 and
/// their "+" variants), which some tools write to save space.
const VORBIS_WAV_TAGS: [u16; 6] = [0x674F, 0x6750, 0x6751, 0x676F, 0x6770, 0x6771];

/// If `bytes` is a WAV file whose audio is an Ogg Vorbis stream, returns that
/// stream (the contents of the `data` chunk).
fn vorbis_in_wav(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut is_vorbis = false;
    let mut pos = 12;
    while let Some(header) = bytes.get(pos..pos + 8) {
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let body_end = (pos + 8).saturating_add(size).min(bytes.len());
        let body = &bytes[pos + 8..body_end];
        match &header[..4] {
            b"fmt " if body.len() >= 2 => {
                is_vorbis = VORBIS_WAV_TAGS.contains(&u16::from_le_bytes([body[0], body[1]]));
                if !is_vorbis {
                    return None;
                }
            }
            b"data" => return (is_vorbis && body.starts_with(b"OggS")).then_some(body),
            _ => {}
        }
        // Chunks are padded to an even length.
        pos = body_end.saturating_add(size & 1);
    }
    None
}

fn decode(path: &Path) -> Result<Sample, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_FILE_BYTES {
        return Err("file is too large".to_string());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut hint = Hint::new();
    let source = match vorbis_in_wav(&bytes) {
        Some(ogg) => {
            hint.with_extension("ogg");
            ogg.to_vec()
        }
        None => {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                hint.with_extension(ext);
            }
            bytes
        }
    };
    let stream = MediaSourceStream::new(Box::new(std::io::Cursor::new(source)), Default::default());
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("unsupported format ({e})"))?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or("no audio track")?;
    let track_id = track.id;
    let mut rate = track.codec_params.sample_rate.unwrap_or(44_100);
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("unsupported codec ({e})"))?;

    let mut data: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            // Symphonia reports end of stream as an I/O error.
            Err(SymphoniaError::IoError(_)) | Err(SymphoniaError::ResetRequired) => break,
            // A damaged tail still leaves a usable sample: keep what decoded.
            Err(_) if !data.is_empty() => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        };
        let spec = *decoded.spec();
        rate = spec.rate;
        let channels = spec.channels.count().max(1);
        let mut buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buffer.copy_interleaved_ref(decoded);
        for frame in buffer.samples().chunks_exact(channels) {
            let left = finite(frame[0]);
            data.push(left);
            data.push(if channels > 1 { finite(frame[1]) } else { left });
        }
        if data.len() / 2 > MAX_FRAMES {
            return Err("file is longer than ten minutes".to_string());
        }
    }
    if data.is_empty() {
        return Err("file contains no audio".to_string());
    }
    if rate == 0 {
        return Err("file has no sample rate".to_string());
    }
    Ok(Sample {
        data,
        rate,
        stretch: 1.0,
    })
}

fn finite(sample: f32) -> f32 {
    if sample.is_finite() {
        sample
    } else {
        0.0
    }
}

/// Bit depth of exported FLAC files.
const FLAC_BITS: usize = 24;
/// Where a FLAC file's stream header holds its smallest and largest block
/// sizes: straight after the "fLaC" marker and the first block header.
const FLAC_MIN_BLOCK: usize = 8;
const FLAC_MAX_BLOCK: std::ops::Range<usize> = 10..12;

/// Writes interleaved stereo samples as a 24-bit FLAC file.
pub fn write_flac(path: &Path, samples: &[f32], rate: u32) -> Result<(), String> {
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;

    let full_scale = ((1i32 << (FLAC_BITS - 1)) - 1) as f32;
    let pcm: Vec<i32> = samples
        .iter()
        .map(|s| (finite(*s).clamp(-1.0, 1.0) * full_scale).round() as i32)
        .collect();
    let config = flacenc::config::Encoder::default()
        .into_verified()
        .map_err(|(_, e)| format!("could not set up the FLAC encoder: {e:?}"))?;
    let source = flacenc::source::MemSource::from_samples(&pcm, 2, FLAC_BITS, rate as usize);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size)
        .map_err(|e| format!("could not encode FLAC: {e:?}"))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream
        .write(&mut sink)
        .map_err(|e| format!("could not encode FLAC: {e:?}"))?;
    let mut bytes = sink.as_slice().to_vec();
    // The encoder counts the short final block in the header's smallest
    // block size. FLAC excludes it, and decoders (Fader's own included) take
    // unequal sizes to mean a variable-block file and reject the frames.
    if bytes.len() > FLAC_MAX_BLOCK.end {
        bytes.copy_within(FLAC_MAX_BLOCK, FLAC_MIN_BLOCK);
    }
    std::fs::write(path, bytes).map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// Writes interleaved stereo samples as a 16-bit PCM WAV file.
pub fn write_wav(path: &Path, samples: &[f32], rate: u32) -> Result<(), String> {
    let data_len =
        u32::try_from(samples.len() * 2).map_err(|_| "audio is too long for a WAV file")?;
    let file =
        File::create(path).map_err(|e| format!("could not create {}: {e}", path.display()))?;
    let mut out = BufWriter::new(file);
    let mut header = Vec::with_capacity(44);
    header.extend_from_slice(b"RIFF");
    let riff_len = data_len
        .checked_add(36)
        .ok_or("audio is too long for a WAV file")?;
    header.extend_from_slice(&riff_len.to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes()); // PCM
    header.extend_from_slice(&2u16.to_le_bytes()); // stereo
    header.extend_from_slice(&rate.to_le_bytes());
    header.extend_from_slice(&(rate * 4).to_le_bytes()); // bytes per second
    header.extend_from_slice(&4u16.to_le_bytes()); // bytes per frame
    header.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    header.extend_from_slice(b"data");
    header.extend_from_slice(&data_len.to_le_bytes());
    let write = |out: &mut BufWriter<File>| -> std::io::Result<()> {
        out.write_all(&header)?;
        for s in samples {
            let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
            out.write_all(&v.to_le_bytes())?;
        }
        out.flush()
    };
    write(&mut out).map_err(|e| format!("could not write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_round_trip_keeps_length_rate_and_shape() {
        let path = std::env::temp_dir().join(format!("fader-wav-{}.wav", std::process::id()));
        let samples: Vec<f32> = (0..2000)
            .map(|i| ((i / 2) as f32 * 0.05).sin() * 0.5)
            .collect();
        write_wav(&path, &samples, 48_000).unwrap();
        let loaded = Sample::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.rate, 48_000);
        assert_eq!(loaded.frames(), 1000);
        let worst = samples
            .iter()
            .zip(&loaded.data)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(worst < 0.001, "worst error {worst}");
    }

    fn wav_with(tag: u16, data: &[u8]) -> Vec<u8> {
        let mut fmt = tag.to_le_bytes().to_vec();
        fmt.extend_from_slice(&[0u8; 15]); // odd length, to exercise chunk padding
        let mut bytes = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        bytes.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&fmt);
        bytes.push(0);
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(data);
        bytes
    }

    #[test]
    fn vorbis_stream_is_found_inside_a_wav_container() {
        assert_eq!(
            vorbis_in_wav(&wav_with(0x674F, b"OggS-stream")),
            Some(&b"OggS-stream"[..])
        );
        assert_eq!(
            vorbis_in_wav(&wav_with(0x6750, b"OggS")),
            Some(&b"OggS"[..])
        );
    }

    #[test]
    fn plain_and_malformed_wavs_are_not_treated_as_vorbis() {
        assert_eq!(vorbis_in_wav(&wav_with(1, b"OggS-stream")), None);
        assert_eq!(vorbis_in_wav(&wav_with(0x674F, b"not ogg")), None);
        assert_eq!(vorbis_in_wav(b"RIFF"), None);
        assert_eq!(vorbis_in_wav(b"OggS and then some more"), None);
        let mut truncated = wav_with(0x674F, b"OggS-stream");
        truncated.truncate(20);
        assert_eq!(vorbis_in_wav(&truncated), None);
    }

    /// Decodes every sample in a real library and reports what fails:
    /// `FADER_LIBRARY=<folder> cargo test -p fader-engine -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a sample library on disk"]
    fn whole_library_decodes() {
        let root = std::env::var("FADER_LIBRARY").expect("set FADER_LIBRARY to a sample folder");
        let files = fader_core::library::search(&[root.into()], ".", usize::MAX);
        let failures: Vec<String> = files.iter().filter_map(|f| Sample::load(f).err()).collect();
        println!("{} files, {} failed", files.len(), failures.len());
        failures.iter().take(20).for_each(|f| println!("  {f}"));
        assert!(!files.is_empty());
        // A handful of very short factory files do not decode; allow under 1%.
        assert!(
            failures.len() * 100 <= files.len(),
            "{} of {} failed",
            failures.len(),
            files.len()
        );
    }

    #[test]
    fn wav_with_a_zero_sample_rate_is_an_error_not_a_crash() {
        let path = std::env::temp_dir().join(format!("fader-rate0-{}.wav", std::process::id()));
        write_wav(&path, &[0.25; 64], 0).unwrap();
        let result = Sample::load(&path);
        std::fs::remove_file(&path).ok();
        assert!(result.is_err());
    }

    #[test]
    fn load_reports_missing_and_invalid_files() {
        assert!(Sample::load(Path::new("/no/such/file.wav")).is_err());
        let path = std::env::temp_dir().join(format!("fader-bad-{}.wav", std::process::id()));
        std::fs::write(&path, b"this is not audio").unwrap();
        let result = Sample::load(&path);
        let _ = std::fs::remove_file(&path);
        assert!(result.unwrap_err().contains("could not load"));
    }

    #[test]
    fn flac_round_trip_keeps_length_rate_and_shape() {
        let path = std::env::temp_dir().join(format!("fader-flac-{}.flac", std::process::id()));
        // A sine with some noise, long enough to span many FLAC blocks.
        let mut seed = 1u32;
        let samples: Vec<f32> = (0..200_000)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((i / 2) as f32 * 0.05).sin() * 0.5 + (seed >> 16) as f32 / 65_536.0 * 0.02
            })
            .collect();
        write_flac(&path, &samples, 44_100).unwrap();
        let loaded = Sample::load(&path);
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        std::fs::remove_file(&path).ok();
        let loaded = loaded.unwrap();
        assert_eq!(loaded.rate, 44_100);
        assert_eq!(loaded.data.len(), samples.len());
        for (a, b) in loaded.data.iter().zip(&samples) {
            assert!((a - b).abs() < 1e-4);
        }
        assert!(
            size < samples.len() as u64 * 3,
            "FLAC should be smaller than raw 24-bit"
        );
    }
}
