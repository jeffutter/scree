# Plan: Scree demo

## Purpose
- Audience: developers who work with coding agents and may adopt scree.
- Takeaway: agents and people share one small tracker. It works in a shell, in Claude Code, in its TUI and in Herdr.
- Constraints / hard guidelines:
  - A single video under 2 minutes.
  - No voiceover. The on-screen headlines have to explain everything.
  - No explanatory comments typed inside terminals.
  - Terminals sit in windows on a desktop.

## Style
- Active style: signature (gqlfiddle.dev navy, gold and cyan)

## Audio intent
- Voiceover: no
- Sound effects: no
- Background music: no
- Notes: silent. Leave each result on screen long enough to read.

## Segment outline
| Segment | Seconds | Headlines |
|---|---|---|
| title | 5 | Scree |
| claude | 16.5 | Ask your agent. It already knows scree. / It reads the backlog and files the work |
| cli-list | 6.5 | A full command line |
| cli-split | 7.5 | You get text. Agents get JSON. |
| cli-work | 14 | Agents claim, prove and finish |
| worktrees | 29.5 | Tickets follow your worktree / Zoom out when you want to / It cleans up after itself |
| ask | 9.5 | Agents ask. You decide. |
| tui | 22 | A terminal UI for you / Answer in two keys / The board updates live |
| herdr | 21.2 | Built into Herdr / A badge shows what needs you / Every project on one board |
| close | 6 | One binary. One SQLite file. |

## Capturing
From the repo root: `nix develop .#demo -c demo/video/capture.sh [name...]`. Then, in `demo/video/`,
`videowright init` (once per checkout) and
`videowright render videos/demo/timeline.ts --output exports/scree-demo.mp4`.
Captures are not committed; `exports/scree-demo.mp4` is.

- `scripts/*.py` drive a real terminal. `record.py` turns the session into frames with `agg`.
- `claude` runs the real Claude Code CLI. It needs a signed-in `claude` that trusts `demo/.work/shopfront`.
  A take that does not file the ticket fails. Record it again.
- `herdr` needs macOS with Herdr installed. It opens a second window with its own data, presses nothing,
  and calls the mod's button handlers through a hook. `segments/herdr` draws the pointer.
- A capture script can name a moment with `t.mark(name)` and a headline can use that name, as
  `worktrees` does. After a new capture, check the numeric headline times in `segments/tui` and
  `segments/claude` against the video, and the click points in `segments/herdr` against the screenshots.

---

## Log

### 2026-12-01 - Pilot
- Project, signature style, capture pipeline (VHS PNG frames, played back on a canvas).
- Built cli-list, cli-split, cli-work (27s) for review of the look before the other scenes.

### 2026-12-01 - Full cut
- All nine segments, 108s.
- Replaced VHS with `agg` for the new captures: VHS tore frames and ran short at this size.

### 2026-12-01 - Worktrees
- Added the worktrees segment after cli-work. 137.7s in total.
