# Scree for Herdr

A [Herdr](https://herdr.dev) mod that shows scree tickets inside the window. One mod, three views chosen by the layout block's `props.view`:

- **panel**: a side panel of the focused space's project, grouped Active, Ready, Draft and Done (plus Abandoned on demand), with criteria progress bars and a ticket detail view.
- **board**: a full-window board of every Project and Worktree, with Draft, Ready, Active and Done columns (plus Abandoned on demand) and one swimlane per project. A second tab lists the open Decisions of every Project, where you answer them.
- **indicator**: a floating pill ("2 decisions") shown only while a Decision is open; clicking it opens the board on that list. As **counter** it draws nothing and only publishes the open count.

![Scree for Herdr](scree/preview.png)

[`scree/`](scree/) is the shareable folder: `mods/scree/`, the [`RECIPE.md`](scree/RECIPE.md) a build is written from, and `preview.png`.

## What it needs

- `scree` (this repo's binary). Reads run `scree --json list` (open tickets, done tickets, or `--all-projects` for the board) and `scree --json show ID` in the space's folder, so scree's project scoping decides which tickets show. The board and the indicator also run `scree --json decisions --all-projects`, which needs a scree that has Decisions. Writes are the seven status commands - `ready`, `start`, `release`, `draft`, `done`, `abandon`, `reopen` - from a ticket's status menu, `edit` from the detail's Edit form, `comment add` and `comment edit` from the Add comment and Edit controls under a ticket's comments, `add` from the create form, and `decision answer` from a Decision's answer form, each run as `scree --json --role human <verb> ...` in the Project root the ticket or Decision lives in (for `add`, the folder you chose to file into). An argv the mod did not build itself is refused before it reaches the binary. "tui" opens `scree tui` in a new pane.
- `mod.json` sets `"focusable": true`.
- A layout with the blocks. For the panel, add a child to the stack `panel-body` inside the column `panel`; for the board, add a sibling of `work-body` in the stack `work-area`:

  ```json
  { "id": "scree", "type": "block", "content": { "mod": "scree", "props": { "view": "panel" } } }
  { "id": "scree-board", "type": "block", "content": { "mod": "scree", "props": { "view": "board" } } }
  ```

  For open Decisions, add one entry to the `floating` array at the layout's root. It reads the queue and publishes the open count as the shared value `scree.openDecisions`, which the board alone does only once it has been shown. Pick `"counter"`, which draws nothing, to show the number on a Board button, or `"indicator"` for a floating pill (it needs the `scree-board` block, which its click shows):

  ```json
  { "id": "scree-decisions", "content": { "mod": "scree", "props": { "view": "counter" } }, "edge": "top", "align": "center" }
  ```

  Then tab-bar buttons that show the panel and board:

  ```js
  // Scree panel button
  run("layout.select", { stack: "panel-body", child: "scree" });
  run("layout.show", { id: "panel" });
  // Board button (toggles back to the normal work area)
  run("layout.select", { stack: "work-area", child: "scree-board" }); // or child "work-body" to leave
  ```

  To show the count in a circle on the Board button, and open the Decisions list while any are waiting: in a cloned `tabs` mod, with `shared` and `setShared` imported from `herdr` and `boardOn` meaning the board is showing:

  ```js
  const open = shared("scree.openDecisions") ?? 0;
  const toggleBoard = () => {
    if (!boardOn && open > 0) {
      setShared("scree.boardView", "decisions"); // the board's tab: "tickets" or "decisions"
      setShared("scree.boardJump", Date.now()); // tells the board to close what covers the list
    }
    run("layout.select", { stack: "work-area", child: boardOn ? "work-body" : "scree-board" });
  };
  // the last child of the Board button, after its label:
  // .when(open > 0, el => el.child(div().h(16).min_w(16).px(4).flex_none().flex().items_center().justify_center()
  //   .rounded(8).bg(t.working).text_color(t.background).text_size(10).font_weight(700).child(String(open))))
  ```

  Herdr's shipped layouts and the `tabs` mod are read-only, so clone them (`herdr-app do layout.clone`, `herdr-app do mod.clone`) and edit the clones. The `tabs` mod's `panelButton("changes", ...)` line is the one to copy for a Scree button. That line only shows a button whose name is in the mod's `enabled` list, so add `"scree"` to the list too:

  ```js
  const enabled = [...new Set([...(shared("workspace.panels") ?? ["files", "changes"]), "scree"])];
  ```

## Install by hand

Copy `scree/mods/scree/` to `~/.config/herdr-app/mods/scree/` and run `herdr-app check ~/.config/herdr-app/mods/scree`. The mod looks for `scree` on `PATH`.

## Install with nix

The flake exports `packages.<system>.herdr-mod`: the mod laid out as a Herdr home's `mods/` folder, with its scree binary pinned to the same flake's `scree` package.

```nix
# inputs.scree.url = "github:jeffutter/scree";
home.file.".config/herdr-app/mods/scree" = {
  source = "${inputs.scree.packages.${pkgs.system}.herdr-mod}/mods/scree";
  recursive = true; # Herdr writes jsconfig.json and .d.ts files into mod folders
};
```

Link the folder per file (`recursive = true`) so Herdr can write its own files beside the mod's. `nix build .#herdr-mod` also runs the mod's node test (`scree.test.mjs`).

## Use

- Click the Scree button for the panel. The panel header shows the Project and Worktree it is scoped to next to "Scree". Section headers fold; "This worktree" / "All worktrees" switches scope; the chips filter by All, Agent, Human and Blocked only. "Show abandoned" adds an Abandoned section (panel) or column (board), hidden by default and not counted in the headline; it costs one extra list call per poll, and abandoned tickets of removed worktrees stay archived and hidden. With it on, an abandoned ticket's status menu offers reopen. Click a row for the ticket detail; "Back" or Escape returns.
- Click the Board button for the board. A project whose visible tickets are all done starts folded; one with any open ticket starts expanded. Clicking a project header pins your choice either way, and it survives polls and restarts. Click a card to open its detail, "+N more" to expand a long cell. Escape in a detail returns to the board; on the board it closes the board.
- While any Project has an open Decision, the Board button shows the count (or, with the `indicator` view, a pill floats in the window); it disappears when none are left. Click it for the Decisions list. The count covers all Projects in the scree database on the focused space's machine, not other machines.
- The board's "Tickets" and "Decisions (N)" chips switch tabs, and the choice survives restarts. The list is in scree's order (most unblocking first). Click a Decision for its question, recommendation, options and linked unfinished tickets; click a ticket to open it, and Back or Escape returns to the Decision.
- Answer a Decision by choosing "Accept recommendation" (preselected when there is one), one of the options, or "Own answer", with an optional rationale, then "Answer". It leaves the list at once. A refusal shows scree's message and keeps what you typed; a Decision settled elsewhere says "No longer open". Back and Escape keep your draft, Cancel discards it.
- Click a ticket's status mark - a panel row, a board card, or the detail's status chip - for its status menu, which lists the statuses scree can move it to from where it stands. Choosing one runs the change and refetches at once, so the card moves without waiting for the next poll; Escape or a click anywhere else closes the menu. Abandon records a fixed reason ("abandoned from the scree mod"), and a refusal shows scree's own message in a strip under the header.
- Click Edit in a ticket's detail to change its title, description, plan or For; Save runs `scree edit` with only what changed.
- Click "Add comment" under a ticket's comments to write a new one; Add runs `scree comment add`. An empty body is refused, and Escape or Cancel discards.
- Click Edit on a comment in a ticket's detail to change its text in place; Save runs `scree comment edit` and the comment shows "(edited)" afterwards. Only one comment edits at a time; an empty body is refused, and Escape or Cancel discards. This needs a scree that has `comment edit`.
- Click "New" in the panel header, or "New ticket" on a board Project header, to file a ticket: title, description, plan, one acceptance criterion per line, For and Status (draft or ready). The form shows which project it files into; Create opens the new ticket.
- "tui" (panel header) and "Open in scree tui" (detail) open `scree tui` in a new pane on the right, for a space on this machine.
- The mod polls every 3 s; no server is involved.

To run the node test by hand: `node herdr/scree/mods/scree/scree.test.mjs`.
