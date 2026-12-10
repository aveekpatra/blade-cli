# Overview

## The problem

Editing video with an agent today means the agent shells out to ffmpeg. It cannot see the footage unless it extracts frames by hand. Cuts either re-encode or snap to the nearest keyframe. The person has no way to point at a moment and say "this bit". Browser editors are built for people and have no CLI at all.

## What Scrub is

- A native macOS app for watching, scrubbing, marking and cutting.
- A CLI, `scrub`, that an agent calls from its shell. It lists the timeline, renders frames and contact sheets to image files, reads comments and makes edits.
- An engine written in Rust that owns every project. The app and the CLI are both its clients.

The person and the agent work on the same project at the same time. When the agent deletes a range, the person sees the timeline close up. When the person drops a marker with a comment, the agent finds it with `scrub markers`.

## A session

1. The person opens Scrub and drags in three videos from their phone.
2. They scrub through. At the cough at 1:02 they press M and type "cut this". They press I at 2:10 and O at 2:40, then M, and type "too slow, keep the best 5 seconds".
3. They tell Claude "clean up the video in Scrub".
4. Claude runs `scrub markers` and sees both comments with their times.
5. For the first, it runs `scrub sheet m1 --around 8` and gets one image of 17 consecutive frames with frame numbers under each. It sees where the cough starts and ends and runs `scrub delete f1859..f1893`.
6. For the second, it runs `scrub sheet m2 --count 16`, picks the jump at 2:21, runs `scrub delete 2:10..2:21 2:26..2:40` and then `scrub done m2 --reply "Kept 2:21 to 2:26, the jump"`.
7. Claude runs `scrub wait`. It blocks until the person has reviewed the cuts and handed it back with Cmd-Return, or added more notes.
8. When the person is happy, Claude runs `scrub export ~/Desktop/trip.mp4`. All three videos came from the same phone, so the export copies samples without re-encoding and takes a few seconds.

## In scope

- Import many files of different sizes and frame rates into one project.
- Split, delete, keep, trim, move, copy, insert, reorder.
- Mute a clip's audio.
- Markers on a frame or a range, with threaded comments from both sides.
- Frames, contact sheets, audio levels and silence detection for the agent.
- Undo and redo shared by the person and the agent, and full history.
- Export by copying samples when possible, by hardware re-encoding otherwise.

## Out of scope

Color, effects, titles, transitions, speed changes, keyframes, picture in picture, more than one video track. If a feature needs a second track or a render graph, it does not belong in Scrub.

Not now, maybe later: a music track, per-clip volume, transcripts, Windows and Linux. See the [roadmap](11-roadmap.md).

## Principles

- The agent never waits on Scrub. Every speed target is in [Media and performance](07-media.md), and they are acceptance tests.
- Local only. No network, no accounts, no telemetry.
- The agent is a first-class user. Output is short text, ids are stable, multi-cut edits are atomic, and every edit can be dry-run or tied to a revision.
- Nothing is lost. Edits go to a journal before they are confirmed, source files are never written, and exports go to a temporary file first.
