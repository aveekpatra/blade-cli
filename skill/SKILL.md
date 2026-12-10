---
name: blade
description: Cut, trim, join and reorder video together with the user in Blade, a local macOS video editor with a CLI. Use when the user asks to edit, cut, tighten, review, assemble or export a video, mentions Blade, or refers to markers or comments they left on a video.
---

# blade

Before any video task, run:

```bash
blade skill
```

and follow its output. It prints the guide for the installed version of Blade. Run it again after Blade updates.

The guide ends with a line starting `[blade:skill] end of guide`. If that line is missing, the output was cut off. Save it to a file and read the file in parts, for example `blade skill > "$TMPDIR/blade-skill.md"`.

If `blade` is not found, ask the user to open Blade.app once, which links the CLI to `~/.local/bin/blade`.
