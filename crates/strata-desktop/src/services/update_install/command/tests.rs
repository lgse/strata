// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn verifier_command_enforces_timeout_output_cap_and_cancellation() {
    assert!(
        matches!(run(Command::new("sh").args(["-c", "exec sleep 60"]), &InstallCancel::new(), Duration::from_millis(50)), Err(InstallStop::Failed(m)) if m.contains("timed out"))
    );
    assert!(
        matches!(run(Command::new("sh").args(["-c", "exec yes"]), &InstallCancel::new(), Duration::from_secs(2)), Err(InstallStop::Failed(m)) if m.contains("too much output"))
    );
    let cancel = InstallCancel::new();
    let c2 = cancel.clone();
    let worker = std::thread::spawn(move || {
        run(
            Command::new("sh").args(["-c", "exec sleep 60"]),
            &c2,
            Duration::from_secs(2),
        )
    });
    std::thread::sleep(Duration::from_millis(50));
    cancel.cancel();
    assert!(matches!(
        worker.join().expect("ok"),
        Err(InstallStop::Cancelled)
    ));
}
