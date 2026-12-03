# belay findings

Things belay lacks or does differently from what scree needs, found while
porting. Each entry: tried / expected / happened / suggested fix. Entries under "Clippy lint exceptions (SCR-78)" were fixed in belay.

Belay is locked at `cf52bf1761b591659da332a501ea8db78ce52ed0`, the `v0.1.1`
release tag. Two places name it as a tag: `Cargo.toml` (`tag = "v0.1.1"`, seven
dependencies) and `flake.nix` (`github:jeffutter/belay?ref=v0.1.1`). Three name
the full sha: `Cargo.lock` (eight belay packages, all `#cf52bf17...`),
`flake.lock` (node `belay`), and the three CI workflows (`ci.yml`, `cd.yml`,
`audit.yml`), which pin a sha after `@` because that is the only thing that makes
a reusable-workflow ref immutable. The `belay-pins` check (`flake.nix`) compares `flake.lock`'s rev against every
`git+` source in `Cargo.lock`, each belay dep's `tag` or `rev` in `Cargo.toml`,
and the `@<rev>` in each workflow. Every *lock* statement below points here instead of
repeating a hash.

Baseline binary (built from scree commit `e7631fa`, "chore: Release scree version
0.8.0"), for behavior diffs in later tickets: rebuild with `git archive e7631fa | tar -x -C <dir>` then `cargo build`.
The path used at the time was a session scratchpad that may be gone.

## `--project` is not a shared flag

- Tried: `belay_cli::global_args!("SCREE", human = "human")` for scree's global
  `--project` / `SCREE_PROJECT`.
- Expected: some way to add a tool-specific global flag.
- Happened: `global_args!` gives only `--db`, `--json`, `--text`, `--role`,
  `--author`, `--session`. `Root` can flatten `GlobalArgs` next to its own
  `#[arg(long, global = true, env = "SCREE_PROJECT")] project`, and clap accepts
  it at any level. No belay change is needed; `src/main.rs` keeps it on `Root`.
- Suggested fix: none required. A line in `docs/adopting.md` saying a tool may
  add its own global beside `GlobalArgs` would help.

## Env-only values are not in `Globals`

- Tried: reading the role, author and session for the old `scree::run`.
- Expected: values folded from `SCREE_ROLE` etc. as the old clap args did.
- Happened: `Globals` holds only what the command line typed; the resolved
  identity is in `cli.caller()`. The skeleton shim re-reads `SCREE_ROLE`,
  `SCREE_AUTHOR` and `SCREE_SESSION` from the environment for the old code.
  The shim goes away as commands move onto `cli.caller()`.
- Suggested fix: none; this is documented behavior.
- Resolved (SCR-76): `scree::run` takes the caller from `cli.caller()`; `OldCli`, `explicit_role` and the `SCREE_*` re-reads are gone. Accepted differences: an invalid `SCREE_ROLE` is now a usage error (exit 2) instead of being ignored, and belay also treats `CLAUDE_CODE_ENTRYPOINT` and `PI_CODING_AGENT` as agent markers (the test harness scrubs both).

## `cargo tree -d | grep belay` is not empty

- Happened: it prints lines, but only because belay crates are listed as
  dependents of duplicated third-party crates (`signal-hook` 0.3.18 and 0.4.6,
  `syn` 2 and 3). Every belay crate resolves to one revision (see lock statement
  above); `cargo tree -d | grep '^belay'` is empty.
- `cargo tree -i rusqlite` shows one version, 0.43.0, shared with
  `belay-sqlite`.

## Unused dependency warnings

- Resolved: `belay-skill`, `belay-sqlite`, `belay-git` and `belay-discovery` are
  all used now (`src/skill.rs:8`, `src/db.rs:22,30`,
  `src/lifecycle.rs:228` + `src/tui/state.rs:15`, `src/web/control.rs:12`);
  `cargo check --all-targets` is quiet.

## Export, import, graph, streams (SCR-57)

- `export` writes JSON through `json_out` → `RawText::done` behind `Reply`
  (`src/lib.rs:352`), and `graph --format mermaid` writes plain text via
  `RawText::line` (`src/lib.rs:261`). Neither is an `Outcome::Print` string
  anymore.
- `import` exits 1 when it skipped records (`report.warning()`): a result with Findings status in the results ticket.
- `import` reads in three steps: `ByteSource::resolve` for stdin
  (`src/lib.rs:356`), `import::load` for a path (`src/import.rs:43`),
  `import::parse` for the DOM (`src/import.rs:193`). See the ByteSource section
  below. `graph --format mermaid` conflicting with `--json` stays a usage error
  in the adapter. No behavior change observed; the four test files pass unchanged.

## Forcing a Role (SCR-58)

- Tried: finding a way for `belay_cli::Cli` to override the caller's Role (web forces human, tui defaults to human).
- Expected: a setter or constructor option on the caller.
- Happened: none found; `cli.caller()` reflects flags and env only. The override stays in the adapter: `identity::resolve(Some(Role::Human), ...)` in `src/lib.rs` before `start_web` / `start_tui`.
- Suggested fix: optional `Cli::caller_with_role(Role)`; not required.
- Resolved (SCR-76/SCR-94): `identity::resolve` is gone. Web uses
  `cli.caller_with_role(Role::Human)` (`src/lib.rs:199`); tui uses it only when
  no Role was stated (`src/lib.rs:137-146`). Sweep advisories are contract
  warnings carried through `Report::warnings` (`src/sweep.rs:275-279` mapped at
  `src/lib.rs:244-246`), independent of `SCREE_LOG`. The info line stays a
  tracing event. Known hole: the tui start path drops those advisories — SCR-103.

## Errors (SCR-59)

- `ErrorBody::new` appends the source chain, so `Error::Db` and `Error::Io` now carry a fixed text ("database error", "I/O error") and the cause follows; messages read "database error: <rusqlite text>".
- `Cli::finish` needs a `Render` type for the success side even when a command
  only failed (unreadable cwd, a failing old command). There is no uninhabited
  `Nothing` type; `src/main.rs:16-18` turbofishes
  `cli.finish::<belay_core::Reply, _>` for the unreadable-cwd path. `Cli::fail`
  is still absent in belay at the locked revision (only `finish`,
  `belay-cli/src/output.rs:44`) — keep it as the suggested fix. Note
  `Error::detail()` (`src/error.rs:82`) is scree's chain renderer since SCR-90.
- Accepted (SCR-77): `Error::Db` is gone. A bare `rusqlite::Error` converts into `Error::Database(belay_sqlite::Error)`, whose own `From<rusqlite::Error>` picks `Busy` or `Sqlite`; scree no longer repeats the busy/locked check. The message still reads "database error: <cause>".
- SCR-90: scree keeps wrapped causes in the source chain via `Error::caused(category, message, source)` instead of interpolating them into the message string. The interpolation workaround is gone; belay's `ErrorBody` renders "message: cause" from the chain.

## Results as Report and Render (SCR-60)

- Every result is a `Render` type behind `belay_core::Reply` (a boxed `dyn
  Render`; plain text comes from each result's `text()`, not `RawText`).
  `RawText` is the raw-bytes type (`belay-core/src/render.rs:63`). `Outcome` and
  `output::decide_format` are gone.
- Tried: `Render` for text that can be empty (empty list, graph with nothing). Expected: the old blank line. Happened: belay writes nothing for empty text. Accepted (SCR-77): scree's `"\n"` shim is removed, so an empty list, graph, streams or sweep writes nothing in text. The belay contract check wants non-empty text from its `ok` command, so `tests/contract.rs` uses `streams` (which always prints a header) instead of `list`. Suggested fix: say in `docs/contract.md` that empty text is written as nothing.
- Tried: `Report::warnings` for import. Happened: belay writes `warning: <text>` itself, so `import::Report::warning()` no longer carries the prefix; stderr is byte-identical.
- Observed difference: `export --text` still refuses, but the error is now written in text (`error: ...`) because the error format follows the chosen format. This is the table row "Parse errors follow the JSON or text error contract" in spirit; add it to the table if it is not covered.
- The bare-`scree` hint under a human list (`hint: run scree --help`) was unreachable since `main` answers a bare call with help; the code is removed here. SCR-72 restored bare listing (`src/main.rs:22-29`, `src/lib.rs:225`) but never brought the `hint: run scree --help` line back — a bare human list prints without it. This is an open product gap, not a plan.
- Export writes its JSON through `json_out` → `RawText::done`, so a value that
  cannot serialize is exit 1, not silence (SCR-91). `graph --format mermaid`
  uses `RawText::line`; `skill` returns belay's `Generated`; `tui`/`web` return
  `RawText::empty()` (`src/lib.rs:148,201`); the quiet commands print nothing
  because their text is empty. `Render::raw` still exists as a trait method with
  a `None` default (`belay-core/src/render.rs:19`) — what SCR-84 deleted was the
  `raw` arm of scree's `render!` macro, not the method.

## Long text arguments (SCR-62)

- Tried: reporting which field an empty, over-long or non-UTF-8 text came from.
- Expected: `TextError` to carry the field name, as the old `text_arg` messages did.
- Resolved (SCR-82): `belay_cli::TextError` now carries `field` (the `TextName::NAME`) and `cause`; scree's `Error::Text` wraps it with `#[from]`. Messages name the argument by belay's name (`description`, `body`, `reason`), no longer `--description` or `comment body`.
- Suggested fix: `TextError` variants (or `resolve`) carrying `TextName::NAME`.
- Tried: non-UTF-8 stdin. belay categorizes `NotUtf8` as `invalid` (exit 4); scree returned usage (exit 2). Accepted (SCR-77): scree takes belay's category, so non-UTF-8 stdin or file bytes exit 4 with code `invalid`; the override in `Error::category` is removed. A stdin that cannot be read at all (a directory) is still a usage error, exit 2.
- Usage lines list a required text group first: `scree comment add [OPTIONS] <BODY|--body-file <PATH>> <ID>`, though the positional order is still `ID BODY`. Cosmetic; clap renders required groups before positionals.
- A text positional's arg id is `<name>_inline`; the generated reference already shows the value name, and `src/skill.rs` has no `_inline` handling (SCR-77 checked `scree skill` for `_INLINE`: none).
- A stdin that is a terminal is now refused (`cannot read standard input from a terminal`); the old code read the terminal. Covered by "Text input" differences; worth a line in the table.
- Limits chosen: description, plan, handoff, evidence, comment body, rationale 1 MiB; criterion, reason, question, option, answer 64 KiB; title 4 KiB (`src/cli.rs:19-102`). `import FILE` now also accepts `-` for stdin via `ByteSource` (SCR-87), superseding the old "path only" note. `--title -` and `add -` read stdin (TitlePositional and TitleFlag support `-`), so the old `add -` still works; titles have no `--title-file`.

## Database port: `.migrate.lock` file and error wording

- Tried: `belay_sqlite::Database::open` in place of the old `db::open`.
- Happened: a database that is behind now gets a `<db>.migrate.lock` file
  beside it (kept, never removed). The "schema newer than supported" message
  now ends "upgrade the program" where the old one said "upgrade scree"; exit
  code 8 and the JSON `storage` code are unchanged. The `uuid_v7` function
  registers through `Database::setup` before migration 8 with no trouble.
- Suggested fix: none needed; both belong in the design doc's "Behavior that
  changes" table.

## Git scope with belay-git (SCR-64)

- Behavior differences observed, in addition to the design doc's "Submodule scope changes" row:
  - Git cannot start (empty `PATH`): `scope::detect` now returns an error, exit 8 (storage), nothing written. The old binary read it as "no repository" and used `LOCAL`; `scree sweep` used to skip every Project with a warning and exit 1, now exits 8. The design doc's table has no row for this; the ticket asks for exit 8. Suggested table row: "Git that cannot run is a storage error, not 'outside a repository'".
  - A directory that does not exist: resolved (SCR-82). `belay_git::detect` returns `Scope::None`, which is what `--project-root`, `sweep --project` and `project relink` need to fall back to a lookup by stored path.
  - Linked worktree of a `--separate-git-dir` repo without `core.worktree`: Unscoped (LOCAL), as the table says (cairn's row); scree's test named in the third sub-bullet no longer exists; the case is pinned in belay instead (`belay-git/tests/scope.rs:253`, `Scope::None`). With `core.worktree` set, scope is unchanged.
- Stored Project roots checked against belay-git on a `sqlite3 .backup` copy of the real database: all 6 roots detect to themselves as `Checkout` (colmena, cairn, human-ai-cli, scree, windmill, /tmp/sttest).
- Resolved (SCR-82): `belay_git::head`, `resolve_commit` and `worktrees` replace `scope::head`, `scope::resolve_commit` and the git call in `sweep::open_worktrees`; scree uses `belay_git::Scope` (`None`, not `Unscoped`). `sweep.rs` keeps its guard that the root is in git's list (`src/sweep.rs:108-111`), so an empty list skips the Project.
- `sweep.rs` lists worktrees with `git worktree list` and does not use `detect`, so a scope-class change cannot archive tickets.

## Server discovery with belay-discovery (SCR-65)

- Wire shape: the status reply is now `{version, pid, port, url}` (old: `{port, url}`). `scree web status` prints it unchanged in JSON; `--text` prints the bare URL through `StatusText` (`src/web/control.rs:26-29`). `scree doctor` reports server presence with `belay_discovery::report` (`src/lib.rs:183-186`).
- Cross-version, checked with the baseline binary (built from scree commit `e7631fa`) on temp databases:
  - New server, OLD `web status`: prints `{"port":N,"url":"..."}` and exits 0. The old reader ignores the extra `version` and `pid` fields. No incompatibility.
  - OLD server, new `web status`: prints `{"port":N,"url":"..."}` and exits 0. belay's `ServerStatus` makes `version` and `pid` optional and omits them when absent, so a missing field is not an error. Difference: the output has no `version` or `pid` keys for an old server.
  - The socket is mode `srw-------` and sits at `<db>.sock`; the lock is `<db>.sock.lock` and is never removed (as before).
- Behavior differences, suggested rows for the design doc's "Behavior that changes" table:
  - Discovery failures (lock file cannot be opened or locked, socket cannot be bound, a path too long for a socket, a server that cannot be asked or replies badly) are exit 8 (storage); the old code reported exit 1. A second server on one database is still exit 1, with the same message naming the URL (scree builds it from the holder's reply, because belay's own message does not).
  - A non-socket file at the socket path is left alone and `scree web` exits 8 (was 1). `web status` treats it as no server (connect to a regular file is refused), as before.
  - A path too long for a socket: the server fails to start (exit 8), `web status` reports no server (exit 3), as before apart from the exit code.
  - The socket is bound after the TCP listener, as belay documents, and removed after the listener stops. Clients that connect before the answerer runs wait for it; the old server accepted from a thread at once.
- Nothing missing from belay-discovery was found. One gap in belay's own error text: `AlreadyServing` says "a server is already serving <db>" and carries the holder's status only as an untyped map, so scree reads `url` out of the map by name.
- Who depends on the `web status` shape: `nix/home-module.nix` mentions `web status` in comments only (line 9); the Herdr mod (`herdr/scree/mods/scree/main.js`) never calls it. Neither needs a change for the new shape.

## The skill reference drops required-one-of groups and keeps unused exit rows

- Tried: `belay_skill::Skill` for `scree skill`.
- Expected: the reference says that `reorder` needs exactly one of
  `--before/--after/--first/--last` and `move` one of `--worktree/--root`, as
  the old usage line (`<--before ...|--first|--last>`) did; and the exit table
  lists only statuses scree uses.
- Happened: the usage line shows `scree reorder <ID> [OPTIONS]` and the
  arguments are plain bullets, so the rule is gone. The table always has the
  `7` (timed out) row, which scree never returns. The `--criterion` help lost
  the sentence that a question goes in `decision add` (belay's text type owns the
  help); `workflow.md` already says it.
- Resolved: the locked belay renders both group usage lines correctly
  (`src/snapshots/scree__skill__tests__snapshot.snap:262,272`). But the
  prescribed cleanup was never done: `src/cli.rs:638,641` still say "give exactly
  one of ..." in the descriptions, so the rule is stated twice in the reference.
  That duplication remains open. The `7` (timed out) row is still emitted
  unconditionally by belay (`belay-core/src/exit.rs:59-65`) and scree still never
  returns it (`src/error.rs:98-111`) — open. The `--criterion` sentence is
  restored (SCR-74, `src/cli.rs:44-50`, snapshot line 144).

## Reference lists a subcommand group only when it has a record

- Happened: `criteria`, `dep`, `comment` and `decision` no longer have a section
  of their own (only their children do). Nothing in the prose pointed at those
  headings. No fix needed; recorded for the migration table.

## Nix packaging with mkTool and mkServiceModule (SCR-68)

- Option diff, old `nix/home-module.nix` vs `belay.lib.mkServiceModule` (`optionName = "scree-web"`): `services.scree-web.{enable,package,port,extraArgs}` all remain with the same types and defaults (port 7733, extraArgs `[ ]`). No option is lost. Lost text only:
  - `port` description no longer says that 0 picks a free port at each start, that `scree web status` reports the bound port, or that a taken port makes the service restart until free; the `example = 0` is gone.
  - `extraArgs` description and example no longer mention `--i-know-this-is-open` or that a non-loopback `--bind` has no login (the example is `[ "--bind" "0.0.0.0" ]`).
  - Suggested fix: let `mkServiceModule` take extra text for the `port` and `extraArgs` descriptions (or an `extraArgsExample`).
- New: an assertion that the host is macOS or Linux. Same: unit text, `SCREE_DB`, `PATH` (git first, `path = pkgs: [ pkgs.git ]`), `Restart=always`, `RestartSec=5` (`restartSec = "5"`), log file names. The rendered Linux unit has one `ExecStart` line (read from `checks.x86_64-linux.home-module`).
- `homeManagerModules.default` is now `import ./nix/home-module.nix { inherit self belay; }` because the module needs belay's `lib`.
- `mkTool` `src` must be a fileset; scree lists `Cargo.toml`, `Cargo.lock`, `clippy.toml`, `src`, `tests`, `skill` and `docs` (`src/web/assets.rs` includes `docs/design-system/tokens.css`).
- Flake inputs: `belay` follows scree's `nixpkgs`, `flake-utils`, `rust-overlay`, `crane` and `home-manager`. Its input URL pins the `v0.1.1` release tag (`?ref=v0.1.1`) and `flake.lock` locks that to the commit named in the lock statement above, so `nix flake update belay` cannot drift ahead of what Cargo resolves. After a belay history rewrite, raise the tag in `Cargo.toml` and `flake.nix`, then re-lock with `nix flake update belay` and `cargo update -p belay-core`.
- Fixed in scree, not belay: the web request log lost the cause of a 500 (`storage: database error` with no "not a database") because `Error::Db` has fixed text. `src/web/error.rs` now logs `belay_core::ErrorBody::new(&err).message`, the text plus the cause chain; `tests/web_live.rs unreadable_database_is_a_generic_500_and_the_detail_is_logged` passes again.
- Untracked files are invisible to a flake build, so `git add -N` was run on the new files (`clippy.toml`, `src/lifecycle.rs`, `src/notes.rs`, `tests/specs.rs`, `docs/belay-findings.md`) for `nix flake check`. Use the same trick for future untracked files.

## Parity run (SCR-70)

The port was checked with a one-off parity script (removed in SCR-79; it is in the history before that commit), which ran 142 scripted steps against the baseline binary and the new one, each on its own temp database, and diffed exit status, stdout and stderr after normalising timestamps, UUIDs, paths and shas. At the time of the parity run it compared the command inventory (47 commands) and every command's long flags, and checked that the new binary's error stream is JSON unless `--text` was given. Result on this tree: zero unclassified differences in both modes. `tests/contract.rs` runs `belay_test::check_binary` plus the conflict (exit 5), refusal (exit 4), not-found (exit 3) and human-only role cases, each checking that a failure changes nothing.

Differences observed, all classified (suggested rows for the design doc's "Behavior that changes" table):

- Parse errors: JSON on stderr (`{"error":{"code":"usage",...}}`) unless `--text`; the old binary wrote clap's plain text. Same message, same exit 2. Under `--text`, any error is now `error: <message>` where it used to be JSON.
- Database errors: exit 8 and code `storage` where it was exit 6 and `database`; "file is not a database" now carries the sqlite cause; the newer-schema message ends "upgrade the program" (was "upgrade scree"). Checked on a non-database file and a copy with `user_version` 99.
- `skill --check` on a missing or different file: text `missing: PATH` / `different: PATH` and JSON `{"path","state"}`; old printed `stale or missing: PATH` in both formats. Exit 1 both.
- `--help` and `scree skill`: layout only. New `--<field>-file` twins on text flags, belay's global flags listed in its own order, a "Long text" section and an exit-code table in the skill, `reorder`/`move` usage lines no longer show the required one-of group (the rule moved into the command description).
- `<db>.migrate.lock` appears beside a database that was opened.
- All success output (JSON and text) of every step is byte-identical; `user_version` is 8 on both.

Schema compatibility, on a `sqlite3 .backup` copy of the real database, in both directions: rows written by the new binary read by the old and the reverse give equal `list`, `show`, `export`, `decisions`, `streams` output, and `user_version` stays 8.

Consumers checked, report only: `herdr/scree/mods/scree/main.js` parses the last JSON error line and only matches message text for "no project"/"no binary", so the JSON usage errors and exit 8 do not change its behavior; `ralph-scree` and `talus` (home-manager `pi-extensions`) use exit 5 and exit 3 only; nothing found depends on exit 6, the `database` code or the `web status` output shape. The installed scree skill text in home-manager does not mention exit 6.

The tree now has 42 leaf commands and 743 tests.

## Error Display carries no cause outside the CLI (SCR-73, SCR-75)

- Tried: fixed `Error::Db` / `Error::Io` text ("database error", "I/O error") with the cause appended by `belay_core::ErrorBody::new`.
- Expected: every surface shows the cause, as the old `database error: {0}` did.
- Happened: only the CLI error path goes through `ErrorBody`. The web 500 log was fixed in SCR-68 (`src/web/error.rs`); the TUI status line (`src/tui/effects.rs`, about 23 `e.to_string()` sites) still showed only "database error". Tracked as SCR-73 and SCR-75.
- Suggested fix: a belay helper that renders an error with its source chain (`ErrorBody::new(&e).message` as a plain function, e.g. `belay_core::display_chain`), so adapters other than the CLI do not rebuild it.
- Resolved (SCR-73/75/90): the TUI maps errors through `e.detail()` (19 sites in `src/tui/effects.rs`, no error `to_string()` left) and the web log uses `ErrorBody::new(e).message` (`src/web/error.rs:46`). Belay still offers no `display_chain` helper; the ask lives in SCR-101's orbit.

## Help text of a text type (SCR-74)

- Tried: `RepeatedText` for `--criterion`.
- Happened: the help lost "repeatable" and the sentence sending questions to `decision add`; the generated skill had one fewer `decision add` mention. Tracked as SCR-74.
- Suggested fix: let a text type take extra help text (or a suffix) from the tool.
- Resolved (SCR-74): the `--criterion` sentence is restored (`src/cli.rs:44-50`, snapshot line 144). The belay-side ask (extra help text on a type) stays open.

## Bare invocation (SCR-72)

- Happened: `Cli`'s help-on-no-command path answered a bare call before the tool could apply its own rule (list tickets for a human on a TTY). scree's skeleton `main` returned help and exit 2. Tracked as SCR-72.
- Suggested fix: document that the tool must handle `command == None` itself, or offer a hook for a default command.
- Resolved (SCR-72): `src/main.rs:22-29` checks for a bare call and lets a human at a terminal fall through to `Command::List` (`src/lib.rs:225`). The belay-side ask (a default-command hook) stays open.

## SCREE_FORMAT bypassed the format checks (SCR-86)

- Tried: `globals.json` and `globals.text` reported "JSON" for a pipe or an agent marker, so `export` and `graph --format mermaid` refused on a default rather than an explicit choice.
- Expected: those two commands should refuse only when the caller explicitly chose the conflicting format, not when it came from an environment default.
- Happened: `cli.format()` now returns `(Format, FormatReason)` and both arms refuse only on `Flag | Variable` (`src/lib.rs:231-246`, `src/lib.rs:335-342`). Regression tests in `tests/graph.rs` and `tests/export.rs`; `docs/cli.md` names both sources.
- Resolved (SCR-86).

## Web HTTP statuses duplicated belay's category table (SCR-85)

- Tried: scree kept its own per-variant match mapping error categories to HTTP status codes.
- Expected: one source of truth for the category-to-status mapping.
- Happened: `Category::http_status` is the single source (`src/web/error.rs:18`, used at `src/web/error.rs:49`). The response status and the log kind both derive from the category, and a Busy error answers 503 everywhere, matching the CLI's exit 8.
- Resolved (SCR-85).

## import read files but not stdin (SCR-87)

- Tried: the import positional was a plain `PathBuf`, so `scree import -` failed, and scree had its own byte rules for reading stdin.
- Expected: `scree import -` should read stdin like every other text argument.
- Happened: `belay_cli::ByteSource` owns the byte rules (`src/cli.rs:296`; `-` reads stdin to 16 MiB, terminal stdin refused) and `import::load` handles the unchecked path branch (empty path, over-limit, non-UTF-8). The default help described an html Bundle; `source_help!(ImportPath, ...)` now states the correct sentence (v0.1.1).
- Resolved (SCR-87, SCR-101, SCR-109).

## The colour rule and the Unicode rule lived twice (SCR-88, SCR-89)

- Tried: `output::use_color` and a second copy in `src/tui/theme.rs` decided colour; `graph::use_unicode` and another heuristic in theme.rs decided glyphs, with different defaults.
- Expected: one predicate per decision, threaded from the CLI.
- Happened: `belay_core::Style::from_env(&env)` (v0.1.1) gives the TUI its colour choice without threading `Cli::style()`. `output::use_unicode` (`src/output.rs`) is the one glyph predicate. `belay_test::isolated_command` scrubs `TERM`/`LANG`/`LC_ALL`/`LC_CTYPE` so results do not depend on the host.
- Resolved (SCR-88, SCR-89, SCR-101, SCR-109).

## Diagnostics went unused (SCR-93)

- Tried: belay's `Diagnostics` struct existed with no tool filling it.
- Expected: a diagnostic command that reports how the current call is configured.
- Happened: `scree doctor` now answers role, format, database, scope and server through it (`src/lib.rs:166-188`), with `DATABASE.report` never opening the file. Two follow-ups found since: SCR-104 (doctor leaves `-wal` and `-shm` beside a database its docs say it never opens) and SCR-106 (`database.problem` text comes from belay's sentence, so a reword breaks scree's CI).
- Resolved (SCR-93).

## Read-only open creates -wal and -shm siblings (SCR-104)

- Tried: `belay_sqlite::Database::report(path)` which calls `connect_read_only` internally.
- Expected: reading a WAL-mode database's schema version without creating any files.
- Happened: SQLite creates `-wal` and `-shm` beside the database when opening a WAL-mode file read-only. belay documents this: "SQLite may still create the `-wal` and `-shm` files beside it" (`belay-sqlite/src/lib.rs:165-167` at rev cf52bf1).
- Suggested fix: none in belay; the behavior is inherent to SQLite's WAL implementation. A tool that must avoid side-effects should read `user_version` from the file header (offset 60, 4 bytes big-endian) when no live WAL needs joining.
- Resolved (SCR-104): scree's `db::read_only_report` reads the header directly when `<path>-wal` is absent or zero-byte, and falls back to `DATABASE.report` only when a non-empty WAL exists (the siblings are already there).

## Candidates confirmed or dropped

- Global `--project` / `SCREE_PROJECT` not in `global_args!`: confirmed, no change needed (first entry).
- No role override for web/tui: confirmed (Forcing a Role).
- Discovery status gained `version` and `pid`: confirmed, compatible both ways (SCR-65).
- rusqlite version alignment: confirmed one version, 0.43.0, shared with `belay-sqlite`.
- `mkServiceModule` option coverage: no option lost; description text lost (SCR-68).
- Title positional and `-` stdin: works, `add -` still reads stdin; titles have no `--title-file` (Long text arguments).
- SCREE_FORMAT bypassed format checks: confirmed, fixed (SCR-86).
- Web HTTP statuses duplicated belay's category table: confirmed, fixed (SCR-85).
- Import read files but not stdin: confirmed, fixed (SCR-87).
- Colour and Unicode rules lived twice: confirmed, fixed (SCR-88, SCR-89).
- Diagnostics went unused: confirmed, fixed (SCR-93).
- Duplicate one-of wording in `src/cli.rs:638,641`: open.
- Unused `7` (timed out) exit row in the skill reference: open.

## Not done / unverified

- Everything is committed on main; the port landed across SCR-55..SCR-99.
- The new binary was never run on the real database; compatibility was checked on `sqlite3 .backup` copies and temp databases only.
- macOS: the launchd path of `mkServiceModule` was not run; only the Linux unit text was read back from `checks.x86_64-linux.home-module`.
- SCR-101 shipped in belay v0.1.1; its three scree-side adoptions landed in SCR-109.
- SCR-77 is still `ready` even though its code shipped in `9ad90c5` — bookkeeping debt, not closed here.
- Design doc "Behavior that changes" table: the suggested rows above (git cannot run, discovery exit 8, non-UTF-8 stdin exit, terminal stdin refusal, error format under `--text`, `skill --check` wording) are not yet added to it. No such table exists anywhere under `docs/` today, so the suggested rows remain unplaced.
- Non-UTF-8 stdin now exits 4 (`invalid`), decided in SCR-77 in favour of belay's category.

## Clippy lint exceptions (SCR-78)

- Env and tty: scree's own `identity::Env` (String values, no stderr tty) is gone; `identity::Env` re-exports `belay_core::Env` and `main.rs` passes `cli.env()`. Behavior difference accepted: values are `OsString`, and a non-UTF-8 value reads as unset through `get` (it was dropped before). `$VISUAL` / `$EDITOR` read through `env.get`.
- stderr lines (sweep warnings, `scree web` listening, open-network and per-request lines): they are neither results nor warnings of a command. Tried `Cli::warn` (needs a `Cli` that an axum handler does not hold, and prints `warning: ` itself). Happened: no logging API. Fixed in belay: `Cli::init_logging()` sends `tracing` events to stderr (level from `SCREE_LOG`, default `info`); scree logs with `tracing::info!`/`warn!` and calls it once in `main`. Output differs: each stderr line now carries belay's `tracing` format (timestamp, level, target) instead of a bare line.
- Terminal ownership (raw mode, alternate screen, mouse): belay has no terminal-session API and it is outside its scope (crossterm and ratatui). Decision: one narrow allow, `terminal::out()` in `src/tui/terminal.rs`, the only place the TUI touches `io::stdout()`.
- Test code: clippy has no per-target setting for `disallowed_methods`. Fixed in belay: `mkTool` takes `clippyTestArgs`, a second check `clippy-tests`. scree lints `--lib --bins` with the lints and `--tests` with `-A clippy::disallowed_methods -A clippy::disallowed_macros`. A local `cargo clippy --all-targets -- -D warnings` now reports the test code's env reads; run the two commands in AGENTS.md instead.

## Re-lock after a belay history rewrite

Seven places name the pin (see the lock statement at the top): the tag in
`Cargo.toml` and `flake.nix`, then `Cargo.lock`, `flake.lock`, and the three CI
workflows. If belay's history is rewritten, the commit behind `v0.1.1` gets a new
sha. Re-lock all seven in this order:

1. Update the `tag = "v0.1.1"` in `Cargo.toml` (seven belay lines) and
   `?ref=v0.1.1` in `flake.nix` if the tag was moved. If the tag still points
   at the right release, skip this step.
2. `cargo update -p belay-core` — cargo resolves from the manifest, so
   Cargo.toml must be correct before this command can succeed. A revision the
   remote has lost makes it fail with "revspec … not found" until the manifest
   is edited.
3. `nix flake update belay`.
4. Replace the `@<sha>` in each of `.github/workflows/ci.yml`, `cd.yml` and
   `audit.yml`.
5. `cargo nextest run && nix flake check`.

The `belay-pins` check verifies that `Cargo.toml` tags match `flake.lock`'s
`original.ref`, that every `git+` source in `Cargo.lock` ends with the locked
rev, and that the three workflows reference it.
