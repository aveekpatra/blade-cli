# Storage and recovery

## Project folder

```
trip.blade/
  project.json     the whole project at some revision
  journal.jsonl    every change since the project was made, one JSON object per line
  exports.jsonl    export jobs: settings, start, end, result
  lock             held by the engine while the project is open
```

`project.json` is pretty-printed on purpose. A person can open it and read the clip list, and `git diff` works on it.

## Journal

Each line is one change:

```json
{"rev":15,"at":1765390000123,"by":"agent","op_id":"9f2c41d7","op":{"delete":{"ranges":[[3000,3126]]}}}
```

- The engine writes the line and calls fsync before it answers. If a client saw an edit succeed, it is on disk.
- `op_id` is a random id the client picks. If a client sends a request again after a dropped connection, the engine finds the op_id in the journal and returns the earlier result instead of applying the edit twice.
- The journal is never rewritten. It is the full history. Undo, redo and restore are entries in it too.

## Snapshot

`project.json` holds the whole project at one revision. The engine rewrites it after every 100 journal entries, when the project closes, and when the engine quits. After 100 entries it writes on a background thread, so the edit that triggers it does not wait for the disk; the journal already holds that edit. It writes `project.json.tmp`, fsyncs it, renames it over `project.json` and fsyncs the folder. A crash at any point leaves the old snapshot or the new one, never half of one.

## Opening a project

1. Take the lock. If another process holds it, fail with `project_locked`.
2. Read `journal.jsonl` and replay it from the first entry, changing the project in place. This rebuilds the undo history too. 3,000 changes on a 1,000-clip timeline with 100 notes replay in about 0.3 s.
3. If the last line is cut off or does not parse, a crash happened while it was being written. No client was ever told that change succeeded. Truncate the file after the last good line, log it, and send a `recovered` event so the app can say so.
4. If a line in the middle does not parse, something else damaged the file. Load everything before it, open the project read-only, and tell the person. Never guess.

`project.json` is for people to read and for a person to rescue a project by hand if the journal is ever lost. The engine does not need it to open a project, and rewrites it from the journal.

Undo history and older revisions come from the journal, so `blade undo` and `blade restore` work after a restart.

## Lock

The lock is an `flock` on `trip.blade/lock`. The kernel releases it when the engine dies, so a crash never leaves a stale lock behind.

## When something crashes

| What crashes | What happens | What is lost |
|---|---|---|
| CLI | The engine finishes the request or never starts it. | Nothing that was confirmed. |
| App | The engine keeps running and the agent keeps working. Reopening the app reconnects and shows the current state. | Playhead and zoom from the last few seconds. The app saves them every 5 seconds. |
| Engine | Clients see the socket close. The app shows "Reconnecting" and starts a new engine. The CLI starts one on its next call and retries once with the same op_id. The new engine replays the journal. | At most the one edit being written, which no client saw succeed. |
| Engine during export | On the next start the engine deletes the `.partial` file and marks the job failed. | The export's progress. Run it again. |
| Power loss | Same as an engine crash. | Same. |

## Source files

- Blade never writes to a source file.
- When a project opens, and on every `blade status` and `blade sources`, Blade checks each source's size and modification time. Only if those changed does it hash the file again. A file with a different hash is `changed`.
- A missing file is looked for before it is called offline. Blade reads up to three folders deep under the folder that holds the project and under the folder the file was in, at most 5,000 entries each, skipping hidden files and other projects. A file with the same size and hash, under any name, is the same file. Blade relinks it with a journal entry by `blade`, so `blade log` shows it and undo history is untouched. This covers the usual case: the project and its footage moved together into a new folder.
- A file that is not found makes its source `offline`. Its clips stay on the timeline and show as red bars in the app. `blade status` names it with the fix. Asking for a frame from it fails with `source_offline`. `blade relink s2 <path>` fixes it after checking the fingerprint, and `--force` skips the check.

## Exports

An export writes `<file>.partial` and renames it when done. It does not replace an existing file without `--force`. It renders the revision that was current when it started, so edits made during the export do not change the output.

## Cache

Everything in `~/Library/Caches/Blade` can be deleted at any time. It holds frame indexes, filmstrips, waveform peaks and rendered frames, keyed by source fingerprint, so two projects that use the same file share them. The engine keeps the cache under 5 GB by deleting the least recently used files. Frames rendered for the agent are deleted after 24 hours.

## Settings

`~/Library/Application Support/Blade/settings.json` holds defaults: projects folder, frame and sheet widths, export codec and quality, whether to install the skill. The app edits it, the engine reads it, and a missing or broken file means defaults.
