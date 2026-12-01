# Scree demo

One silent video of about two and a quarter minutes, composed with [videowright](video/videos/demo/PLAN.md) from recordings of the real binary: [`video/exports/scree-demo.mp4`](video/exports/scree-demo.mp4). On-screen headlines explain each part.

Everything runs against throwaway databases and git repositories, so your real tickets are never touched.

## Rebuild

Two steps: record the captures, then render them. Run from the repository root.

```sh
nix develop .#demo -c demo/video/capture.sh        # all captures into demo/video/captures/
cd demo/video
videowright init                                    # once per checkout
videowright render videos/demo/timeline.ts --output exports/scree-demo.mp4
```

Rendering takes about ten minutes. `videowright` (0.4.1 here) is not part of the demo shell, so install it yourself, with `ffmpeg`.

`capture.sh NAME...` records only those captures; the names are the files in `video/scripts/`, plus `herdr`. Captures are not committed. The rendered video is.

Two captures need more than the demo shell:

- **`claude`** runs the real Claude Code CLI as Haiku. It needs `claude` signed in, and the sample project trusted once: `demo/seed.sh claude && source demo/env.sh && claude`, accept the prompt, then `/exit`. The `claude` function in `env.sh` sandboxes it: only the Bash and Skill tools, only `scree` commands, no user settings or MCP servers. Claude does not take the same path every time; a take that does not file the ticket fails, so run it again.
- **`herdr`** needs macOS with Herdr installed. It opens a second Herdr window with its own data and closes it again. It sends no input: a hook in a copy of the mod calls the same functions the buttons call, and the video draws the pointer.

After recording again, watch the result. The headline times in `video/segments/tui` and `video/segments/claude`, and the click points in `video/segments/herdr`, are fixed numbers that a new recording can drift from.

## Layout

- `seed.sh`, `env.sh`: the sample project and backlog, and the variables that point scree at it.
- `video/scripts/*.py`: one terminal session each. `video/record.py` records it and renders the frames with `agg`.
- `video/herdr/`: the Herdr screenshots.
- `video/segments/`, `video/components/`: the scenes. `video/videos/demo/timeline.ts` orders them.
- `video/styles/signature/`: colours and fonts.

## Publishing

The top-level README plays a copy uploaded to GitHub, because GitHub does not play a video file from the repository inside a README. After a new render, drag `video/exports/scree-demo.mp4` into a comment box or the web editor, and put the `https://github.com/user-attachments/assets/...` URL it gives under "Demo" in the top-level README.
