// SPDX-License-Identifier: MIT

use super::*;

fn pcm(xs: impl IntoIterator<Item = f64>) -> Vec<u8> {
    xs.into_iter()
        .flat_map(|s| ((s * 32_767.0) as i16).to_le_bytes())
        .collect()
}

fn decode(mut s: &[u8]) -> io::Result<(u64, Vec<Option<u8>>)> {
    let dur = read_header(&mut s)?;
    let (mut runs, mut lvls) = (RunReader::default(), vec![None; BUCKETS as usize]);
    while let Some((st, run)) = runs.read(&mut s)? {
        for (i, v) in run.into_iter().enumerate() {
            lvls[st as usize + i] = Some(v);
        }
    }
    Ok((dur, lvls))
}

#[test]
fn streamed_levels_partial_decodes_and_malformed_streams() {
    let dur = 4_096_000;
    let total = dur * u64::from(SAMPLE_RATE) / 1_000_000;
    let mut s = Vec::new();
    write_header(&mut s, dur).expect("h");
    let mut acc = Accumulator::new(dur);
    let samples: Vec<f64> = (0..total)
        .map(|i| {
            if i >= total / 2 {
                0.5 * (i as f64 * 2.0 * std::f64::consts::PI * 440.0 / 8_000.0).sin()
            } else {
                0.0
            }
        })
        .collect();
    for c in samples.chunks(997) {
        acc.push(&pcm(c.iter().copied()), &mut s).expect("p");
    }
    acc.finish(&mut s).expect("f");
    let (d, lvls) = decode(&s).expect("d");
    assert!(d == dur && lvls.iter().all(Option::is_some));
    assert_eq!(rms(lvls[100].expect("q")), 0.0);
    assert!((rms(lvls[900].expect("l")) - 0.354).abs() < 0.02);

    let mut short = Vec::new();
    write_header(&mut short, 60_000_000).expect("h");
    let mut a = Accumulator::new(60_000_000);
    a.push(&pcm(std::iter::repeat_n(0.25, 8_000)), &mut short)
        .expect("p");
    a.finish(&mut short).expect("f");
    let (_, sl) = decode(&short).expect("s");
    assert!(sl[0].is_some() && sl[BUCKETS as usize - 1].is_none());

    let mut hdr = Vec::new();
    write_header(&mut hdr, 1_000_000).expect("h");
    let mut bad_magic = hdr.clone();
    bad_magic[0] = b'X';
    let mut zero = Vec::new();
    write_header(&mut zero, 0).expect("z");
    let (mut skip, mut ovf, mut trunc) = (hdr.clone(), hdr.clone(), hdr);
    write_run(&mut skip, 5, &[1, 2]).expect("s");
    write_run(&mut ovf, 0, &vec![1; MAX_RUN as usize + 1]).expect("o");
    write_run(&mut trunc, 0, &[1, 2, 3]).expect("t");
    trunc.pop();
    for bad in [bad_magic, zero, skip, ovf, trunc] {
        assert!(decode(&bad).is_err());
    }
}
