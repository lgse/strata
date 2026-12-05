// SPDX-License-Identifier: MIT

use super::*;

fn sine(freq: f32, amp: f32) -> Vec<f32> {
    (0..FFT_SIZE)
        .map(|i| amp * (2.0 * PI * freq * i as f32 / SAMPLE_RATE).sin())
        .collect()
}

fn levels_for(samples: &[f32], bars: usize) -> Vec<f32> {
    let mut analyzer = Analyzer::new();
    let mut levels = vec![0.0; bars];
    band_levels(analyzer.power_spectrum(samples), &mut levels);
    levels
}

fn loudest(levels: &[f32]) -> usize {
    levels
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap()
        .0
}

#[test]
fn spectrum_maps_silence_frequencies_and_amplitude() {
    assert!(
        levels_for(&vec![0.0; FFT_SIZE], 48)
            .iter()
            .all(|&l| l == 0.0)
    );

    for freq in [60.0, 440.0, 1_000.0, 8_000.0] {
        let levels = levels_for(&sine(freq, 0.5), 48);
        let expected =
            ((freq / MIN_FREQUENCY).ln() / (MAX_FREQUENCY / MIN_FREQUENCY).ln() * 48.0) as usize;
        let peak = loudest(&levels);
        let distant = if expected > 24 { 0 } else { 47 };
        assert!(
            peak.abs_diff(expected) <= 1 && levels[peak] > 0.8 && levels[distant] < 0.2,
            "{freq} Hz"
        );
    }

    let loud = levels_for(&sine(1_000.0, 0.5), 32);
    let quiet = levels_for(&sine(1_000.0, 0.02), 32);
    let bar = loudest(&loud);
    assert!(quiet[bar] > 0.0 && quiet[bar] < loud[bar] - 0.3);
}
