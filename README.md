# Lobbit

Lob files and text to your other devices from the macOS notch.

Lobbit is a LAN transfer tool that lives in the notch ("Dynamic Island"). It speaks the [LocalSend](https://github.com/localsend/protocol) protocol, so it also works with LocalSend on phones and Windows.

- Devices on the LAN appear automatically. Remote Macs (for example over Tailscale) are added by address once.
- Every device starts untrusted. Mark one trusted after checking that both screens show the same 4-digit code.
- Content from trusted devices lands right away. Content from anyone else waits until you accept it.
- Drag a file onto a device to send it. Hover a device and press ⌘V to send your clipboard.
- Clipboard auto-sync is off by default and can be turned on per trusted device.

**Status:** early development. See the [v1 epic](https://github.com/x0finch/lobbit/issues/1) for progress.

## Layout

| Path | What |
| --- | --- |
| `crates/lobbit-core` | Platform-independent core: layer traits, receive policy, the node, in-memory fakes |
| `macos/` | Native Swift + AppKit shell (coming in Phase 0) |

## Building

CI builds and tests everything on GitHub Actions macOS runners. Locally:

```sh
cargo test --workspace
```
