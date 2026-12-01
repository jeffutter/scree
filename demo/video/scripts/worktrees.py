"""Tickets are scoped to a worktree, can be listed more widely, and are swept with the worktree."""
COLS, ROWS = 106, 22


def run(t):
    def command(text, pause, delay=0.03):
        t.type(text, delay)
        t.key("enter")
        t.sleep(pause)

    def clear():
        t.hide()
        t.run("clear")
        t.show()

    t.run("D=$PWD; source /private/tmp/scree-demo/env.sh; unset SCREE_NO_SWEEP")
    # A second Project, so "all projects" has something to add.
    t.run("git init -q -b main ../billing && (cd ../billing && SCREE_ROLE=human scree add 'Send monthly invoices' --key BILL --status ready >/dev/null)")
    # The prompt names the folder, which is what tells the viewer where each command runs.
    t.run("""PS1=$'\\n\\001\\e[36m\\002\\W\\001\\e[33;1m\\002 \u276f\\001\\e[0m\\002 '; clear""")
    t.show()
    t.sleep(0.5)
    command("git worktree add -q ../checkout -b checkout && cd ../checkout", 0.8)
    command('scree add "Add an Apple Pay button" --status ready', 1.3)
    command("scree list", 2.4)
    command("cd ../shopfront && scree list --status ready", 3.0)
    clear()
    t.mark("wider")
    command("scree list --all-worktrees --status ready", 2.8)
    command("scree list --all-projects --status ready", 3.0)
    clear()
    t.mark("sweep")
    command("git worktree remove ../checkout", 0.8)
    command("scree list --all-worktrees --status ready", 3.8)
