# Working on Scrub

- Read `docs/spec` before changing behavior. Change the spec and the code in the same commit.
- Editing logic belongs in `crates/scrub-core`, with tests. The app has no editing logic; it sends requests.
- `make test` runs the Rust tests. `make snapshot` builds the app and writes a PNG of it with demo data, so UI changes can be checked without clicking.
- Speed targets in `docs/spec/07-media.md` are acceptance tests.
- Docs are plain: short sentences, sentence case headings, ASCII only.
