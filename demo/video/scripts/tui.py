"""The terminal UI: a ticket, the list, answering a question, then a live update."""
COLS, ROWS = 112, 26
FONT_SIZE = 20

def run(t):
    t.run("source /private/tmp/scree-demo/env.sh; source prompt.sh")
    t.run("""SCREE_ROLE=agent SCREE_AUTHOR=claude scree decision add SHOP-4 "Round per line item, or on the total?" --option "Per line item" --option "On the total" --recommend 2 >/dev/null""")
    # The second agent: waits for the answer, then claims the ticket it unblocked.
    t.run("(until scree --json decisions --decided | grep -q SHOP-4; do sleep 0.2; done; sleep 3; SCREE_ROLE=agent SCREE_AUTHOR=claude SCREE_SESSION=sess-c scree start SHOP-4) >/dev/null 2>&1 &")
    t.run("clear; scree tui")
    t.sleep(1)
    t.show()
    t.sleep(2.5)
    for key, pause in (("l", 0.25), ("l", 0.6), ("enter", 1.2), ("page-down", 2.0), ("escape", 0.7), ("tab", 2.2), ("tab", 0.6),
                       ("W", 2.6), ("y", 1.4), ("y", 1.5), ("escape", 5.5)):
        t.key(key)
        t.sleep(pause)
