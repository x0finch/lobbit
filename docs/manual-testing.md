# Manual test plan

CI covers the Rust core, storage and networking (including two runtimes talking over loopback). What it cannot cover is anything that needs a real Mac screen, another device, or macOS permissions. Run these with a signed build from the [Releases page](https://github.com/x0finch/lobbit/releases) (or the `Lobbit-<n>` artifact of an Actions run, which is signed ad hoc).

## Install

1. Download `Lobbit-<version>.dmg` from Releases, open it and drag Lobbit to Applications.
2. Open it. The first time macOS refuses: open **System Settings → Privacy & Security**, find Lobbit, choose **Open Anyway**.
3. Allow **Local Network** access when asked.

Until the signing secrets exist (`scripts/create-signing-secrets.sh`), builds are signed ad hoc, and macOS may ask for permissions again after each update.

## Phase 0 spikes

| # | Check | Expected |
| --- | --- | --- |
| 0.1 | Look at the top of the screen on a MacBook with a notch | A black island hugs the notch, device count on the left, pending badge on the right |
| 0.2 | Same on an external display or a VM without a notch | A small pill at the top center |
| 0.3 | Hover the island | It expands; moving away collapses it after a moment |
| 0.4 | Drag a file from Finder towards the island | It expands while dragging; the device chip highlights; dropping sends |
| 0.5 | In TextEdit, type something. Copy text elsewhere, hover a device chip, press ⌘V | The text is sent to that device. TextEdit keeps focus and does **not** paste. Move away and press ⌘V: TextEdit pastes normally |
| 0.6 | Sandbox: receive a file from a trusted device, then drag it from the file area to the Desktop | It appears in the file area; the drag copies it to the Desktop; "Show in Finder" opens the app's Inbox folder |
| 0.7 | Sandbox: turn on auto-send for a trusted device, copy text in another app | It arrives on the other device; note whether macOS asked for pasteboard permission |

## Phase 1: two Macs (one can be a VM)

| # | Check | Expected |
| --- | --- | --- |
| 1.1 | Start Lobbit on both | Each shows the other with a yellow (untrusted) dot |
| 1.2 | Send a file from A to B | B shows it under Pending; it is not in the file area yet |
| 1.3 | Accept it on B, drag it out and open it | It moves to the file area; macOS shows the "downloaded from the internet" check |
| 1.4 | On A, open B, choose Trust… | Both screens show the same 4-digit code; confirm on A |
| 1.5 | On B, trust A the same way, then send a file from A | It lands on B directly, no Pending |
| 1.6 | Send 6 files from an untrusted device | Only 5 wait in Pending; the 6th is refused |
| 1.7 | Block a device | Its pending items disappear; it can no longer send |
| 1.8 | Visibility: Added devices only | A third, never-added device no longer sees this Mac |
| 1.9 | Clone the VM (UTM → Clone) and start both copies | A warning about the same key in use twice; Reset identity fixes it |
| 1.10 | Two devices with the same name | Names get the first four characters of the fingerprint |

## Phase 2: LocalSend

| # | Check | Expected |
| --- | --- | --- |
| 2.1 | Open LocalSend on a phone on the same Wi-Fi | It appears in the island marked LocalSend, and the Mac appears in LocalSend |
| 2.2 | Send a photo from the phone | It waits in Pending |
| 2.3 | Trust the phone (fingerprint, no code), send again | It lands directly |
| 2.4 | Send text from the phone | Pending (untrusted) or straight to the clipboard (trusted) |
| 2.5 | Drop a folder on the phone's chip | LocalSend receives the folder with its structure |
| 2.6 | Repeat on Windows | Same |

## Phase 3: clipboard

| # | Check | Expected |
| --- | --- | --- |
| 3.1 | Copy files in Finder, hover a device, ⌘V | The files are sent |
| 3.2 | Turn on "Auto-send my clipboard" on A for B, but not "Auto-receive" on B | Copies on A appear in B's clipboard history, B's clipboard is unchanged |
| 3.3 | Turn on "Auto-receive" on B | B's clipboard follows A |
| 3.4 | Untrust B on A | Both switches turn off |
| 3.5 | Copy a password from 1Password or Passwords | It is not sent and not in the history |
| 3.6 | Click an entry in the clipboard history | It is copied back |

## Phase 4: remote

| # | Check | Expected |
| --- | --- | --- |
| 4.1 | On a MacBook, add a Mac mini by its Tailscale IP | It appears, marked Remote; trusting it shows a short code |
| 4.2 | Quit Lobbit on the Mac mini, send a file to it | "Waiting for devices" lists it |
| 4.3 | Start Lobbit on the Mac mini | The queued file arrives within about 30 seconds |
| 4.4 | Queue a file, delete it, bring the Mac mini back | A notice says it could not be sent |
