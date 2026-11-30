# Changelog

## Unreleased


### Added

- `--min-age-days <N>` leaves projects alone that changed in the last `N` days, so only build output of projects you are not working on is removed.

### Fixed

- The kind column in the report and in `--list-kinds` widens to fit a kind name longer than 8 characters, so custom kinds no longer push the paths out of line.


## 0.2.0 — 2026-11-23

### Added

- Custom cleanup rules in `ditch.toml`, or in another file via `--config`. User rules are added to the built-in set and can reuse a built-in kind name.
- Homebrew, Scoop, asdf, and mise packaging under `packaging/`.

## 0.1.0 — 2026-11-20

### Added

- Scan a directory tree and delete regenerable build output for Rust, Node, Python, and other project kinds.
