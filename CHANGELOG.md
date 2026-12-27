# Changelog

## Unreleased

### Changed

- The `php`, `go`, `ruby`, and `terraform` rules, and `dist` for `node`, are opt-in: off unless their kind is named in `--include`. They matched directories that a dependency install or `init` does not bring back, such as a WordPress plugin's own `vendor/`, committed test fixtures, and the selected Terraform workspace (#25).

### Added

- `--include <KINDS>` turns on the opt-in rules of those kinds. `--skip` wins over it. `--only` with an opt-in kind that is not included cleans nothing and prints a note saying so.
- `--list-kinds` marks opt-in rules.

## 0.3.0 — 2026-11-30

### Added

- Built-in rules for PHP, Go, Erlang, Gleam, OCaml, ReScript, PureScript, Scala, Clojure, Ruby, Crystal, Nim, and D.
- Built-in rules for Hugo, mdBook, Sphinx, Jekyll, Terraform, CocoaPods, Carthage, and Meson. Meson `build/` is removed only when it contains `meson-info` or `meson-private`.
- Built-in rules for Godot, Unity, and Unreal. Unity leaves `Assets` and player `Build` folders. Unreal leaves `Saved` and `Content`.
- Node also removes `dist`, `.output`, and `.angular`. Python also removes `.venv` and `htmlcov`. .NET also removes `.vs` and `TestResults`.
- `--min-age-days <N>` leaves projects alone that changed in the last `N` days, so only build output of projects you are not working on is removed.

### Fixed

- The kind column in the report and in `--list-kinds` widens to fit a kind name longer than 8 characters, so custom kinds no longer push the paths out of line. Width is measured in terminal columns, so wide (CJK) and combining characters line up too.
- `--min-age-days` judges a `__pycache__`, or any match from a rule without markers, by the project it sits in, not by the subdirectory it is in.
- `--min-age-days` judges a workspace member or sub-module together with the enclosing projects in the same repository.
- `--min-age-days` counts directory changes, creation and status-change times, and follows symlinks, so a project copied with `cp -a`, freshly installed, or with a linked source directory is no longer taken for idle.
- `--min-age-days` names each project it could not read, and no longer treats a file that vanished during the walk as a reason to skip the project.
- `--min-age-days` walks nested projects once instead of once per project.
- The "Leaving N directories alone" count leaves out directories that `--min-size-mb` drops anyway.


## 0.2.0 — 2026-11-23

### Added

- Custom cleanup rules in `ditch.toml`, or in another file via `--config`. User rules are added to the built-in set and can reuse a built-in kind name.
- Homebrew, Scoop, asdf, and mise packaging under `packaging/`.

## 0.1.0 — 2026-11-20

### Added

- Scan a directory tree and delete regenerable build output for Rust, Node, Python, and other project kinds.
