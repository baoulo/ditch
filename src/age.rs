//! How long ago a project was last worked on, for `--min-age-days`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rayon::prelude::*;
use walkdir::WalkDir;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The newest modification time of any file under `project`, build output
/// included, so a build or test run counts as use. `.git` is not counted,
/// because editors fetch in the background and would make every project look
/// active. Directories named in `exclude` are not counted either, the same as
/// the scan.
///
/// Returns `None` when the answer is in doubt: a directory or file time that
/// cannot be read (an unreadable part could hold the newest change), or no
/// files at all.
pub fn last_change(project: &Path, exclude: &[String]) -> Option<SystemTime> {
    let walk = WalkDir::new(project).into_iter().filter_entry(|entry| {
        let name = entry.file_name().to_string_lossy();
        entry.depth() == 0 || !(name == ".git" || exclude.iter().any(|e| *e == name))
    });
    let mut newest = None;
    for entry in walk {
        let entry = entry.ok()?;
        if entry.file_type().is_file() {
            let modified = entry.metadata().ok()?.modified().ok()?;
            newest = newest.max(Some(modified));
        }
    }
    newest
}

/// Keeps the matches whose project has not changed for at least `days` days.
/// A match's project is the directory it sits in, where its marker is. Returns
/// the matches that stay in the run and how many were left out.
///
/// A project whose last change cannot be read is left out, so a doubt never
/// leads to a delete. A change time in the future counts as recent.
pub fn only_idle(
    found: Vec<(PathBuf, String)>,
    days: u64,
    exclude: &[String],
    now: SystemTime,
) -> (Vec<(PathBuf, String)>, usize) {
    let span = Duration::from_secs(days.saturating_mul(DAY.as_secs()));
    let cutoff = now.checked_sub(span).unwrap_or(SystemTime::UNIX_EPOCH);

    let projects: HashSet<PathBuf> = found
        .iter()
        .filter_map(|(path, _)| path.parent().map(Path::to_path_buf))
        .collect();
    let idle: HashSet<PathBuf> = projects
        .into_par_iter()
        .filter(|project| last_change(project, exclude).is_some_and(|changed| changed < cutoff))
        .collect();

    let total = found.len();
    let kept: Vec<_> = found
        .into_iter()
        .filter(|(path, _)| path.parent().is_some_and(|project| idle.contains(project)))
        .collect();
    let left_out = total - kept.len();
    (kept, left_out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ditch-age-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn days_ago(days: u64) -> SystemTime {
        SystemTime::now() - DAY * days as u32
    }

    /// Writes a file and sets its modification time.
    fn write(path: PathBuf, modified: SystemTime) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "").unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(modified).unwrap();
    }

    fn close(a: SystemTime, b: SystemTime) -> bool {
        let gap = a
            .duration_since(b)
            .or_else(|_| b.duration_since(a))
            .unwrap();
        gap < Duration::from_secs(5)
    }

    #[test]
    fn newest_file_wins_and_build_output_counts() {
        let root = scratch("newest");
        write(root.join("Cargo.toml"), days_ago(90));
        write(root.join("src/main.rs"), days_ago(60));
        write(root.join("target/debug/app"), days_ago(3));
        let changed = last_change(&root, &[]).unwrap();
        assert!(close(changed, days_ago(3)));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn git_and_excluded_dirs_do_not_count() {
        let root = scratch("ignored");
        write(root.join("package.json"), days_ago(90));
        write(root.join(".git/FETCH_HEAD"), days_ago(0));
        write(root.join("data/dump.sql"), days_ago(0));
        let exclude = vec!["data".to_string()];
        let changed = last_change(&root, &exclude).unwrap();
        assert!(close(changed, days_ago(90)));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn no_files_means_unknown() {
        let root = scratch("empty");
        fs::create_dir_all(root.join("node_modules")).unwrap();
        assert_eq!(last_change(&root, &[]), None);
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_directory_means_unknown() {
        use std::os::unix::fs::PermissionsExt;
        let root = scratch("unreadable");
        write(root.join("package.json"), days_ago(90));
        write(root.join("db-data/ibdata1"), days_ago(0));
        fs::set_permissions(root.join("db-data"), fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read_dir(root.join("db-data")).is_ok(); // true when run as root
        let changed = last_change(&root, &[]);
        fs::set_permissions(root.join("db-data"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::remove_dir_all(&root).unwrap();
        if !readable {
            assert_eq!(changed, None);
        }
    }

    #[test]
    fn keeps_only_matches_in_idle_projects() {
        let root = scratch("filter");
        write(root.join("old/Cargo.toml"), days_ago(90));
        write(root.join("old/target/debug/app"), days_ago(80));
        write(root.join("busy/Cargo.toml"), days_ago(90));
        write(root.join("busy/src/lib.rs"), days_ago(2));
        write(root.join("busy/target/debug/app"), days_ago(80));
        let found = vec![
            (root.join("old/target"), "rust".to_string()),
            (root.join("busy/target"), "rust".to_string()),
        ];

        let (kept, left_out) = only_idle(found, 30, &[], SystemTime::now());
        assert_eq!(kept, [(root.join("old/target"), "rust".to_string())]);
        assert_eq!(left_out, 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_project_keeps_or_loses_all_its_matches_together() {
        let root = scratch("together");
        write(root.join("App.csproj"), days_ago(90));
        write(root.join("bin/App.dll"), days_ago(90));
        write(root.join("obj/cache"), days_ago(1));
        let found = vec![
            (root.join("bin"), "dotnet".to_string()),
            (root.join("obj"), "dotnet".to_string()),
        ];

        let (kept, left_out) = only_idle(found, 30, &[], SystemTime::now());
        assert!(kept.is_empty());
        assert_eq!(left_out, 2);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn unknown_or_future_change_is_never_idle() {
        let root = scratch("doubt");
        fs::create_dir_all(root.join("empty/node_modules")).unwrap();
        write(
            root.join("future/package.json"),
            SystemTime::now() + DAY * 30,
        );
        fs::create_dir_all(root.join("future/node_modules")).unwrap();
        let found = vec![
            (root.join("empty/node_modules"), "node".to_string()),
            (root.join("future/node_modules"), "node".to_string()),
        ];

        let (kept, left_out) = only_idle(found, 30, &[], SystemTime::now());
        assert!(kept.is_empty());
        assert_eq!(left_out, 2);
        fs::remove_dir_all(&root).unwrap();
    }
}
