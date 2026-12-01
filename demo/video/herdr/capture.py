"""Capture the Herdr scene into captures/herdr/: screenshots of the real app, and where each click
lands. Run through ../capture.sh.

A second Herdr window is started with its own home, core and scree database, so the person's own
window is never touched. Nothing sends input events: a hook added to a copy of the scree mod calls
the same functions the buttons call, and the video draws the pointer.
"""
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
D = Path("/private/tmp/scree-demo/herdr")  # short: unix socket paths have a length limit
HOME = D / "home"
OUT = HERE.parent / "captures/herdr"
SIZE = (1640, 810)

env = {k: v for k, v in os.environ.items()
       if not k.startswith(("CLAUDE", "HC_", "SCREE_", "AI_AGENT", "HERDR"))}
env.update(HERDR_APP_HOME=str(HOME), HC_SESSION="scree-demo", XDG_STATE_HOME=str(D / "state"),
           XDG_CONFIG_HOME=str(D / "config"), SCREE_DB=str(D / "scree.db"),
           PATH=f"{D}/bin:{env['PATH']}")


def sh(*args, cwd=None, **extra):
    return subprocess.run(args, cwd=cwd, env={**env, **extra}, check=True, capture_output=True, text=True).stdout


def app(command, args=None):
    out = sh("herdr-app", "do", command, *([json.dumps(args)] if args else []))
    if '"error"' in out:
        raise RuntimeError(f"{command}: {out}")
    return json.loads(out)


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def seed():
    write(D / "bin/scree", f'#!/bin/sh\nSCREE_DB={D}/scree.db exec {shutil.which("scree")} "$@"\n')
    (D / "bin/scree").chmod(0o755)

    def scree(project, *args, role="human"):
        who = {"SCREE_ROLE": role}
        if role == "agent":
            who.update(SCREE_AUTHOR="claude", SCREE_SESSION="sess-a")
        return json.loads(sh("scree", "--json", *args, cwd=D / "work" / project, **who))

    for project in ("shopfront", "billing"):
        repo = D / "work" / project
        repo.mkdir(parents=True)
        sh("git", "init", "-q", "-b", "main", cwd=repo)
        sh("git", "-c", "user.name=demo", "-c", "user.email=demo@example.com", "commit", "-q",
           "--allow-empty", "-m", "Initial commit", cwd=repo)

    def add(project, title, *args):
        return scree(project, "add", title, *args)["id"]

    ci = add("shopfront", "Set up CI pipeline", "--key", "SHOP", "--status", "ready")
    search = add("shopfront", "Add product search endpoint", "--status", "ready")
    add("shopfront", "Build search results page", "--status", "ready", "--blocked-by", search)
    cart = add("shopfront", "Fix cart total rounding bug", "--status", "ready")
    add("shopfront", "Choose a payment provider", "--status", "ready", "--for", "human")
    add("shopfront", "Rate limit the public API")
    add("shopfront", "Dark mode")
    sessions = add("shopfront", "Migrate sessions to Redis", "--status", "ready",
                   "--description", "Move session storage from cookies to Redis.",
                   "--criterion", "Sessions survive an app restart",
                   "--criterion", "Old cookies are still accepted",
                   "--criterion", "Load test shows no regression")
    scree("shopfront", "done", ci)
    scree("shopfront", "start", sessions, role="agent")
    scree("shopfront", "check", f"{sessions}#1", "--evidence", "restart test passes", role="agent")
    scree("shopfront", "comment", "add", sessions, "Restart test is green. Cookies next.", role="agent")
    scree("shopfront", "decision", "add", cart, "Round per line item, or on the total?",
          "--option", "Per line item", "--option", "On the total", "--recommend", "2", role="agent")
    invoices = add("billing", "Generate monthly invoices", "--key", "BILL", "--status", "ready")
    add("billing", "Email payment reminders", "--status", "ready")
    add("billing", "Export to the accounting system")
    scree("billing", "start", invoices, role="agent")
    return sessions


def configure():
    mod = HOME / "mods/scree"
    shutil.copytree(REPO / "herdr/scree/mods/scree", mod)
    main = (mod / "main.js").read_text()

    def swap(text, old, new):
        assert text.count(old) == 1, old
        return text.replace(old, new)

    timer = "    cx.timer.every(POLL_MS, (cx) => this.refresh(cx));\n"
    main = swap(main, timer, timer + "    this.seq = null; cx.timer.every(100, (cx) => cx.spawn((cx) => this.debugStep(cx)));\n")
    marker = "  // Parked state is per space/folder"
    main = swap(main, marker, (HERE / "hook.js").read_text().replace("@dir@", str(D)) + marker)
    main = swap(main, "props as layoutProps }", "props as layoutProps, readTextFile, writeTextFile }")
    main = swap(main, '"@scree@"', f'"{D}/bin/scree"')
    (mod / "main.js").write_text(main)
    # Colours of the video's style.
    write(HOME / "themes/signature.json", json.dumps({
        "background": "#101e30", "foreground": "#e7edf6", "selection": "#294063", "cursor": "#e3b341",
        "ansi": ["#26384f", "#f7768e", "#9ece6a", "#e3b341", "#7aa2f7", "#bb9af7", "#2ac3de", "#c7d3e6",
                 "#607290", "#ff9e64", "#73daca", "#f1c75a", "#7aa2f7", "#bb9af7", "#2ac3de", "#ffffff"],
        "colors": {"accent": "#e3b341", "working": "#e3b341"}}))
    write(HOME / "settings.json", json.dumps({"zoom": 1.2, "theme": "signature", "font": "Maple Mono NF",
                                              "ui_font": "Inter", "sounds": {"enabled": False}}))
    write(HOME / "shared.json", json.dumps({"frame.welcomed": "skipped"}))
    # Without this a fresh home announces "Updated to ..." over the window.
    version = sh("herdr-app", "--version").split()[-1]
    write(HOME / "update-notes.json", json.dumps({"last_run": version, "presented": [version]}))
    write(HOME / "window.json", json.dumps({"state": "windowed", "bounds": [60, 60, *SIZE]}))


def wire():
    """The layout and tab-bar buttons of herdr/README.md, in clones of the shipped ones."""
    app("layout.clone", {"name": "main", "as": "demo"})
    app("mod.clone", {"name": "tabs", "as": "scree-tabs"})
    path = HOME / "layouts/demo.json"
    layout = json.loads(path.read_text())

    def find(node, ident):
        if node.get("id") == ident:
            return node
        for child in node.get("children", []):
            if found := find(child, ident):
                return found

    def block(ident, view):
        return {"id": ident, "type": "block", "content": {"mod": "scree", "props": {"view": view}}}

    find(layout, "tabs")["content"]["mod"] = "scree-tabs"
    find(layout, "panel-body")["children"].append(block("scree", "panel"))
    find(layout, "panel")["size"] = {"px": 400}
    work = find(layout, "work")
    i = next(n for n, c in enumerate(work["children"]) if c["id"] == "work-body")
    work["children"][i] = {"id": "work-area", "type": "stack", "active": "work-body",
                           "children": [work["children"][i], block("scree-board", "board")]}
    layout["floating"] = [{"id": "scree-count", "content": {"mod": "scree", "props": {"view": "counter"}},
                           "edge": "top", "align": "center"}]
    path.write_text(json.dumps(layout, indent=2))

    tabs_path = HOME / "mods/scree-tabs/main.js"
    tabs = tabs_path.read_text()
    for old, new in [
        ('?? ["files", "changes"];', '?? ["files", "changes"];\n    if (!enabled.includes("scree")) enabled.push("scree");'),
        ("    return h_flex().size_full()", """    const boardOn = find(root, "work-area")?.active === "scree-board";
    const open = shared("scree.openDecisions") ?? 0;
    const boardButton = h_flex().id("scree-board-toggle").h(26).px(8).gap(5).flex_none().items_center().rounded(6)
      .text_size(12).bg(boardOn ? t.selected : t.chrome).text_color(boardOn ? t.foreground : t.muted)
      .child(svg("mods/scree/scree.svg").size(14)).child("Board")
      .when(open > 0, el => el.child(div().h(16).min_w(16).px(4).flex_none().flex().items_center().justify_center()
        .rounded(8).bg(t.working).text_color(t.background).text_size(10).font_weight(700).child(String(open))));
    return h_flex().size_full()"""),
        ("      .when(w?.buttons,", """      .when(enabled.includes("scree"), el => el.child(panelButton("scree", "Scree", "mods/scree/scree.svg")))
      .child(boardButton)
      .when(w?.buttons,"""),
    ]:
        assert tabs.count(old) == 1, old
        tabs = tabs.replace(old, new)
    tabs_path.write_text(tabs)
    app("layout.switch", {"name": "demo"})


def wait_for(done, what, seconds=30):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if done():
            return
        time.sleep(0.2)
    raise TimeoutError(what)


def mod(mode, *op):
    """Calls the hook of one view and waits for it. A view that just appeared answers late."""
    n = time.time_ns() // 1_000_000
    write(D / f"cmd-{mode}.json", json.dumps({"n": n, "op": op}))
    wait_for((D / f"done-{mode}-{n}").exists, f"{mode} {op}")
    time.sleep(1.5)


def shot(name):
    time.sleep(1)
    sh("herdr-app", "shot", str(OUT / f"{name}.png"))


def main():
    subprocess.run(["hc", "server", "stop"], env=env, capture_output=True)
    shutil.rmtree(D, ignore_errors=True)
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    ticket = seed()
    configure()
    window = subprocess.Popen(["herdr-app"], env=env, cwd=D / "work/shopfront",
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        wait_for(lambda: subprocess.run(["herdr-app", "status"], env=env, capture_output=True).returncode == 0,
                 "the window")
        time.sleep(3)
        wire()
        space = app("space.new", {"name": "shopfront", "folder": str(D / "work/shopfront"),
                                  "argv": ["bash", "--noprofile", "--norc"]})
        time.sleep(1)
        sh("hc", "send", space["terminal"],
           f"PS1=$'\\n\\001\\e[33;1m\\002❯\\001\\e[0m\\002 '; export SCREE_ROLE=human; clear; scree list")
        time.sleep(5)
        shot("terminal")
        app("layout.select", {"stack": "panel-body", "child": "scree"})
        app("layout.show", {"id": "panel"})
        mod("panel", "ready")
        shot("panel")
        mod("panel", "openDetail", ticket)
        shot("detail")
        mod("indicator", "showDecisions")
        mod("board", "ready")
        shot("decisions")
        mod("board", "decision", "SHOP-D-1")
        shot("decision")
        mod("board", "saveAnswer")
        time.sleep(4)
        shot("answered")
        mod("board", "tab", "tickets")
        shot("board")
        errors = json.loads(sh("herdr-app", "status"))["errors"]
        if errors:
            raise RuntimeError(f"Herdr reported: {errors}")
    finally:
        window.terminate()
        window.wait(timeout=10)
        subprocess.run(["hc", "server", "stop"], env=env, capture_output=True)
        shutil.rmtree(D, ignore_errors=True)
    print(f"  {len(list(OUT.glob('*.png')))} screenshots")


sys.exit(main())
