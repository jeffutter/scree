"""Claude Code finds the scree skill, lists work and files a ticket."""
import subprocess

COLS, ROWS = 108, 23
DEMO = "repo"
SEED = "claude"
FONT_SIZE = 22

def run(t):
    t.run("D=$PWD; source ../env.sh; source $D/prompt.sh; clear")
    t.run("claude")
    t.wait("don't ask on", 60)
    t.sleep(1)
    t.show()
    t.sleep(0.7)
    t.type("What is available to work on? Then file a ticket for product reviews with two acceptance criteria. Be brief.", 0.026)
    t.sleep(0.4)
    t.key("enter")
    t.sleep(3.2)
    # The rest of the thinking is cut.
    t.hide()
    t.wait("Bash(scree add", 120)
    t.sleep(16)
    t.show()
    t.sleep(7)
    # Claude does not take the same path every time: keep only a take that really filed the ticket.
    listed = subprocess.run(["scree", "--db", "../.work/scree.db", "show", "SHOP-10", "--text"], capture_output=True, text=True)
    if "review" not in listed.stdout.lower():
        raise RuntimeError("Claude did not file the ticket: record again")
