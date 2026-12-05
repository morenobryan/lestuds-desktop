//! GPUI-free backup state and daily-check behaviour.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use lestuds_desktop::backup::{BackupClock, BackupService, BackupState};
use lestuds_store::{
    paths, BackupInfo, BackupRun, Store, StoreError, DEFAULT_BACKUP_RETENTION,
    MAX_BACKUP_COLLISION_SUFFIX,
};
use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

/// An injected clock so a local day can be crossed deterministically.
struct ManualClock(Mutex<OffsetDateTime>);

impl ManualClock {
    const fn new(now: OffsetDateTime) -> Self {
        Self(Mutex::new(now))
    }

    fn set(&self, now: OffsetDateTime) {
        *self.0.lock().expect("clock") = now;
    }
}

impl BackupClock for ManualClock {
    fn now(&self) -> OffsetDateTime {
        *self.0.lock().expect("clock")
    }
}

fn local_instant(year: i32, month: Month, day: u8, hour: u8, minute: u8) -> OffsetDateTime {
    let date = Date::from_calendar_date(year, month, day).expect("date");
    let time = Time::from_hms(hour, minute, 0).expect("time");
    let offset = UtcOffset::from_hms(-5, 0, 0).expect("offset");
    PrimitiveDateTime::new(date, time).assume_offset(offset)
}

/// The instant the friendly labels are read at: noon on the backups' local day.
fn label_now() -> OffsetDateTime {
    local_instant(2026, Month::December, 1, 12, 0)
}

fn info_at(year: i32, month: Month, day: u8, time: Option<(u8, u8)>) -> BackupInfo {
    let (hour, minute) = time.unwrap_or((0, 0));
    BackupInfo {
        path: PathBuf::from("lestuds.db"),
        created_at: local_instant(year, month, day, hour, minute),
        size_bytes: 1,
        has_time: time.is_some(),
        sequence: 0,
    }
}

#[test]
fn friendly_labels_say_today_yesterday_or_the_date() {
    let now = local_instant(2026, Month::December, 5, 10, 0);
    let label = |info: BackupInfo| {
        BackupState {
            last_backup: Some(info),
            ..BackupState::default()
        }
        .last_backup_label(now)
    };
    assert_eq!(label(info_at(2026, Month::December, 5, None)), "Today");
    assert_eq!(
        label(info_at(2026, Month::December, 5, Some((0, 0)))),
        "Today at 00:00"
    );
    assert_eq!(label(info_at(2026, Month::December, 4, None)), "Yesterday");
    assert_eq!(
        label(info_at(2026, Month::December, 4, Some((23, 5)))),
        "Yesterday at 23:05"
    );
    assert_eq!(label(info_at(2026, Month::November, 28, None)), "28 Nov");
    assert_eq!(
        label(info_at(2026, Month::March, 2, Some((9, 15)))),
        "2 Mar at 09:15"
    );
    assert_eq!(
        label(info_at(2025, Month::December, 30, None)),
        "30 Dec 2025"
    );
    // Across a year boundary, yesterday is still yesterday.
    let new_year = local_instant(2027, Month::January, 1, 8, 0);
    let state = BackupState {
        last_backup: Some(info_at(2026, Month::December, 31, None)),
        ..BackupState::default()
    };
    assert_eq!(state.last_backup_label(new_year), "Yesterday");
}

fn service(home: &Path, now: OffsetDateTime) -> (BackupService, Arc<ManualClock>) {
    let mut store = Store::open(&paths::database_path(home)).expect("open store");
    store.migrate().expect("migrate store");
    let clock = Arc::new(ManualClock::new(now));
    let service = BackupService::new(
        home.to_path_buf(),
        Arc::new(store),
        Arc::clone(&clock) as Arc<dyn BackupClock>,
    );
    (service, clock)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .expect("file name")
        .to_string_lossy()
        .into_owned()
}

fn date_name(now: OffsetDateTime) -> String {
    let date = now.date();
    format!(
        "lestuds-{:04}-{:02}-{:02}.db",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

fn timed_name(now: OffsetDateTime, sequence: u32) -> String {
    let date = now.date();
    let time = now.time();
    let stem = format!(
        "lestuds-{:04}-{:02}-{:02}-{:02}{:02}{:02}",
        date.year(),
        u8::from(date.month()),
        date.day(),
        time.hour(),
        time.minute(),
        time.second()
    );
    if sequence == 0 {
        format!("{stem}.db")
    } else {
        format!("{stem}-{sequence}.db")
    }
}

fn temporary_names(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .expect("read backup directory")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("tmp"))
        })
        .collect()
}

#[test]
fn daily_check_runs_once_per_local_day_across_the_utc_boundary() {
    let home = tempfile::tempdir().expect("tempdir");
    let late = local_instant(2026, Month::December, 1, 23, 30);
    let (service, clock) = service(home.path(), late);

    // 23:30 at UTC-05:00 is already 2 December in UTC; a UTC-keyed check would
    // skip this day's backup entirely.
    assert_eq!(
        late.to_offset(UtcOffset::UTC).date(),
        Date::from_calendar_date(2026, Month::December, 2).expect("utc date")
    );

    let first = service
        .daily_check()
        .expect("daily check")
        .expect("a backup is due on the first local day");
    assert_eq!(file_name(&first.backup.path), "lestuds-2026-12-01.db");

    assert!(
        service.daily_check().expect("same-day check").is_none(),
        "a second check on the same local day must be a no-op"
    );

    // 00:10 local is the next local day but the *same* UTC date as `late`.
    let after_midnight = local_instant(2026, Month::December, 2, 0, 10);
    assert_eq!(
        after_midnight.to_offset(UtcOffset::UTC).date(),
        late.to_offset(UtcOffset::UTC).date(),
        "both instants share one UTC date"
    );
    clock.set(after_midnight);

    let second = service
        .daily_check()
        .expect("daily check")
        .expect("the new local day is due");
    assert_eq!(file_name(&second.backup.path), "lestuds-2026-12-02.db");
    assert!(
        service.daily_check().expect("same-day check").is_none(),
        "the new local day is backed up exactly once"
    );

    let state = service.snapshot().expect("snapshot");
    assert_eq!(
        state
            .last_backup
            .as_ref()
            .map(|backup| file_name(&backup.path)),
        Some("lestuds-2026-12-02.db".to_owned())
    );
}

#[test]
fn manual_backup_updates_state_and_shows_time_only_when_real() {
    let home = tempfile::tempdir().expect("tempdir");
    let now = local_instant(2026, Month::December, 1, 9, 15);
    let (service, _clock) = service(home.path(), now);

    let initial = service.snapshot().expect("snapshot");
    assert!(initial.last_backup.is_none());
    assert_eq!(initial.retention, DEFAULT_BACKUP_RETENTION);
    assert!(!initial.running);
    assert!(initial.error.is_none());
    assert_eq!(initial.last_backup_label(label_now()), "No backup yet");

    let first = service.backup_now().expect("first manual backup");
    assert!(!first.backup.has_time);
    assert!(first.warning.is_none());
    let state = service.snapshot().expect("snapshot");
    let last = state.last_backup.as_ref().expect("last backup is loaded");
    assert_eq!(last.path, first.backup.path);
    assert!(!last.has_time, "the stored name is date-only");
    assert_eq!(state.retention, DEFAULT_BACKUP_RETENTION);
    assert_eq!(state.last_backup_label(label_now()), "Today");

    // A second manual backup on the same day gets a real time suffix, and only
    // that name may show a time in Settings.
    let second = service.backup_now().expect("second manual backup");
    assert!(second.backup.has_time);
    let state = service.snapshot().expect("snapshot");
    assert_eq!(state.last_backup_label(label_now()), "Today at 09:15");
    assert_eq!(service.backup_dir(), home.path().join("backups"));
}

#[test]
fn daily_check_is_a_no_op_after_a_manual_backup_on_the_same_local_day() {
    let home = tempfile::tempdir().expect("tempdir");
    let now = local_instant(2026, Month::December, 1, 14, 0);
    let (service, _clock) = service(home.path(), now);

    service.backup_now().expect("manual backup");
    assert!(service.daily_check().expect("daily check").is_none());

    let listed = service.snapshot().expect("snapshot");
    assert!(listed.last_backup.is_some());
    let backups = std::fs::read_dir(service.backup_dir()).expect("read backups");
    assert_eq!(backups.count(), 1, "the check must not add a second backup");
}

#[test]
fn a_failed_manual_backup_sets_a_non_blocking_error() {
    let home = tempfile::tempdir().expect("tempdir");
    let now = local_instant(2026, Month::December, 1, 12, 34);
    let (service, _clock) = service(home.path(), now);

    let backups = home.path().join("backups");
    std::fs::create_dir_all(&backups).expect("backups dir");
    std::fs::write(backups.join(date_name(now)), b"existing").expect("date backup");
    for sequence in 0..=MAX_BACKUP_COLLISION_SUFFIX {
        std::fs::write(backups.join(timed_name(now, sequence)), b"existing").expect("timed backup");
    }

    let error = service
        .backup_now()
        .expect_err("every same-day destination is occupied");

    let mut state = service
        .snapshot()
        .expect("state stays readable after a failure");
    state.apply_started();
    assert!(state.running);
    state.apply_failure(error.to_string());

    assert!(!state.running, "a failure must end the running state");
    assert!(state
        .error
        .as_deref()
        .is_some_and(|message| message.contains("already exists")));
    assert!(state.last_backup.is_some(), "the old backup is still shown");
    assert!(
        temporary_names(&backups).is_empty(),
        "a failed backup must not leave a temporary file"
    );

    // The error is non-blocking: a later read and the daily check still work.
    assert!(service.daily_check().expect("daily check").is_none());
    assert_eq!(service.snapshot().expect("snapshot").retention, 14);
}

#[test]
fn the_daily_sweep_uses_wall_clock_not_the_injected_clock() {
    let home = tempfile::tempdir().expect("tempdir");
    let future = local_instant(2030, Month::January, 1, 12, 0);
    let (service, _clock) = service(home.path(), future);
    let backups = service.backup_dir();
    std::fs::create_dir_all(&backups).expect("backups dir");
    // A backup name for the injected future day makes the daily check a no-op;
    // the only operation left is the stale-temp sweep.
    std::fs::write(backups.join(date_name(future)), b"existing").expect("future backup");
    let fresh = backups.join(".lestuds-backup-999-0.tmp");
    std::fs::write(&fresh, b"fresh").expect("fresh temp");

    assert!(service.daily_check().expect("daily check").is_none());
    assert!(
        fresh.is_file(),
        "a future injected clock must not age a live temporary copy"
    );
}

#[test]
fn a_settings_refresh_loads_a_backup_created_outside_the_app() {
    let home = tempfile::tempdir().expect("tempdir");
    let now = local_instant(2026, Month::December, 1, 10, 0);
    let (app, _clock) = service(home.path(), now);
    let mut state = app.snapshot().expect("snapshot");
    assert!(state.last_backup.is_none());

    // A second service over the same home models `lestuds backup` running while
    // the app is open on another view.
    let (external, _external_clock) = service(home.path(), now);
    external.backup_now().expect("external backup");

    app.refresh_state(&mut state).expect("refresh");
    assert!(
        state.last_backup.is_some(),
        "opening Settings sees the CLI backup"
    );

    // A refresh must not cancel a backup that is already running.
    state.apply_started();
    app.refresh_state(&mut state)
        .expect("refresh while running");
    assert!(state.running);
}

#[test]
fn a_per_minute_probe_runs_once_per_day_and_respects_the_running_flag() {
    let home = tempfile::tempdir().expect("tempdir");
    let first_day = local_instant(2026, Month::December, 1, 9, 0);
    let (service, clock) = service(home.path(), first_day);
    let mut state = service.snapshot().expect("snapshot");

    let first = service
        .run_due(&mut state)
        .expect("probe")
        .expect("a backup is due on the first probe");
    assert_eq!(file_name(&first.backup.path), "lestuds-2026-12-01.db");
    assert!(!state.running);
    assert_eq!(state.last_backup_label(label_now()), "Today");

    assert!(
        service
            .run_due(&mut state)
            .expect("same-day probe")
            .is_none(),
        "later probes the same day are cheap no-ops"
    );

    // A probe must not start a second run while one is running.
    clock.set(local_instant(2026, Month::December, 2, 9, 0));
    state.apply_started();
    assert!(service
        .run_due(&mut state)
        .expect("probe while running")
        .is_none());
    assert!(state.running, "the probe leaves the running flag alone");
    let backups = std::fs::read_dir(service.backup_dir()).expect("read backups");
    assert_eq!(backups.count(), 1, "no backup ran under the guard");

    // Once the run finishes the next local day is backed up exactly once.
    state.running = false;
    let second = service
        .run_due(&mut state)
        .expect("probe")
        .expect("the new local day is due");
    assert_eq!(file_name(&second.backup.path), "lestuds-2026-12-02.db");
    assert!(service
        .run_due(&mut state)
        .expect("same-day probe")
        .is_none());
}

#[test]
fn a_refresh_while_running_cannot_clobber_the_newest_backup() {
    let home = tempfile::tempdir().expect("tempdir");
    let now = local_instant(2026, Month::December, 1, 10, 0);
    let (app, _clock) = service(home.path(), now);
    let mut state = app.snapshot().expect("snapshot");

    // Start the card with an external backup, then mark a manual run in flight.
    let (external, _external_clock) = service(home.path(), now);
    external.backup_now().expect("external backup");
    app.refresh_state(&mut state).expect("initial refresh");
    let before = state.last_backup.clone().expect("last backup");
    state.apply_started();

    // Another backup lands while the manual run is still marked running. A
    // refresh must not replace the card's authoritative entry with it.
    let later = now + time::Duration::minutes(1);
    let (other, _other_clock) = service(home.path(), later);
    other.backup_now().expect("concurrent backup");
    app.refresh_state(&mut state)
        .expect("refresh while running");

    assert!(state.running);
    assert_eq!(
        state.last_backup,
        Some(before),
        "a stale listing must not clobber the running backup"
    );
}

#[test]
fn a_prune_warning_is_shown_without_losing_the_backup() {
    let now = local_instant(2026, Month::December, 1, 10, 0);
    let mut state = BackupState::default();
    let run = BackupRun {
        backup: BackupInfo {
            path: PathBuf::from("lestuds-2026-12-01.db"),
            created_at: now,
            size_bytes: 1,
            has_time: false,
            sequence: 0,
        },
        pruned: 0,
        warning: Some(StoreError::Io(io::Error::other("prune failed"))),
    };

    state.apply_run(&run);
    assert!(!state.running);
    assert!(
        state.error.is_none(),
        "a prune warning is not a backup failure"
    );
    assert!(state
        .warning
        .as_deref()
        .is_some_and(|warning| warning.contains("prune failed")));
    assert_eq!(state.last_backup_label(label_now()), "Today");
}

#[test]
fn a_due_run_marks_running_before_the_backup_and_finish_merges_it() {
    let home = tempfile::tempdir().expect("tempdir");
    let now = local_instant(2026, Month::December, 1, 9, 0);
    let (service, _clock) = service(home.path(), now);
    let mut state = service.snapshot().expect("snapshot");

    assert!(state.claim_due(true));
    assert!(
        state.running,
        "the card is visibly running before the blocking backup starts"
    );
    assert!(
        !state.claim_due(true),
        "a second due claim must not start an overlapping run"
    );

    let result = service.daily_check();
    assert!(matches!(result, Ok(Some(_))), "the claimed day backs up");
    state.finish_due(&result);

    assert!(!state.running);
    assert_eq!(state.last_backup_label(label_now()), "Today");
    assert!(state.error.is_none());
    assert!(state.warning.is_none());
}

#[test]
fn run_due_is_a_no_op_while_a_run_owns_the_card() {
    let home = tempfile::tempdir().expect("tempdir");
    let now = local_instant(2026, Month::December, 1, 9, 0);
    let (service, _clock) = service(home.path(), now);
    let mut state = service.snapshot().expect("snapshot");
    state.apply_started();

    assert!(
        service.run_due(&mut state).expect("guarded run").is_none(),
        "the running guard must refuse the whole due sequence"
    );
    assert!(state.running, "the owner's flag is left alone");
    assert!(
        !service.backup_dir().exists(),
        "no directory IO or backup may happen under the guard"
    );
}

#[test]
fn a_stale_refresh_cannot_clobber_a_running_backup() {
    let home = tempfile::tempdir().expect("tempdir");
    let now = local_instant(2026, Month::December, 1, 10, 0);
    let (app, _clock) = service(home.path(), now);
    let mut state = app.snapshot().expect("snapshot");

    // Load a first external backup, then let a run own the card.
    let (external, _external_clock) = service(home.path(), now);
    external.backup_now().expect("first external backup");
    app.refresh_state(&mut state).expect("initial refresh");
    let owned = state.last_backup.clone().expect("owned backup");
    state.apply_started();

    // A second backup lands while the card is running. Taking that listing is
    // fine, but applying it must not replace the entry the run owns.
    let later = now + time::Duration::minutes(1);
    let (other, _other_clock) = service(home.path(), later);
    other.backup_now().expect("concurrent backup");
    let during_run = app.snapshot().expect("snapshot taken during the run");

    assert!(
        !state.apply_refresh(&during_run),
        "a refresh while running is refused"
    );
    assert!(state.running, "the running flag is preserved");
    assert_eq!(
        state.last_backup,
        Some(owned),
        "the running backup remains authoritative"
    );
}

#[test]
fn refresh_state_checks_running_before_touching_the_directory() {
    let home = tempfile::tempdir().expect("tempdir");
    let now = local_instant(2026, Month::December, 1, 10, 0);
    let (service, _clock) = service(home.path(), now);

    // Replace the backup directory with a file so any directory read fails.
    let backups = service.backup_dir();
    std::fs::create_dir_all(&backups).expect("backups dir");
    std::fs::remove_dir(&backups).expect("remove backups dir");
    std::fs::write(&backups, b"not a directory").expect("blocking file");

    let mut running = BackupState::default();
    running.apply_started();
    assert!(
        service.refresh_state(&mut running).is_ok(),
        "a running card must skip the directory read entirely"
    );
    assert!(running.running);

    let mut idle = BackupState::default();
    assert!(
        service.refresh_state(&mut idle).is_err(),
        "the blocking path proves an idle refresh would have done IO"
    );
}
