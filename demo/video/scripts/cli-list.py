"""The backlog as a person sees it."""
COLS, ROWS = 106, 22


def run(t):
    t.run("D=$PWD; source /private/tmp/scree-demo/env.sh; source $D/prompt.sh; clear")
    t.show()
    t.sleep(0.6)
    t.type("scree list", 0.045)
    t.key("enter")
    t.sleep(6)
