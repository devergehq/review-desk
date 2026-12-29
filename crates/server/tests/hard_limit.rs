//! **Review Desk never starts, resumes or drives Claude.** DEV-1335, for DEV-1331's hard limit.
//!
//! Not a behaviour any other test could catch, because the failure is code that exists, not
//! code that runs: a Claude invocation behind a flag nobody sets in CI would pass every other
//! test here. So this reads every file under `crates/` and `web/` and fails on any of:
//!
//! | Rule | Where | Why it is refused |
//! | -- | -- | -- |
//! | Claude's print flag, short or long, after its name | everywhere | running Claude headless |
//! | the streaming JSON format's name | everywhere | driving Claude over a pipe |
//! | Claude's name as a quoted program: the bare name, a command line starting with it, or a path ending in it | everywhere | starting Claude, whatever the call looks like |
//! | Claude Code's package name | everywhere | starting Claude through a package runner |
//! | Claude's dot-directory as a path component | everywhere | reading the developer's Claude files or login |
//! | a process module (`std`, `tokio`, `async-std`, `smol` and the process crates), however imported or aliased, `Command::new`, and the libc calls that start one (`exec*`, `fork`, `posix_spawn`, `popen`, `system`) | every Rust file under `crates/` but its `tests/`: `src`, `build.rs` and any crate added later | spawning anything; `gh`, `git` and `rulebook` are the ones there are, pinned by count. `std::process::ExitCode`, `exit` and `id` are not process APIs and are allowed |
//! | `child_process`, `execa`, `process.getBuiltinModule`, `Bun.spawn`, `Deno.Command` | every file under `web/` but `test`, `e2e`, `scripts` and the lockfile | the dashboard and its server spawn nothing |
//!
//! **Claude's name is matched in any case**, because macOS's file system is not
//! case-sensitive and `.Claude` reaches the same directory. The code rules are matched on the
//! file with **all whitespace removed**, so a space before a parenthesis or a line break inside an
//! import changes nothing; the prose rules are matched with whitespace collapsed to one space.
//!
//! **What no text check can catch: a name assembled at run time** — `"cla" + "ude"`, or a
//! module name built from pieces and loaded dynamically. That is what review is for; this test
//! raises the cost of doing it by accident, not by intent. It catches the dynamic loader in
//! the dashboard (`getBuiltinModule`) so that route at least has to be argued for.
//!
//! **This file excludes itself by path**: [`this_file`] is this file's location, made from
//! `CARGO_MANIFEST_DIR` rather than typed, and the walk skips exactly that path. It names the
//! patterns, so it would otherwise find them. A renamed copy is not skipped, and fails. The
//! patterns are also assembled from pieces, so a grep for them over the repository does not land
//! here either.
//!
//! **What is not read, by root-relative path, never by a directory's name** — a source
//! directory called `dist` deep in `web/app` is read like any other: the build's own output
//! (`target`, `web/.nuxt`, `web/.output`, `web/dist`), installed packages (`web/node_modules`),
//! test output, and the `.json` files in `crates/harvest/tests/fixtures`, which are GitHub's
//! answers about other repositories — another project's source, recorded as data. Anything
//! else in that directory is read like any source, so code cannot hide there by its
//! directory. A symlinked file is read through
//! its link; a symlinked directory anywhere but those paths fails the walk rather than being
//! skipped.
//!
//! Test code (`crates/*/tests`, `web/test`, `web/e2e`, `web/scripts`) is outside the two
//! process-API rules: it spawns the binary under test, the type generator, and `hostname` or
//! `ifconfig` to find an address to bind. None of it ships, and the other rules still apply
//! to it.

use std::path::{Path, PathBuf};

/// This file, which names every pattern and is skipped by path.
fn this_file() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("hard_limit.rs")
}

const THIS_FILE: &str = "crates/server/tests/hard_limit.rs";

/// The repository's root, two up from this crate.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("the repository root")
}

/// Root-relative paths that are built, installed, recorded output or recorded data.
const NOT_READ: &[&str] = &[
    ".git",
    "target",
    "web/.nuxt",
    "web/.output",
    "web/dist",
    "web/node_modules",
    "web/playwright-report",
    "web/test-results",
];

/// Recorded data: the `.json` files directly in this directory are not read; nothing else is skipped.
const RECORDED: &str = "crates/harvest/tests/fixtures";

fn is_recorded(relative: &str) -> bool {
    relative
        .strip_prefix(RECORDED)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|name| !name.contains('/') && name.ends_with(".json"))
}

/// One file, four ways: as written, whitespace gone, and lowercased with and without its whitespace collapsed.
struct Text {
    raw: String,
    stripped: String,
    /// `raw` lowercased, and lowercased with whitespace collapsed, for Claude's name in any case.
    lower: String,
    lower_collapsed: String,
}

impl Text {
    fn of(bytes: &[u8]) -> Self {
        let raw = String::from_utf8_lossy(bytes).into_owned();
        let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let stripped = raw.split_whitespace().collect::<String>();
        Text {
            lower: raw.to_lowercase(),
            lower_collapsed: collapsed.to_lowercase(),
            raw,
            stripped,
        }
    }
}

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

const CLAUDE: &str = concat!("cla", "ude");

fn print_flag(text: &Text) -> usize {
    count(&text.lower_collapsed, &format!("{CLAUDE} -p"))
        + count(&text.lower_collapsed, &format!("{CLAUDE} --{}", "print"))
}

fn stream_json(text: &Text) -> usize {
    count(&text.raw, &format!("stream-{}", "json"))
}

/// The name as a program: `"claude"`, `"claude …"`, `"…/claude"`, in any of three quotes.
fn quoted_program(text: &Text) -> usize {
    ['"', '\'', '`']
        .iter()
        .map(|quote| {
            count(&text.lower, &format!("{quote}{CLAUDE}{quote}"))
                + count(&text.lower, &format!("{quote}{CLAUDE} "))
                + count(&text.lower, &format!("/{CLAUDE}{quote}"))
        })
        .sum()
}

/// Claude Code's package, `@anthropic-ai/claude-code`, as `npx` or a runner would name it.
fn package_name(text: &Text) -> usize {
    count(&text.lower, &format!("{CLAUDE}-{}", "code"))
}

/// `.claude` where it starts a path component: not `docs.claude.com`, but `~/.claude`,
/// `".claude"`, `/.claude/` and `.join(".claude")`.
fn dot_directory(text: &Text) -> usize {
    let needle = format!(".{CLAUDE}");
    let text = &text.lower;
    text.match_indices(&needle)
        .filter(|(at, _)| {
            let before = text[..*at].chars().next_back();
            let after = text[at + needle.len()..].chars().next();
            let starts_a_component =
                before.is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '.');
            let ends_a_component =
                after.is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '-');
            starts_a_component && ends_a_component
        })
        .count()
}

/// Any way Rust reaches a process API, whitespace removed.
///
/// The process modules themselves, not their items, so an alias (`use std::process as p`)
/// or a type alias over one is still a use of the module. `ExitCode` and `exit` end this
/// process rather than starting another, and are not counted.
fn rust_process(text: &Text) -> usize {
    let stripped = &text.stripped;
    let modules: usize = [
        "std::process",
        "tokio::process",
        "async_std::process",
        "async_process",
        "smol::process",
        "duct::",
        "subprocess::",
    ]
    .iter()
    .map(|module| count(stripped, module))
    .sum();
    let harmless = count(stripped, "std::process::ExitCode") + count(stripped, "std::process::exit(")
            // This process's own number, which `GET /health` reports (DEV-1643).
            + count(stripped, "std::process::id(");
    // `use std::{fs, process, …}` and `use std::{process::Command}`.
    let in_std_lists = stripped
        .match_indices("std::{")
        .filter(|(at, _)| {
            let list = &stripped[at + "std::{".len()..];
            let list = &list[..list.find('}').unwrap_or(list.len())];
            list.split(',').any(|item| {
                item == "process" || item.starts_with("process::") || item.starts_with("processas")
            })
        })
        .count();
    let calls: usize = [
        "Command::new(",
        "posix_spawn",
        "execv",
        "execl",
        "fork(",
        "popen(",
        "libc::system(",
    ]
    .iter()
    .map(|call| count(stripped, call))
    .sum();
    modules.saturating_sub(harmless) + in_std_lists + calls
}

/// Any way the dashboard's shipped code reaches a process API.
fn web_process(text: &Text) -> usize {
    count(&text.raw, &format!("child_{}", "process"))
        + count(&text.raw, &format!("exe{}", "ca"))
        + count(&text.stripped, "getBuiltinModule")
        + count(&text.stripped, "Bun.spawn")
        + count(&text.stripped, "Deno.Command")
}

/// One thing that may not appear.
struct Refused {
    name: &'static str,
    why: &'static str,
    found: fn(&Text) -> usize,
    /// Whether a root-relative path is read for it.
    applies: fn(&str) -> bool,
    /// Root-relative files allowed to hold it, how many times, and why.
    allowed: &'static [(&'static str, usize, &'static str)],
}

fn everywhere(_: &str) -> bool {
    true
}

/// Every Rust file under `crates/` but a crate's `tests/`: `src`, `build.rs`, and a crate
/// nobody has written yet.
fn rust_that_ships(relative: &str) -> bool {
    let Some(rest) = relative.strip_prefix("crates/") else {
        return false;
    };
    let inside_the_crate = rest.split_once('/').map_or("", |(_, inside)| inside);
    relative.ends_with(".rs") && !inside_the_crate.starts_with("tests/")
}

/// Every file under `web/` but its tests, its scripts and the lockfile, which names the
/// packages the tests use.
fn web_that_ships(relative: &str) -> bool {
    relative.starts_with("web/")
        && ![
            "web/test/",
            "web/e2e/",
            "web/scripts/",
            "web/pnpm-lock.yaml",
        ]
        .iter()
        .any(|out| relative.starts_with(out))
}

fn refused() -> Vec<Refused> {
    vec![
        Refused {
            name: "Claude's print flag",
            why: "runs Claude headless",
            found: print_flag,
            applies: everywhere,
            allowed: &[],
        },
        Refused {
            name: "the streaming JSON format",
            why: "drives Claude over a pipe",
            found: stream_json,
            applies: everywhere,
            allowed: &[],
        },
        Refused {
            name: "Claude's name as a quoted program",
            why: "starts Claude",
            found: quoted_program,
            applies: everywhere,
            allowed: &[],
        },
        Refused {
            name: "Claude Code's package name",
            why: "starts Claude through a package runner",
            found: package_name,
            applies: everywhere,
            allowed: &[],
        },
        Refused {
            name: "Claude's dot-directory",
            why: "reaches into the developer's Claude files or login",
            found: dot_directory,
            applies: everywhere,
            allowed: &[],
        },
        Refused {
            name: "a process API in shipped Rust",
            why: "spawns a process",
            found: rust_process,
            applies: rust_that_ships,
            // `use std::process::{Command, Stdio}`, the one `Command::new(&self.program)`,
            // the `std::process::Output` its test double builds, and the `Command::new` with
            // which a test starts itself again, to be killed while its `gh` waits (DEV-2082):
            // four, and a fifth fails.
            //
            // And the keeper of that `gh`: `use std::process::Command` and one `fork`. The
            // fork runs no program. It waits, and ends the `gh` whose time is over.
            //
            // And `git`, in `review-desk post` alone (DEV-1554): `use std::process::Command`,
            // its `Command::new("git")` and the `.output()` it reads. It commits a signed-off
            // review's screenshots to `pr-assets` and pushes; it drives nothing but git.
            //
            // And `rulebook`, in one file: `use std::process::Command` and its one
            // `Command::new(program)`. It is a local store with a command line. It starts no
            // session, and Review Desk runs only its `for`, `list` and `propose`.
            //
            // And `codesign` and `launchctl`, in `link.rs`'s own test and nowhere else in it
            // (DEV-1643): a temporary job, the only way to own a named service on a Mac.
            allowed: &[
                (
                    "crates/harvest/src/gh.rs",
                    4,
                    "the harvest reads GitHub through `gh`, the one process Review Desk runs",
                ),
                (
                    "crates/harvest/src/keeper.rs",
                    2,
                    "a fork that runs no program ends a `gh` whose time is over",
                ),
                (
                    "crates/cli/src/assets.rs",
                    3,
                    "post commits the signed-off review's screenshots to pr-assets with git",
                ),
                (
                    "crates/server/src/rulebook.rs",
                    2,
                    "the rules are read from, and proposed to, the `rulebook` command",
                ),
                (
                    "crates/server/src/link.rs",
                    3,
                    "its test signs a copy of itself and gives launchd a temporary job",
                ),
            ],
        },
        Refused {
            name: "a process API in the dashboard",
            why: "spawns a process from the dashboard",
            found: web_process,
            applies: web_that_ships,
            allowed: &[],
        },
    ]
}

/// Every file under `directory` that is read, or the symlinked directories that stopped it.
fn files(root: &Path, directory: &Path, into: &mut Vec<PathBuf>, linked: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let relative = relative(root, &path);
        if NOT_READ.contains(&relative.as_str()) || is_recorded(&relative) {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            // Followed for a file; a directory reached through a link is reported, not read.
            match std::fs::metadata(&path) {
                Ok(target) if target.is_file() => into.push(path),
                Ok(target) if target.is_dir() => linked.push(relative),
                _ => {}
            }
        } else if kind.is_dir() {
            files(root, &path, into, linked);
        } else if kind.is_file() {
            into.push(path);
        }
    }
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// What the walk found: `path: name ×n (why)`, one per line.
fn breaches(root: &Path) -> Vec<String> {
    let me = this_file().canonicalize().expect("this test's own file");
    let mut all = Vec::new();
    let mut linked = Vec::new();
    files(root, &root.join("crates"), &mut all, &mut linked);
    files(root, &root.join("web"), &mut all, &mut linked);

    let mut found: Vec<String> = linked
        .into_iter()
        .map(|path| format!("{path}: a symlinked directory, which this walk does not read"))
        .collect();
    let rules = refused();
    for path in all {
        if path.canonicalize().is_ok_and(|path| path == me) {
            continue;
        }
        let relative = relative(root, &path);
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let text = Text::of(&bytes);
        for rule in &rules {
            if !(rule.applies)(&relative) {
                continue;
            }
            let n = (rule.found)(&text);
            let allowed = rule
                .allowed
                .iter()
                .find(|(allowed, _, _)| *allowed == relative)
                .map_or(0, |(_, times, _)| *times);
            if n > allowed {
                found.push(format!("{relative}: {} ×{n} ({})", rule.name, rule.why));
            }
        }
    }
    found
}

#[test]
fn nothing_under_crates_or_web_starts_resumes_or_drives_claude() {
    let root = root();
    let mut read = Vec::new();
    files(&root, &root.join("crates"), &mut read, &mut Vec::new());
    files(&root, &root.join("web"), &mut read, &mut Vec::new());
    assert!(
        read.len() > 50,
        "the walk found {} files; it is not reading the source",
        read.len()
    );

    let found = breaches(&root);
    assert!(
        found.is_empty(),
        "Review Desk never starts, resumes or drives Claude (DEV-1331). Found:\n{}",
        found.join("\n")
    );
}

#[test]
fn this_file_is_where_it_says_it_is() {
    assert!(
        this_file().is_file(),
        "{THIS_FILE} has moved; the walk skips it by that path"
    );
    assert!(this_file().ends_with(THIS_FILE));
}

#[test]
fn every_allowed_file_still_exists() {
    let root = root();
    for rule in refused() {
        for (allowed, _, why) in rule.allowed {
            assert!(
                root.join(allowed).is_file(),
                "{allowed} is allowed {} because {why}, and is gone; drop it from the list",
                rule.name
            );
        }
    }
}

/// Each way of writing it is caught, including the six a reviewer planted that the first
/// version of this test passed, and a second process in the one file allowed one.
#[test]
fn every_way_of_writing_it_is_caught() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let root = directory.path().canonicalize().unwrap();
    let plant = |path: &str, body: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    };
    let c = CLAUDE;
    let cases = [
        ("crates/server/src/a.rs", format!("use std::process::Command as Cmd;\nfn a() {{ Cmd::new(\"{c}\").args([\"-p\", \"x\"]); }}\n")),
        ("crates/server/src/b.rs", "fn b() { std::process::Command::new (\"x\"); }\n".to_string()),
        ("crates/server/src/c.rs", format!("fn c() {{ home_dir().join(\".{c}\"); }}\n")),
        ("crates/server/src/d.rs", "use std::process::{\n    Stdio,\n    Command,\n};\n".to_string()),
        ("crates/store/src/e.rs", "use tokio::process::Command;\n".to_string()),
        ("web/app/probe.ts", format!("import {{ spawn }} from 'node:child_{}'\nspawn('x', [])\n", "process")),
        ("web/app/home.ts", format!("const at = '~/.{c}'\n")),
        ("web/app/dist/p.ts", format!("const run = '{c} -p'\n")),
        ("web/app/resume.ts", format!("const run = `{c} --resume`\n")),
        ("web/app/bin.ts", format!("const bin = '/usr/local/bin/{c}'\n")),
        ("web/e2e/drive.ts", format!("const how = 'stream-{}'\n", "json")),
        (
            "crates/harvest/tests/fixtures/hidden.rs",
            format!("fn h() {{ let _ = \"{c}\"; }}\n"),
        ),
        ("crates/cli/tests/f.rs", format!("const FLAG: &str = \"{c}  --{}\";\n", "print")),
        // Round 2's plants: a fifth crate, Rust outside `src`, the module aliased, libc in
        // braces, the package runner, Claude's name in capitals, and the dashboard's server.
        (
            "crates/runner/src/lib.rs",
            "fn r() { std::process::Command::new([\"cla\", \"ude\"].concat()); }\n".to_string(),
        ),
        (
            "crates/server/build.rs",
            "fn main() { let _ = std::process::Command::new(\"sh\"); }\n".to_string(),
        ),
        (
            "crates/server/zz_helper.rs",
            "use std::{fs, process};\n".to_string(),
        ),
        (
            "crates/store/src/g.rs",
            "use std::process as p;\ntype C = p::Command;\n".to_string(),
        ),
        ("crates/cli/src/h.rs", "use libc::{execvp};\n".to_string()),
        (
            "web/scripts/npx.mjs",
            format!("execSync('npx @anthropic-ai/{c}-code -p hi')\n"),
        ),
        ("web/app/cap.ts", format!("join(home, '.{}', 'x')\n", "Cl".to_string() + &c[2..])),
        ("web/app/upper.ts", format!("spawn('{}', [])\n", c.to_uppercase())),
        (
            "web/server/api/j.ts",
            format!("import {{ spawn }} from 'node:child_{}'\n", "process"),
        ),
        (
            "web/app/loader.ts",
            "const cp = process.getBuiltinModule(name)\n".to_string(),
        ),
        (
            "crates/harvest/src/gh.rs",
            "use std::process::{Command, Stdio};\nfn a() { Command::new(&self.program); }\nfn o() -> std::process::Output { todo!() }\nfn b() { Command::new(\"x\"); }\nfn c() { Command::new(\"y\"); }\n".to_string(),
        ),
    ];
    for (path, body) in &cases {
        plant(path, body);
    }
    // Things that are not breaches: a domain, the product's name in prose, a CLI subcommand.
    plant(
        "crates/cli/src/exit.rs",
        "use std::process::ExitCode;\nfn e() { std::process::exit(1) }\n",
    );
    plant("web/app/fine.ts", &format!("const docs = 'https://docs.{c}.com'\nconst who = 'Your own Claude Code session'\nenum MessageCommand {{}}\n"));
    plant("web/node_modules/x/index.js", &format!("spawn('{c}')\n"));
    plant(
        &format!("{RECORDED}/blob.json"),
        &format!("{{\"text\": \"~/.{c}/\"}}\n"),
    );

    let found = breaches(&root);
    for (path, _) in &cases {
        assert!(
            found
                .iter()
                .any(|line| line.starts_with(&format!("{path}:"))),
            "{path} was not caught; found {found:#?}"
        );
    }
    for path in [
        "web/app/fine.ts",
        "crates/cli/src/exit.rs",
        "web/node_modules",
        "crates/harvest/tests/fixtures/blob.json",
    ] {
        assert!(
            !found.iter().any(|line| line.starts_with(path)),
            "{path} should not be caught; found {found:#?}"
        );
    }
}

/// A symlinked directory is reported, not silently skipped; a symlinked file is read.
#[cfg(unix)]
#[test]
fn a_symlink_is_read_or_reported() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let root = directory.path().canonicalize().unwrap();
    let elsewhere = tempfile::tempdir().expect("another directory");
    let outside = elsewhere.path().join("x.ts");
    std::fs::write(&outside, format!("const how = 'stream-{}'\n", "json")).unwrap();
    std::fs::create_dir_all(root.join("web/app")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("web/app/linked.ts")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), root.join("web/app/linked-dir")).unwrap();

    let found = breaches(&root);
    assert!(
        found
            .iter()
            .any(|line| line.starts_with("web/app/linked.ts:")),
        "{found:#?}"
    );
    assert!(
        found
            .iter()
            .any(|line| line.starts_with("web/app/linked-dir:")),
        "{found:#?}"
    );
}
