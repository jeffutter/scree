# Scene 5: an agent asks, a human answers (about 40s). Seed: decisions.
Source scenes/common.tape
Set TypingSpeed 50ms
Output out/05-decisions.mp4

Hide
Type "source ./env.sh && export SCREE_ROLE=agent SCREE_FORMAT=text SCREE_AUTHOR=claude SCREE_SESSION=sess-b && clear"
Enter
Show

Sleep 1s
Type "# an agent hits a question only a human should settle"
Enter
Type 'scree decision add SHOP-4 "Round per line item or on the order total?" --option "Per line item" --option "On the total" --recommend 2'
Enter
Sleep 4s

Type "clear"
Enter
Type "# the ticket is now blocked, so the agent is offered other work"
Enter
Type "scree list"
Enter
Sleep 6s

# Hand the terminal to the human.
Hide
Type "export SCREE_ROLE=human && unset SCREE_AUTHOR SCREE_SESSION && clear"
Enter
Show

Type "# the human sees what is waiting, and answers it"
Enter
Type "scree tui"
Enter
Sleep 4s

# The decisions queue.
Type "W"
Sleep 3s

# Move to the agent's question, accept its recommendation, confirm.
Type "j"
Sleep 3s
Type "y"
Sleep 2s
Type "y"
Sleep 3s

# Back to the board: the ticket is no longer blocked.
Escape
Sleep 4s
Type "q"
Sleep 1s

Type "clear"
Enter
Type "# the answer and its date are kept for the next agent"
Enter
Type "scree decisions --decided"
Enter
Sleep 6s
