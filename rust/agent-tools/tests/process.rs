#![cfg(unix)]

use std::io::Read;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use oxap_tools::process::{run, run_with_budget, Error, Outcome, OUTPUT_BYTES};

fn never() -> bool {
    false
}

fn sh(script: &str) -> [&str; 3] {
    ["/bin/sh", "-c", script]
}

fn alive(pid: i32) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

fn recorded_child(dir: &Path) -> i32 {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Ok(text) = std::fs::read_to_string(dir.join("child.pid")) {
            if let Ok(pid) = text.trim().parse() {
                return pid;
            }
        }
        assert!(Instant::now() < deadline, "the child never wrote its pid");
        sleep(Duration::from_millis(20));
    }
}

fn assert_gone(pid: i32) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        if Instant::now() >= deadline {
            let _ = std::process::Command::new("/bin/kill")
                .args(["-9", &pid.to_string()])
                .status();
            panic!("child {pid} outlived its command");
        }
        sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_timed_out_command_takes_its_backgrounded_children_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let argv = sh("(sleep 30 & echo $! > child.pid); sleep 30");
    let outcome = run(&argv, Some(dir.path()), Duration::from_secs(1), &never);
    assert!(matches!(outcome, Err(Error::Timeout)), "{outcome:?}");
    assert_gone(recorded_child(dir.path()));
}

#[test]
fn a_child_that_ignores_sigterm_is_still_taken_down() {
    let dir = tempfile::tempdir().unwrap();
    let argv = sh("(trap '' TERM; sleep 30) & echo $! > child.pid; sleep 30");
    let outcome = run(&argv, Some(dir.path()), Duration::from_secs(1), &never);
    assert!(matches!(outcome, Err(Error::Timeout)), "{outcome:?}");
    assert_gone(recorded_child(dir.path()));
}

#[test]
fn a_command_that_exits_early_still_takes_its_children_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let argv = sh("(sleep 30 & echo $! > child.pid); exit 0");
    let finished = run(&argv, Some(dir.path()), Duration::from_secs(10), &never).unwrap();
    assert_eq!(finished.status.code(), Some(0));
    assert_gone(recorded_child(dir.path()));
}

#[test]
fn a_cancelled_run_is_refused() {
    let outcome = run(&sh("sleep 2"), None, Duration::from_secs(5), &|| true);
    assert!(matches!(outcome, Err(Error::Cancelled)), "{outcome:?}");
}

#[test]
fn a_cancel_during_the_run_ends_it() {
    let began = Instant::now();
    let cancelled = || began.elapsed() >= Duration::from_millis(200);
    let outcome = run(&sh("sleep 30"), None, Duration::from_secs(10), &cancelled);
    assert!(matches!(outcome, Err(Error::Cancelled)), "{outcome:?}");
    assert!(began.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_command_runs_in_the_directory_it_is_given() {
    let argv = sh("[ \"$(pwd)\" = / ] && ls -al >/dev/null && printf ok");
    let finished = run(&argv, Some(Path::new("/")), Duration::from_secs(10), &never).unwrap();
    assert_eq!(finished.stdout, b"ok");
}

#[test]
fn a_command_started_without_home_user_or_logname_gets_them_from_the_user_database() {
    let name = "a_command_started_without_home_user_or_logname_gets_them_from_the_user_database";
    if std::env::var_os("OXAP_TOOLS_PROCESS_UNSET").is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--test-threads=1"])
            .env("OXAP_TOOLS_PROCESS_UNSET", "1")
            .env_remove("HOME")
            .env("USER", "")
            .env_remove("LOGNAME")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    assert!(std::env::var_os("HOME").is_none());
    let argv = sh("test -n \"$HOME\" && test -n \"$USER\" && test -n \"$LOGNAME\" && test -n \"$PATH\" && printf '%s\\n%s\\n%s\\n%s\\n' \"$HOME\" \"$USER\" \"$LOGNAME\" \"$PATH\"");
    let finished = run(&argv, None, Duration::from_secs(5), &never).unwrap();
    assert_eq!(finished.status.code(), Some(0));
    assert!(!finished.stdout.windows(2).any(|pair| pair == b"\n\n"));
}

#[test]
fn a_command_never_sees_the_provider_service_token() {
    let name = "a_command_never_sees_the_provider_service_token";
    if std::env::var_os("OXAP_TOOLS_PROCESS_TOKEN").is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--test-threads=1"])
            .env("OXAP_TOOLS_PROCESS_TOKEN", "1")
            .env("OXAP_PROVIDER_SERVICE_TOKEN", "secret")
            .env("RETIRED_PROVIDER_SERVICE_TOKEN", "secret")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    for token in [
        "OXAP_PROVIDER_SERVICE_TOKEN",
        "RETIRED_PROVIDER_SERVICE_TOKEN",
    ] {
        assert_eq!(std::env::var_os(token).as_deref(), Some("secret".as_ref()));
    }
    let argv = sh("printf %s \"${OXAP_PROVIDER_SERVICE_TOKEN-unset} ${RETIRED_PROVIDER_SERVICE_TOKEN-unset}\"");
    let finished = run(&argv, None, Duration::from_secs(5), &never).unwrap();
    assert_eq!(finished.stdout, b"unset unset");
}

#[test]
fn stdout_and_stderr_are_captured_beyond_one_pipe_buffer() {
    let argv = sh("head -c 70000 /dev/zero; head -c 70001 /dev/zero >&2; exit 4");
    let finished = run(&argv, None, Duration::from_secs(5), &never).unwrap();
    assert_eq!(finished.status.code(), Some(4));
    assert_eq!(finished.stdout.len(), 70_000);
    assert_eq!(finished.stderr.len(), 70_001);
}

#[test]
fn a_command_is_killed_by_sigpipe_as_it_would_be_from_a_shell() {
    let finished = run(
        &sh("kill -PIPE $$; echo survived"),
        None,
        Duration::from_secs(5),
        &never,
    )
    .unwrap();
    assert_eq!(finished.status.signal(), Some(13));
    let piped = run(
        &sh("while true; do echo x; done | head -1"),
        None,
        Duration::from_secs(5),
        &never,
    )
    .unwrap();
    assert_eq!(piped.stdout, b"x\n");
}

#[test]
fn output_past_the_cap_is_refused() {
    let script = format!("head -c {} /dev/zero", OUTPUT_BYTES + 1);
    let outcome = run(&sh(&script), None, Duration::from_secs(30), &never);
    assert!(matches!(outcome, Err(Error::StreamTooLong)), "{outcome:?}");
}

#[test]
fn a_command_killed_by_a_signal_reports_it() {
    let finished = run(&sh("kill -9 $$"), None, Duration::from_secs(5), &never).unwrap();
    assert_eq!(finished.status.signal(), Some(9));
}

#[test]
fn the_run_returns_once_the_leader_exits_with_a_background_writer_holding_the_pipe() {
    let began = Instant::now();
    let finished = run(&sh("sleep 2 &"), None, Duration::from_secs(1), &never).unwrap();
    assert_eq!(finished.status.code(), Some(0));
    assert!(began.elapsed() < Duration::from_secs(1));
}

#[test]
fn the_timeout_holds_after_the_pipes_close() {
    let argv = sh("exec >/dev/null 2>&1; sleep 2");
    let outcome = run(&argv, None, Duration::from_millis(100), &never);
    assert!(matches!(outcome, Err(Error::Timeout)), "{outcome:?}");
}

#[test]
fn a_missing_program_is_an_io_error() {
    let outcome = run(
        &["/nonexistent/program"],
        None,
        Duration::from_secs(1),
        &never,
    );
    assert!(matches!(outcome, Err(Error::Io(_))), "{outcome:?}");
}

#[test]
fn a_budget_of_zero_hands_over_a_command_whose_timeout_has_already_passed() {
    let outcome = run_with_budget(
        &sh("sleep 30"),
        None,
        Duration::ZERO,
        Some(Duration::ZERO),
        &never,
    );
    let Ok(Outcome::Moved(mut moved)) = outcome else {
        panic!("{outcome:?}");
    };
    let leader = moved.leader.id() as i32;
    assert!(alive(leader));
    moved.end_group();
    assert_eq!(moved.leader.wait().unwrap().signal(), Some(15));
}

#[test]
fn a_handed_over_command_keeps_running_and_writing_to_its_pipes() {
    let argv = sh("echo before; sleep 0.5; echo after; exit 6");
    let outcome = run_with_budget(
        &argv,
        None,
        Duration::from_secs(10),
        Some(Duration::from_millis(200)),
        &never,
    );
    let Ok(Outcome::Moved(mut moved)) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(moved.stdout_head, b"before\n");
    let mut rest = Vec::new();
    moved.stdout.take().unwrap().read_to_end(&mut rest).unwrap();
    assert_eq!(rest, b"after\n");
    assert_eq!(moved.leader.wait().unwrap().code(), Some(6));
}

#[test]
fn a_budget_ends_the_wait_on_a_command_whose_leader_left_a_writer_behind() {
    let began = Instant::now();
    let argv = sh("(while true; do echo x; sleep 0.01; done) & sleep 0.1");
    let outcome = run_with_budget(
        &argv,
        None,
        Duration::from_secs(10),
        Some(Duration::from_millis(500)),
        &never,
    );
    let Ok(Outcome::Finished(finished)) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(began.elapsed() < Duration::from_secs(8));
    assert_eq!(finished.status.code(), Some(0));
    assert!(finished.stdout.contains(&b'x'));
}

#[test]
fn a_command_that_ends_after_the_last_exit_check_but_within_its_budget_is_finished_not_handed_over()
{
    let outcome = run_with_budget(
        &sh("sleep 5 & exit 3"),
        None,
        Duration::from_secs(10),
        Some(Duration::from_millis(90)),
        &never,
    );
    let Ok(Outcome::Finished(finished)) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(finished.status.code(), Some(3));
}

#[test]
fn a_command_that_ends_as_its_budget_passes_keeps_everything_it_wrote() {
    let checks = std::cell::Cell::new(0);
    let stall = || {
        checks.set(checks.get() + 1);
        if checks.get() == 2 {
            sleep(Duration::from_millis(1_200));
        }
        false
    };
    let argv = sh("head -c 12000 /dev/zero");
    let outcome = run_with_budget(
        &argv,
        None,
        Duration::from_secs(10),
        Some(Duration::from_secs(1)),
        &stall,
    );
    let Ok(Outcome::Finished(finished)) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(checks.get() >= 2);
    assert_eq!(finished.status.code(), Some(0));
    assert_eq!(finished.stdout.len(), 12_000);
}
