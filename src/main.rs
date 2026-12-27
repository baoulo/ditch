mod age;
mod rules;

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;

use clap::Parser;
use rayon::prelude::*;
use unicode_width::UnicodeWidthStr;
use walkdir::WalkDir;

use rules::Rule;

/// Recursively find development projects and delete their build output.
#[derive(Parser)]
#[command(version, after_help = "Supported kinds: run with --list-kinds")]
struct Cli {
    /// Directories to scan (defaults to the current directory)
    paths: Vec<PathBuf>,

    /// Only report what would be deleted and how much space it would free
    #[arg(short = 'n', long)]
    dry_run: bool,

    /// Delete without asking for confirmation
    #[arg(short, long)]
    yes: bool,

    /// Only clean these project kinds (comma separated, e.g. rust,elixir)
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,

    /// Skip these project kinds (comma separated, e.g. node)
    #[arg(long, value_delimiter = ',')]
    skip: Vec<String>,

    /// Also clean the opt-in rules of these kinds (comma separated: php, go,
    /// ruby, terraform, node for dist). They can delete files that do not come
    /// back, so check a dry run first
    #[arg(long, value_delimiter = ',')]
    include: Vec<String>,

    /// Directory names to never descend into (comma separated)
    #[arg(long, value_delimiter = ',')]
    exclude: Vec<String>,

    /// Hide entries smaller than this many megabytes
    #[arg(long, default_value_t = 0.0)]
    min_size_mb: f64,

    /// Leave projects alone that changed in the last N days (0 checks nothing)
    #[arg(long, value_name = "N", default_value_t = 0)]
    min_age_days: u64,

    /// List the supported project kinds and what they clean, then exit
    #[arg(long)]
    list_kinds: bool,

    /// Load extra rules from this file instead of ./ditch.toml
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
}

struct Target {
    path: PathBuf,
    kind: String,
    size: u64,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    let user_rules = match user_rules(cli.config.as_deref()) {
        Ok(rules) => rules,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };
    let mut rules = rules::builtin_rules();
    rules.extend(user_rules);

    if cli.list_kinds {
        let width = kind_width(rules.iter().map(|r| r.kind.as_str()));
        for rule in &rules {
            let markers = if rule.markers.is_empty() {
                "(anywhere)".to_string()
            } else {
                rule.markers.join(", ")
            };
            let opt_in = if rule.opt_in {
                format!("  (opt-in: --include {})", rule.kind)
            } else {
                String::new()
            };
            println!(
                "{} {} -> {}{opt_in}",
                pad(&rule.kind, width),
                pad(&markers, 45),
                rule.dirs.join(", ")
            );
        }
        return ExitCode::SUCCESS;
    }

    let known = rules::kinds_of(&rules);
    for k in cli.only.iter().chain(&cli.skip).chain(&cli.include) {
        if !known.iter().any(|kind| kind == k) {
            eprintln!("error: unknown kind '{k}' (known: {})", known.join(", "));
            return ExitCode::FAILURE;
        }
    }
    let active = active_rules(&rules, &cli.only, &cli.skip, &cli.include);
    for kind in needs_include(&rules, &cli.only, &cli.include) {
        eprintln!("note: {kind} is off by default; add --include {kind} to clean it");
    }

    let roots = if cli.paths.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        cli.paths.clone()
    };

    eprintln!("Scanning...");
    let mut found = Vec::new();
    for root in &roots {
        if !root.is_dir() {
            eprintln!("warning: {} is not a directory, skipping", root.display());
            continue;
        }
        scan(root, &active, &cli.exclude, &mut found);
    }

    // Sizes come first, so the age check only reports on directories that
    // --min-size-mb would keep.
    let min_size = (cli.min_size_mb * 1024.0 * 1024.0) as u64;
    let mut targets: Vec<Target> = found
        .into_par_iter()
        .map(|(path, kind)| Target {
            size: dir_size(&path),
            path,
            kind,
        })
        .filter(|t| t.size >= min_size)
        .collect();

    if cli.min_age_days > 0 && !targets.is_empty() {
        let check = age::Check {
            days: cli.min_age_days,
            roots: &roots,
            rules: &rules,
            exclude: &cli.exclude,
        };
        let filtered = age::only_idle(targets, |t| &t.path, &check, SystemTime::now());
        report_left_out(&filtered, cli.min_age_days);
        targets = filtered.kept;
    }
    targets.sort_by_key(|t| std::cmp::Reverse(t.size));

    if targets.is_empty() {
        println!("Nothing to clean.");
        return ExitCode::SUCCESS;
    }

    let width = kind_width(targets.iter().map(|t| t.kind.as_str()));
    for t in &targets {
        println!(
            "{:>10}  {} {}",
            human(t.size),
            pad(&t.kind, width),
            t.path.display()
        );
    }
    print_summary(&targets, width);

    if cli.dry_run {
        println!("\nDry run: nothing was deleted.");
        return ExitCode::SUCCESS;
    }

    if !cli.yes && !confirm(targets.len()) {
        println!("Aborted.");
        return ExitCode::SUCCESS;
    }

    let results = delete(&targets);

    let mut freed = 0;
    let mut failures = 0;
    for (t, res) in results {
        match res {
            Ok(()) => freed += t.size,
            Err(e) => {
                failures += 1;
                eprintln!("failed to delete {}: {e}", t.path.display());
            }
        }
    }
    println!("\nFreed {}.", human(freed));
    if failures > 0 {
        eprintln!(
            "{failures} director{} could not be deleted.",
            if failures == 1 { "y" } else { "ies" }
        );
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// The rules a run uses. `--only` and `--skip` filter by kind. An opt-in rule
/// also needs its kind in `--include`, and `--skip` wins over `--include`.
fn active_rules<'a>(
    rules: &'a [Rule],
    only: &[String],
    skip: &[String],
    include: &[String],
) -> Vec<&'a Rule> {
    rules
        .iter()
        .filter(|r| only.is_empty() || only.contains(&r.kind))
        .filter(|r| !skip.contains(&r.kind))
        .filter(|r| !r.opt_in || include.contains(&r.kind))
        .collect()
}

/// Kinds named in `--only` that clean nothing, because all their rules are
/// opt-in and the kind is not in `--include`.
fn needs_include(rules: &[Rule], only: &[String], include: &[String]) -> Vec<String> {
    only.iter()
        .filter(|kind| !include.contains(kind))
        .filter(|kind| {
            let mut of_kind = rules.iter().filter(|r| &&r.kind == kind).peekable();
            of_kind.peek().is_some() && of_kind.all(|r| r.opt_in)
        })
        .cloned()
        .collect()
}

/// Deletes every target. A symlink inside a target is removed, not followed,
/// so whatever it points to survives.
fn delete(targets: &[Target]) -> Vec<(&Target, io::Result<()>)> {
    targets
        .par_iter()
        .map(|t| (t, fs::remove_dir_all(&t.path)))
        .collect()
}

/// Says which directories the age check left out and why.
fn report_left_out<T>(filtered: &age::Filtered<T>, min_age_days: u64) {
    let dirs = |n: usize| if n == 1 { "directory" } else { "directories" };
    if filtered.recent > 0 {
        let projects = if filtered.recent == 1 {
            "its project"
        } else {
            "their projects"
        };
        let days = match min_age_days {
            1 => "1 day".to_string(),
            n => format!("{n} days"),
        };
        eprintln!(
            "Leaving {} {} alone: {projects} changed in the last {days}.",
            filtered.recent,
            dirs(filtered.recent)
        );
    }
    for (project, doubt) in &filtered.doubts {
        eprintln!(
            "Leaving {} {} in {} alone: could not tell when it last changed ({}).",
            doubt.matches,
            dirs(doubt.matches),
            project.display(),
            doubt.reason
        );
    }
}

fn user_rules(config: Option<&Path>) -> Result<Vec<Rule>, String> {
    let path = match config {
        Some(path) => {
            if !path.is_file() {
                return Err(format!("config file not found: {}", path.display()));
            }
            path.to_path_buf()
        }
        None => {
            let default = PathBuf::from("ditch.toml");
            if !default.is_file() {
                return Ok(Vec::new());
            }
            default
        }
    };
    rules::load_rules(&path)
}

/// Walks `dir` looking for build output directories. Does not follow symlinks
/// and does not descend into directories it has marked for deletion.
fn scan(dir: &Path, rules: &[&Rule], exclude: &[String], out: &mut Vec<(PathBuf, String)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let entries: Vec<_> = entries.flatten().collect();
    let names: Vec<String> = entries
        .iter()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();

    for (entry, name) in entries.iter().zip(&names) {
        // file_type() does not follow symlinks, so symlinked dirs are skipped.
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_dir() || name == ".git" || exclude.contains(name) {
            continue;
        }
        let path = entry.path();

        let matched = rules
            .iter()
            .find(|r| r.matches_dir(name) && r.has_marker(&names) && has_sentinel(r, &path));
        match matched {
            Some(rule) => out.push((path, rule.kind.clone())),
            // Dependency trees can be enormous, and what is inside belongs to
            // other packages; never walk into one we're not deleting.
            None if name == "node_modules" => {}
            None if name == "vendor" && has_dependency_manifest(&names) => {}
            None => scan(&path, rules, exclude, out),
        }
    }
}

/// A manifest whose dependency manager owns a `vendor/` beside it.
fn has_dependency_manifest(names: &[String]) -> bool {
    names
        .iter()
        .any(|n| matches!(n.as_str(), "composer.json" | "go.mod" | "Gemfile"))
}

fn has_sentinel(rule: &Rule, dir: &Path) -> bool {
    rule.sentinels.is_empty() || rule.sentinels.iter().any(|s| dir.join(s).exists())
}

/// Disk usage of a directory tree, counting hard-linked files once
/// (cargo hard-links binaries between `target/*/deps` and `target/*`).
fn dir_size(dir: &Path) -> u64 {
    let mut seen = HashSet::new();
    WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| !m.is_dir())
        .map(|m| disk_usage(&m, &mut seen))
        .sum()
}

#[cfg(unix)]
fn disk_usage(m: &fs::Metadata, seen: &mut HashSet<(u64, u64)>) -> u64 {
    use std::os::unix::fs::MetadataExt;
    if m.nlink() > 1 && !seen.insert((m.dev(), m.ino())) {
        return 0;
    }
    m.blocks() * 512
}

#[cfg(not(unix))]
fn disk_usage(m: &fs::Metadata, _seen: &mut HashSet<(u64, u64)>) -> u64 {
    m.len()
}

/// Column width for kind names, in terminal columns: at least 8, wider when a
/// kind needs it.
fn kind_width<'a>(kinds: impl Iterator<Item = &'a str>) -> usize {
    kinds.map(UnicodeWidthStr::width).max().unwrap_or(0).max(8)
}

/// `text` padded with spaces to `width` terminal columns. Rust's `{:<width$}`
/// counts chars, which misaligns wide (CJK) and combining characters.
fn pad(text: &str, width: usize) -> String {
    let fill = width.saturating_sub(text.width());
    format!("{text}{}", " ".repeat(fill))
}

fn print_summary(targets: &[Target], width: usize) {
    let mut by_kind: BTreeMap<&str, (usize, u64)> = BTreeMap::new();
    for t in targets {
        let e = by_kind.entry(t.kind.as_str()).or_default();
        e.0 += 1;
        e.1 += t.size;
    }
    println!();
    for (kind, (count, size)) in &by_kind {
        println!("{:>10}  {} ({count} dirs)", human(*size), pad(kind, width));
    }
    let total: u64 = targets.iter().map(|t| t.size).sum();
    println!(
        "{:>10}  {} ({} dirs)",
        human(total),
        pad("total", width),
        targets.len()
    );
}

fn confirm(count: usize) -> bool {
    print!("\nDelete these {count} directories? [y/N] ");
    let _ = io::stdout().flush();
    let mut answer = String::new();
    io::stdin().read_line(&mut answer).is_ok() && matches!(answer.trim(), "y" | "Y" | "yes")
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ditch-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: PathBuf) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }

    /// Scans `root` with the built-in rules that `keep` accepts. Paths come
    /// back relative to `root`, sorted. Leaves `root` in place.
    fn collect(
        root: &Path,
        keep: impl Fn(&Rule) -> bool,
        exclude: &[&str],
    ) -> Vec<(String, String)> {
        let rules = rules::builtin_rules();
        let refs: Vec<&Rule> = rules.iter().filter(|r| keep(r)).collect();
        let exclude: Vec<String> = exclude.iter().map(|e| e.to_string()).collect();
        let mut out = Vec::new();
        scan(root, &refs, &exclude, &mut out);
        let mut found: Vec<_> = out
            .into_iter()
            .map(|(path, kind)| {
                // Join components with `/` so the expected paths hold on Windows too.
                let relative = path.strip_prefix(root).unwrap();
                let parts: Vec<_> = relative
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect();
                (parts.join("/"), kind)
            })
            .collect();
        found.sort();
        found
    }

    /// Like `collect`, then removes `root`.
    fn scan_with(
        root: &Path,
        keep: impl Fn(&Rule) -> bool,
        exclude: &[&str],
    ) -> Vec<(String, String)> {
        let found = collect(root, keep, exclude);
        fs::remove_dir_all(root).unwrap();
        found
    }

    /// What a run without `--include` finds: every built-in rule but the
    /// opt-in ones.
    fn found(root: &Path) -> Vec<(String, String)> {
        scan_with(root, |r| !r.opt_in, &[])
    }

    fn by_default(r: &Rule) -> bool {
        !r.opt_in
    }

    fn everything(_: &Rule) -> bool {
        true
    }

    fn hit(path: &str, kind: &str) -> (String, String) {
        (path.to_string(), kind.to_string())
    }

    #[test]
    fn needs_the_marker_in_the_parent() {
        let root = scratch("marker");
        write(root.join("web/package.json"));
        write(root.join("web/node_modules/x/index.js"));
        write(root.join("loose/node_modules/x/index.js"));
        assert_eq!(found(&root), [hit("web/node_modules", "node")]);
    }

    #[test]
    fn rust_target_needs_a_sentinel() {
        let root = scratch("sentinel");
        write(root.join("built/Cargo.toml"));
        write(root.join("built/target/CACHEDIR.TAG"));
        write(root.join("hand-made/Cargo.toml"));
        write(root.join("hand-made/target/notes.txt"));
        assert_eq!(found(&root), [hit("built/target", "rust")]);
    }

    #[test]
    fn pycache_matches_without_a_marker() {
        let root = scratch("pycache");
        write(root.join("scripts/__pycache__/a.pyc"));
        assert_eq!(found(&root), [hit("scripts/__pycache__", "python")]);
    }

    #[test]
    fn suffix_marker_matches_a_project_file() {
        let root = scratch("suffix");
        write(root.join("app/App.csproj"));
        write(root.join("app/bin/App.dll"));
        write(root.join("app/obj/project.assets.json"));
        assert_eq!(
            found(&root),
            [hit("app/bin", "dotnet"), hit("app/obj", "dotnet")]
        );
    }

    #[test]
    fn does_not_descend_into_a_match() {
        let root = scratch("nested");
        write(root.join("Cargo.toml"));
        write(root.join("target/CACHEDIR.TAG"));
        write(root.join("target/pkg/package.json"));
        write(root.join("target/pkg/node_modules/x"));
        assert_eq!(found(&root), [hit("target", "rust")]);
    }

    #[test]
    fn skipped_node_modules_is_not_walked() {
        let root = scratch("skip-node");
        write(root.join("package.json"));
        write(root.join("node_modules/dep/__pycache__/a.pyc"));
        assert!(scan_with(&root, |r| r.kind != "node", &[]).is_empty());
    }

    #[test]
    fn never_enters_git_or_excluded_dirs() {
        let root = scratch("excluded");
        write(root.join(".git/hooks/__pycache__/a.pyc"));
        write(root.join("vendor/lib/__pycache__/a.pyc"));
        write(root.join("src/__pycache__/a.pyc"));
        assert_eq!(
            scan_with(&root, |_| true, &["vendor"]),
            [hit("src/__pycache__", "python")]
        );
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_symlinks() {
        let root = scratch("symlink");
        let elsewhere = scratch("symlink-target");
        write(elsewhere.join("__pycache__/a.pyc"));
        std::os::unix::fs::symlink(&elsewhere, root.join("linked")).unwrap();
        std::os::unix::fs::symlink(elsewhere.join("__pycache__"), root.join("__pycache__"))
            .unwrap();
        // Clean up before asserting, so a failure leaves nothing behind.
        let hits = found(&root);
        fs::remove_dir_all(&elsewhere).unwrap();
        assert!(hits.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn deleting_a_target_keeps_what_its_symlinks_point_to() {
        let root = scratch("delete-symlink");
        let elsewhere = scratch("delete-symlink-target");
        write(elsewhere.join("keep.txt"));
        write(root.join("__pycache__/a.pyc"));
        std::os::unix::fs::symlink(&elsewhere, root.join("__pycache__/linked-dir")).unwrap();
        std::os::unix::fs::symlink(elsewhere.join("keep.txt"), root.join("__pycache__/linked"))
            .unwrap();
        let targets = [Target {
            path: root.join("__pycache__"),
            kind: "python".to_string(),
            size: 0,
        }];
        let ok = delete(&targets).iter().all(|(_, res)| res.is_ok());
        let target_gone = !root.join("__pycache__").exists();
        let kept = elsewhere.join("keep.txt").exists();
        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&elsewhere).unwrap();
        assert!(ok && target_gone && kept);
    }

    #[test]
    fn added_ecosystems_match_their_project_files() {
        let root = scratch("ecosystems");
        write(root.join("php/composer.json"));
        write(root.join("php/vendor/pkg/x.php"));
        write(root.join("go/go.mod"));
        write(root.join("go/vendor/mod/x.go"));
        write(root.join("ocaml/dune-project"));
        write(root.join("ocaml/_build/default"));
        write(root.join("res/bsconfig.json"));
        write(root.join("res/_build/x"));
        write(root.join("res2/rescript.json"));
        write(root.join("res2/_build/x"));
        write(root.join("purs/spago.yaml"));
        write(root.join("purs/output/A"));
        write(root.join("clj/deps.edn"));
        write(root.join("clj/.cpcache/x"));
        write(root.join("clj/target/x"));
        write(root.join("rb/Gemfile"));
        write(root.join("rb/vendor/bundle/x"));
        write(root.join("cr/shard.yml"));
        write(root.join("cr/lib/dep"));
        write(root.join("nim/app.nimble"));
        write(root.join("nim/nimcache/x"));
        write(root.join("dub/dub.json"));
        write(root.join("dub/.dub/x"));
        let default = collect(&root, by_default, &[]);
        let all = collect(&root, everything, &[]);
        fs::remove_dir_all(&root).unwrap();
        let always = [
            hit("clj/.cpcache", "clojure"),
            hit("clj/target", "clojure"),
            hit("cr/lib", "crystal"),
            hit("dub/.dub", "d"),
            hit("nim/nimcache", "nim"),
            hit("ocaml/_build", "ocaml"),
            hit("purs/output", "purescript"),
            hit("res/_build", "rescript"),
            hit("res2/_build", "rescript"),
        ];
        assert_eq!(default, always);
        let mut with_opt_in = always.to_vec();
        with_opt_in.extend([
            hit("go/vendor", "go"),
            hit("php/vendor", "php"),
            hit("rb/vendor", "ruby"),
        ]);
        with_opt_in.sort();
        assert_eq!(all, with_opt_in);
    }

    #[test]
    fn shared_directory_names_follow_the_first_matching_rule() {
        let root = scratch("shared");
        write(root.join("java/build.gradle"));
        write(root.join("java/build/libs/app.jar"));
        write(root.join("gl/gleam.toml"));
        write(root.join("gl/build/dev/app"));
        write(root.join("ex/mix.exs"));
        write(root.join("ex/_build/dev"));
        write(root.join("erl/rebar.config"));
        write(root.join("erl/_build/default"));
        write(root.join("both/composer.json"));
        write(root.join("both/go.mod"));
        write(root.join("both/Gemfile"));
        write(root.join("both/vendor/x"));
        let default = collect(&root, by_default, &[]);
        let all = collect(&root, everything, &[]);
        fs::remove_dir_all(&root).unwrap();
        let always = [
            hit("erl/_build", "erlang"),
            hit("ex/_build", "elixir"),
            hit("gl/build", "gleam"),
            hit("java/build", "gradle"),
        ];
        assert_eq!(default, always);
        let mut with_opt_in = always.to_vec();
        with_opt_in.push(hit("both/vendor", "php"));
        with_opt_in.sort();
        assert_eq!(all, with_opt_in);
    }

    #[test]
    fn sbt_target_needs_build_sbt_in_its_parent() {
        let root = scratch("sbt");
        write(root.join("build.sbt"));
        write(root.join("target/scala-2.13"));
        write(root.join("sub/target/scala-2.13"));
        assert_eq!(found(&root), [hit("target", "scala")]);
    }

    #[test]
    fn node_dist_is_opt_in_and_build_and_out_stay() {
        let root = scratch("node-ext");
        write(root.join("package.json"));
        write(root.join("dist/app.js"));
        write(root.join(".output/server/index.mjs"));
        write(root.join(".angular/cache/x"));
        write(root.join("build/app.js"));
        write(root.join("out/app.js"));
        let default = collect(&root, by_default, &[]);
        let all = collect(&root, everything, &[]);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(default, [hit(".angular", "node"), hit(".output", "node")]);
        assert_eq!(
            all,
            [
                hit(".angular", "node"),
                hit(".output", "node"),
                hit("dist", "node"),
            ]
        );
    }

    #[test]
    fn python_removes_dot_venv_and_htmlcov() {
        let root = scratch("py-ext");
        write(root.join("pyproject.toml"));
        write(root.join(".venv/pyvenv.cfg"));
        write(root.join("htmlcov/index.html"));
        write(root.join("venv/pyvenv.cfg"));
        write(root.join("env/pyvenv.cfg"));
        assert_eq!(
            found(&root),
            [hit(".venv", "python"), hit("htmlcov", "python")]
        );
    }

    #[test]
    fn dotnet_removes_vs_and_test_results() {
        let root = scratch("dotnet-ext");
        write(root.join("App.csproj"));
        write(root.join(".vs/App/v17"));
        write(root.join("TestResults/a.trx"));
        assert_eq!(
            found(&root),
            [hit(".vs", "dotnet"), hit("TestResults", "dotnet")]
        );
    }

    #[test]
    fn docs_and_infra_match_their_project_files() {
        let root = scratch("docs-infra");
        write(root.join("hugo/hugo.toml"));
        write(root.join("hugo/public/index.html"));
        write(root.join("hugo-yaml/hugo.yaml"));
        write(root.join("hugo-yaml/public/index.html"));
        write(root.join("book/book.toml"));
        write(root.join("book/book/index.html"));
        write(root.join("sphinx/conf.py"));
        write(root.join("sphinx/_build/html/index.html"));
        write(root.join("jekyll/_config.yml"));
        write(root.join("jekyll/_site/index.html"));
        write(root.join("tf/main.tf"));
        write(root.join("tf/.terraform/providers/x"));
        write(root.join("pods/Podfile"));
        write(root.join("pods/Pods/A"));
        write(root.join("carthage/Cartfile"));
        write(root.join("carthage/Carthage/Build/A"));
        let default = collect(&root, by_default, &[]);
        let all = collect(&root, everything, &[]);
        fs::remove_dir_all(&root).unwrap();
        let always = [
            hit("book/book", "mdbook"),
            hit("carthage/Carthage", "carthage"),
            hit("hugo-yaml/public", "hugo"),
            hit("hugo/public", "hugo"),
            hit("jekyll/_site", "jekyll"),
            hit("pods/Pods", "cocoapods"),
            hit("sphinx/_build", "sphinx"),
        ];
        assert_eq!(default, always);
        let mut with_opt_in = always.to_vec();
        with_opt_in.push(hit("tf/.terraform", "terraform"));
        with_opt_in.sort();
        assert_eq!(all, with_opt_in);
    }

    #[test]
    fn meson_build_needs_a_sentinel() {
        let root = scratch("meson");
        write(root.join("ok/meson.build"));
        write(root.join("ok/build/meson-info/intro-buildoptions.json"));
        write(root.join("priv/meson.build"));
        write(root.join("priv/build/meson-private/build.dat"));
        write(root.join("bare/meson.build"));
        write(root.join("bare/build/compile_commands.json"));
        assert_eq!(
            found(&root),
            [hit("ok/build", "meson"), hit("priv/build", "meson")]
        );
    }

    #[test]
    fn game_projects_leave_source_and_player_output() {
        let root = scratch("games");
        write(root.join("godot/project.godot"));
        write(root.join("godot/.godot/imported/x"));
        write(root.join("unity/ProjectSettings/ProjectSettings.asset"));
        write(root.join("unity/Library/ArtifactDB"));
        write(root.join("unity/Temp/x"));
        write(root.join("unity/Assets/scene.unity"));
        write(root.join("unity/Build/player"));
        write(root.join("unreal/Game.uproject"));
        write(root.join("unreal/Binaries/Win64/x"));
        write(root.join("unreal/Intermediate/Build/x"));
        write(root.join("unreal/DerivedDataCache/x"));
        write(root.join("unreal/Saved/Logs/x"));
        write(root.join("unreal/Content/Map.umap"));
        assert_eq!(
            found(&root),
            [
                hit("godot/.godot", "godot"),
                hit("unity/Library", "unity"),
                hit("unity/Temp", "unity"),
                hit("unreal/Binaries", "unreal"),
                hit("unreal/DerivedDataCache", "unreal"),
                hit("unreal/Intermediate", "unreal"),
            ]
        );
    }

    #[test]
    fn vendor_beside_a_manifest_is_not_walked_when_left_alone() {
        let root = scratch("vendor-walk");
        // A package inside a plugin's vendor/ that ships its own node_modules.
        write(root.join("plugin/composer.json"));
        write(root.join("plugin/vendor/acme/ui/package.json"));
        write(root.join("plugin/vendor/acme/ui/node_modules/x/i.js"));
        write(root.join("gomod/go.mod"));
        write(root.join("gomod/vendor/m/__pycache__/a.pyc"));
        write(root.join("rails/Gemfile"));
        write(root.join("rails/vendor/tools/__pycache__/a.pyc"));
        let default = collect(&root, by_default, &[]);
        let with_php = collect(&root, |r| !r.opt_in || r.kind == "php", &[]);
        fs::remove_dir_all(&root).unwrap();
        assert!(default.is_empty(), "{default:?}");
        assert_eq!(with_php, [hit("plugin/vendor", "php")]);
    }

    #[test]
    fn vendor_without_a_project_file_is_still_walked() {
        let root = scratch("loose-vendor");
        write(root.join("vendor/pkg/__pycache__/a.pyc"));
        assert_eq!(found(&root), [hit("vendor/pkg/__pycache__", "python")]);
    }

    fn kinds(list: &[&str]) -> Vec<String> {
        list.iter().map(|k| k.to_string()).collect()
    }

    /// Kind and directories of each rule, for comparing rule selections.
    fn summary(rules: &[&Rule]) -> Vec<(String, Vec<String>)> {
        rules
            .iter()
            .map(|r| (r.kind.clone(), r.dirs.clone()))
            .collect()
    }

    #[test]
    fn opt_in_rules_need_include() {
        let rules = rules::builtin_rules();
        let none = kinds(&[]);
        let default = active_rules(&rules, &none, &none, &none);
        assert!(default.iter().all(|r| !r.opt_in));
        for kind in ["php", "go", "ruby", "terraform"] {
            assert!(default.iter().all(|r| r.kind != kind), "{kind}");
        }
        assert!(default.iter().all(|r| !r.matches_dir("dist")));
        assert!(default.iter().any(|r| r.matches_dir("node_modules")));

        let with_php = active_rules(&rules, &none, &none, &kinds(&["php"]));
        assert!(with_php.iter().any(|r| r.kind == "php"));
        assert!(with_php.iter().all(|r| r.kind != "terraform"));
        assert_eq!(with_php.len(), default.len() + 1);

        let with_node = active_rules(&rules, &none, &none, &kinds(&["node"]));
        assert!(with_node.iter().any(|r| r.matches_dir("dist")));
    }

    #[test]
    fn skip_wins_over_include_and_only_still_filters() {
        let rules = rules::builtin_rules();
        let none = kinds(&[]);
        let skipped = active_rules(&rules, &none, &kinds(&["php"]), &kinds(&["php"]));
        assert!(skipped.iter().all(|r| r.kind != "php"));

        let only_php = active_rules(&rules, &kinds(&["php"]), &none, &kinds(&["php"]));
        assert_eq!(
            summary(&only_php),
            [("php".to_string(), kinds(&["vendor"]))]
        );

        let only_node = active_rules(&rules, &kinds(&["node"]), &none, &none);
        assert!(only_node.iter().all(|r| r.kind == "node" && !r.opt_in));
    }

    #[test]
    fn rules_from_ditch_toml_are_never_opt_in() {
        let user = rules::parse_rules(
            "[[rule]]\nkind = \"php\"\nmarkers = [\"artisan\"]\ndirs = [\"vendor\"]\n",
        )
        .unwrap();
        let none = kinds(&[]);
        let active = active_rules(&user, &none, &none, &none);
        assert_eq!(summary(&active), [("php".to_string(), kinds(&["vendor"]))]);
        // opt_in is not a setting a user rule can carry.
        let err = rules::parse_rules("[[rule]]\nkind = \"x\"\ndirs = [\"y\"]\nopt_in = true\n")
            .unwrap_err();
        assert!(err.contains("opt_in"), "{err}");
    }

    #[test]
    fn only_an_opt_in_kind_without_include_gets_a_note() {
        let rules = rules::builtin_rules();
        let none = kinds(&[]);
        assert_eq!(needs_include(&rules, &kinds(&["php"]), &none), ["php"]);
        assert_eq!(
            needs_include(&rules, &kinds(&["rust", "terraform"]), &none),
            ["terraform"]
        );
        assert!(needs_include(&rules, &kinds(&["php"]), &kinds(&["php"])).is_empty());
        // node has rules that are on by default, so --only node cleans something.
        assert!(needs_include(&rules, &kinds(&["node"]), &none).is_empty());
        assert!(needs_include(&rules, &kinds(&["rust"]), &none).is_empty());
    }

    #[test]
    fn kind_column_fits_the_longest_kind() {
        assert_eq!(kind_width(["rust", "node"].into_iter()), 8);
        assert_eq!(kind_width(["rust", "documentation"].into_iter()), 13);
        // Escapes keep these independent of how the source file is encoded.
        assert_eq!(kind_width(["document\u{e9}e"].into_iter()), 10);
        assert_eq!(kind_width(["documente\u{301}e"].into_iter()), 10);
        assert_eq!(
            kind_width(["\u{6587}\u{6863}\u{6587}\u{6863}\u{6587}"].into_iter()),
            10
        );
    }

    #[test]
    fn padding_counts_terminal_columns() {
        assert_eq!(pad("rust", 8), "rust    ");
        assert_eq!(pad("\u{6587}\u{6863}", 8), "\u{6587}\u{6863}    ");
        assert_eq!(pad("e\u{301}", 3), "e\u{301}  ");
        assert_eq!(pad("documentation", 8), "documentation");
    }
}
