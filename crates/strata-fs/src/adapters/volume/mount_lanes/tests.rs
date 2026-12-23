// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    path::Path,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};

use futures_lite::future::{block_on, poll_once};

use super::{
    Class, LaneKey, Lanes, NOT_RESPONDING_AFTER, Progress, Responsiveness, STALLED_AFTER, Target,
    Unanswered,
};
use crate::{
    adapters::volume::{MountTable, mount_watch},
    test_support::{Gate, PrivateContext},
};

const MOUNTS: &str = "1 0 8:1 / / rw - ext4 /dev/root rw\n2 1 8:2 / /home rw - ext4 /dev/home rw\n42 1 0:90 / /mnt/nas rw - nfs4 nas:/export rw\n43 1 8:17 / /mnt/usb rw - vfat /dev/sdb1 rw\n";

/// Bench times are in units where 2.0 is `STALLED_AFTER`.
struct Bench {
    lanes: Lanes,
    mounts: MountTable,
    generation: u64,
    start: Instant,
}

impl Bench {
    fn new() -> Self {
        let mut b = Self {
            lanes: Lanes::default(),
            mounts: MountTable::parse(b""),
            generation: 0,
            start: Instant::now(),
        };
        b.follow(MOUNTS);
        b
    }
    fn follow(&mut self, mounts: &str) {
        self.mounts = MountTable::parse(mounts);
        self.generation += 1;
        self.lanes.follow(self.generation, &self.mounts);
    }
    fn at(&self, s: f64) -> Instant {
        self.start + STALLED_AFTER.mul_f64(s / 2.0)
    }
    fn target<'a>(&self, p: &'a str) -> Target<'a> {
        self.lanes.target(Path::new(p), &self.mounts)
    }
    fn ask(&mut self, p: &str, class: Class, s: f64) -> Result<u64, Unanswered> {
        let (now, target) = (self.at(s), self.target(p));
        let probe = self.lanes.verdict(&target, class, now, None)?;
        Ok(self.lanes.admit(probe.unwrap_or(target.key), now))
    }
    fn ask_remote(&mut self, auth: &str, s: f64) -> Result<u64, Unanswered> {
        let now = self.at(s);
        let target = Target {
            key: LaneKey::Remote(auth.into()),
            path: None,
            lexical: None,
        };
        let probe = self.lanes.verdict(&target, Class::Interactive, now, None)?;
        Ok(self.lanes.admit(probe.unwrap_or(target.key), now))
    }
    fn call(&mut self, p: &str, s: f64) -> u64 {
        self.ask(p, Class::Interactive, s).expect("ok")
    }
    fn answer(&mut self, t: u64, s: f64) {
        self.lanes.beat(t, self.at(s));
        self.lanes.finish(t, self.at(s));
    }
    fn fail(&mut self, t: u64, s: f64) {
        self.lanes.finish(t, self.at(s));
    }
    fn answers(&mut self, p: &str, s: f64) -> bool {
        self.ask(p, Class::Interactive, s)
            .map(|t| self.answer(t, s))
            .is_ok()
    }
    fn learn(&mut self, t: u64, p: &str, id: u64, s: f64) {
        self.lanes.learn(t, Path::new(p), id, self.at(s));
    }
    fn state(&self, p: &str, s: f64) -> Responsiveness {
        self.lanes.responsiveness(&self.target(p), self.at(s))
    }
    fn state_once_not_responding(&self, p: &str) -> Responsiveness {
        let at = self.start + NOT_RESPONDING_AFTER;
        self.lanes.responsiveness(&self.target(p), at)
    }
}

#[test]
fn stall_escalation_progress_recovery_background_and_mount_scoping() {
    // Stall escalation, isolation, recovery only when all stalled calls answer.
    let mut b = Bench::new();
    let stuck = b.call("/mnt/nas", 0.0);
    b.learn(stuck, "/mnt/nas", 42, 0.0);
    let waiting = b.call("/mnt/nas", 1.9);
    assert_eq!(
        b.ask("/mnt/nas/x", Class::Interactive, 2.0),
        Err(Unanswered::TimedOut)
    );
    assert!(b.answers("/mnt/usb/p", 2.0) && b.answers("/home/me", 2.0));
    assert_eq!(b.state("/mnt/nas", 1.9), Responsiveness::Answering);
    assert_eq!(b.state("/mnt/nas", 2.0), Responsiveness::Stalled);
    assert_eq!(
        b.state_once_not_responding("/mnt/nas"),
        Responsiveness::NotResponding
    );
    b.answer(stuck, 10.5);
    assert_eq!(b.state("/mnt/nas", 10.5), Responsiveness::Stalled);
    b.answer(waiting, 10.6);
    assert!(b.state("/mnt/nas", 10.6) == Responsiveness::Answering && b.answers("/mnt/nas", 10.7));

    // Failing without progress leaves stalled until a probe answers; beat keeps answering; background yields.
    let mut b = Bench::new();
    let stuck = b.call("/mnt/nas", 0.0);
    b.learn(stuck, "/mnt/nas", 42, 0.0);
    b.fail(stuck, 3.0);
    assert_eq!(b.state("/mnt/nas", 3.1), Responsiveness::Stalled);
    let probe = b.call("/mnt/nas/a", 3.2);
    assert!(
        b.ask("/mnt/nas/b", Class::Interactive, 3.3) == Err(Unanswered::TimedOut)
            && b.ask("/mnt/nas", Class::Background, 3.3) == Err(Unanswered::Skipped)
    );
    b.fail(probe, 6.2);
    assert_eq!(
        b.state_once_not_responding("/mnt/nas"),
        Responsiveness::NotResponding
    );
    let p2 = b.call("/mnt/nas", 10.1);
    b.answer(p2, 10.2);
    assert!(
        b.state("/mnt/nas", 10.2) == Responsiveness::Answering && b.answers("/mnt/nas/b", 10.3)
    );

    let listing = b.call("/mnt/nas/big", 11.0);
    b.lanes.beat(listing, b.at(12.0));
    assert!(
        b.state("/mnt/nas/big", 12.9) == Responsiveness::Answering
            && !b.lanes.watch(b.at(12.5))
            && b.lanes.watch(b.at(14.1))
    );
    b.answer(listing, 14.2);
    let inter = b.call("/mnt/usb", 14.0);
    assert_eq!(
        b.ask("/mnt/usb", Class::Background, 14.1),
        Err(Unanswered::Skipped)
    );
    b.answer(inter, 14.2);
    let bg = b.ask("/mnt/usb", Class::Background, 14.3).expect("bg");
    assert!(
        b.ask("/mnt/usb", Class::Background, 14.4) == Err(Unanswered::Skipped)
            && b.answers("/mnt/usb", 14.5)
    );
    b.answer(bg, 14.6);

    // Symlink mount learning, enter/leave link isolation, & mount-table swap clearing.
    let mut b = Bench::new();
    let sym = b.call("/home/me/nas", 0.0);
    b.learn(sym, "/home/me/nas", 42, 0.5);
    assert!(
        !b.answers("/home/me/nas", 2.5)
            && !b.answers("/mnt/nas/docs", 2.5)
            && b.answers("/home/me/docs", 2.5)
    );

    let mut b = Bench::new();
    let load = b.call("/home/me", 0.0);
    b.learn(load, "/home/me", 2, 0.0);
    let lex = b.target("/home/me/nas").lexical;
    assert!(
        b.lanes
            .enter(load, Path::new("/home/me/nas"), lex, b.at(0.5))
    );
    assert!(!b.answers("/home/me/nas/x", 3.0) && b.answers("/home/me/docs", 3.0));
    b.lanes.leave(load, false, b.at(3.5));
    let other = b.call("/home", 3.6);
    assert!(
        b.lanes
            .enter(other, Path::new("/home/me/nas"), lex, b.at(3.7))
    );
    assert!(
        !b.lanes
            .enter(load, Path::new("/home/me/nas"), lex, b.at(3.8))
    );
    b.lanes.leave(other, true, b.at(3.9));
    assert_eq!(b.state("/home/me/nas", 3.9), Responsiveness::Answering);

    let mut b = Bench::new();
    let stuck = b.call("/mnt/nas", 0.0);
    b.learn(stuck, "/mnt/nas", 42, 0.0);
    let _u = b.call("/mnt/usb/a", 0.0);
    assert!(!b.answers("/mnt/nas", 3.0) && !b.answers("/mnt/usb/a", 3.0));
    b.follow("1 0 8:1 / / rw - ext4 /dev/root rw\n51 1 8:33 / /mnt/usb rw - vfat /dev/sdc1 rw\n");
    let after = b.call("/mnt/nas", 3.1);
    b.fail(stuck, 3.2);
    assert!(b.answers("/mnt/usb/a", 3.1) && b.state("/mnt/nas", 6.0) == Responsiveness::Stalled);
    b.answer(after, 6.0);
}

#[test]
fn a_stalled_mount_lets_in_one_background_request_at_a_time() {
    let mut b = Bench::new();
    let slow = b
        .ask("/mnt/nas", Class::Background, 0.0)
        .expect("idle mount");
    b.learn(slow, "/mnt/nas", 42, 0.0);
    b.fail(slow, 3.0);
    let check = b
        .ask("/mnt/nas/a", Class::Background, 3.1)
        .expect("first check");
    assert_eq!(
        b.ask("/mnt/nas/b", Class::Background, 3.2),
        Err(Unanswered::Skipped)
    );
    b.fail(check, 3.3);
    assert_eq!(b.state("/mnt/nas", 3.3), Responsiveness::Stalled);
    let check = b
        .ask("/mnt/nas/a", Class::Background, 3.4)
        .expect("next check");
    b.answer(check, 3.5);
    assert_eq!(b.state("/mnt/nas", 3.5), Responsiveness::Answering);
}

#[test]
fn gvfs_authority_isolation_and_dropped_vs_unanswered_remote_calls() {
    let mut b = Bench::new();
    let stuck = b.ask_remote("smb://@nas:-1", 0.0).expect("ok");
    assert_eq!(
        b.ask_remote("smb://@nas:-1", 2.0),
        Err(Unanswered::TimedOut)
    );
    assert!(b.ask_remote("sftp://@server:-1", 2.0).is_ok() && b.answers("/mnt/nas", 2.0));
    b.fail(stuck, 2.5);
    let probe = b.ask_remote("smb://@nas:-1", 2.6).expect("probe");
    assert_eq!(
        b.ask_remote("smb://@nas:-1", 2.7),
        Err(Unanswered::TimedOut)
    );
    b.answer(probe, 2.8);
    assert!(b.ask_remote("smb://@nas:-1", 2.9).is_ok());

    let long_a = format!("mtp://Xiaomi_{}_A/DCIM", "X".repeat(70));
    let long_b = format!("mtp://Xiaomi_{}_B/DCIM", "X".repeat(70));
    for (a, b) in [
        (
            "gphoto2://[usb:001,003]/DCIM",
            "gphoto2://[usb:001,004]/DCIM",
        ),
        ("mtp://Phone%C2%A0One/DCIM", "mtp://Phone%C2%A0Two/DCIM"),
        (long_a.as_str(), long_b.as_str()),
        ("mtp://Device_%FF_A/DCIM", "mtp://Device_%FF_B/DCIM"),
    ] {
        assert_ne!(super::authority(a), super::authority(b));
    }
    assert_eq!(
        super::authority("gphoto2://[usb:001,003]/DCIM"),
        super::authority("gphoto2://%5Busb:001,003%5D/DCIM")
    );
    assert_eq!(
        super::authority("SMB://NAS/share"),
        super::authority("smb://nas/share")
    );

    let quiet = STALLED_AFTER + Duration::from_millis(200);
    for (auth, answers_after, given_up_after, expected) in [
        (
            "sftp://@strata-dropped-call.invalid:-1",
            quiet + Duration::from_secs(5),
            quiet,
            Responsiveness::Answering,
        ),
        (
            "sftp://@strata-unanswered-call.invalid:-1",
            quiet,
            quiet + Duration::from_secs(5),
            Responsiveness::Stalled,
        ),
    ] {
        PrivateContext::new().block_on(async {
            let call = async {
                glib::timeout_future(answers_after).await;
                Err::<(), _>(glib::Error::new(gio::IOErrorEnum::TimedOut, "no answer"))
            };
            let _ = glib::future_with_timeout(
                given_up_after,
                super::run_remote(auth.into(), Class::Interactive, call),
            )
            .await;
        });
        assert_eq!(super::remote_responsiveness(auth.into()), expected);
        assert!(super::admit_remote(auth.into(), Class::Background).is_ok());
    }

    // Confirmed NotMounted counts as progress and clears a stalled remote lane;
    // drop_remote clears a stalled remote lane and wakes followers immediately.
    let err = glib::Error::new(gio::IOErrorEnum::NotMounted, "not mounted");
    let outcome = Err::<(), _>(err);
    assert!(super::Outcome::made_progress(&outcome));
    let auth = "sftp://@strata-not-mounted-lane.invalid:-1";
    super::lanes().stalls.insert(
        LaneKey::Remote(auth.into()),
        Instant::now() - super::NOT_RESPONDING_AFTER,
    );
    assert_eq!(
        super::remote_responsiveness(auth.into()),
        Responsiveness::NotResponding
    );
    let admitted = super::admit_remote(auth.into(), Class::Interactive).expect("probe admitted");
    admitted.progress().answered(&outcome);
    drop(admitted);
    assert_eq!(
        super::remote_responsiveness(auth.into()),
        Responsiveness::Answering
    );

    let notified = std::rc::Rc::new(Cell::new(false));
    let flag = notified.clone();
    let cb: std::rc::Rc<dyn Fn()> = std::rc::Rc::new(move || flag.set(true));
    super::follow(&cb);
    super::lanes().stalls.insert(
        LaneKey::Remote(auth.into()),
        Instant::now() - super::NOT_RESPONDING_AFTER,
    );
    assert_eq!(
        super::remote_responsiveness(auth.into()),
        Responsiveness::NotResponding
    );
    super::drop_remote(auth);
    assert_eq!(
        super::remote_responsiveness(auth.into()),
        Responsiveness::Answering
    );
    assert!(notified.get());
}

#[test]
fn a_request_after_a_publish_removed_its_mount_runs_its_own_work() {
    crate::test_support::isolated_test(
        "adapters::volume::mount_lanes::tests::a_request_after_a_publish_removed_its_mount_runs_its_own_work",
        || {
            let root = tempfile::tempdir().expect("fixture");
            let nas = root.path().join("nas");
            let generation = Cell::new(u64::MAX / 2);
            let publish = |mounted: bool| {
                generation.set(generation.get() + 1);
                let mut lines = "1 0 8:1 / / rw - ext4 /dev/root rw\n".to_owned();
                if mounted {
                    lines += &format!("42 1 0:90 / {} rw - nfs4 nas:/export rw\n", nas.display());
                }
                let t = MountTable::parse(lines);
                mount_watch::publish_for_isolated_test(Some(t.clone()));
                drop(super::lanes_following(generation.get(), &t));
            };
            let checked = |ans: u32, work: Box<dyn FnOnce(&Progress) + Send>| -> Pin<Box<dyn Future<Output = Result<Arc<u32>, Unanswered>> + '_>> {
                let mut f = Box::pin(super::run_joined(&nas, "check".into(), move |p, _| { work(p); ans }));
                assert!(block_on(poll_once(f.as_mut())).is_none());
                f
            };
            for reads in [false, true] {
                publish(true);
                let gate = Gate::default();
                let mut stuck = gate.racer();
                let first = checked(
                    7,
                    Box::new(move |p| {
                        if reads {
                            p.begin_reading();
                        }
                        stuck();
                    }),
                );
                let deadline = Instant::now() + Duration::from_secs(10);
                while !gate.reached() {
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(5));
                }
                let behind = checked(8, Box::new(|_| {}));
                publish(false);
                let again = PrivateContext::new()
                    .block_on(glib::future_with_timeout(
                        Duration::from_secs(5),
                        super::run_joined(&nas, "check".into(), |_, _| 9u32),
                    ))
                    .ok();
                let waited = [first, behind].map(|f| {
                    PrivateContext::new()
                        .block_on(glib::future_with_timeout(Duration::from_secs(5), f))
                        .ok()
                });
                drop(gate);
                assert_eq!(again, Some(Ok(Arc::new(9))));
                assert_eq!(waited, [const { Some(Err(Unanswered::TimedOut)) }; 2]);
            }
        },
    );
}
