// SPDX-License-Identifier: MIT

use std::{ffi::OsStr, process::Command};

use gio::prelude::*;

use super::{ORIGINAL_GDK_DEBUG, restore_command_from, restore_launch_context_from};

const RESTARTED_DEBUG: &str = "misc:no-portals";

#[test]
fn restores_original_gdk_debug_for_commands_and_launch_contexts()
-> Result<(), Box<dyn std::error::Error>> {
    for (original, cmd_expected, ctx_expected) in [
        (Some("misc"), "misc|unset", Some("GDK_DEBUG=misc")),
        (Some(""), "unset|unset", None),
        (
            None,
            "misc:no-portals|unset",
            Some("GDK_DEBUG=misc:no-portals"),
        ),
    ] {
        let mut command = Command::new("sh");
        command
            .args([
                "-c",
                "printf '%s|%s' \"${GDK_DEBUG-unset}\" \"${STRATA_ORIGINAL_GDK_DEBUG-unset}\"",
            ])
            .env("GDK_DEBUG", RESTARTED_DEBUG);
        if let Some(val) = original {
            command.env(ORIGINAL_GDK_DEBUG, val);
        }
        restore_command_from(&mut command, original.map(OsStr::new));
        assert_eq!(
            String::from_utf8(command.output()?.stdout)?,
            cmd_expected,
            "{original:?}"
        );

        let ctx = gio::AppLaunchContext::new();
        ctx.setenv("GDK_DEBUG", RESTARTED_DEBUG);
        if let Some(val) = original {
            ctx.setenv(ORIGINAL_GDK_DEBUG, val);
        }
        restore_launch_context_from(&ctx, original.map(OsStr::new));
        let env = ctx.environment();
        let debug = env
            .iter()
            .find(|e| e.as_encoded_bytes().starts_with(b"GDK_DEBUG="));
        assert_eq!(
            debug.map(|e| e.to_str()),
            ctx_expected.map(Some),
            "{original:?}"
        );
        assert!(!env.iter().any(|e| {
            e.as_encoded_bytes()
                .starts_with(ORIGINAL_GDK_DEBUG.as_bytes())
        }));
    }
    Ok(())
}
