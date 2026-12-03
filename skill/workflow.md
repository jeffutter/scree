1. Claim the first Available ticket: `scree start --next`.
2. Read the whole ticket with `scree show SCR-12`: description, plan, criteria, comments and `decisions`. A decided Decision linked to it is the answer: follow it.
3. While you work, record findings and check each criterion when it is met, with evidence:

        scree comment add SCR-12 "Found that the parser drops empty lines"
        scree check SCR-12#1 --evidence "cargo test passes"

4. Commit, then run `scree done SCR-12`. It links the HEAD commit and branch of the checkout. Link other commits with `--commit SHA` or `scree link`.

If you cannot finish, release the ticket with a handoff note: what is done, what you tried, what is next. The next worker sees it first in `show` and `start`. Each release replaces the earlier note, and `done` clears it.

    scree release SCR-12 --handoff "Done: parser fix. Tried: a regex, too slow. Next: add the benchmark."

To drop the ticket instead: `scree abandon SCR-12 "Superseded by SCR-14"`.

A crashed session leaves its ticket `active`. `scree list --stale` shows active tickets with no comment, check or edit for 4 hours, or for `--older-than 30m`. Take one over with `scree start SCR-12 --reclaim`, then read its comments before you continue.
