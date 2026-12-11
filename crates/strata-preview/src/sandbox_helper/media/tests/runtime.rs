// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use super::{Decoder, Header, MediaPreviewSize, Packet};

const TEST_NAME: &str = "sandbox_helper::media::tests::runtime::media_runtime_overrides_decode_without_prlimit_or_nice_on_path";
const HELPER_REQUEST: &str = "STRATA_TEST_MEDIA_RUNTIME_REQUEST";

fn program(name: &str) -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .expect(name)
        .canonicalize()
        .expect("canon")
}

fn quoted(p: &Path) -> String {
    format!("'{}'", p.to_string_lossy().replace('\'', "'\\''"))
}

fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!{}\n{body}\n", program("sh").display())).expect("script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

#[test]
fn media_runtime_overrides_decode_without_prlimit_or_nice_on_path() {
    if let Ok(req) = std::env::var(HELPER_REQUEST) {
        let args: Vec<String> = serde_json::from_str(&req).expect("req");
        crate::sandbox_helper::run(&args).expect("helper");
        return;
    }

    let dir = tempfile::tempdir().expect("dir");
    let root = dir.path();
    let media = root.join("clip.mp4");
    super::ff(
        "-f lavfi -i testsrc2=size=64x48:rate=30:duration=6 -f lavfi -i sine=frequency=440:duration=6 -f lavfi -i color=c=blue:size=64x48 -map 0:v -map 1:a -map 2:v -c:v:0 libx264 -threads:v:0 1 -c:a aac -c:v:1 png -frames:v:1 1 -disposition:v:1 attached_pic",
        &media,
    );

    let bin = root.join("bin");
    fs::create_dir(&bin).expect("bin");
    let (lim, prio, limiter, out) = (
        root.join("l"),
        root.join("p"),
        root.join("prlimit"),
        root.join("o"),
    );
    script(
        &limiter,
        &format!(
            "printf '%s\\n' \"$*\" >> {}\nexec {} \"$@\"",
            quoted(&lim),
            quoted(&program("prlimit"))
        ),
    );
    script(
        &bin.join("ffmpeg"),
        &format!(
            "IFS= read -r p < /proc/self/stat\nprintf '%s\\n' \"$p\" >> {}\nexec {} \"$@\"",
            quoted(&prio),
            quoted(&program("ffmpeg"))
        ),
    );
    symlink(program("ffprobe"), bin.join("ffprobe")).expect("ffprobe");

    let base_nice = rustix::process::getpriority_process(None).expect("nice");
    for (op, val, magic, bg) in [
        ("preview-media", "64x48", b"STRRAW01", false),
        ("audio-peaks", "0", b"STRPEAK1", true),
        ("audio-cover", "64", b"\x89PNG\r\n\x1a\n", false),
    ] {
        fs::write(&lim, []).expect("w");
        fs::write(&prio, []).expect("w");
        let args = [
            op,
            media.to_str().expect("in"),
            out.to_str().expect("out"),
            val,
            "software",
        ];
        let st = Command::new(std::env::current_exe().expect("exe"))
            .args(["--exact", TEST_NAME, "--nocapture"])
            .env(HELPER_REQUEST, serde_json::to_string(&args).expect("json"))
            .env("PATH", &bin)
            .env("STRATA_SANDBOX_PRLIMIT", &limiter)
            .stdout(Stdio::null())
            .status()
            .expect("spawn");
        assert!(st.success(), "{op}: {st}");
        let bytes = fs::read(&out).expect("out");
        assert!(bytes.starts_with(magic) && bytes.len() > 40, "{op}");
        let ls = fs::read_to_string(&lim).expect("lim");
        assert!(
            !ls.is_empty()
                && ls.lines().all(|l| l.contains("--core=0")
                    && l.contains("--fsize=536870912")
                    && l.contains("--as=2147483648"))
        );
        let exp = if bg {
            (base_nice + 10).min(19)
        } else {
            base_nice
        };
        let ps = fs::read_to_string(&prio).expect("prio");
        assert!(!ps.is_empty());
        for line in ps.lines() {
            let n: i32 = line
                .rsplit_once(") ")
                .expect("s")
                .1
                .split_whitespace()
                .nth(16)
                .expect("n")
                .parse()
                .expect("i32");
            assert_eq!(n, exp);
        }
    }
}

#[test]
fn known_audio_duration_decodes_a_seek_without_ffprobe() {
    let dir = tempfile::tempdir().expect("dir");
    let root = dir.path();
    let (flac, out, bin) = (root.join("t.flac"), root.join("o"), root.join("bin"));
    super::ff("-f lavfi -i sine=frequency=440:duration=2", &flac);
    fs::create_dir(&bin).expect("bin");
    symlink(program("ffmpeg"), bin.join("ffmpeg")).expect("ffmpeg");
    script(&bin.join("ffprobe"), "exit 1");
    let helper = |known: Option<&str>| {
        let (input, output) = (flac.to_str().expect("in"), out.to_str().expect("out"));
        let mut args = vec!["preview-audio", input, output, "520x800", "software", "30"];
        args.extend(known);
        Command::new(std::env::current_exe().expect("exe"))
            .args(["--exact", TEST_NAME, "--nocapture"])
            .env(HELPER_REQUEST, serde_json::to_string(&args).expect("json"))
            .env("PATH", &bin)
            .env("STRATA_SANDBOX_PRLIMIT", program("prlimit"))
            .stdout(Stdio::null())
            .status()
            .expect("spawn")
            .success()
    };
    assert!(
        !helper(None),
        "without a known duration the failing probe must fail the seek"
    );
    assert!(helper(Some("2000000")));
    let bytes = fs::read(&out).expect("out");
    let mut r = bytes.as_slice();
    let h = Header::read(&mut r, MediaPreviewSize::new(520, 800), 30).expect("hdr");
    assert!(h.audio && h.width == 0 && h.duration_us == 2_000_000);
    assert!(matches!(
        Decoder::new(h).read(&mut r).expect("frame"),
        Packet::Frame(f) if f.tick == 30 && f.samples.iter().any(|&s| s != 0)
    ));
}
