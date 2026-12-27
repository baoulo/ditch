# ditch


<img width="600"  alt="ditch" src="https://github.com/user-attachments/assets/01684c66-2cf8-4bdb-9a94-ab48f5598f58" />



`ditch` walks a directory tree, finds build output and other regenerable project junk, and deletes it. Source files, lockfiles, and git history stay put. Run it again after a rebuild and you get the disk space back.

It only removes a directory when a project file sits next to it (`Cargo.toml` beside `target/`, `package.json` beside `node_modules/`, and so on). The exception is `__pycache__`, which is removed wherever it appears.

## Install

```sh
cargo install ditch
```

To track `main` instead of the published release:

```sh
cargo install --git https://github.com/baoulo/ditch.git
```

Or from a checkout:

```sh
cargo install --path .
```

This crate uses the 2024 edition, so you need Rust 1.85 or newer.

Release binaries are also packaged for Homebrew, Scoop, asdf, and mise. The formulas live under `packaging/` and install from GitHub Releases. Checksums are filled by `sastri release update` after a release exists.

```sh
brew install baoulo/tap/ditch
```

```powershell
scoop bucket add baoulo https://github.com/baoulo/scoop-bucket
scoop install ditch
```

```sh
asdf plugin add ditch https://github.com/baoulo/asdf-ditch.git
asdf install ditch 0.3.0
```

```sh
mise use -g github:baoulo/ditch@0.3.0
```

## Quick start

See what would be deleted under the current directory, and how much space it would free. Nothing is removed.

```sh
ditch -n
```

```text
Scanning...
     1.4 GB  rust     ./server/target
   612.8 MB  node     ./web/node_modules
    94.2 MB  node     ./web/.next
    18.6 MB  python   ./tools/.mypy_cache

     1.4 GB  rust     (1 dirs)
   707.0 MB  node     (2 dirs)
    18.6 MB  python   (1 dirs)
     2.1 GB  total    (4 dirs)

Dry run: nothing was deleted.
```

Drop the `-n` to delete. `ditch` prints the same report and then asks:

```text
Delete these 4 directories? [y/N]
```

`y`, `Y`, or `yes` deletes. Anything else, including Enter, aborts. Pass `-y` to skip the question.

## Usage

```text
ditch [OPTIONS] [PATHS]...
```

With no paths, `ditch` scans the current directory. Each path must be a directory. A file or a missing path is skipped with a warning.

| Flag | What it does |
| --- | --- |
| `-n`, `--dry-run` | Report matches and sizes. Delete nothing. |
| `-y`, `--yes` | Delete without asking. |
| `--only <KINDS>` | Only these project kinds, comma-separated. |
| `--skip <KINDS>` | Ignore these project kinds, comma-separated. |
| `--include <KINDS>` | Also clean the [opt-in](#opt-in-kinds) rules of these kinds, comma-separated. |
| `--exclude <NAMES>` | Directory names never to descend into, comma-separated. |
| `--min-size-mb <N>` | Leave directories smaller than `N` megabytes alone. Default `0`. |
| `--min-age-days <N>` | Leave projects alone that changed in the last `N` days. Default `0`, which checks nothing. |
| `--list-kinds` | Print the supported kinds and exit. |
| `--config <PATH>` | Load extra rules from this file instead of `./ditch.toml`. |
| `-h`, `--help` | Print help. |
| `-V`, `--version` | Print the version. |

`--only`, `--skip`, and `--include` accept the kind names below. An unknown name is an error, and nothing is scanned. If you pass both `--only` and `--skip`, a kind has to be listed in `--only` and absent from `--skip`. `--skip` also wins over `--include`.

## Examples

Scan a few trees and only print the large hits:

```sh
ditch -n --min-size-mb 100 ~/src ~/work
```

Clean Rust and Node projects, and leave everything else:

```sh
ditch -n --only rust,node ~/src
```

Clean everything except Node. `node_modules` is not walked, so a project buried inside one is left alone too:

```sh
ditch --skip node ~/src
```

Skip a vendored tree and a data directory by name, at any depth:

```sh
ditch -n --exclude vendor,datasets ~/src
```

Only clean projects you have not touched for a month, so the ones you are working on keep their build output:

```sh
ditch -n --min-age-days 30 ~/src
```

Delete without a prompt, for a script or a cron job:

```sh
ditch -y --min-size-mb 50 --min-age-days 30 ~/src
```

Also clean Composer's `vendor/` in a tree that only holds your own Laravel apps. Check the dry run before you drop `-n`:

```sh
ditch -n --include php ~/src/laravel-apps
```

List every kind the binary knows about, including rules loaded from `ditch.toml`:

```sh
ditch --list-kinds
```

Clean only a custom kind named in that file:

```sh
ditch -n --only docs
```

## What gets removed

A directory is a match when its name is in the right-hand column and its parent contains one of the markers. Rows marked opt-in are off unless you name their kind in `--include`.

| Kind | Marker in the parent | Directories removed |
| --- | --- | --- |
| rust | `Cargo.toml` | `target` |
| elixir | `mix.exs` | `_build`, `cover`, `.elixir_ls` |
| node | `package.json` | `node_modules`, `.next`, `.nuxt`, `.svelte-kit`, `.parcel-cache`, `.turbo`, `.output`, `.angular` |
| node (opt-in) | `package.json` | `dist` |
| python | none | `__pycache__` |
| python | `pyproject.toml`, `setup.py`, `setup.cfg`, `requirements.txt` | `.pytest_cache`, `.mypy_cache`, `.ruff_cache`, `.tox`, `.nox`, `.venv`, `htmlcov` |
| maven | `pom.xml` | `target` |
| gradle | `build.gradle`, `build.gradle.kts`, `settings.gradle`, `settings.gradle.kts` | `build`, `.gradle` |
| dotnet | `*.csproj`, `*.fsproj`, `*.vbproj` | `bin`, `obj`, `.vs`, `TestResults` |
| haskell | `stack.yaml` | `.stack-work` |
| haskell | `*.cabal`, `cabal.project` | `dist-newstyle` |
| zig | `build.zig` | `zig-cache`, `.zig-cache`, `zig-out` |
| swift | `Package.swift` | `.build` |
| dart | `pubspec.yaml` | `.dart_tool`, `build` |
| elm | `elm.json` | `elm-stuff` |
| cmake | `CMakeLists.txt` | `cmake-build-debug`, `cmake-build-release` |
| php (opt-in) | `composer.json` | `vendor` |
| go (opt-in) | `go.mod` | `vendor` |
| erlang | `rebar.config` | `_build` |
| gleam | `gleam.toml` | `build` |
| ocaml | `dune-project` | `_build` |
| rescript | `rescript.json`, `bsconfig.json` | `_build` |
| purescript | `spago.yaml`, `spago.dhall` | `output` |
| scala | `build.sbt` | `target` |
| clojure | `deps.edn`, `project.clj` | `.cpcache`, `target` |
| ruby (opt-in) | `Gemfile` | `vendor` |
| crystal | `shard.yml` | `lib` |
| nim | `*.nimble` | `nimcache` |
| d | `dub.json`, `dub.sdl` | `.dub` |
| hugo | `hugo.toml`, `hugo.yaml`, `hugo.json` | `public` |
| mdbook | `book.toml` | `book` |
| sphinx | `conf.py` | `_build` |
| jekyll | `_config.yml` | `_site` |
| terraform (opt-in) | `*.tf` | `.terraform` |
| cocoapods | `Podfile` | `Pods` |
| carthage | `Cartfile` | `Carthage` |
| meson | `meson.build` | `build` |
| godot | `project.godot` | `.godot` |
| unity | `ProjectSettings` | `Library`, `Temp` |
| unreal | `*.uproject` | `Binaries`, `Intermediate`, `DerivedDataCache` |

A marker of `*` matches by suffix, so `*.csproj` matches `App.csproj`.

Rust `target/` has one extra check. It is removed only when it contains `CACHEDIR.TAG`, `.rustc_info.json`, `debug`, or `release`. A hand-made directory named `target` next to a `Cargo.toml` is left alone.

A Scala `target/` is removed when `build.sbt` is in that same parent. A submodule `target/` whose parent has no `build.sbt` stays. When a parent matches more than one rule, the first rule in the table wins, so `target/` next to both `Cargo.toml` and `build.sbt` is Rust when the Rust check passes.

Node `build/` and `out/` stay, and so do Python `venv/` and `env/`. Those names are shared with other tools and with hand-made folders. With `--include`, `vendor/` next to `composer.json`, `go.mod`, or a `Gemfile` is removed in full, including `vendor/bundle`.

`ditch` does not remove global caches (`~/.cargo`, the npm cache, `~/Library/Caches`, and the rest). It does not remove in-source build directories from CMake or Make unless they use one of the names in the table. A generic `build/` is removed for Gleam, Gradle, and Dart when the matching project file is in the parent. Meson `build/` also needs `meson-info` or `meson-private` inside it.

Hugo, mdBook, Sphinx, and Jekyll match their default output directory. A site that publishes somewhere else stays. Unity removes `Library` and `Temp`. `Assets` and player `Build` folders stay. Unreal removes `Binaries`, `Intermediate`, and `DerivedDataCache`. `Saved` and `Content` stay.

Most of these directories come back from a normal build. `node_modules`, Crystal `lib`, `Pods`, and `Carthage` come back from a dependency install.

### Opt-in kinds

These rules match directories that a build, install, or `init` often does not bring back, so they are off by default. Turn one on with `--include` only for a tree where you know the layout, and read the dry run first.

| Kind | Directory | Why it is opt-in |
| --- | --- | --- |
| php | `vendor` | WordPress plugins and other packages ship their own `vendor/` next to a `composer.json`. `composer install` does not restore a package's own `vendor/` once it is gone, so the plugin breaks until it is reinstalled. Projects that test PHP tooling can commit `vendor/` fixtures. |
| go | `vendor` | Projects that vendor their modules with `go mod vendor` usually commit `vendor/`. |
| ruby | `vendor` | A Rails app can keep committed files in `vendor/`, not only installed gems. |
| terraform | `.terraform` | It also records the selected workspace and the settings `init` was run with, and a local backend can keep state in it. After a fresh `init` you are back on the `default` workspace. |
| node | `dist` | JavaScript GitHub Actions commit `dist/` so they run without a build step, some packages commit it too, and sites copy front-end libraries into their assets with `dist/` and `package.json`. |

`--only php` on its own cleans nothing and says so. Pass `--include php` as well. Rules you write in `ditch.toml` are never opt-in.

A `vendor/` next to `composer.json`, `go.mod`, or a `Gemfile` that is not removed is not scanned either, the same as `node_modules`. What is inside belongs to other packages.

## Custom rules

A `ditch.toml` in the current directory adds rules. It does not replace the built-in ones. `--config` loads a file from somewhere else instead of `./ditch.toml`. `ditch` does not look for a config file inside the trees it scans, so a `ditch.toml` buried in `~/src` changes nothing.

`kind` and `dirs` are required and must be non-empty. `markers` and `sentinels` are optional and default to empty. An empty `markers` list matches the directory anywhere, the same way `__pycache__` does. A marker that starts with `*` matches by suffix. Reusing a built-in kind name adds another rule under that name. `--only` and `--skip` apply to the combined set. Unknown keys, a missing `kind` or `dirs`, or an empty `dirs` list is an error, and nothing is deleted.

This file removes a MkDocs site, coverage HTML next to a Python project, and editor scratch directories wherever they appear:

```toml
[[rule]]
kind = "docs"
markers = ["mkdocs.yml"]
dirs = ["site"]

[[rule]]
kind = "python"
markers = ["pyproject.toml"]
dirs = ["htmlcov"]
sentinels = [".gitignore"]

[[rule]]
kind = "editor"
markers = []
dirs = [".scratch"]
```

`ditch -n` from that directory reports the custom kinds beside the built-in ones:

```text
Scanning...
     1.4 GB  rust     ./server/target
    86.0 MB  docs     ./docs/site
     4.2 MB  python   ./tools/htmlcov
     1.1 MB  python   ./tools/.mypy_cache
    12.0 KB  editor   ./notes/.scratch

     1.4 GB  rust     (1 dirs)
    86.0 MB  docs     (1 dirs)
     5.3 MB  python   (2 dirs)
    12.0 KB  editor   (1 dirs)
     1.5 GB  total    (5 dirs)

Dry run: nothing was deleted.
```

The `python` row includes both the built-in caches and `htmlcov`. `htmlcov` is removed only when `pyproject.toml` is next to it and the directory contains `.gitignore`. `.scratch` is removed in any directory, because its marker list is empty.

Limit a run to the custom kind, or load the same file from another path:

```sh
ditch -n --only docs
ditch -n --config ~/dotfiles/ditch.toml ~/src
```

`--list-kinds` prints user rules after the built-in ones:

```text
docs     mkdocs.yml                                    -> site
python   pyproject.toml                                -> htmlcov
editor   (anywhere)                                    -> .scratch
```

A suffix marker works the same way as `*.csproj`. This removes `bin/` and `obj/` next to an Unreal module file:

```toml
[[rule]]
kind = "unreal"
markers = ["*.Build.cs"]
dirs = ["Binaries", "Intermediate"]
```

A missing `--config` path or a file that does not parse exits with status 1 and deletes nothing:

```text
error: config file not found: /tmp/no-such.toml
```

## How a scan works

`ditch` does not follow symlinks, so a symlinked directory is neither entered nor deleted. It never enters `.git`. It never enters a directory named in `--exclude`.

Once a directory matches, it is not scanned further. Nested projects inside `target/` or `node_modules` are not listed on their own. The whole matched directory is one row in the report.

Matches are sized in parallel, then printed largest first, with a per-kind summary. On Unix the size is allocated disk usage, and a hard-linked file is counted once. Cargo hard-links binaries inside `target/`, so the number tracks what you would get back. Elsewhere the size is the sum of file lengths.

`--min-size-mb` is applied before the prompt. Directories under the threshold are not listed and not deleted.

`--min-age-days` looks at the project, not at the matched directory. The project starts at the directory with the marker in it, and widens upward to every enclosing directory with a marker, up to the repository root holding `.git`. So a workspace member is judged with its workspace, and a `__pycache__`, which has no marker of its own, is judged with the project it sits in. The project stops at the first repository root and never goes above the scan root, so separate repositories under one directory are judged apart.

A project's age is the time since anything inside it last changed. That counts files and directories, so deleting or renaming a file counts. Each entry counts as changed at the latest of its modification, creation and (on Unix) status-change times, because `cp -a`, unpacked archives and installed packages keep old modification times. Symlinks are followed, so a linked source directory counts. Build output counts, so a build or a test run keeps a project current. `.git` does not count, because editors fetch in the background, and directories named in `--exclude` do not count either. All matches in one project stay or go together. When part of the project cannot be read, or a time lies in the future, the project is left alone.

Age means changed, not used. A project you only run, without editing or rebuilding it, looks idle. Its `node_modules` is removed, and the next start needs an `npm install`. `ditch` says which directories it left alone, after `--min-size-mb` has been applied:

```text
Leaving 12 directories alone: their projects changed in the last 30 days.
Leaving 1 directory in ./api alone: could not tell when it last changed (IO error for operation on ./api/db: Permission denied (os error 13)).
```

The check reads every file in each project once, nested projects included, so a scan with `--min-age-days` takes longer than one without. A symlink to something large, such as a data directory, is walked in full. To skip it, name it in `--exclude`. The scan and the age check then both pass it over, and changes inside it no longer count toward the project's age.

## Exit status

| Code | When |
| --- | --- |
| 0 | Nothing to remove, a dry run, a successful delete, or you answered no at the prompt. |
| 1 | The config file is missing or invalid, an unknown kind was requested, or at least one directory could not be deleted. |

Directories that did delete are still removed when a later one fails. The `Freed` line counts only the ones that succeeded.
