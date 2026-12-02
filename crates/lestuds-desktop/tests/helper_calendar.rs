//! The process-backed calendar provider, driven by fake helper scripts.
//!
//! No test here ever calls `request` or `busy` on the real helper, so CI never
//! shows a permission prompt.

#![allow(clippy::expect_used, clippy::indexing_slicing)]

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lestuds_desktop::calendar::{
    resolve_helper, BusyInterval, CalendarAccess, CalendarError, CalendarProvider, HelperCalendar,
    HELPER_NAME, MAX_HELPER_OUTPUT,
};
use time::OffsetDateTime;

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

const fn provider(path: PathBuf) -> HelperCalendar {
    HelperCalendar::new(Some(path), Duration::from_millis(1500))
}

fn at(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(seconds).expect("timestamp")
}

#[test]
fn status_maps_every_access_value() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cases = [
        ("not_determined", CalendarAccess::NotDetermined),
        ("denied", CalendarAccess::Denied),
        ("restricted", CalendarAccess::Restricted),
        ("granted", CalendarAccess::Granted),
    ];
    for (wire, expected) in cases {
        let path = script(
            dir.path(),
            &format!("status-{wire}.sh"),
            &format!(r#"echo '{{"access":"{wire}"}}'"#),
        );
        assert_eq!(provider(path).access(), expected, "{wire}");
    }
}

#[test]
fn request_runs_the_request_subcommand() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = script(
        dir.path(),
        "helper.sh",
        r#"case "$1" in
  request) echo '{"access":"granted"}' ;;
  *) echo '{"access":"not_determined"}' ;;
esac"#,
    );
    let calendar = provider(path);
    assert_eq!(calendar.access(), CalendarAccess::NotDetermined);
    assert_eq!(calendar.request_access(), CalendarAccess::Granted);
}

#[test]
fn busy_passes_the_window_and_parses_intervals() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = script(
        dir.path(),
        "busy.sh",
        r#"if [ "$1" = busy ] && [ "$2" = 1000 ] && [ "$3" = 8200 ]; then
  echo '{"busy":[{"start":1200,"end":1800},{"start":5000,"end":5600}]}'
else
  echo '{"busy":[]}'
fi"#,
    );
    let intervals = provider(path).busy(at(1000), at(8200)).expect("busy");
    assert_eq!(
        intervals,
        vec![
            BusyInterval {
                start: at(1200),
                end: at(1800)
            },
            BusyInterval {
                start: at(5000),
                end: at(5600)
            },
        ]
    );
}

#[test]
fn busy_without_access_reports_the_access_state_and_no_intervals() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = script(dir.path(), "denied.sh", r#"echo '{"access":"denied"}'"#);
    assert_eq!(
        provider(path).busy(at(0), at(100)),
        Err(CalendarError::NotGranted(CalendarAccess::Denied))
    );
}

#[test]
fn a_failing_helper_is_an_error_not_a_guess() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = script(
        dir.path(),
        "fail.sh",
        r#"echo '{"access":"granted"}'; exit 3"#,
    );
    let calendar = provider(path);
    assert_eq!(calendar.access(), CalendarAccess::Unavailable);
    assert_eq!(calendar.busy(at(0), at(1)), Err(CalendarError::Failed));
}

#[test]
fn garbage_output_is_an_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = script(dir.path(), "garbage.sh", "echo 'not json at all'");
    let calendar = provider(path);
    assert_eq!(calendar.access(), CalendarAccess::Unavailable);
    assert_eq!(calendar.busy(at(0), at(1)), Err(CalendarError::Failed));

    let odd = script(dir.path(), "odd.sh", r#"echo '{"access":"maybe"}'"#);
    assert_eq!(provider(odd).access(), CalendarAccess::Unavailable);

    let bad = script(
        dir.path(),
        "bad.sh",
        r#"echo '{"busy":[{"start":"x","end":2}]}'"#,
    );
    assert_eq!(provider(bad).busy(at(0), at(1)), Err(CalendarError::Failed));
}

#[test]
fn oversized_output_is_rejected_and_the_child_does_not_hang() {
    let dir = tempfile::tempdir().expect("tempdir");
    // Endless output: the reader stops at the cap and the child is killed.
    let path = script(dir.path(), "flood.sh", "yes '{\"busy\":[]}'");
    let started = Instant::now();
    assert_eq!(
        provider(path).busy(at(0), at(1)),
        Err(CalendarError::Failed)
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(MAX_HELPER_OUTPUT, 64 * 1024);
}

#[test]
fn oversized_output_followed_by_a_clean_exit_is_still_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = script(
        dir.path(),
        "big.sh",
        "head -c 70000 /dev/zero | tr '\\0' 'x'\nexit 0",
    );
    assert_eq!(
        provider(path).busy(at(0), at(1)),
        Err(CalendarError::Failed)
    );
}

#[test]
fn a_timeout_kills_the_whole_process_group() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pid_file = dir.path().join("grandchild.pid");
    let path = script(
        dir.path(),
        "group.sh",
        &format!("sleep 30 &\necho $! > '{}'\nwait", pid_file.display()),
    );
    let calendar = HelperCalendar::new(Some(path), Duration::from_millis(400));
    assert_eq!(calendar.busy(at(0), at(1)), Err(CalendarError::Timeout));
    let pid = fs::read_to_string(&pid_file)
        .expect("grandchild pid")
        .trim()
        .to_owned();
    // Give the signal a moment to land, then the grandchild must be gone.
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let alive = std::process::Command::new("kill")
            .args(["-0", &pid])
            .stderr(std::process::Stdio::null())
            .status()
            .expect("kill -0")
            .success();
        if !alive {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "grandchild {pid} survived the timeout"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_slow_helper_times_out_and_is_killed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let marker = dir.path().join("finished");
    let path = script(
        dir.path(),
        "slow.sh",
        &format!(
            "sleep 3\ntouch '{}'\necho '{{\"access\":\"granted\"}}'",
            marker.display()
        ),
    );
    let calendar = HelperCalendar::new(Some(path), Duration::from_millis(200));
    let started = Instant::now();
    assert_eq!(calendar.busy(at(0), at(1)), Err(CalendarError::Timeout));
    assert_eq!(calendar.access(), CalendarAccess::Unavailable);
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "returned in {:?}",
        started.elapsed()
    );
    // The killed shell never gets to its second command.
    std::thread::sleep(Duration::from_millis(3300));
    assert!(!marker.exists(), "the helper must have been killed");
}

#[test]
fn a_missing_helper_is_unavailable() {
    let none = HelperCalendar::new(None, Duration::from_millis(200));
    assert_eq!(none.access(), CalendarAccess::Unavailable);
    assert_eq!(none.request_access(), CalendarAccess::Unavailable);
    assert_eq!(none.busy(at(0), at(1)), Err(CalendarError::Unavailable));

    let gone = HelperCalendar::new(
        Some(PathBuf::from("/nonexistent/lestuds-calendar-helper")),
        Duration::from_millis(200),
    );
    assert_eq!(gone.access(), CalendarAccess::Unavailable);
    assert_eq!(gone.busy(at(0), at(1)), Err(CalendarError::Unavailable));
}

#[test]
fn discovery_prefers_env_then_sibling_then_baked() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sibling_dir = dir.path().join("MacOS");
    fs::create_dir_all(&sibling_dir).expect("mkdir");
    let sibling = sibling_dir.join(HELPER_NAME);
    fs::write(&sibling, "x").expect("write sibling");
    let baked = dir.path().join("baked-helper");
    fs::write(&baked, "x").expect("write baked");
    let env = dir.path().join("env-helper");

    // The env override wins even before the file exists: tests and smoke runs set it.
    assert_eq!(
        resolve_helper(Some(OsString::from(&env)), Some(&sibling_dir), Some(&baked)),
        Some(env)
    );
    assert_eq!(
        resolve_helper(None, Some(&sibling_dir), Some(&baked)),
        Some(sibling)
    );
    // An empty env value is ignored.
    assert_eq!(
        resolve_helper(
            Some(OsString::new()),
            Some(&dir.path().join("none")),
            Some(&baked)
        ),
        Some(baked.clone())
    );
    assert_eq!(resolve_helper(None, None, Some(&baked)), Some(baked));
    assert_eq!(
        resolve_helper(None, Some(&sibling_dir), Some(&dir.path().join("missing"))),
        Some(sibling_dir.join(HELPER_NAME))
    );
    assert_eq!(resolve_helper(None, None, None), None);
    assert_eq!(
        resolve_helper(
            None,
            Some(&dir.path().join("none")),
            Some(&dir.path().join("missing"))
        ),
        None
    );
}

#[cfg(target_os = "macos")]
#[test]
fn the_real_helper_reports_a_valid_access_status() {
    // Only `status`: it never prompts. Skipped when `swiftc` was unavailable at build time.
    let Some(path) = option_env!("LESTUDS_CALENDAR_HELPER_BUILT") else {
        return;
    };
    let calendar = HelperCalendar::new(Some(PathBuf::from(path)), Duration::from_secs(10));
    let access = calendar.access();
    assert!(
        matches!(
            access,
            CalendarAccess::NotDetermined
                | CalendarAccess::Denied
                | CalendarAccess::Restricted
                | CalendarAccess::Granted
        ),
        "unexpected {access:?}"
    );
}
