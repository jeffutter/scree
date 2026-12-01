"""An agent claims a ticket, checks its criteria and finishes it."""
COLS, ROWS = 106, 22


def run(t):
    t.run("D=$PWD; source /private/tmp/scree-demo/env.sh; source $D/prompt.sh; export CLAUDECODE=1 SCREE_SESSION=sess-b; clear")
    t.show()
    t.sleep(0.5)
    t.type("scree start --next | jq -c '{id, status}'", 0.028)
    t.key("enter")
    t.sleep(1.3)
    t.type("""scree check SHOP-2#1 --evidence "ranked results" | jq -c '.criteria[0] | {ref, checked}'""", 0.024)
    t.key("enter")
    t.sleep(1.4)
    t.type('for n in 2 3; do scree check SHOP-2#$n --evidence "tests pass" >/dev/null; done', 0.018)
    t.key("enter")
    t.sleep(0.8)
    t.type("scree done SHOP-2 | jq -c '{id, status}'", 0.028)
    t.key("enter")
    t.sleep(2.6)
