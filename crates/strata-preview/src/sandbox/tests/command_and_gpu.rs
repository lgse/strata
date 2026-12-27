// SPDX-License-Identifier: MIT

use std::{
    fs,
    path::{Path, PathBuf},
};

use super::{MEDIA_PREVIEW, PDF_PREVIEW, args_of, cmd, has_all, has_none, joined, run};
use crate::sandbox::{
    MediaPreviewBackend, ParseOperation, gpu_devices, polaris_gpu_available_at, runtime,
    sandbox_input_path,
};

const ISO: &str = "--unshare-all --die-with-parent --new-session --clearenv";
const LIM: &str = "--as=2147483648 --cpu=10";

fn has_win(args: &[String], w: [&str; 3]) -> bool {
    args.windows(3).any(|x| x == w)
}

fn sw(inp: &str, op: ParseOperation, val: i32) -> String {
    joined(inp, op, val, MediaPreviewBackend::Software, &[])
}

#[test]
fn sandbox_commands_enforce_bwrap_limits_alternatives_and_secret_isolation() {
    let c = cmd(
        "/a/p.jpg",
        ParseOperation::ThumbnailImage,
        256,
        MediaPreviewBackend::Software,
        &[],
    );
    assert_eq!(c.get_program(), Path::new("/usr/bin/bwrap"));
    let args = args_of(&c);
    let lim = |f: &str| {
        args.iter()
            .find_map(|a| a.strip_prefix(f))
            .expect(f)
            .parse::<u64>()
            .expect("u64")
    };
    assert!(lim("--fsize=") >= 50_000_000 * 4 && lim("--fsize=") < lim("--as="));
    has_all(&args.join(" "), &[ISO, "--info-fd 2"]);

    let rt = runtime::current();
    assert!(has_win(&args, ["--setenv", "PATH", &rt.path]));
    assert!(has_win(&args, ["--ro-bind", &rt.root, &rt.root]));
    assert!(has_win(&args, ["--", &rt.prlimit, "--as=2147483648"]));
    assert!(!args.iter().any(|a| a == "/etc/alternatives"));
    let glx = args
        .windows(3)
        .filter(|b| b[0] == "--ro-bind-try" && b[1].starts_with("/etc/alternatives/glx--"))
        .count();
    assert_eq!(glx, 18);

    has_all(
        &sw("/a/u.heic", ParseOperation::PreviewImage, 0),
        &[
            "--ro-bind-try /etc/alternatives/magick",
            "--ro-bind-try /etc/alternatives/convert",
        ],
    );
    let meta = args_of(&cmd(
        "/a/u.mkv",
        ParseOperation::MediaMetadata,
        0,
        MediaPreviewBackend::Software,
        &[],
    ));
    has_all(
        &meta.join(" "),
        &[
            ISO,
            LIM,
            "media-metadata /input.mkv /output/result.json 0 software",
            "libblas.so.3-x86_64-linux-gnu",
        ],
    );
    assert!(
        !meta
            .iter()
            .any(|a| matches!(a.as_str(), "/etc/alternatives" | "/home" | "/sys"))
    );

    let pdf = sw("/a/u.pdf", PDF_PREVIEW.clone(), 2);
    has_all(
        &pdf,
        &[
            "--fsize=536870912",
            "--setenv MALLOC_ARENA_MAX 1",
            "--size 536870912 --tmpfs /tmp",
            "preview-pdf /input.pdf /output/result.png 2:640x800 software",
        ],
    );
    has_none(&pdf, &["--nproc", "--share-net"]);

    let zip = ParseOperation::ArchiveList {
        format: crate::model::ArchiveFormat::Zip,
        password: Some(crate::services::SecretString::new("s3cret".into())),
    };
    has_none(&sw("/a/u.zip", zip, 0), &["s3cret", "--share-net"]);

    let pr = rt.prlimit.as_str();
    let media = args_of(&cmd(
        "/a/u.mkv",
        MEDIA_PREVIEW.clone(),
        0,
        MediaPreviewBackend::Automatic,
        &[],
    ));
    assert!(has_win(&media, ["--setenv", runtime::PRLIMIT_VARIABLE, pr]));
    assert!(!media.windows(2).any(|a| a == ["--", pr]));
    let mj = media.join(" ");
    has_none(
        &mj,
        &[
            "--as=",
            "--cpu=",
            "--fsize=",
            "MALLOC_ARENA_MAX",
            "--bind /tmp/private-output /output",
        ],
    );
    has_all(
        &mj,
        &[
            "--size 536870912 --tmpfs /tmp",
            "preview-media /input.mkv /dev/stdout",
        ],
    );
    for (i, e) in [
        ("/p/A.ARW", "/input.ARW"),
        ("/t/no", "/input"),
        ("/t/a.ar-w", "/input"),
        ("/t/a.abcdefghij", "/input"),
    ] {
        assert_eq!(sandbox_input_path(Path::new(i)), e);
    }
}

#[test]
fn gpu_discovery_polaris_policy_and_sandbox_isolation() {
    let tmp = tempfile::tempdir().expect("tmp");
    let m = tmp.path();
    let mk_node = |name: &str, pci: Option<(u16, u16)>| -> PathBuf {
        fs::create_dir_all(m.join("dev/dri")).expect("dri");
        let n = m.join("dev/dri").join(name);
        fs::write(&n, []).expect("w");
        if let Some((v, d)) = pci {
            let p = m.join("sys/class/drm").join(name).join("device");
            fs::create_dir_all(&p).expect("pci");
            fs::write(p.join("vendor"), format!("0x{v:04x}\n")).expect("v");
            fs::write(p.join("device"), format!("0x{d:04x}\n")).expect("d");
        }
        n
    };

    let r = vec![
        mk_node("renderD128", Some((0x1002, 0x67df))),
        mk_node("renderD129", Some((0x1002, 0x73bf))),
        mk_node("renderD130", None),
    ];
    for p in [
        "dev/dri/card0",
        "dev/nvidia0",
        "dev/nvidiactl",
        "dev/nvidia-uvm",
        "dev/other",
    ] {
        fs::write(m.join(p), []).expect("w");
    }
    let all: Vec<_> = r
        .iter()
        .cloned()
        .chain([m.join("dev/nvidia0"), m.join("dev/nvidiactl")])
        .collect();
    let (dev, drm) = (m.join("dev"), m.join("sys/class/drm"));
    assert_eq!(gpu_devices(&dev, MediaPreviewBackend::Automatic), all);
    assert_eq!(gpu_devices(&dev, MediaPreviewBackend::VaApi), r);
    assert_eq!(gpu_devices(&dev, MediaPreviewBackend::Vulkan), all);
    assert!(gpu_devices(&dev, MediaPreviewBackend::Software).is_empty());
    assert!(polaris_gpu_available_at(&dev, &drm));
    fs::remove_file(&r[0]).expect("rm");
    assert!(!polaris_gpu_available_at(&dev, &drm));

    let devs: Vec<PathBuf> = ["/dev/dri/renderD128", "/dev/nvidia0"]
        .map(PathBuf::from)
        .into();
    let accel = joined(
        "/a/u.mkv",
        MEDIA_PREVIEW.clone(),
        0,
        MediaPreviewBackend::Automatic,
        &devs,
    );
    has_all(
        &accel,
        &[
            "--dev-bind-try /dev/dri/renderD128 /dev/dri/renderD128",
            "--ro-bind /sys /sys",
            "--ro-bind-try /run/opengl-driver",
        ],
    );
    has_none(&accel, &["--cpu=10", "--bind /tmp/private-output /output"]);
    for (op, v, be) in [
        (MEDIA_PREVIEW.clone(), 0, MediaPreviewBackend::Software),
        (
            ParseOperation::ThumbnailVideo,
            128,
            MediaPreviewBackend::Automatic,
        ),
    ] {
        has_none(
            &joined("/a/u.mkv", op, v, be, &devs),
            &["--dev-bind-try", "/sys", "/run/opengl-driver"],
        );
    }
}

#[test]
fn flatpak_requests_expose_one_file_and_only_what_the_operation_needs() {
    let devices = [PathBuf::from("/dev/dri/renderD128")];
    let request = |operation, backend| {
        let request = run("/home/user/clip.mp4", operation, 0, backend, &devices)
            .flatpak()
            .expect("request");
        let arguments = request
            .arguments
            .iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(request.readable, [Path::new("/home/user/clip.mp4")]);
        (arguments, request)
    };

    let (arguments, thumbnail) = request(
        ParseOperation::ThumbnailImage,
        MediaPreviewBackend::Automatic,
    );
    has_all(
        &arguments,
        &[
            LIM,
            "--preview-helper thumbnail-image /home/user/clip.mp4 /tmp/private-output/",
        ],
    );
    assert_eq!(thumbnail.writable, [Path::new("/tmp/private-output")]);
    assert!(!thumbnail.capture_stdout && !thumbnail.share_gpu);

    for (backend, share_gpu) in [
        (MediaPreviewBackend::Automatic, true),
        (MediaPreviewBackend::Software, false),
    ] {
        let (arguments, media) = request(MEDIA_PREVIEW, backend);
        has_all(&arguments, &["/home/user/clip.mp4 /dev/stdout 640x800"]);
        // The media helper limits each decoder it starts.
        has_none(&arguments, &["--as=", "/tmp/private-output"]);
        assert!(media.writable.is_empty() && media.capture_stdout);
        assert_eq!(media.share_gpu, share_gpu);
    }
}
