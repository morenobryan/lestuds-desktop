//! One-time move of the library out of the App Group container.
//!
//! Early builds kept `lestuds.db` (with its `-wal` and `-shm`) and `config.json` in the shared
//! container. A file lock held there when iOS suspends the app gets it killed (0xdead10cc), so
//! the library now lives in the app's private data home and only `captures/` and `widget.json`
//! stay shared.

use std::io;
use std::path::Path;

use lestuds_store::paths;

const CONFIG: &str = "config.json";

/// Move the library from `shared` to `data_home` when `shared` has a database and `data_home`
/// has none. A no-op when both are the same directory. Best effort: if the move fails the
/// originals stay where they were, no partial copy is left, and the next launch tries again.
pub fn from_shared(shared: &Path, data_home: &Path) {
    if shared == data_home {
        return;
    }
    let (old_db, new_db) = (
        paths::database_path(shared),
        paths::database_path(data_home),
    );
    if !old_db.exists() || new_db.exists() {
        return;
    }
    let Some(db) = old_db.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    // The database goes last: its presence is the marker that the move finished.
    let names = [
        CONFIG.to_owned(),
        format!("{db}-wal"),
        format!("{db}-shm"),
        db.to_owned(),
    ];
    let present: Vec<&String> = names
        .iter()
        .filter(|name| shared.join(name).exists())
        .collect();
    let staged = |name: &str| data_home.join(format!("{name}.migrating"));
    if stage(shared, &present, &staged).is_err() {
        for name in &present {
            let _ = std::fs::remove_file(staged(name));
        }
        return;
    }
    for name in &present {
        let to = data_home.join(name);
        // A config already in the private home wins; the staged copy is dropped.
        let result = if name.as_str() == CONFIG && to.exists() {
            std::fs::remove_file(staged(name))
        } else {
            std::fs::rename(staged(name), &to)
        };
        if result.is_err() {
            return;
        }
    }
    for name in &present {
        let _ = std::fs::remove_file(shared.join(name));
    }
}

fn stage(
    shared: &Path,
    present: &[&String],
    staged: &dyn Fn(&str) -> std::path::PathBuf,
) -> io::Result<()> {
    for name in present {
        std::fs::copy(shared.join(name), staged(name))?;
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::from_shared;

    fn write(dir: &std::path::Path, name: &str, body: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), body).unwrap();
    }

    fn read(dir: &std::path::Path, name: &str) -> Option<String> {
        std::fs::read_to_string(dir.join(name)).ok()
    }

    #[test]
    fn moves_the_database_with_its_log_and_config() {
        let dir = tempfile::tempdir().unwrap();
        let (shared, home) = (dir.path().join("shared"), dir.path().join("home"));
        std::fs::create_dir_all(&home).unwrap();
        for (name, body) in [
            ("lestuds.db", "db"),
            ("lestuds.db-wal", "wal"),
            ("lestuds.db-shm", "shm"),
            ("config.json", "cfg"),
            ("widget.json", "widget"),
        ] {
            write(&shared, name, body);
        }
        from_shared(&shared, &home);
        assert_eq!(read(&home, "lestuds.db").as_deref(), Some("db"));
        assert_eq!(read(&home, "lestuds.db-wal").as_deref(), Some("wal"));
        assert_eq!(read(&home, "lestuds.db-shm").as_deref(), Some("shm"));
        assert_eq!(read(&home, "config.json").as_deref(), Some("cfg"));
        for name in [
            "lestuds.db",
            "lestuds.db-wal",
            "lestuds.db-shm",
            "config.json",
        ] {
            assert!(!shared.join(name).exists(), "{name} stays behind");
        }
        // What the extensions use is not the library's business.
        assert_eq!(read(&shared, "widget.json").as_deref(), Some("widget"));
        assert!(!home.join("lestuds.db.migrating").exists());
    }

    #[test]
    fn leaves_an_existing_private_library_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (shared, home) = (dir.path().join("shared"), dir.path().join("home"));
        write(&shared, "lestuds.db", "old");
        write(&home, "lestuds.db", "new");
        from_shared(&shared, &home);
        assert_eq!(read(&home, "lestuds.db").as_deref(), Some("new"));
        assert_eq!(read(&shared, "lestuds.db").as_deref(), Some("old"));
    }

    #[test]
    fn does_nothing_when_both_are_the_same_directory() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "lestuds.db", "db");
        from_shared(dir.path(), dir.path());
        assert_eq!(read(dir.path(), "lestuds.db").as_deref(), Some("db"));
    }

    #[test]
    fn a_library_in_the_shared_directory_opens_from_the_private_home() {
        use crate::MobileCore;
        let dir = tempfile::tempdir().unwrap();
        let (shared, home) = (dir.path().join("shared"), dir.path().join("home"));
        // An earlier build: the library lives in the shared directory.
        let old = MobileCore::open(shared.clone(), shared.clone(), Box::new(|| {})).unwrap();
        let lane = old.call_json(r#"{"type":"createLane","name":"Kept"}"#);
        old.close();
        assert!(lane.contains("ok"));
        let core = MobileCore::open(home.clone(), shared.clone(), Box::new(|| {})).unwrap();
        let lanes = core.call_json(r#"{"type":"lanes"}"#);
        assert!(lanes.contains("Kept"), "{lanes}");
        core.close();
        assert!(home.join("lestuds.db").exists());
        assert!(!shared.join("lestuds.db").exists());
    }
}
