"""An agent runs the same command."""
COLS, ROWS = 60, 18
FONT_SIZE = 22

def run(t):
    t.run("D=$PWD; source /private/tmp/scree-demo/env.sh; source $D/prompt.sh; export CLAUDECODE=1; clear")
    t.show()
    t.sleep(0.8)
    t.type("scree list --status active", 0.045)
    t.key("enter")
    t.sleep(5.5)
