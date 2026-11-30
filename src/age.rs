//! How long ago a project was last worked on, for `--min-age-days`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rayon::prelude::*;
use walkdir::WalkDir;

use crate::rules::Rule;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// What the age check needs to know besides the matches themselves.
pub struct Check<'a> {
    pub days: u64,
    /// The scan roots. A project never reaches above the root it was found in.
    pub roots: &'a [PathBuf],
    /// Every known rule, used only for its markers, to tell where a project is.
    pub rules: &'a [Rule],
    pub exclude: &'a [String],
}

/// The matches that stay in the run, and why the others were left out.
pub struct Filtered<T> {
    pub kept: Vec<T>,
    /// Matches left out because their project changed recently.
    pub recent: usize,
    /// Projects whose last change could not be worked out, by path.
    pub doubts: BTreeMap<PathBuf, Doubt>,
}

pub struct Doubt {
    pub reason: String,
    /// How many matches in this project were left out.
    pub matches: usize,
}

/// Keeps the matches whose project has not changed for at least `check.days`
/// days. All matches in one project stay or go together.
///
/// A project whose last change cannot be read is left out, so a doubt never
/// leads to a delete. A change time in the future counts as recent.
pub fn only_idle<T>(
    found: Vec<T>,
    path_of: impl Fn(&T) -> &Path,
    check: &Check,
    now: SystemTime,
) -> Filtered<T> {
    let span = Duration::from_secs(check.days.saturating_mul(DAY.as_secs()));
    let cutoff = now.checked_sub(span).unwrap_or(SystemTime::UNIX_EPOCH);

    let mut listings = HashMap::new();
    let projects: Vec<PathBuf> = found
        .iter()
        .map(|item| project_of(path_of(item), check, &mut listings))
        .collect();
    let changes = last_changes(&projects.iter().cloned().collect(), check.exclude);

    let mut filtered = Filtered {
        kept: Vec::new(),
        recent: 0,
        doubts: BTreeMap::new(),
    };
    for (item, project) in found.into_iter().zip(projects) {
        let change = changes
            .get(&project)
            .cloned()
            .unwrap_or_else(|| Err("the project was not walked".to_string()));
        match change {
            Ok(changed) if changed < cutoff => filtered.kept.push(item),
            Ok(_) => filtered.recent += 1,
            Err(reason) => {
                filtered
                    .doubts
                    .entry(project)
                    .or_insert(Doubt { reason, matches: 0 })
                    .matches += 1;
            }
        }
    }
    filtered
}

/// The directory whose age decides a match's fate.
///
/// It starts at the match's parent, where its marker is, and widens upward:
/// to every enclosing directory that holds a marker (a workspace root, a
/// parent module, or for a rule without markers such as `__pycache__`, the
/// project it sits in), and to the repository root holding `.git`. It stops at
/// the first repository root, so separate repositories under one directory are
/// judged apart, and it never goes above the scan root.
fn project_of(
    found: &Path,
    check: &Check,
    listings: &mut HashMap<PathBuf, Vec<String>>,
) -> PathBuf {
    let Some(start) = found.parent() else {
        return found.to_path_buf();
    };
    let root = check
        .roots
        .iter()
        .filter(|root| found.starts_with(root))
        .max_by_key(|root| root.components().count());

    let mut project = start;
    for dir in start.ancestors() {
        let names = listings
            .entry(dir.to_path_buf())
            .or_insert_with(|| list(dir));
        let has_marker = check
            .rules
            .iter()
            .any(|rule| !rule.markers.is_empty() && rule.has_marker(names));
        if has_marker || names.iter().any(|name| name == ".git") {
            project = dir;
        }
        if names.iter().any(|name| name == ".git") || Some(dir) == root.map(PathBuf::as_path) {
            break;
        }
    }
    project.to_path_buf()
}

fn list(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

type Change = Result<SystemTime, String>;

/// The newest change under each project. Projects nested in another project
/// are answered from the outer project's walk, so every file is read once.
fn last_changes(projects: &HashSet<PathBuf>, exclude: &[String]) -> HashMap<PathBuf, Change> {
    let tops: Vec<&PathBuf> = projects
        .iter()
        .filter(|project| !project.ancestors().skip(1).any(|a| projects.contains(a)))
        .collect();
    tops.into_par_iter()
        .flat_map_iter(|top| walk(top, projects, exclude))
        .collect()
}

struct Frame {
    path: PathBuf,
    newest: Option<SystemTime>,
    doubt: Option<String>,
}

/// Walks `top` once and returns the newest change of every project in it.
///
/// Files and directories count, build output included, so a build or test run
/// counts as use. `.git` is not counted, because editors fetch in the
/// background and would make every project look active. Directories named in
/// `exclude` are not counted either, the same as the scan. Symlinks are
/// followed, so a linked source directory counts; a symlink loop or a file
/// that vanished during the walk is passed over.
///
/// A project's answer is in doubt when anything in it could not be read,
/// because an unreadable part could hold the newest change.
fn walk(top: &Path, projects: &HashSet<PathBuf>, exclude: &[String]) -> Vec<(PathBuf, Change)> {
    let entries = WalkDir::new(top)
        .follow_links(true)
        .into_iter()
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            entry.depth() == 0 || !(name == ".git" || exclude.iter().any(|e| *e == name))
        });

    let mut out = Vec::new();
    // The open directories from `top` down to the current entry.
    let mut stack: Vec<Frame> = Vec::new();
    for entry in entries {
        let path = match &entry {
            Ok(entry) => entry.path(),
            Err(err) => err.path().unwrap_or(top),
        };
        while stack
            .last()
            .is_some_and(|frame| !path.starts_with(&frame.path))
        {
            close(&mut stack, projects, &mut out);
        }

        let (change, is_dir) = match &entry {
            Ok(entry) => (
                entry
                    .metadata()
                    .map_err(|err| err.to_string())
                    .and_then(changed),
                entry.file_type().is_dir(),
            ),
            Err(err) if passes_over(err) => continue,
            Err(err) => (Err(err.to_string()), false),
        };
        if is_dir {
            stack.push(Frame {
                path: path.to_path_buf(),
                newest: None,
                doubt: None,
            });
        }
        match stack.last_mut() {
            Some(frame) => match change {
                Ok(time) => frame.newest = frame.newest.max(Some(time)),
                Err(reason) => {
                    frame.doubt.get_or_insert(reason);
                }
            },
            // `top` itself could not be read.
            None => out.push((top.to_path_buf(), change)),
        }
    }
    while !stack.is_empty() {
        close(&mut stack, projects, &mut out);
    }
    out
}

/// Pops the innermost open directory, passes its result to the one around it,
/// and records it when it is a project.
fn close(stack: &mut Vec<Frame>, projects: &HashSet<PathBuf>, out: &mut Vec<(PathBuf, Change)>) {
    let frame = stack.pop().expect("close is only called with open frames");
    if let Some(parent) = stack.last_mut() {
        parent.newest = parent.newest.max(frame.newest);
        if parent.doubt.is_none() {
            parent.doubt.clone_from(&frame.doubt);
        }
    }
    if projects.contains(&frame.path) {
        let change = match (frame.doubt, frame.newest) {
            (Some(reason), _) => Err(reason),
            (None, Some(time)) => Ok(time),
            (None, None) => Err("no change time could be read".to_string()),
        };
        out.push((frame.path, change));
    }
}

fn passes_over(err: &walkdir::Error) -> bool {
    err.loop_ancestor().is_some()
        || err
            .io_error()
            .is_some_and(|err| err.kind() == io::ErrorKind::NotFound)
}

/// The latest of the times that say when an entry was last touched. Copies
/// made with `cp -a`, unpacked archives and installed packages keep old
/// modification times, but their creation and status-change times are new.
fn changed(meta: fs::Metadata) -> Result<SystemTime, String> {
    let modified = meta.modified().map_err(|err| err.to_string())?;
    let mut newest = modified.max(meta.created().unwrap_or(modified));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(secs), Ok(nanos)) = (
            u64::try_from(meta.ctime()),
            u32::try_from(meta.ctime_nsec()),
        ) {
            newest = newest.max(SystemTime::UNIX_EPOCH + Duration::new(secs, nanos));
        }
    }
    Ok(newest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules;
    use std::fs::File;
    use std::sync::LazyLock;

    // Writing a file sets its creation and status-change times to the real
    // present, and those cannot be set back. So the tests judge from a "now" a
    // year ahead: those times are then a year old, and a file's modification
    // time, set relative to that "now", decides its age.
    static NOW: LazyLock<SystemTime> = LazyLock::new(|| SystemTime::now() + DAY * 365);

    fn days_ago(days: u32) -> SystemTime {
        *NOW - DAY * days
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ditch-age-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Writes a file and sets its modification time.
    fn write(path: PathBuf, modified: SystemTime) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "").unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(modified).unwrap();
    }

    /// Runs the 30-day check on `found` under `root`, judged from `now`, then
    /// removes `root`. Returns the kept paths relative to `root`, how many were
    /// recent, and the doubtful projects relative to `root`.
    fn idle_from(
        root: &Path,
        found: &[&str],
        now: SystemTime,
    ) -> (Vec<String>, usize, Vec<String>) {
        let rules = rules::builtin_rules();
        let roots = [root.to_path_buf()];
        let check = Check {
            days: 30,
            roots: &roots,
            rules: &rules,
            exclude: &["data".to_string()],
        };
        let found: Vec<PathBuf> = found.iter().map(|path| root.join(path)).collect();
        let filtered = only_idle(found, |path| path, &check, now);
        fs::remove_dir_all(root).unwrap();
        let relative = |path: &Path| {
            let parts: Vec<_> = path
                .strip_prefix(root)
                .unwrap()
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            parts.join("/")
        };
        let kept = filtered.kept.iter().map(|path| relative(path)).collect();
        let doubts = filtered.doubts.keys().map(|path| relative(path)).collect();
        (kept, filtered.recent, doubts)
    }

    fn idle(root: &Path, found: &[&str]) -> (Vec<String>, usize, Vec<String>) {
        idle_from(root, found, *NOW)
    }

    #[test]
    fn keeps_only_matches_in_idle_projects() {
        let root = scratch("filter");
        write(root.join("old/Cargo.toml"), days_ago(90));
        write(root.join("old/target/debug/app"), days_ago(80));
        write(root.join("busy/Cargo.toml"), days_ago(90));
        write(root.join("busy/src/lib.rs"), days_ago(2));
        write(root.join("busy/target/debug/app"), days_ago(80));
        let (kept, recent, doubts) = idle(&root, &["old/target", "busy/target"]);
        assert_eq!(kept, ["old/target"]);
        assert_eq!(recent, 1);
        assert!(doubts.is_empty());
    }

    #[test]
    fn build_output_counts_as_use() {
        let root = scratch("build");
        write(root.join("app/Cargo.toml"), days_ago(90));
        write(root.join("app/target/debug/app"), days_ago(3));
        assert_eq!(idle(&root, &["app/target"]).1, 1);
    }

    #[test]
    fn git_and_excluded_dirs_do_not_count() {
        let root = scratch("ignored");
        write(root.join("web/package.json"), days_ago(90));
        write(root.join("web/node_modules/x/index.js"), days_ago(90));
        write(root.join("web/.git/FETCH_HEAD"), days_ago(0));
        write(root.join("web/data/dump.sql"), days_ago(0));
        assert_eq!(idle(&root, &["web/node_modules"]).0, ["web/node_modules"]);
    }

    #[test]
    fn a_project_keeps_or_loses_all_its_matches_together() {
        let root = scratch("together");
        write(root.join("app/App.csproj"), days_ago(90));
        write(root.join("app/bin/App.dll"), days_ago(90));
        write(root.join("app/obj/cache"), days_ago(1));
        let (kept, recent, _) = idle(&root, &["app/bin", "app/obj"]);
        assert!(kept.is_empty());
        assert_eq!(recent, 2);
    }

    #[test]
    fn markerless_matches_are_judged_by_the_project_around_them() {
        let root = scratch("pycache");
        write(root.join("proj/pyproject.toml"), days_ago(90));
        write(root.join("proj/src/app/main.py"), days_ago(1));
        write(root.join("proj/src/util/helpers.py"), days_ago(60));
        write(
            root.join("proj/src/util/__pycache__/helpers.pyc"),
            days_ago(60),
        );
        write(root.join("loose/__pycache__/a.pyc"), days_ago(60));
        let (kept, recent, _) = idle(&root, &["proj/src/util/__pycache__", "loose/__pycache__"]);
        assert_eq!(kept, ["loose/__pycache__"]);
        assert_eq!(recent, 1);
    }

    #[test]
    fn a_workspace_member_is_judged_with_its_workspace() {
        let root = scratch("workspace");
        write(root.join("repo/.git/HEAD"), days_ago(90));
        write(root.join("repo/package.json"), days_ago(90));
        write(root.join("repo/src/index.js"), days_ago(1));
        write(root.join("repo/packages/legacy/package.json"), days_ago(90));
        write(
            root.join("repo/packages/legacy/node_modules/x/i.js"),
            days_ago(90),
        );
        assert_eq!(idle(&root, &["repo/packages/legacy/node_modules"]).1, 1);
    }

    #[test]
    fn separate_repositories_are_judged_apart() {
        let root = scratch("repos");
        write(root.join("package.json"), days_ago(90));
        write(root.join("notes.md"), days_ago(1));
        write(root.join("old/.git/HEAD"), days_ago(90));
        write(root.join("old/Cargo.toml"), days_ago(90));
        write(root.join("old/target/debug/app"), days_ago(90));
        write(root.join("busy/.git/HEAD"), days_ago(90));
        write(root.join("busy/Cargo.toml"), days_ago(1));
        write(root.join("busy/target/debug/app"), days_ago(90));
        let (kept, recent, _) = idle(&root, &["old/target", "busy/target"]);
        assert_eq!(kept, ["old/target"]);
        assert_eq!(recent, 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_with_old_modification_times_is_recent() {
        let root = scratch("copied");
        write(root.join("web/package.json"), days_ago(400));
        write(root.join("web/node_modules/x/index.js"), days_ago(400));
        // `cp -a` and `tar` set directory times back too.
        for dir in ["web/node_modules/x", "web/node_modules", "web"] {
            File::open(root.join(dir))
                .unwrap()
                .set_modified(days_ago(400))
                .unwrap();
        }
        // Judged from the real present, the files were created moments ago.
        let (kept, recent, _) = idle_from(&root, &["web/node_modules"], SystemTime::now());
        assert!(kept.is_empty());
        assert_eq!(recent, 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_source_directory_counts() {
        let root = scratch("linked");
        let elsewhere = scratch("linked-src");
        write(elsewhere.join("main.rs"), days_ago(1));
        write(root.join("app/Cargo.toml"), days_ago(90));
        write(root.join("app/target/debug/app"), days_ago(90));
        std::os::unix::fs::symlink(&elsewhere, root.join("app/src")).unwrap();
        let recent = idle(&root, &["app/target"]).1;
        fs::remove_dir_all(&elsewhere).unwrap();
        assert_eq!(recent, 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_loop_or_broken_link_is_passed_over() {
        let root = scratch("loop");
        write(root.join("app/Cargo.toml"), days_ago(90));
        write(root.join("app/target/debug/app"), days_ago(90));
        std::os::unix::fs::symlink(root.join("app"), root.join("app/self")).unwrap();
        std::os::unix::fs::symlink(root.join("gone"), root.join("app/broken")).unwrap();
        assert_eq!(idle(&root, &["app/target"]).0, ["app/target"]);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_directory_is_a_named_doubt() {
        use std::os::unix::fs::PermissionsExt;
        let root = scratch("unreadable");
        write(root.join("web/package.json"), days_ago(90));
        write(root.join("web/node_modules/x/index.js"), days_ago(90));
        write(root.join("web/db/ibdata1"), days_ago(90));
        let db = root.join("web/db");
        fs::set_permissions(&db, fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read_dir(&db).is_ok(); // true when run as root
        let rules = rules::builtin_rules();
        let roots = [root.clone()];
        let check = Check {
            days: 30,
            roots: &roots,
            rules: &rules,
            exclude: &[],
        };
        let filtered = only_idle(vec![root.join("web/node_modules")], |p| p, &check, *NOW);
        fs::set_permissions(&db, fs::Permissions::from_mode(0o755)).unwrap();
        fs::remove_dir_all(&root).unwrap();
        if !readable {
            assert!(filtered.kept.is_empty());
            let doubt = &filtered.doubts[&root.join("web")];
            assert_eq!(doubt.matches, 1);
            assert!(doubt.reason.contains("db"), "{}", doubt.reason);
        }
    }

    #[test]
    fn future_change_is_never_idle() {
        let root = scratch("future");
        write(root.join("web/package.json"), *NOW + DAY * 30);
        fs::create_dir_all(root.join("web/node_modules")).unwrap();
        let (kept, recent, _) = idle(&root, &["web/node_modules"]);
        assert!(kept.is_empty());
        assert_eq!(recent, 1);
    }

    #[test]
    fn nested_projects_each_get_an_answer() {
        let root = scratch("nested");
        write(root.join("Cargo.toml"), days_ago(90));
        write(root.join("crates/a/Cargo.toml"), days_ago(90));
        let projects: HashSet<PathBuf> = [root.clone(), root.join("crates/a")].into();
        let changes = last_changes(&projects, &[]);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(changes.len(), 2);
        assert!(changes.values().all(Result::is_ok));
    }
}
