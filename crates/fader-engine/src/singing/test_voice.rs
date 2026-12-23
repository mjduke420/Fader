//! A stand-in singer for tests: a bright buzz like that of the vocal cords
//! through the resonances of a vowel, at a normal singing level.

use super::filter::Filter;
use crate::voice::oscillator;
use fader_core::Wave;

const PEAK: f32 = 0.4;

#[derive(Clone, Copy, Debug)]
pub enum Vowel {
    Ah,
    Ee,
}

/// Sings a vowel for `seconds` with its pitch in Hz given over time.
pub fn sing(vowel: Vowel, seconds: f32, rate: f32, hz: impl Fn(f32) -> f32) -> Vec<f32> {
    let formants: [(f32, f32); 3] = match vowel {
        Vowel::Ah => [(730.0, 1.0), (1_090.0, 0.7), (2_440.0, 0.2)],
        Vowel::Ee => [(270.0, 1.0), (2_290.0, 0.7), (3_010.0, 0.5)],
    };
    let mut throat = formants.map(|(hz, gain)| (Filter::band_pass(hz, 6.0, rate), gain));
    let mut phase = 0.0f32;
    let mut audio: Vec<f32> = (0..(seconds * rate) as usize)
        .map(|i| {
            let step = hz(i as f32 / rate) / rate;
            phase = (phase + step).fract();
            let buzz = oscillator(Wave::Saw, phase, step, &mut 1);
            let shaped: f32 = throat
                .iter_mut()
                .map(|(filter, gain)| filter.run(buzz) * *gain)
                .sum();
            shaped + buzz * 0.03
        })
        .collect();
    let loudest = audio.iter().fold(1e-9f32, |m, s| m.max(s.abs()));
    audio.iter_mut().for_each(|s| *s *= PEAK / loudest);
    audio
}
