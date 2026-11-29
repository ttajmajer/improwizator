# Contributing

Thanks for your interest in Improwizator. Issues and merge requests in English or Polish are welcome.

## Before you start

- For anything larger than a small fix, open an issue first so we can agree on the approach.
- A change that alters the architecture should be described in the issue first (context, proposed
  decision, consequences).

## Code

- Music logic (`crates/core`) consists of pure functions without I/O, tested deterministically
  (the generator takes an RNG seed).
- The MIDI layer (`crates/midi`) stays thin and is tested against a mock output.
- Timing: never `sleep` in the main loop; use a monotonic clock and schedule ahead. Every NOTE ON must
  have a guaranteed NOTE OFF, also on exit or error (All Notes Off).
- The GUI must not block the MIDI timing thread; communicate over channels.
- Keep dependencies few; discuss new ones in the issue first.
- Code, identifiers and commit messages are in English.
- UI strings live only in `crates/app/src/i18n.rs`; every message needs both an English and a Polish
  text (the compiler enforces it). Adding a language means adding a `Lang` variant and a column.
- Documentation exists in Polish (`docs/`) and English (`docs/en/`, same file names). When you change
  one, update the other or say in the merge request that a translation is needed.

## Checks

All of these must pass before a merge request:

```
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace
```

Describe what you verified manually (e.g. with a software synth via `scripts/demo.sh`) and what you
could not verify (e.g. hardware synths).

## Commits

One change per commit, short imperative subject with a type prefix: `feat:`, `fix:`, `test:`,
`docs:`, `refactor:`. Branches: `feat/<topic>`, `fix/<topic>`.

## License

Improwizator is dual licensed (GPL-3.0-only and a commercial license, see [COMMERCIAL.md](COMMERCIAL.md)).
Before your first merge request can be merged you must agree to the
[Contributor License Agreement](CLA.md): put the statement from CLA.md in the merge request
description and sign off your commits (`git commit -s`). You keep the copyright to your work.

Only add dependencies whose licenses are compatible with both the GPL-3.0 and closed distribution
(MIT, Apache-2.0, BSD, ISC, Zlib and similar). No GPL/LGPL/AGPL dependencies.
