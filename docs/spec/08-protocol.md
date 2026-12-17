# Protocol

The engine listens on a Unix socket at `~/Library/Application Support/Blade/engine.sock`. Messages are JSON objects, one per line, in UTF-8. One connection can carry many requests. Each response carries its request's id, and responses can arrive out of order when a request waits on media.

## Hello

The first message on every connection:

```
-> {"hello": {"client": "cli", "version": "0.1.0", "protocol": 1}}
<- {"hello": {"engine": "0.1.0", "protocol": 1, "pid": 4120, "built": 1765400000}}
```

If the protocol numbers differ, the engine closes the connection. If the client's version is newer than the engine's, or the versions match and the client's binary is newer than `built` (the engine binary's file time), the client asks for the open projects, sends `{"id": 0, "cmd": "quit"}`, starts its own engine and opens the same projects in it. The engine finishes any running export before it quits.

## Request

```json
{"id": 7, "cmd": "delete", "project": "trip", "by": "agent", "agent": "claude", "op_id": "9f2c41d7", "if_rev": 14, "dry_run": false,
 "args": {"ranges": ["0:10..0:12", "m1"]}}
```

- `cmd` is the CLI command name. `args` holds the CLI arguments by name. Times stay strings; the engine resolves them against the project.
- `project` can be left out when one project is open.
- `by` is `agent` from the CLI and `you` from the app.
- `agent` is the agent's name from `--as` or `BLADE_AGENT`. The CLI always sends it.
- `op_id`, `if_rev` and `dry_run` apply to edits only.

## Response

```json
{"id": 7, "ok": true, "result": {"rev": 15, "summary": "delete 2 ranges, -4.200s (126 frames)", "length": 5916}}
```

```json
{"id": 7, "ok": false, "error": {"code": "rev_conflict", "message": "project is at rev 16, not 14", "hint": "run: blade log --since 14"}}
```

## Holding the timeline

The app sends `{"cmd": "takeover", "project": "trip", "by": "you"}` when the person takes the timeline from an agent, and `{"cmd": "handback", ...}` when they give it back. Both answer with the new `lock`. See [Editing](04-editing.md#one-editor-at-a-time).

## Events

After `{"id": 1, "cmd": "subscribe", "project": "trip"}` a client gets events for that project until it disconnects. `"project": "*"` subscribes to all projects, which the app uses to learn about projects the agent opens.

| Event | Sent when | Carries |
|---|---|---|
| `state` | after every change, and to a new subscriber | the whole project, plus `path`, `filmstrips` by source id, `last`: who made the last change and what it was, and `scene`: the zooms, transitions and subtitle cues worked out on the timeline, when there are any (see [Zooms, transitions and the look](12-effects.md) and [Subtitles](13-subtitles.md)) |
| `opened`, `closed` | a project opens or closes | project name and path |
| `job` | export or analysis progress | job id, kind (`export`, `filmstrip`, `motion`, `text`, `transcript`), progress from 0 to 1, status, detail |
| `activity` | an agent reads frames, sheets, text or the transcript, or searches | project, agent name, a short text like `looking at 0:09..0:20` |
| `lock` | an agent takes its hold on the timeline or starts doing something else, its renewed hold runs 10 s past the expiry last sent, the person takes over or hands back, or an agent unlocks | `lock`: null, or `holder` (`agent` or `person`), `agent`, `doing`, and `expires_in` seconds. The engine sends nothing when a hold lapses; the app counts down. Every `state` event carries the same `lock`. |
| `app` | someone ran `blade app` | `action`: `front`, `background` or `quit`, and the project. Only subscribers to `*` get it. |
| `cache` | a filmstrip or peaks file is ready | source id, kind, path |
| `show` | the agent ran `show` | time and the selected id |
| `play` | the agent ran `play` | range |
| `say` | the agent ran `say` | text |
| `handoff` | the person handed the project back | their message, if any |
| `recovered` | opening found a torn journal line | what was dropped |

Each subscriber has its own queue and its own thread writing to it, so a client that reads slowly never holds up the engine or a project. A newer `state`, `lock` or `activity` event for a project, or `job` event for a job, replaces one still waiting in the queue: a client that falls behind skips to the newest. A client more than 10,000 events behind, or that takes more than 10 s to read one, is dropped. The engine encodes each event once for all subscribers, and builds `state` only when someone is subscribed.

Sending the whole project on every change keeps the app simple. A project with 500 clips and 100 markers is about 80 KB of JSON, which takes well under a millisecond to send over a local socket.

## Error codes

| Code | Exit code | Meaning |
|---|---|---|
| `bad_args` | 2 | Missing or wrong arguments |
| `bad_time` | 2 | A time or range did not parse. The message shows the syntax. |
| `out_of_range` | 2 | A time is past the end, or a trim goes past the source |
| `ambiguous_project` | 2 | Several projects are open. Pass `-p`. |
| `not_found` | 4 | No such project, source, clip, marker or job |
| `no_project` | 4 | No project is open |
| `rev_conflict` | 3 | `if_rev` did not match |
| `taken_over` | 3 | The person took over the timeline. Edits wait until they hand it back; reading works. |
| `locked` | 3 | Only for the app: an agent holds the timeline, so the person's edit waits |
| `project_locked` | 1 | Another process holds the project |
| `read_only` | 1 | The project opened read-only after damage |
| `source_offline` | 1 | The source file is missing |
| `media_error` | 1 | AVFoundation refused. The message includes its text. |
| `busy` | 1 | An export is already running |
| `timeout` | 6 | `wait` timed out |
| `not_implemented` | 1 | The command exists in the spec but not yet in the code |
