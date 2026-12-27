use std::fs;
use std::path::Path;

use serde::Deserialize;

/// A rule describing build output for one kind of project.
///
/// A directory named in `dirs` is only considered build output when its parent
/// directory contains at least one of the `markers` (e.g. `Cargo.toml` next to
/// `target/`). Markers starting with `*` match by suffix (e.g. `*.csproj`).
/// An empty `markers` list means the directory is always safe to remove.
///
/// If `sentinels` is non-empty, the candidate directory must also contain at
/// least one of those entries, as an extra guard against false positives.
///
/// An `opt_in` rule is off unless its kind is passed to `--include`. Built-in
/// rules are opt-in when the directory they match is often not regenerable:
/// committed, shipped inside another package, or holding settings. Rules from
/// `ditch.toml` are never opt-in, because the user wrote them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub kind: String,
    #[serde(default)]
    pub markers: Vec<String>,
    pub dirs: Vec<String>,
    #[serde(default)]
    pub sentinels: Vec<String>,
    #[serde(skip)]
    pub opt_in: bool,
}

struct Builtin {
    kind: &'static str,
    markers: &'static [&'static str],
    dirs: &'static [&'static str],
    sentinels: &'static [&'static str],
    opt_in: bool,
}

const BUILTINS: &[Builtin] = &[
    Builtin {
        kind: "rust",
        markers: &["Cargo.toml"],
        dirs: &["target"],
        sentinels: &["CACHEDIR.TAG", ".rustc_info.json", "debug", "release"],
        opt_in: false,
    },
    Builtin {
        kind: "elixir",
        markers: &["mix.exs"],
        dirs: &["_build", "cover", ".elixir_ls"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "node",
        markers: &["package.json"],
        dirs: &[
            "node_modules",
            ".next",
            ".nuxt",
            ".svelte-kit",
            ".parcel-cache",
            ".turbo",
            ".output",
            ".angular",
        ],
        sentinels: &[],
        opt_in: false,
    },
    // JavaScript GitHub Actions commit `dist`, some packages do too, and sites
    // copy front-end libraries with their `dist` and `package.json` into assets.
    Builtin {
        kind: "node",
        markers: &["package.json"],
        dirs: &["dist"],
        sentinels: &[],
        opt_in: true,
    },
    Builtin {
        kind: "python",
        markers: &[],
        dirs: &["__pycache__"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "python",
        markers: &[
            "pyproject.toml",
            "setup.py",
            "setup.cfg",
            "requirements.txt",
        ],
        dirs: &[
            ".pytest_cache",
            ".mypy_cache",
            ".ruff_cache",
            ".tox",
            ".nox",
            ".venv",
            "htmlcov",
        ],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "maven",
        markers: &["pom.xml"],
        dirs: &["target"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "gradle",
        markers: &[
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
            "settings.gradle.kts",
        ],
        dirs: &["build", ".gradle"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "dotnet",
        markers: &["*.csproj", "*.fsproj", "*.vbproj"],
        dirs: &["bin", "obj", ".vs", "TestResults"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "haskell",
        markers: &["stack.yaml"],
        dirs: &[".stack-work"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "haskell",
        markers: &["*.cabal", "cabal.project"],
        dirs: &["dist-newstyle"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "zig",
        markers: &["build.zig"],
        dirs: &["zig-cache", ".zig-cache", "zig-out"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "swift",
        markers: &["Package.swift"],
        dirs: &[".build"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "dart",
        markers: &["pubspec.yaml"],
        dirs: &[".dart_tool", "build"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "elm",
        markers: &["elm.json"],
        dirs: &["elm-stuff"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "cmake",
        markers: &["CMakeLists.txt"],
        dirs: &["cmake-build-debug", "cmake-build-release"],
        sentinels: &[],
        opt_in: false,
    },
    // WordPress plugins and other packages ship their own `vendor/` next to a
    // `composer.json`, and `composer install` does not restore a package's own
    // `vendor/`. Test fixtures can commit one.
    Builtin {
        kind: "php",
        markers: &["composer.json"],
        dirs: &["vendor"],
        sentinels: &[],
        opt_in: true,
    },
    // Projects that vendor with `go mod vendor` usually commit the result.
    Builtin {
        kind: "go",
        markers: &["go.mod"],
        dirs: &["vendor"],
        sentinels: &[],
        opt_in: true,
    },
    Builtin {
        kind: "erlang",
        markers: &["rebar.config"],
        dirs: &["_build"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "gleam",
        markers: &["gleam.toml"],
        dirs: &["build"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "ocaml",
        markers: &["dune-project"],
        dirs: &["_build"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "rescript",
        markers: &["rescript.json", "bsconfig.json"],
        dirs: &["_build"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "purescript",
        markers: &["spago.yaml", "spago.dhall"],
        dirs: &["output"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "scala",
        markers: &["build.sbt"],
        dirs: &["target"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "clojure",
        markers: &["deps.edn", "project.clj"],
        dirs: &[".cpcache", "target"],
        sentinels: &[],
        opt_in: false,
    },
    // A Rails app can keep committed files in `vendor/`, not only installed gems.
    Builtin {
        kind: "ruby",
        markers: &["Gemfile"],
        dirs: &["vendor"],
        sentinels: &[],
        opt_in: true,
    },
    Builtin {
        kind: "crystal",
        markers: &["shard.yml"],
        dirs: &["lib"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "nim",
        markers: &["*.nimble"],
        dirs: &["nimcache"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "d",
        markers: &["dub.json", "dub.sdl"],
        dirs: &[".dub"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "hugo",
        markers: &["hugo.toml", "hugo.yaml", "hugo.json"],
        dirs: &["public"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "mdbook",
        markers: &["book.toml"],
        dirs: &["book"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "sphinx",
        markers: &["conf.py"],
        dirs: &["_build"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "jekyll",
        markers: &["_config.yml"],
        dirs: &["_site"],
        sentinels: &[],
        opt_in: false,
    },
    // `.terraform` also holds the selected workspace and `init` settings, and a
    // local backend can keep state in it. `init` does not bring those back.
    Builtin {
        kind: "terraform",
        markers: &["*.tf"],
        dirs: &[".terraform"],
        sentinels: &[],
        opt_in: true,
    },
    Builtin {
        kind: "cocoapods",
        markers: &["Podfile"],
        dirs: &["Pods"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "carthage",
        markers: &["Cartfile"],
        dirs: &["Carthage"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "meson",
        markers: &["meson.build"],
        dirs: &["build"],
        sentinels: &["meson-info", "meson-private"],
        opt_in: false,
    },
    Builtin {
        kind: "godot",
        markers: &["project.godot"],
        dirs: &[".godot"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "unity",
        markers: &["ProjectSettings"],
        dirs: &["Library", "Temp"],
        sentinels: &[],
        opt_in: false,
    },
    Builtin {
        kind: "unreal",
        markers: &["*.uproject"],
        dirs: &["Binaries", "Intermediate", "DerivedDataCache"],
        sentinels: &[],
        opt_in: false,
    },
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    #[serde(default)]
    rule: Vec<Rule>,
}

impl Rule {
    pub fn matches_dir(&self, name: &str) -> bool {
        self.dirs.iter().any(|dir| dir == name)
    }

    pub fn has_marker(&self, names: &[String]) -> bool {
        if self.markers.is_empty() {
            return true;
        }
        self.markers
            .iter()
            .any(|marker| match marker.strip_prefix('*') {
                Some(suffix) => names.iter().any(|name| name.ends_with(suffix)),
                None => names.iter().any(|name| name == marker),
            })
    }
}

pub fn builtin_rules() -> Vec<Rule> {
    BUILTINS.iter().map(Rule::from).collect()
}

/// Kind names in first-seen order. A repeated kind, including one added by a
/// user rule, appears once.
pub fn kinds_of(rules: &[Rule]) -> Vec<String> {
    let mut kinds = Vec::new();
    for rule in rules {
        if !kinds.iter().any(|kind| kind == &rule.kind) {
            kinds.push(rule.kind.clone());
        }
    }
    kinds
}

pub fn parse_rules(text: &str) -> Result<Vec<Rule>, String> {
    let config: ConfigFile = toml::from_str(text).map_err(|err| err.to_string())?;
    validate(&config.rule)?;
    Ok(config.rule)
}

pub fn load_rules(path: &Path) -> Result<Vec<Rule>, String> {
    let text = fs::read_to_string(path)
        .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    parse_rules(&text).map_err(|err| format!("{}: {err}", path.display()))
}

fn validate(rules: &[Rule]) -> Result<(), String> {
    for (index, rule) in rules.iter().enumerate() {
        let n = index + 1;
        if rule.kind.is_empty() {
            return Err(format!("rule {n}: kind must not be empty"));
        }
        if rule.dirs.is_empty() || rule.dirs.iter().any(|dir| dir.is_empty()) {
            return Err(format!("rule {n}: dirs must not be empty"));
        }
    }
    Ok(())
}

fn owned(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

impl From<&Builtin> for Rule {
    fn from(builtin: &Builtin) -> Self {
        Self {
            kind: builtin.kind.to_string(),
            markers: owned(builtin.markers),
            dirs: owned(builtin.dirs),
            sentinels: owned(builtin.sentinels),
            opt_in: builtin.opt_in,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_valid_file() {
        let rules = parse_rules(
            r#"
[[rule]]
kind = "docs"
markers = ["mkdocs.yml"]
dirs = ["site"]

[[rule]]
kind = "python"
markers = ["pyproject.toml"]
dirs = ["htmlcov"]
sentinels = [".gitignore"]
"#,
        )
        .unwrap();

        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].kind, "docs");
        assert_eq!(rules[0].dirs, ["site"]);
        assert!(rules[0].sentinels.is_empty());
        assert_eq!(rules[1].sentinels, [".gitignore"]);
    }

    #[test]
    fn rejects_a_missing_required_field() {
        let err = parse_rules("[[rule]]\nkind = \"docs\"\n").unwrap_err();
        assert!(err.contains("dirs"), "{err}");
    }

    #[test]
    fn suffix_marker_matches_by_ending() {
        let rule = Rule {
            kind: "dotnet".into(),
            markers: vec!["*.csproj".into()],
            dirs: vec!["bin".into()],
            sentinels: vec![],
            opt_in: false,
        };
        let names = ["App.csproj".into(), "Program.cs".into()];
        assert!(rule.has_marker(&names));
        assert!(!rule.has_marker(&["Program.cs".into()]));
    }

    #[test]
    fn empty_marker_list_matches_anywhere() {
        let rule = Rule {
            kind: "python".into(),
            markers: vec![],
            dirs: vec!["__pycache__".into()],
            sentinels: vec![],
            opt_in: false,
        };
        assert!(rule.has_marker(&[]));
        assert!(rule.has_marker(&["unrelated.txt".into()]));
    }
}
