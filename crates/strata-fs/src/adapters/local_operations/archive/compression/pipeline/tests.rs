// SPDX-License-Identifier: MIT

use super::*;
use std::sync::{
    atomic::AtomicUsize,
    mpsc::{Receiver, Sender, channel},
};

const DEADLINE: Duration = Duration::from_secs(30);
const LIMITS: Limits = Limits {
    workers: 4,
    memory: 100,
};

impl Member for usize {
    fn held_bytes(&self) -> usize {
        1
    }
}

fn failure(name: &str) -> ArchiveError {
    ArchiveError::Failed(name.to_owned())
}

/// Runs in a thread, so that a deadlock fails the test.
fn finishes<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = channel();
    let runner = thread::spawn(move || sender.send(run()));
    match receiver.recv_timeout(DEADLINE) {
        Ok(result) => result,
        Err(_) if runner.is_finished() => {
            resume_unwind(runner.join().expect_err("the runner sent nothing"))
        }
        Err(error) => panic!("the pipeline never finished: {error}"),
    }
}

fn gate() -> (Sender<()>, Receiver<()>) {
    channel()
}

#[test]
fn members_are_written_in_order_while_the_first_is_still_encoding() {
    let written = finishes(|| {
        let cancelled = AtomicBool::new(false);
        let mut written = Vec::new();
        let (open, opened) = gate();
        encode_in_order(
            LIMITS,
            &cancelled,
            &mut |member: usize| {
                written.push(member);
                Ok(())
            },
            |pipeline| {
                pipeline.encode(1, move |_| {
                    opened.recv_timeout(DEADLINE).expect("a later member runs");
                    Ok(0)
                })?;
                for member in 1..40 {
                    let open = open.clone();
                    if member % 3 == 0 {
                        pipeline.pass(member)?;
                    } else {
                        pipeline.encode(1, move |_| {
                            if member == 38 {
                                open.send(()).expect("the first member waits");
                            }
                            Ok(member)
                        })?;
                    }
                }
                Ok(())
            },
        )
        .map(|()| written)
    });
    assert_eq!(written, Ok((0..40).collect()));
}

#[test]
fn running_members_stay_within_the_limits() {
    for (charge, most_running) in [(1, 4), (40, 2), (60, 1), (500, 1)] {
        let peak = finishes(move || {
            let (cancelled, running, peak) = (
                AtomicBool::new(false),
                AtomicUsize::new(0),
                AtomicUsize::new(0),
            );
            encode_in_order(LIMITS, &cancelled, &mut |_: usize| Ok(()), |pipeline| {
                for member in 0..12 {
                    let (running, peak) = (&running, &peak);
                    pipeline.encode(charge, move |_| {
                        peak.fetch_max(
                            running.fetch_add(1, Ordering::SeqCst) + 1,
                            Ordering::SeqCst,
                        );
                        thread::sleep(Duration::from_millis(5));
                        running.fetch_sub(1, Ordering::SeqCst);
                        Ok(member)
                    })?;
                }
                Ok(())
            })
            .expect("members encode");
            peak.into_inner()
        });
        assert!(peak <= most_running, "charge {charge}: {peak} at once");
    }
}

#[test]
fn the_earliest_error_wins_and_nothing_after_it_is_written() {
    for fails_in_write in [false, true] {
        let (result, written) = finishes(move || {
            let cancelled = AtomicBool::new(false);
            let mut written = Vec::new();
            let (open, opened) = gate();
            let result = encode_in_order(
                LIMITS,
                &cancelled,
                &mut |member: usize| {
                    if member == 1 {
                        return Err(failure("second"));
                    }
                    written.push(member);
                    Ok(())
                },
                |pipeline| {
                    pipeline.encode(1, |_| Ok(0))?;
                    pipeline.encode(1, move |_| {
                        opened
                            .recv_timeout(DEADLINE)
                            .expect("the third fails first");
                        if fails_in_write {
                            Ok(1)
                        } else {
                            Err(failure("second"))
                        }
                    })?;
                    pipeline.encode(1, move |_| {
                        open.send(()).expect("the second waits");
                        Err(failure("third"))
                    })?;
                    pipeline.encode(1, |_| Ok(3))?;
                    Err(failure("submission"))
                },
            );
            (result, written)
        });
        assert_eq!(result, Err(failure("second")), "in write: {fails_in_write}");
        assert_eq!(written, [0], "in write: {fails_in_write}");
    }
}

#[test]
fn a_failed_submission_is_reported_after_the_members_before_it() {
    let (result, written) = finishes(|| {
        let cancelled = AtomicBool::new(false);
        let mut written = 0;
        let result = encode_in_order(
            LIMITS,
            &cancelled,
            &mut |_: usize| {
                written += 1;
                Ok(())
            },
            |pipeline| {
                for member in 0..3 {
                    pipeline.encode(1, move |_| Ok(member))?;
                }
                Err(failure("submission"))
            },
        );
        (result, written)
    });
    assert_eq!((result, written), (Err(failure("submission")), 3));
}

#[test]
fn an_error_that_the_submission_ignores_is_still_reported() {
    let (result, written) = finishes(|| {
        let cancelled = AtomicBool::new(false);
        let mut written = Vec::new();
        let result = encode_in_order(
            LIMITS,
            &cancelled,
            &mut |member: usize| {
                written.push(member);
                Ok(())
            },
            |pipeline| {
                pipeline.encode(1, |_| Err(failure("first")))?;
                // Costs all there is, so it waits for the first member.
                let ignored = pipeline.encode(100, |_| Ok(1));
                assert_eq!(ignored, Err(failure("first")));
                assert_eq!(pipeline.pass(2), Err(failure("first")));
                Ok(())
            },
        );
        (result, written)
    });
    assert_eq!((result, written), (Err(failure("first")), Vec::new()));
}

#[test]
fn a_cancellation_or_an_error_stops_running_workers() {
    for cancels in [true, false] {
        let (result, running) = finishes(move || {
            let (cancelled, running) = (AtomicBool::new(false), AtomicUsize::new(0));
            let result = encode_in_order(LIMITS, &cancelled, &mut |_: usize| Ok(()), |pipeline| {
                let (cancelled, running) = (&cancelled, &running);
                pipeline.encode(1, move |_| {
                    while running.load(Ordering::SeqCst) < 2 {
                        thread::yield_now();
                    }
                    if cancels {
                        cancelled.store(true, Ordering::Relaxed);
                        return Ok(0);
                    }
                    Err(failure("first"))
                })?;
                for member in 1..20 {
                    pipeline.encode(1, move |stop| {
                        running.fetch_add(1, Ordering::SeqCst);
                        while stop.check().is_ok() {
                            thread::yield_now();
                        }
                        running.fetch_sub(1, Ordering::SeqCst);
                        Ok(member)
                    })?;
                }
                Ok(())
            });
            (result, running.into_inner())
        });
        let expected = if cancels {
            ArchiveError::Cancelled
        } else {
            failure("first")
        };
        assert_eq!((result, running), (Err(expected), 0));
    }
}

#[test]
#[should_panic(expected = "encoder bug")]
fn a_panicking_encoder_does_not_hang_the_writer() {
    finishes(|| {
        let cancelled = AtomicBool::new(false);
        encode_in_order(LIMITS, &cancelled, &mut |_: usize| Ok(()), |pipeline| {
            pipeline.encode(1, |_| panic!("encoder bug"))?;
            pipeline.encode(1, |_| Ok(1))
        })
    })
    .expect("the panic comes first");
}

#[test]
fn available_memory_is_read_in_kibibytes() {
    let meminfo = "MemTotal:       64000000 kB\nMemAvailable:       2048 kB\n";
    assert_eq!(available_memory(meminfo), Some(2 << 20));
    assert_eq!(available_memory("MemTotal: 1 kB\n"), None);
}

#[test]
fn the_memory_budget_shrinks_with_what_is_available() {
    for (available, budget) in [
        (Some(64 << 10), 256),
        (Some(800), 200),
        (Some(300), 128),
        (Some(100), 50),
        (Some(0), 0),
        (None, 128),
    ] {
        let found = memory_budget(available.map(|mib| mib * MIB), 256 * MIB);
        assert_eq!(found, budget * MIB, "{available:?} MiB available");
    }
}
