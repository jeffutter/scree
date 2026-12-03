Record a question, a choice or an entry in a list of decisions with `scree decision add`, however it is phrased: "Which layout?", "Storage format", "Pick a library" and "decide X" are all Decisions. Being asked to record decisions means Decisions. Use `scree add` only for work, with criteria that check the finished work.

A new ticket needs a title and at least one criterion. Leave `--plan` empty unless the human asked you to plan now. Create tickets as drafts, which `next` skips until a human makes them ready:

    scree add "Fix the parser" --criterion "Empty lines are kept"

A subtask under a ticket you have claimed may be `ready`:

    scree add "Add a test" --parent SCR-12 --status ready

Raise a Decision only for a choice that is costly to reverse and that only a human can settle. Otherwise pick the best option and say why in a comment.

To raise a Decision:

1. Search for an earlier answer: `scree decisions --decided --search "layout"`.
2. If a matching Decision exists, open or decided, link it to your ticket and stop: `scree decision link D-3 SCR-12`.
3. Pick the ticket the choice affects. If there is none, first create a draft ticket for that work (not for the question).
4. Add the Decision with 2 to 4 distinct options, and your preferred one as `--recommend` (1-based):

        scree decision add SCR-12 "Which layout?" --option "Flat files" --option "Nested folders" --recommend 1

5. If the output lists a matching `similar` Decision, link that one too.
6. Work another ticket: one waiting on an open Decision is not Available. Do not poll. Only a human answers (`decision answer`). Report the waiting tickets at the end of the session.
