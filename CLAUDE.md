# CLAUDE.md

## Language

- **Talk to the user in Chinese (简体中文).** Chat replies, questions and summaries addressed to the user are written in Chinese.
- **Everything else is in English.** This includes code, identifiers, comments, doc comments, commit messages, branch names, pull request titles and bodies, issue titles and bodies, issue comments, README and other docs in this repo, CI configuration, log messages and user-facing strings in source (localization comes later).
- When the user writes a requirement in Chinese, translate it into English before putting it into an issue, a commit or the code.

## Project

Lobbit is a LAN transfer tool that lives in the macOS notch ("Dynamic Island"). It works like LocalSend with a better interaction model:

- Devices on the LAN are discovered automatically; no pairing code. Remote devices (e.g. over Tailscale) are added by address once.
- Every peer is untrusted by default. The user marks a device trusted after comparing a 4-digit short code shown on both screens. LocalSend devices are trusted by remembering their certificate fingerprint instead.
- Content from trusted devices lands automatically; content from untrusted devices waits in "Pending".
- Clipboard is sent manually (hover a device and press ⌘V). Each trusted native device has two independent auto-sync switches.
- Wire protocol is LocalSend protocol v2, so it interoperates with LocalSend on phones and Windows.

The requirements doc is the source of truth: https://claude.ai/artifact/C8WnqFdubmHBsayofQXgpL

## Architecture

- **Rust core** (`crates/`): discovery, protocol, trust policy, storage. No UI dependencies.
- **Native shell** (`macos/`): Swift + AppKit, draws the notch island and bridges system APIs (drag and drop, hover, pasteboard, Keychain, quarantine). Talks to the core through UniFFI. No business logic in the shell.
- Core layers are traits, so each can be swapped for an in-memory fake in tests:
  `Discovery`, `Peer`, `ReceivePolicy`, `Inbox`, `PendingStore`, `History`, `PeerRegistry`, `Presenter`,
  plus `Pasteboard`, a shell bridge the core needs to land text.
- All received content goes through `ReceivePolicy`. Never add a path that lands content without it.

## Build

- Builds run on GitHub Actions macOS runners; do not assume Xcode on the developer's machine.
- Every push: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`, then build the app bundle.
- Signing: fixed self-signed certificate from repository secrets. No notarization.

## Conventions

- Minimum macOS 14.
- Keep the epic issue's checklists up to date when a task is finished.
- Prefer small pull requests, one checklist item or a few related ones each.
