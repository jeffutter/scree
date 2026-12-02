# Scree

Scree is a ticket tracker for you and your coding agents. Tickets have a status, acceptance criteria, comments, dependencies and subtasks. An agent claims the next ready ticket, works it, checks off criteria with evidence, and marks it done. You read the same tickets from the command line, a terminal UI, [Herdr](https://herdr.dev) or a browser.

Everything runs on your machine. Scree is one binary with one SQLite file. It has no accounts, no cloud service, and nothing that has to stay running.

## Demo

A silent tour in a little over two minutes: Claude Code, the command line, worktrees, decisions, the terminal UI and Herdr.

https://github.com/user-attachments/assets/ea594bf9-9287-48bd-af8b-b096d6b8a83e

Recorded from the real binary and composed by the scripts in [`demo/`](demo/README.md).

## Install

Scree runs on Linux x86_64 and macOS aarch64. Check the install with `scree --version`.

### With Nix

Try it without installing:

```sh
nix run github:jeffutter/scree -- list
```

Install it into your profile:

```sh
nix profile install github:jeffutter/scree
```

Or add it to a flake. Add `scree.url = "github:jeffutter/scree";` to your inputs, then use `inputs.scree.packages.${system}.default` in `environment.systemPackages` or `home.packages`. To pin a release, use `github:jeffutter/scree/v0.8.0`.

### From a GitHub release

Each [release](https://github.com/jeffutter/scree/releases) has a tarball and a `.sha256` file per platform. Download both, verify, and put `scree` on your `PATH`:

```sh
VERSION=v0.8.0
PLATFORM=macos-aarch64    # or linux-x86_64
gh release download "$VERSION" -R jeffutter/scree -p "scree-$VERSION-$PLATFORM.*"
shasum -a 256 -c "scree-$VERSION-$PLATFORM.sha256"
tar xzf "scree-$VERSION-$PLATFORM.tar.gz"
install -m 755 scree ~/.local/bin/scree    # any directory on your PATH
```

Without the `gh` CLI, download the same two files from the release page in a browser. On macOS a browser download is quarantined and Gatekeeper may block the binary. Clear it with `xattr -d com.apple.quarantine scree`.

### From source

Build inside `nix develop`, which provides the Rust toolchain. A plain `cargo build` needs a C compiler on your `PATH` for the bundled SQLite. The binary is `target/debug/scree`, or `target/release/scree` with `--release`.

## Set up your agent

Agents learn scree from a skill file. Scree generates it from its own command definitions, so it matches the version you installed:

```sh
mkdir -p ~/.claude/skills/scree
scree skill > ~/.claude/skills/scree/SKILL.md
```

Any agent that reads Markdown instructions can use the same file. To check whether an installed copy is out of date after an upgrade, run `scree skill --check ~/.claude/skills/scree/SKILL.md`. Exit code 1 means regenerate it.

Nix users can link the `skill` package from this flake into the skills directory instead.

Inside Claude Code, scree prints JSON on its own. For another harness, export `SCREE_FORMAT=json`.

## Work a ticket

1. Create tickets, or ask your agent to. New tickets are `draft`, and you promote them to `ready` when they are worth doing:

   ```sh
   scree add "Fix the login redirect" --criterion "Redirect keeps the query string"
   scree ready SCR-1
   ```

2. Ask your agent to pick up work. For example: "Take the next scree ticket and work it."

3. The agent runs `scree start --next`, which claims the first available ticket for it. The claim is atomic, so several agents can work one repository without taking the same ticket. It reads the description, plan and comments, does the work, and adds a comment for each finding.

4. As each acceptance criterion is met, the agent runs `scree check SCR-1#1 --evidence "..."`. A check is a claim by whoever made it, stored with their evidence. Scree does not verify it.

5. The agent runs `scree done SCR-1`. It is refused while a criterion is unchecked. An agent that cannot finish a ticket releases it back to `ready`, or abandons it with a reason.

Some tickets are marked for a human with `--for human`. `scree next` hides them from agents and reports how many are waiting, and an agent cannot start one.

## One command line for you and your agents

The commands your agent runs work for you too. On a terminal they print text. In a pipe or an agent session such as Claude Code, they print JSON. Force one with `--text` or `--json`.

```sh
scree list                           # open tickets in the current worktree
scree list --available               # ready and unblocked
scree show SCR-12                    # the full ticket
scree next                           # the next available ticket for you
scree dep add SCR-14 SCR-12          # SCR-14 waits for SCR-12
scree reorder SCR-15 --before SCR-12
scree comment add SCR-12 "Needs a design call"
scree graph                          # the dependency graph
scree streams                        # which tickets can be worked in parallel
scree export --all > tickets.json    # every ticket of the project, as one file
scree import tickets.json            # load that file here as new tickets
scree export --all | scree import -  # or pipe directly
```

Run `scree --help` for the full list, or read the [CLI reference](docs/cli.md).

## Projects and worktrees

Scree reads the scope from git. A ticket belongs to the repository and worktree it was created in, and `list` and `next` show the current worktree. Widen the view when you want to:

```sh
scree list --all-worktrees           # the whole project
scree list --all-projects            # every project on this machine
```

When a worktree is removed, its done tickets are archived and its unfinished tickets are abandoned and then archived. This happens when a command touches the project, or on request with `scree sweep`. Set `SCREE_NO_SWEEP=1` to turn it off. There is no `delete`: a ticket is abandoned, never removed.

Ids work from any directory. Outside a git repository, a write needs `--project PATH`, or it creates an unscoped `LOCAL` ticket.

## Decisions

When an agent meets a question that you should settle, it records a decision and links it to a ticket. The ticket stays blocked until you answer, and one decision can block several tickets.

```sh
scree decision add SCR-12 "Round per line item, or on the total?" \
  --option "Per line item" --option "On the total" --recommend 2

scree decisions                      # what is waiting for you
scree decision answer D-1 --accept   # take the recommendation
scree decisions --decided            # past answers, for the next agent
```

You can also answer with `--option N` or your own text. Only a human can answer: an agent is refused.

## Terminal UI

Run `scree tui` for a board, a list and a ticket detail view. A banner shows how many decisions are waiting; press `W` to answer them. The screen updates when an agent changes tickets in another process. Press `?` for every key; `q` quits. See [`docs/tui.md`](docs/tui.md).

## Herdr

[`herdr/`](herdr/README.md) holds a [Herdr](https://herdr.dev) mod: a side panel of the focused space's tickets, a full-window board of every project, and a list of open decisions you can answer there, with their count on a tab bar button. You can also change a ticket's status, edit it, comment, and file new ones. The [mod's README](herdr/README.md) covers installing it and the layout changes it needs. The flake exports it as `packages.<system>.herdr-mod`.

## Web UI

Run `scree web` and open the printed address (loopback, port 7733 by default) for the same tickets in a browser, with live updates. `scree web status` prints the address of the running server, so `open "$(scree web status --text)"` opens it. It exits 3 when none runs. See [`docs/web-ui.md`](docs/web-ui.md).

The flake's Home Manager module keeps the server running as a user service (launchd on macOS, systemd on Linux), on port 7733 by default (set `services.scree-web.port`; 0 picks a free port):

```nix
imports = [ inputs.scree.homeManagerModules.default ];
services.scree-web.enable = true;
```

The service and the CLI find each other through the database path. It uses `scree/scree.db` under Home Manager's `xdg.dataHome`, so a shell with a different `SCREE_DB` or `XDG_DATA_HOME` doesn't see it. While the service runs, a `scree web` you start by hand on that database is refused. If yours holds the database first, the service restarts in a loop until you stop it. On macOS, logs are `~/Library/Logs/scree-web.log` and `scree-web.err.log`. On Linux, use `journalctl --user -u scree-web`.

## Concepts

| Term | Meaning |
| --- | --- |
| Ticket | A unit of work with a title, status, criteria, comments and a position. Named like `SCR-12`. |
| Subtask | A ticket with a parent, named `SCR-12.3`. Subtasks run in order, and the parent waits for them. |
| Status | `draft`, `ready`, `active`, `done` or `abandoned`. |
| Available | Ready and not blocked. Computed, never stored. |
| Decision | A question for a human, named like `D-3`, linked to one or more tickets. |
| Position | Order among siblings. Changed by placing one ticket before or after another, never by typing a number. |
| Project and Worktree | The repository and linked checkout a ticket was created in. |

The [glossary](GLOSSARY.md) defines every term.

## Where data lives

The database is `$XDG_DATA_HOME/scree/scree.db`, usually `~/.local/share/scree/scree.db`. Change it with `--db` or `SCREE_DB`.

A project is identified by the path of its root checkout. If you move the repository, run `scree project relink OLD NEW` to keep its tickets.

## More documentation

The design is written down in [`docs/`](docs/): the [CLI reference](docs/cli.md), the [terminal UI](docs/tui.md), the [web UI](docs/web-ui.md), the [data model](docs/data-model.md), the [architecture](docs/architecture.md), the [generated skill](docs/skill.md) and the [architecture decisions](docs/adr/). Contributors should read [`CLAUDE.md`](CLAUDE.md) for the workflow used in this repository.

## License

[MIT](LICENSE)
