// SPDX-License-Identifier: MIT

use super::wayland::{attach_failed, no_shared_conn};
#[cfg(feature = "x11")]
use super::x11::with_state;
use super::*;
use crate::transfer::{Error, Status, Unsupported};

#[test]
fn parent_parse_modal_state_and_attach_errors() {
    assert!(Parent::parse("") == Ok(Parent::None) && Parent::parse(" \t\n") == Ok(Parent::None));
    for (raw, want) in [
        ("x11:400003", 0x40_0003),
        ("x11:0X4a", 0x4a),
        ("  x11:FFFFFFFF  ", u32::MAX),
    ] {
        assert!(matches!(Parent::parse(raw), Ok(Parent::X11(x)) if x.get() == want));
    }
    let bad = [
        "x11:",
        "x11:0",
        "x11:0x0x1",
        "x11:-1",
        "x11:1g",
        "x11:123456789",
        "x11:٣",
    ];
    for s in bad {
        assert_eq!(Parent::parse(s), Err(ParseError::BadXid), "{s:?}");
    }
    for (raw, want) in [
        ("wayland:{6e1b…}:x y", "{6e1b…}:x y"),
        (" wayland:abc\n", "abc"),
    ] {
        assert!(matches!(Parent::parse(raw), Ok(Parent::Wayland(h)) if h.as_str() == want));
    }
    assert_eq!(Parent::parse("wayland:"), Err(ParseError::EmptyHandle));
    assert_eq!(Parent::parse("wayland:a\0b"), Err(ParseError::BadHandle));
    let ok = format!("wayland:{}", "a".repeat(MAX_WAYLAND_HANDLE));
    assert!(matches!(Parent::parse(&ok), Ok(Parent::Wayland(_))));
    let over = format!("wayland:{}", "a".repeat(MAX_WAYLAND_HANDLE + 1));
    assert_eq!(
        Parent::parse(&over),
        Err(ParseError::TooLong(MAX_WAYLAND_HANDLE + 1))
    );
    assert_eq!(Parent::parse("400003"), Err(ParseError::Unrecognised));
    let long = format!("{}é:1", "k".repeat(31));
    assert_eq!(
        Parent::parse("X11:1"),
        Err(ParseError::UnknownKind("X11".into()))
    );
    assert_eq!(
        Parent::parse(&long),
        Err(ParseError::UnknownKind("k".repeat(31)))
    );
    assert_eq!(Parent::parse("x11:0x00ABC").unwrap().to_string(), "x11:abc");
    assert_eq!(
        Parent::parse("wayland:abc").unwrap().to_string(),
        "wayland:abc"
    );

    #[cfg(feature = "x11")]
    {
        let (a, m, d) = (7, 8, 9);
        assert_eq!(with_state(&[a, m], d, true), Some(vec![a, m, d]));
        assert_eq!(with_state(&[a, d, m], d, false), Some(vec![a, m]));
        assert_eq!(
            (with_state(&[d], d, true), with_state(&[a], d, false)),
            (None, None)
        );
        assert_eq!(with_state(&[], d, true), Some(vec![d]));
    }

    let p = |r| Outcome::parentless(r, Fallback::Compositor);
    let no_disp = p(Reason::NoDisplay);
    assert_eq!(
        attach_failed(&Error::Unsupported(Unsupported::NoSharedDisplay)),
        no_disp
    );
    let st = Status {
        backend: "wayland",
        shared: false,
        own: true,
        data_control: Some("ext"),
        unsupported: Some(Unsupported::NoSharedDisplay),
        x11: false,
    };
    assert_eq!(no_shared_conn(&st), no_disp);
    assert_eq!(
        attach_failed(&Error::WindowClosed("gone".into())),
        p(Reason::WindowClosed)
    );
    let nl = Error::Unsupported(Unsupported::NotLinux("W".into()));
    assert_eq!(attach_failed(&nl), p(Reason::NotLinux("W".into())));
    let conn = attach_failed(&Error::Connection("broken".into()));
    assert!(
        matches!(conn, Outcome::Parentless { reason: Reason::Failed(e), .. } if e.contains("broken"))
    );
}
