  // Capture hook, added to the copy of the mod that herdr/capture.py runs. Never part of the mod.
  async debugStep(cx) {
    const raw = await readTextFile(`@dir@/cmd-${this.mode}.json`);
    if (!raw) return;
    const cmd = JSON.parse(raw);
    if (cmd.n === this.seq) return;
    this.seq = cmd.n;
    const [op, a] = cmd.op;
    if (op === "decision") this.openDecision(this.queue(location().on).rows.find((r) => decisionId(r) === a), cx);
    else if (op === "tab") setShared(BOARD_VIEW, a);
    else if (op !== "ready") this[op](...cmd.op.slice(1), cx);
    cx.notify();
    await writeTextFile(`@dir@/done-${this.mode}-${cmd.n}`, "");
  }

