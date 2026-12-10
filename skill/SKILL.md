---
name: scrub
description: Cut, trim, join and reorder video together with the user in Scrub, a local macOS video editor with a CLI. Use when the user asks to edit, cut, tighten, review, assemble or export a video, mentions Scrub, or refers to markers or comments they left on a video.
---

# scrub

Before any video task, run:

```bash
scrub skill
```

and follow its output. It prints the guide for the installed version of Scrub. Run it again after Scrub updates.

The guide ends with a line starting `[scrub:skill] end of guide`. If that line is missing, the output was cut off. Save it to a file and read the file in parts, for example `scrub skill > "$TMPDIR/scrub-skill.md"`.

If `scrub` is not found, ask the user to open Scrub.app once, which links the CLI to `~/.local/bin/scrub`.
