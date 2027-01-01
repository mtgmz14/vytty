<p align="center">
  <img src="build/icon.png" width="96" alt="Vytty logo">
</p>

<h1 align="center">Vytty</h1>

<p align="center">
  <b>A portable, minimal terminal for servers, devices and everything in between.</b><br>
  SSH · Telnet · Serial · Local shells · Split view · SFTP · Encrypted password vault · Daily logs · Syntax highlighting<br>
  Imports from MobaXterm, PuTTY, SecureCRT, mRemoteNG, Tabby and OpenSSH · NetBox sync · Verified updates
</p>

<p align="center">
  <img src="docs/screenshot-main.png" alt="Vytty main window" width="900">
</p>

Vytty takes the parts of MobaXterm and SecureCRT that you use every day and leaves out the rest. It is one
small executable written in Rust. Run it portable (no installer, no registry, nothing unpacked, no folder next to the
`.exe`) or install it with the MSI package (Program Files and a Start menu entry). Either way, sessions, settings,
the vault and logs all live in one data folder - `Documents\Vytty` by default - that you can move or rename in
Settings (a USB stick works too).

## Features

**Connections**
- SSH (password, private key incl. `.ppk`, Pageant/OpenSSH agent, keyboard-interactive/MFA)
- SSH jump hosts (bastions, also several in a row), local port forwarding and SOCKS5 dynamic forwarding
- "Legacy algorithms" switch for old devices and servers (`diffie-hellman-group1`, `ssh-rsa`, `aes-cbc`)
- Telnet with NAWS/TTYPE negotiation and **auto-login** (answers `Username:` / `Password:` prompts)
- Serial console (COM ports; baud, data bits, parity, stop bits, flow control)
- Local shells: PowerShell, pwsh, CMD, WSL, Git Bash, bash/zsh
- Host key verification with a `known_hosts` store and a loud warning when a key changes

**Sessions**
- Session tree with folders and subfolders, drag & drop, search (name, host, user, folder, notes)
- Multi-select in the tree (Ctrl / Shift click, Ctrl+A) to move, delete or set a credential on many sessions at once (Delete key)
- Per-session name, color, highlight profile, logging on/off, startup commands and notes
- Quick connect bar: `user@host:22`, `ssh -p 2222 host`, `telnet host 23`, a serial port and its speed, a local shell
- Duplicate, open all sessions in a folder, save a quick-connect tab as a session
- Vytty JSON import and export with optional settings, snippets and password-protected vault entries
- **Import from MobaXterm** (`.mxtsessions` / `MobaXterm.ini`): folders (nested), hosts, ports, users, key paths, SSH gateways and serial settings for hundreds of sessions at once; SSH/Telnet/Serial/Shell/SFTP mapped, other types skipped and reported — reads the username from the session field, the host (`user@host`) or the session name, so it lines up with your credentials

**Integrations**
- **Import** sessions from **MobaXterm**, **PuTTY / KiTTY** (`.reg` export), **SecureCRT** (XML export or the session
  folder), **mRemoteNG** (`confCons.xml`, passwords included), **Tabby** (`config.yaml`: profiles, groups, vault
  passwords and keys, terminal settings and colors), **OpenSSH** `~/.ssh/config` (ProxyJump, forwards) and
  **CSV** (Excel, CMDB / IPAM exports). Importing the same file twice does not duplicate anything; where the file has
  another password than the vault, Vytty asks which one to keep
- **Export** to an OpenSSH config, CSV and an **Ansible** inventory (groups from folders, `ansible_network_os` from
  the highlighting profile)
- **NetBox**: every device (and optionally VM) becomes a session, in folders by site / role / tenant; syncing again
  updates them. The API token is kept in the vault
- **ssh:// and telnet:// links** (Windows, opt-in): links in NetBox, Zabbix, LibreNMS or a wiki open a tab in Vytty -
  the saved session for that host if there is one
- **Open with**: WinSCP, FileZilla, PuTTY, Windows Terminal, Remote Desktop, VNC, a device's web UI or any program
  from a session's menu, plus ping and traceroute in a tab

**Password vault**
- Every saved session can have its own password / key passphrase
- AES-256-GCM, key derived with scrypt from a master password that is never stored
- **Remember on this computer**: enter the master password once; the key is then protected by Windows (DPAPI, for
  your account on that PC) or the Linux desktop keyring, so a copied folder still asks elsewhere
- Optional "no master password" mode for convenience (clearly labelled as obfuscation only)
- Passwords typed at connect time can be saved to the vault with one checkbox
- **Credentials** (like MobaXterm user credentials): named username + password pairs. A session can pick one, or with
  *auto* on, every session whose username matches uses that password, so one entry covers all devices with the same
  login. A password saved in the session itself always wins.

**Syntax highlighting**
- Dates and times, IPv4 / IPv6 and MAC addresses, `user@host`, `[  OK  ]` / `[FAILED]`, error / warning / success
  words in logs and service output, disk usage percentages, container states (`CrashLoopBackOff`, `OOMKilled`...)
- **Auto** (the default) uses these everywhere and adds the network device rules only while a router or switch
  prompt is on screen (`R1#`, `core-sw01(config-if)#`) - a shell prompt brings the general rules back, so a hop from a
  jump host to a device and back is followed. Fixed profiles per session or tab: **General**, **Cisco IOS / IOS-XE**,
  **Cisco NX-OS** or none
- Network device rules: interfaces (`GigabitEthernet1/0/1`, `Eth1/1`, `Po10`, `Vlan10`…), up / down / err-disabled
  states, syslog messages colored by severity (`%LINK-3-UPDOWN`), CLI errors, config sections, route codes
- Output that is already colored by the remote side, and full-screen apps (vim, htop, less), are left untouched
- Custom regex rules with a live preview

**Logging**
- One log file per host and day: `<data folder>/logs/<hostname>#YYYY-MM-DD.log`
- Connection events of every session in `logs/Vytty-events#YYYY-MM-DD.log` and as `[Vytty HH:MM:SS]` lines in the
  terminal: name lookup, the address that answered, server version, algorithms, host key, each login method tried and
  why it failed, errors with a hint, and how long the session lasted
- The hostname is read from the prompt (`user@host:~$`, `[root@db-01 ~]#`, `R1#`), so every session to the same
  host that day **appends** to the same file, with OPEN/CLOSE markers - whether you connected by IP or name.
  Hopping from a jump host to another machine switches to that machine's file. Without a recognisable prompt the
  session's host address is used
- Optional `[HH:MM:SS]` and `[session name]` prefix on every line; escape codes and backspaces are cleaned up
- Log folder is configurable

**Quality of life (MobaXterm-style)**
- Copy on select, paste on right click, paste on middle click (all configurable; Shift+right click = menu)
- Or the Windows Terminal way: `Ctrl+C` copies the selection (without one it interrupts as usual) and `Ctrl+V`
  pastes; right click copies the selection, otherwise pastes or shows the menu. **Settings → Mouse & clipboard** has
  presets for PuTTY / MobaXterm, Windows Terminal and Linux terminals
- Copy from **tmux** with the mouse (`set -g mouse on`) and from vim / neovim: OSC 52 puts their selection on the
  clipboard; Shift+drag selects in Vytty itself
- Confirmation before pasting multiple lines, and optionally before pasting a line that ends with Enter (it would
  run at once); "Paste without Enter" drops the line break
- **Multi-exec**: type once into every tab at the same time (per-tab opt-out)
- SFTP side panel for the active SSH tab:
  - **follows the terminal**: `cd` in the shell (or switch tmux panes) and the panel goes along, without typing
    anything into the terminal (Linux servers; OSC 7 shells anywhere)
  - cached listings, so folders and tabs switch instantly; folders are prefetched when you hover them
  - **drag files out** to Explorer / the desktop to download, **drag files or whole folders in** to upload
  - big files work too: drag a 10 GB video to the desktop and let go right away - the file appears there and
    downloads in the background with progress in the status bar (small files are dragged as real files, so they
    can also be dropped into other apps)
    (drop onto a folder row to upload into that folder, or onto the terminal to upload to the current folder)
  - multi-select (Ctrl / Shift), recursive folder download, upload and delete, rename, new folder, "cd here"
  - keyboard: Enter, Backspace (parent folder), Delete, F2, F5, Ctrl+A
- **Folder sync** (Sync panel): a folder on a server mirrored to a folder on this computer as files appear - e.g.
  the reports Claude Code writes on a Linux box land in a Windows folder right away. Own background connection,
  instant with `inotifywait` on the server (else every 2 s), local edits kept as copies, optional mirrored deletes
- Snippets / macros: the list starts empty; add your own and send them with one click (`\n` = Enter, `\x03` = Ctrl+C)
- Press **R** in a disconnected tab to reconnect
- Find in scrollback (regex, match case), Ctrl+wheel zoom, clickable links (Ctrl+click)
- **Split view**: drag a tab onto the left, right, top or bottom half of the terminal area to see two sessions side
  by side (or one above the other); drag the divider to resize, "Unsplit" in the tab menu
- Tab rename, drag to reorder, color, activity indicator, close others / to the right
- The window opens where you left it: size, position and maximized state
- Bell: off, flash, sound or both; 20 000 lines of scrollback (configurable)

**Look**

Three interface styles - **Minimal** (flat, square, hairline borders; the default), **Compact** (denser, for long
session lists) and **Rounded** - and 18 themes that color both the UI and the terminal: Graphite, Paper, Mono Dark,
Mono Light, Classic, Amber, Vytty Dark, Vytty Light, Dracula, Nord, Tokyo Night, Catppuccin Mocha, Gruvbox Dark,
Solarized Dark, Solarized Light, Monokai, One Dark, Green Phosphor.

<p align="center"><img src="docs/screenshot-themes.png" alt="Theme picker" width="780"></p>

## Download

Grab a file from the [Releases](https://github.com/mtgmz14/vytty/releases) page:

| File | |
| --- | --- |
| `Vytty-x.y.z-portable.exe` | Windows: the program itself, one file. Put it in a folder of its own (e.g. `C:\Tools\Vytty`) and run it |
| `Vytty-x.y.z.msi` | Windows installer: the same program in `C:\Program Files\Vytty`, with a Start menu entry (found by Windows search and launchers such as Fluent Search or PowerToys Run) and an entry in Settings → Apps to uninstall it |
| `Vytty-x.y.z.AppImage` | Linux |

The first start creates the data folder `Documents\Vytty` (`~/Documents/Vytty` on Linux) and asks you to set up the
vault; data of an older version (`VyttyData` next to the program) is moved there by itself. On Windows Vytty uses the
Microsoft Edge WebView2 Runtime that comes with Windows 10 and 11 (if a locked-down PC lacks it, Vytty says so).

**Verifying a download.** `SHA256SUMS.txt` in every release lists the SHA-256 of each file (`Get-FileHash` on
Windows, `sha256sum -c --ignore-missing SHA256SUMS.txt` on Linux). That this repository's release workflow built a
file can be verified as well: see [SECURITY.md](SECURITY.md).

**Updates.** Vytty checks for new releases at startup and every 6 hours and asks before it does anything. An update
is installed only when its SHA-256 matches the release's checksum list *and* that list carries a valid Ed25519
signature from the key built into Vytty - a modified or corrupted file is refused. `Vytty-x.y.z-portable.exe` is not
replaced while in use: the new version is saved next to it and started, and the old file is removed after the new
version has started (a renamed copy such as `Vytty.exe` is swapped in place). The portable version needs no helper
programs or scripts for this. A copy installed from the MSI downloads the new `Vytty-x.y.z.msi` (to `%TEMP%`, checked the same way) and
hands it to Windows Installer (`msiexec /passive`, started by a one-line `cmd` that waits for it and then starts Vytty
again): Windows asks for administrator permission and replaces the old version. If you cancel, the old version
starts again. In **Settings → About** you can switch to *Only
tell me* (Vytty never downloads anything - the right choice on managed work PCs) or turn the check off.

**Endpoint protection (CrowdStrike, Defender).** The binaries are not code-signed yet, so machine-learning based
scanners may flag a new release. Since 0.11 there is no self-extracting launcher any more - just one executable. See
[docs/PODPISYWANIE.md](docs/PODPISYWANIE.md) (Polish) for what triggers these alarms, free signing options and what to
send to your security team.

## Moving sessions and settings between copies of Vytty

Open **Settings → Import / export → Vytty**. **Export sessions & settings…** always saves the session tree and
credential profiles. Check **Include application settings** for all five groups or choose individual ones.
You can move the appearance and terminal preferences, mouse and keyboard options, highlighting profiles and rules,
snippets, and connection and logging preferences.

Enter an export password to include encrypted vault entries for the sessions and credential profiles.
**Session details, settings and snippet text remain readable in the JSON file.** Check them before sharing it.

In **Import sessions & settings…**, review the counts and select which settings to replace. Settings start
unchecked. Uncheck **Add sessions** to restore settings without adding duplicate sessions. Selected lists replace
the current lists, including when the file contains zero entries. Only import files you trust.

The log directory, folder sync jobs, external tools, NetBox, link handling, sidebar layout and update preferences
stay local. Paths stored in individual sessions, such as SSH key paths, still travel with the session.
The file is still `vytty-sessions` version 1. Older files work and older releases ignore the optional `settings` field.

## Migrating from MobaXterm, PuTTY, SecureCRT, mRemoteNG, Tabby

**Settings → Import / export → Import from other tools** reads:
- **PuTTY / KiTTY**: `reg export HKCU\Software\SimonTatham\PuTTY\Sessions putty.reg` (KiTTY:
  `HKCU\Software\9bis.com\KiTTY\Sessions`), then import `putty.reg`
- **SecureCRT**: *File → Export Settings… → XML*, or point Vytty at the session folder
  (`%APPDATA%\VanDyke\Config\Sessions`)
- **mRemoteNG**: `confCons.xml` (usually `%APPDATA%\mRemoteNG`); its passwords go into Vytty's vault (a protected
  file asks for its master password)
- **Tabby**: `config.yaml` (`%APPDATA%\tabby`, `~/.config/tabby` on Linux) - profiles, groups, jump hosts, forwards;
  passwords and keys from Tabby's vault (asks for its passphrase) or the Windows Credential Manager; optionally the
  terminal settings and the color scheme
- **OpenSSH**: `~/.ssh/config` - one session per host name, with everything that applies to it (patterns such as
  `Host prod-*` included), `ProxyJump` (as jump hosts), `LocalForward` / `DynamicForward`; what is left out is listed
- **CSV**: a header row with any of `name, host, port, protocol, username, folder, notes, key, serial, baud, platform`

### MobaXterm

In MobaXterm, right-click **User sessions → Export all sessions to file** (or a folder → *Export sessions from this folder*) to get a `.mxtsessions` file. In Vytty open **Settings → Import / export → Import MobaXterm sessions…** and pick that file. Folders (including nested ones), hostnames, ports, usernames, private-key paths, SSH gateways and serial parameters are imported in one go, for hundreds of sessions at a time. SSH, Telnet, Serial, Shell and SFTP sessions are mapped; RDP/VNC/browser and other types Vytty does not speak are skipped and counted in the summary.

**Passwords:** MobaXterm session files never contain them — MobaXterm keeps passwords encrypted in the Windows registry, tied to your Windows account. Right after the import Vytty lists the usernames it found (e.g. `admin · 281 sessions`, `deploy · 12 sessions`) and lets you enter **one password per username**; each becomes an *auto* credential, so all 281 `admin` sessions log in with it. You can manage these later in **Settings → Credentials**. For per-host passwords there is also **Add passwords in bulk…**: paste one line per session (`host user password`, `host password`, or `name password`, separated by Tab, comma or two spaces) and Vytty matches each to the imported session and stores it in its own encrypted vault. Or just let Vytty save each password the first time you connect.

## Keyboard shortcuts

The defaults; **Settings → Keyboard** changes them (add or remove keys per action, a key given to another action
moves there). With **Ctrl+C copies the selection, Ctrl+V pastes** (Settings → Mouse & clipboard) `Ctrl+C` and
`Ctrl+V` work as in Windows Terminal as well.

| Shortcut | Action |
| --- | --- |
| `Ctrl+Shift+N` | New session |
| `Ctrl+Shift+K` | Quick connect |
| `Ctrl+Shift+E` | Search sessions |
| `Ctrl+Shift+T` | Duplicate tab |
| `Ctrl+Shift+W` | Close tab |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous tab |
| `Alt+1` … `Alt+9` | Go to tab |
| `Ctrl+Shift+C` / `Ctrl+Insert` | Copy |
| `Ctrl+Shift+V` / `Shift+Insert` | Paste |
| `Ctrl+Shift+F` | Find |
| `Ctrl+Shift+M` | Toggle multi-exec |
| `Ctrl+Shift+R` | Reconnect |
| `Ctrl+Shift+L` | Clear scrollback |
| `Ctrl+Shift+B` | Show / hide the side panel (also the button next to the logo) |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Zoom in / out / reset |
| `Ctrl+,` | Settings |
| `F11` | Full screen |

## Data folder

`Documents\Vytty` by default; **Settings → About → Change…** moves it elsewhere or renames it (Vytty restarts and
takes everything along). A folder that already holds Vytty's data can be chosen as well; it is then used as it is.
If the folder is on a drive or a share that is not connected, Vytty says so and does not start a new one in its place.
The program file itself can be anywhere. The web view's caches are kept on the computer
(`%LOCALAPPDATA%\Vytty\WebView`), not in the data folder.

```
Documents/Vytty/
  settings.json      UI and terminal settings, snippets
  sessions.json      folders and sessions (no passwords)
  vault.json         encrypted credentials
  known_hosts.json   trusted SSH host key fingerprints
  window-state.json  window size, position, maximized
  logs/SW-CORE-01#2026-09-26.log
  logs/Vytty-events#2026-09-26.log
```

## Code signing policy

The Windows binaries are not Authenticode-signed yet; the release workflow is prepared for signing through the
SignPath Foundation (free for open source), a certificate file or Azure Artifact Signing. The policy - who builds,
reviews and approves signed releases - and the privacy statement are in [SECURITY.md](SECURITY.md).

## Building from source

Requirements: Rust (stable, via [rustup](https://rustup.rs)), Node.js 20+ and npm (for the xterm.js files and the
test tooling). On Linux also the WebKitGTK development packages (`libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev
libxdo-dev` on Debian / Ubuntu); on Windows the WebView2 Runtime.

```bash
git clone https://github.com/mtgmz14/vytty.git
cd vytty
npm install
npm start            # build the UI and run a development build (data goes to ./data)
npm run test:rust    # backends against test SSH / Telnet servers, importers, vault, updater
npm test             # UI and release tooling tests
npm run test:e2e     # end-to-end: drives the real app (Linux: run it under xvfb-run)
npm run dist:win     # dist/Vytty-<version>-portable.exe
npm run dist:msi     # the MSI installer in target/release/bundle/msi (Windows; WiX is downloaded by Tauri)
npm run dist:linux   # an AppImage in target/release/bundle/appimage
```

Pushing a `v*` tag runs the tests, builds the Windows (portable and MSI) and Linux binaries, starts each one once as
a smoke test (the MSI is also installed over an older version and removed again), attests
the build provenance and creates the release. The updater's signing key is kept offline, so the release waits as a
draft until `npm run release:sign -- v<version>` - run where the key is kept - has checked every file against the
checksum list and its provenance, signed the list and published the release. With the repository secret
`VYTTY_UPDATE_SIGNING_KEY` set, the workflow signs and publishes on its own.

## Tech

Rust: [Tauri 2](https://tauri.app), [russh](https://github.com/Eugeny/russh) and russh-sftp, [tokio](https://tokio.rs),
[serialport-rs](https://github.com/serialport/serialport-rs), [portable-pty](https://github.com/wez/wezterm/tree/main/pty),
[reqwest](https://github.com/seanmonstar/reqwest) with rustls and the system certificate verifier. The interface is
plain JavaScript with [xterm.js](https://xtermjs.org/) and no framework; all network and file access goes through one
Rust command (`crates/vytty-core` holds the logic, `src-tauri` the window).

## Roadmap

- Split panes inside a tab
- X11 forwarding
- Microsoft Store (MSIX) and winget packages

## Po polsku

Vytty to przenośny (portable) terminal SSH / Telnet / Serial i lokalna konsola: drzewo sesji z
folderami, zaszyfrowany sejf haseł dla każdej sesji, podświetlanie składni (logi, usługi, adresy, błędy; reguły dla routerów i
switchy włączają się same, gdy na ekranie jest ich prompt), dzienne pliki logów per host (`hostname#RRRR-MM-DD.log` -
wszystkie sesje na ten sam host danego dnia dopisują się do jednego pliku), kopiowanie po zaznaczeniu i wklejanie prawym przyciskiem albo jak w Windows Terminal (Ctrl+C kopiuje zaznaczenie,
Ctrl+V wkleja, prawy przycisk kopiuje albo wkleja; gotowe zestawy PuTTY / Windows Terminal / Linux, skróty klawiszowe do
zmiany w Ustawienia → Keyboard; także z tmux z myszą, OSC 52), multi-exec, podział ekranu na dwie sesje (przeciągnij zakładkę na połowę okna), panel SFTP
podążający za `cd` w terminalu, synchronizacja folderów (pliki, które np. Claude Code tworzy na serwerze, od razu
trafiają do folderu na Windows), sejf z opcją „Zapamiętaj na tym komputerze” (hasło główne wpisujesz raz), snippety,
18 motywów w trzech stylach (Minimal, Compact, Rounded) i weryfikowane automatyczne aktualizacje (podpis Ed25519,
bez skryptów pomocniczych, tryb „tylko powiadamiaj” dla komputerów służbowych). Import sesji z MobaXterm, PuTTY,
SecureCRT, mRemoteNG, Tabby (profile, grupy, hasła i klucze z sejfu Tabby, ustawienia terminala i kolory),
`~/.ssh/config` i CSV, eksport do `ssh_config`, CSV i inwentarza Ansible, synchronizacja
z NetBoxem, obsługa linków `ssh://` / `telnet://` i „Otwórz w…” (WinSCP, PuTTY, RDP...). Od wersji 0.11 całość jest
napisana w Ruście (Tauri 2): na Windows to jeden mały plik `.exe`, bez instalatora i bez rozpakowywania; obok niego nie
powstaje żaden folder. Kto woli instalację, ma `Vytty-x.y.z.msi`: program trafia do `C:\Program Files\Vytty`, ma
skrót w menu Start (znajdą go wyszukiwarka Windows, Fluent Search, PowerToys Run) i wpis w Ustawienia → Aplikacje,
a aktualizuje się sam: pobiera nowy pakiet MSI, sprawdza podpis i instaluje go przez Instalator Windows (system pyta o
uprawnienia administratora). Wszystkie dane są w `Dokumenty\Vytty` (do przeniesienia lub zmiany nazwy w Ustawienia → About),
okno otwiera się w rozmiarze i stanie z zamknięcia, a dziennik zdarzeń (`logs/Vytty-events#RRRR-MM-DD.log`) opisuje
każde logowanie, rozłączenie i błąd. Audyt wersji 0.10: [docs/AUDYT-0.10.0.md](docs/AUDYT-0.10.0.md),
podpisywanie i CrowdStrike: [docs/PODPISYWANIE.md](docs/PODPISYWANIE.md).

## License

[MIT](LICENSE)
