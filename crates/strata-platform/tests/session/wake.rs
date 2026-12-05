// SPDX-License-Identifier: MIT

use std::time::Duration;

use crate::support::{Display, Proc, Session, example};

fn count_runs(app: &Proc, during: Duration) -> usize {
    let from = app.line_count();
    std::thread::sleep(during);
    app.lines()[from..]
        .iter()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["late_ms"].is_f64())
        .count()
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn an_update_reaches_runes_loop_while_the_window_is_covered() {
    let (shown_d, cov_d) = (Duration::from_secs(2), Duration::from_secs(3));
    for mode in ["waker", "timer", "update"] {
        let s = Session::start();
        let mut cmd = s.command(example("wake-probe"), Display::Wayland);
        cmd.args([mode, "16"]);
        let app = s.spawn("wake-probe", cmd);
        s.wait_window(app.pid());
        app.wait_json("ran", |v| v["ev"] == "ran");
        assert!(count_runs(&app, shown_d) >= 62, "{mode} shown");
        let cover = s.peer(Display::Wayland);
        cover.map("cover");
        let cw = s.wait_window(cover.pid());
        s.sway_command(&format!("[con_id={}] fullscreen enable", cw.id));
        s.wait_window_where("cover", |w| w.id == cw.id && w.focused);
        std::thread::sleep(Duration::from_millis(300));
        let covered = count_runs(&app, cov_d);
        if mode == "update" {
            assert!(covered >= 93, "{mode} covered: {covered}");
        }
    }
}
