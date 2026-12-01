# InSwitch

A small Windows clone of Input Director: use one keyboard and mouse to control
two (or more) PCs on the same network, and share the clipboard between them.

InSwitch is written in Rust and has a tray icon and a Windows 11 style
settings window. Download it from
[Releases](https://github.com/windcom-acd/InSwitch/releases/latest) as an
installer (`InSwitch-Setup.exe`, recommended) or as a portable
`InSwitch-Portable.exe` that runs without installing.

## Screenshots

InSwitch follows the Windows light or dark theme. Full screenshots in each
theme are in [docs/screenshots/light](docs/screenshots/light) and
[docs/screenshots/dark](docs/screenshots/dark).

| | |
|---|---|
| ![Home](docs/screenshots/home.png) | ![Monitor setup](docs/screenshots/layout.png) |
| **Home**: connection status and quick actions | **Monitor setup**: drag the PCs into place |
| ![Mouse & transitions](docs/screenshots/transitions.png) | ![Shortcuts](docs/screenshots/shortcuts.png) |
| **Mouse & transitions** | **Shortcuts** |
| ![Mirror input](docs/screenshots/mirror.png) | ![Macros & bindings](docs/screenshots/macros.png) |
| **Mirror input**: type on both PCs at once | **Macros & key bindings** |
| ![Clipboard & sync](docs/screenshots/clipboard.png) | ![Security](docs/screenshots/security.png) |
| **Clipboard & file copy** | **Security and access control** |

## Features

- **Keyboard and mouse sharing** over the LAN. Move the pointer across a chosen
  screen edge on the master and the keys and pointer are forwarded to the slave.
- **Monitor setup.** Both PCs' monitors on one canvas, like Input Director's
  layout. Drag the other PC's screens next to any of this PC's monitors; they
  snap into place, and green lines show where the pointer crosses. Works with
  any number of monitors on either PC, including different resolutions and
  partly overlapping edges. The slave reports its monitors automatically and
  shows the arrangement read-only.
- **Transition control.** Switch immediately, after pushing against the edge
  for a delay, or only on a double tap. Optional corner dead zones, a required
  modifier key, no switching while a mouse button is held (on by default) and
  no switching while a full-screen app or game is running. Optionally return to
  the master after a chosen idle time, and forward keys and clicks created by
  other software (remote desktop, macro and accessibility tools).
- **Shortcuts.** Configurable hotkeys to jump to the slave, return to the
  master, turn edge switching on or off, lock the PC being controlled, and a
  `Ctrl+Alt+Del` substitute that opens Task Manager on the slave. Plus the
  fixed `Ctrl+Alt+Esc` emergency release.
- **Slave pointer speed** from 25% to 400% of the master's mouse motion.
- **Encrypted transport.** Every connection performs a mutual-challenge
  handshake and then encrypts all traffic with ChaCha20-Poly1305. The master
  can restrict which slave IP addresses may connect.
- **Clipboard sharing.** Text and PNG images (each can be turned off) are
  synchronised in both directions, with echo suppression so copies do not
  bounce back and forth.
- **File copy.** Copy files or folders in Explorer on one PC and press `Ctrl+V`
  on the other. They download in the background over a separate encrypted
  connection (so input stays smooth), are saved in
  `Downloads\InSwitch\<PC name> <date>`, and land on the clipboard ready to
  paste. Home shows progress. Copies above the size limit on the Clipboard page
  (2 GB by default) are skipped.
- **Lock sync.** "Lock all PCs" locks both machines; each PC can opt out.
- **Mirror input.** The master's keyboard and mouse act on both PCs at once,
  for example to set up two PCs the same way. Mirror keyboard, mouse or both;
  absolute or relative pointer movement; optionally only the main screens.
  Start and stop it on the **Mirror input** page, from Home, the tray menu or
  a shortcut; `Ctrl+Alt+Esc` also stops it. The slave keeps its own input.
- **Macros and key bindings.** Record keystrokes and replay them with a
  shortcut, and turn one key combination into another. Each can type on this
  PC, the other PC or whichever PC you are controlling.
- **Pointer options.** A ripple where the pointer arrives, hiding the pointer
  on the PC you switched away from, choosing where a shortcut switch puts the
  pointer, and remembering whether edge switching is on.
- **Startup and Remote Desktop.** Start connected or paused, and pause
  switching while the PC is used through Remote Desktop (on by default).
- **Tray application.** A dot on the icon shows the state (grey waiting,
  blue connected, green controlling, amber error). Left click opens settings;
  the right click menu can connect, disconnect, lock all PCs, or exit.
- **Emergency release.** Press `Ctrl+Alt+Esc` on either PC to give control back
  to the local machine immediately.
- **Watchdog behaviour.** If the connection drops or the peer stops responding
  while the master is in control, both sides release all held keys and buttons
  and the master gets its pointer back.
- **No stuck keys.** Keys and buttons held on the master while control moves to
  the slave are released on the master, not sent to the slave.
- **Start with Windows**, **start minimised to the tray**, and a light, dark or
  system theme that follows the Windows accent colour.

### Security page

- **Access control**: allow any paired computer, only listed computers (names
  or IP addresses), only computers on a network/mask, or none. Applies to
  connections and pairing requests in both directions.
- **Run as administrator**: Windows hides input going to apps that run as
  administrator (Task Manager, some business software) from normal apps, so
  switching and control fail while the pointer is over them. InSwitch
  warns with the app's name and offers to restart elevated. With **Start with
  Windows** on, an elevated InSwitch registers a sign-in task so there is
  no consent prompt at each sign-in.
- **If the other PC asks this PC to shut down**: shut down (20 second
  warning, `shutdown /a` cancels), sleep, or ignore.
- **Keep this PC awake while connected**, **Synchronise locking**, and
  **Only administrators may change settings**.

## Requirements

- Windows 10 or 11 (x86-64).
- [Rust](https://rustup.rs/) with the `x86_64-pc-windows-gnu` target.
- [WinLibs GCC](https://winlibs.com/) (the LLVM-MinGW `gcc.exe` does not link
  Rust binaries correctly). Install with:

  ```powershell
  winget install BrechtSanders.WinLibs.POSIX.UCRT
  ```

The Rust host toolchain may be either MSVC or GNU; the build script always
builds the GNU target with WinLibs GCC.

## Build

```powershell
.\build.ps1
```

The executable is written to:

```
target\x86_64-pc-windows-gnu\release\inswitch.exe
```

`build.ps1 -Run` also starts it. `build.ps1 -DebugBuild` builds the debug
profile.

The binary is self-contained apart from the normal Windows system DLLs. Copy
`inswitch.exe` to both PCs, or use the installer below.

## Install

Run `InSwitch-Setup.exe` on both PCs (from the
[GitHub releases](https://github.com/windcom-acd/InSwitch/releases), or built
with `release.ps1`). It asks for administrator rights once and:

- installs to `C:\Program Files\InSwitch` with a Start menu shortcut (and an
  optional desktop shortcut),
- allows InSwitch through Windows Firewall on every network type, so
  discovery, pairing, input and file copy work without firewall prompts,
- adds InSwitch to **Settings > Apps** for uninstalling. Uninstalling removes
  the firewall rule and autostart; settings in `%APPDATA%\InSwitch` are kept.

InSwitch used to be called InputSwitch. On first start it copies the old
settings from `%APPDATA%\InputSwitch` and replaces the old autostart entry.
Exit the old InputSwitch before starting InSwitch.

## Updates

InSwitch checks GitHub for a newer release every few hours (**General >
Updates**, can be turned off) and shows **Install update** on Home when one is
out. Installing downloads `InSwitch-Setup.exe` from the release, asks for
administrator rights, installs silently, and starts InSwitch again. Update
both PCs: they must run the same version.

## Publishing a release

1. Raise `version` in `Cargo.toml`.
2. `.
elease.ps1` builds `dist\inswitch.exe` and `dist\InSwitch-Setup.exe`
   (needs Inno Setup: `winget install JRSoftware.InnoSetup`).
3. `.
elease.ps1 -Publish -Notes "What changed"` also creates the GitHub
   release `vX.Y.Z` with the installer attached, using the GitHub CLI (`gh`).

The repository must be public so the app can download releases without
signing in. Keep the asset name `InSwitch-Setup.exe`; the updater looks for it.

## First-time setup

1. Run `inswitch.exe` on both PCs. If Windows Firewall asks, allow it on
   **private networks** on both PCs.
2. Within a few seconds each PC appears on the other's **Home** page under
   **Connect to a PC**.
3. On either PC, click **Connect** next to the other PC. Choose which keyboard
   and mouse you want to use, and on which side the other PC stands.
4. The other PC shows a request with six digits. Check that they match the
   digits on this PC and click **Accept**.

That's it: no IP addresses or codes to type. The two PCs remember each other
and reconnect automatically from then on, even if their IP addresses change.
The Home page shows **Connected** and the latency, and the tray icon turns
blue. You can drag the screens into place on **Monitor setup**, or remove the pairing
with **Forget** on the Home or Connection page.

Discovery uses UDP port 45874 (broadcast on the local network) and pairing
uses TCP port 45875; the connection itself uses TCP port 45873. If the PCs
don't see each other (different subnets, VPN, firewall), use **Manual
connection** on the Connection page: set the role, the master's address and a
shared pairing code as before.

Closing the settings window hides it to the tray; InSwitch keeps running.
Use **Exit InSwitch** in the tray menu to quit. Saved changes take effect
immediately and are written to `%APPDATA%\InSwitch\config.toml`.

## Using it

- Move the pointer off a master monitor where it touches one of the slave's
  screens on **Monitor setup**. The slave's pointer appears at the matching
  spot and now receives all input. **Mouse & transitions** controls how eager
  this is.
- Move back across the same edge on the slave to return to the master. Moving
  between the slave's own monitors works normally.
- While the master is controlling the slave, the slave's own keyboard and mouse
  are ignored. This prevents both PCs from fighting over the pointer.
- `Ctrl+Alt+Esc` releases control on either side and gives both PCs their own
  input back. The master's pointer returns to the edge.
- Shortcuts set on the **Shortcuts** page jump straight to the slave or back to
  the master from anywhere on the screen.
- Clipboard changes are sent both ways while connected. Both sides must turn
  on **Share the clipboard**.
- To copy files, select them in Explorer and press `Ctrl+C`, move to the other
  PC and press `Ctrl+V` once Home says the copy finished. Both PCs need
  **Files and folders** turned on.
- **Lock all PCs** locks the local workstation and asks the peer to lock too,
  unless the peer turned lock sync off.

## Files

| Path | Purpose |
| --- | --- |
| `%APPDATA%\InSwitch\config.toml` | Settings (including the pairing code) |
| `%APPDATA%\InSwitch\inswitch.log` | Diagnostic log (last 300 events in the UI) |
| `%USERPROFILE%\Downloads\InSwitch` | Files copied from the other PC |
| `assets\icon.svg` | App icon source; `icon-*.png` and `inswitch.ico` are rendered from it |

Command-line options are available for provisioning and testing:

```text
inswitch.exe --help
inswitch.exe --master --port 45873 --code ABCD1234EFGH5678 --tray
inswitch.exe --slave 192.168.1.20:45873 --code ABCD1234EFGH5678 --tray
```

## Security notes

- Click-to-connect pairing runs an X25519 key exchange. Both PCs derive the
  same 256-bit key and show six digits derived from it; matching digits prove
  no one in the middle intercepted the exchange. The key is stored in
  `config.toml` and used like a pairing code for every later connection.
  Nothing is paired without clicking **Accept** on the other PC.
- A manual pairing code is a pre-shared key. It is never sent over the network.
- Each connection uses a fresh random salt and challenge. The key is derived
  with SHA-256, the two sides prove knowledge of it with HMAC-SHA256, and all
  subsequent frames use ChaCha20-Poly1305 with per-direction counters. Replayed
  frames are rejected.
- The default code has 64 bits of entropy (`16` random hex characters). That is
  far stronger than the 8-digit PIN used by Input Director, but it is not a
  password. Keep it private and change it if you suspect it leaked.
- InSwitch is designed for a trusted LAN. Do not expose the port to the
  internet. There is no forward secrecy or certificate infrastructure: anyone
  who knows the code can pair. On the master, **Allowed slave addresses**
  limits pairing to known IP addresses.
- The app does not require administrator rights for normal use. Windows blocks
  synthetic input into elevated windows from a non-elevated process, so run
  InSwitch as administrator if you need to control elevated applications.
- UAC secure desktop, `Ctrl+Alt+Del`, the sign-in screen, and the lock screen
  cannot be controlled by a user-mode application. InSwitch lets the local
  PC handle those.

## Limitations

- One master and one slave per connection. The master can only be connected to
  one slave at a time.
- Both PCs must run the same version of InSwitch.
- Absolute mouse input (Remote Desktop, some virtual machines) is ignored for
  forwarding; normal relative mice are supported.
- Pointer acceleration on the slave may make movement feel slightly different
  from the master. Games with raw-input or anti-cheat hooks may ignore injected
  input.
- Clipboard sharing supports text, images (encoded as PNG) and files. Rich-text
  formats are not transferred. Copied files are downloaded to a folder first,
  so pasting moves nothing until the download finishes.
- Mirroring copies input to one slave. Macros record keys only, not mouse
  movement, and keys typed while recording are not sent to other apps.
- If InSwitch is killed while the pointer is hidden, the pointer comes back
  the next time it starts, or after signing out and in again.
- `Ctrl+Alt+Del` itself is reserved by Windows; the shortcut opens Task Manager
  on the slave instead.
- The transport runs over plain TCP; the payload is encrypted, but traffic
  analysis can still see that two hosts are connected.

## Troubleshooting

- **The other PC isn't listed**: both PCs must run InSwitch on the same
  network, and Windows Firewall must allow InSwitch on private networks
  (UDP 45874, TCP 45875 and 45873). If the network is set to **Public** in
  Windows, switch it to **Private** or allow the app there. Otherwise use
  **Manual connection**.
- **Pairing failed / incorrect code** (manual setup): the code must match exactly. Whitespace
  is stripped, letter case is preserved.
- **Cannot reach master**: check the master's LAN address, that both PCs are on
  the same network, and that the firewall allows the port. `ipconfig` on the
  master shows its address; the settings window also displays it.
- **Connected but no input**: the master only forwards while the pointer has
  crossed the chosen edge, and only when the slave status is **CONNECTED**.
  Check the log in the settings window.
- **Files do not copy**: turn on **Files and folders** on both PCs and allow
  TCP port 45875 (the pairing port) through the firewall. The log names the
  reason, for example the size limit.
- **Clipboard does not sync**: enable the option on both sides, then copy
  something new. On first connection the existing clipboard is not replayed.
- **Control stops after minimising the window**: fixed in this version. Windows
  11 throttles background apps and then silently removes their input hooks;
  InSwitch now opts out of throttling, runs its input threads at high
  priority, and reinstalls the hooks if Windows drops them anyway (the log
  says "hooks reinstalled" when that happens).
- **The pointer doesn't cross**: on **Monitor setup**, check for a green line
  between the two PCs' screens. Without one, the screens don't touch.
- **Stuck pointer/keys**: press `Ctrl+Alt+Esc`; if the network is gone, both
  sides release automatically within a few seconds.
- **Port already in use**: change the port on both sides and reconnect.

## License

InSwitch is open source under the [MIT License](LICENSE): you may use, copy,
modify and distribute it, including commercially, as long as the copyright
notice is kept. It comes without warranty.
