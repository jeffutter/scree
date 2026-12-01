"""An agent records a question; the ticket is blocked until a human answers."""
COLS, ROWS = 106, 22


def run(t):
    t.run("D=$PWD; source /private/tmp/scree-demo/env.sh; source $D/prompt.sh; export CLAUDECODE=1 SCREE_SESSION=sess-b; clear")
    t.show()
    t.sleep(0.4)
    t.type("""scree decision add SHOP-4 "Round per line item, or on the total?" --option "Per line item" --option "On the total" --recommend 2 | jq -c '{id, status}'""", 0.016)
    t.key("enter")
    t.sleep(1.2)
    t.type("scree show SHOP-4 | jq -c '{id, blocked, blocking_decisions}'", 0.022)
    t.key("enter")
    t.sleep(2.4)
