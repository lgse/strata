// SPDX-License-Identifier: MIT

use super::*;

fn pcm(values: impl IntoIterator<Item = i16>) -> Vec<u8> {
    values
        .into_iter()
        .flat_map(|v| {
            let b = v.to_le_bytes();
            [b[0], b[1], b[0], b[1]]
        })
        .collect()
}

#[test]
fn pcm_history_windows_trims_and_clears() {
    let mut history = PcmHistory::default();
    history.push(&pcm((0..8).map(|v| v * 4096)));
    let mut win = [1.0; 4];

    assert!(history.window_ending_at(6, &mut win) && win == [0.25, 0.375, 0.5, 0.625]);
    assert!(history.window_ending_at(2, &mut win) && win == [0.0, 0.0, 0.0, 0.125]);
    assert!(history.window_ending_at(100, &mut win) && win[3] == 0.875);

    let mut trimmed = PcmHistory::default();
    trimmed.push(&pcm(std::iter::repeat_n(1, 5 * HISTORY_SAMPLES)));
    let n = HISTORY_SAMPLES as u64;
    trimmed.trim_behind(n / 2);
    assert!(trimmed.window_ending_at(n / 2, &mut win) && trimmed.window_ending_at(5, &mut win));

    trimmed.trim_behind(3 * n);
    assert!(
        !trimmed.window_ending_at(5, &mut win) && !trimmed.window_ending_at(2 * n - 1, &mut win)
    );
    assert!(
        trimmed.window_ending_at(2 * n + 4, &mut win) && trimmed.window_ending_at(5 * n, &mut win)
    );

    trimmed.clear();
    assert!(!trimmed.window_ending_at(1, &mut win));
}
