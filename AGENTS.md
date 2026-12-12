# Phoenixgram Agent Guide

Phoenixgram is a Rust and GPUI port of Telegram Desktop that uses MTProto through the pinned Rust Grammers client. Use English for project documentation, comments, commit messages, issue text, default UI copy, progress reports, and handoffs.

## Source of truth

- Read [PORTING.md](docs/PORTING.md) before choosing a feature or changing its status.
- Treat the official Telegram Desktop tag and commit listed in [README.md](README.md) as the current reference. Read the relevant C++ behavior, style definitions, and language strings in the sibling checkout before writing the Rust equivalent.
- Read [the source map](src/AGENTS.md) before editing Rust files. Trace an action from its entry point through MTProto and back to the visible result.
- Use the official Telegram Desktop checkout as the sole reference for features, design, and animations.
- Treat the sibling Telegram Desktop checkout as read-only when porting features. Record intentional version changes in the source map and setup docs.

## Rust and GPUI

- Keep protocol handling, session state, and rendered views separate. Preserve Telegram update ordering and use Telegram IDs to identify chats and messages.
- Use the pinned GPUI Kit version in Cargo.lock. Inspect the matching crate source to confirm APIs and reuse its input, focus, layout, and scrolling primitives.
- Ship every new panel, bar, popover, list state change, and loaded image with a short animation (at most 200 ms for entrances; reuse upstream durations from the `.style` files and the helpers in `src/anim.rs`). Honor reduced motion, and list the animation in the README Animations table.
- Follow the upstream screen's hierarchy, interactions, and style values. Put shared geometry and colors in the view or theme layer. Check resize behavior, keyboard focus, loading, empty, and error states from the code.
- Keep secrets out of source, docs, logs, and examples. Read custom app credentials and any database key from the process environment. The built-in fallback is limited to the public development pair from the pinned Telegram Desktop source. Keep test and production session data separate.
- Keep the Cargo dependency pins reproducible. Record the pinned Grammers version and Telegram layer, and document upstream gaps and any local patches.

## Checks and reporting

Run the checks relevant to the change from the project root.

~~~powershell
cargo fmt --all -- --check
cargo check --locked
cargo clippy --locked -- -D warnings
~~~

Add a focused offline test when it protects a concrete regression such as stale history responses or incorrect message ordering. The project owner handles interactive and visual review. Leave launching the GUI, signing in, and using a real account to the owner unless asked. Report source comparison, compilation, protocol and storage verification, and manual findings with their actual evidence.

Update feature coverage as routes become wired and verified. Keep repeatable setup commands in README and source references and open parity work in PORTING.

