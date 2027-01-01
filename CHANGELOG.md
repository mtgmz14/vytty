# Changelog

## 0.20.0 - 2027-01-01

**The window no longer freezes, and can always be closed**
- Fast clicking could leave a grey or black window that did not react and could only be ended in the Task Manager.
  Several causes are fixed: two panes of a split view taking the focus from each other for ever, a covered window
  left behind by dialogs that opened and closed at the same moment, two file dialogs at once, a dropped file or link
  replacing the interface, and an event channel that fell silent after one lost message.
- The close button works even when the interface does not: Vytty notices within 2 seconds and closes, or asks with a
  system dialog when sessions are connected. Closing a second time asks with a system dialog as well.
- When the process that draws the window crashes, the page is loaded again. When the interface does not answer or does
  not start, Vytty says so.
- Double clicks press a button once, and questions that appear by themselves (host key, password) ignore clicks and
  Enter for half a second, so what you were typing does not answer them.

**Sessions**
- The tree stays quick with thousands of sessions, sorts `web-2` before `web-10`, and works with the keyboard: arrow
  keys, Enter, Space, Delete.
- The editor writes only what you changed, stays open when saving fails, and shows the listen address of a forward.
- Questions before deleting name the sessions that use the deleted one as their jump host.
- Quick connect accepts `user@domain@host` and IPv6 addresses without brackets.
- What cannot be saved (a full disk, a locked file) is said and tried again, also before quitting.
- A damaged `sessions.json` or `vault.json` is no longer taken for an empty one: it is kept under another name, the
  copy from the last start takes its place, and Vytty says so. Opening many sessions at once no longer loses changes.
- A password is saved in the vault when the server has accepted it, not before. **Add passwords in bulk** shows which
  session gets one before it saves, and takes passwords with commas and spaces as they are.

**Terminal**
- Highlighting keeps the program's own colors, is faster on very long lines, and tries out your own rules first: a
  pattern that would block the window is marked and not used.
- The size of the text and the zoom are separate now, so Ctrl+0 returns to your size. Duplicating a tab keeps a
  serial, quick-connect or local tab what it was. Links that programs print open with Ctrl+click.
- On Windows the terminal treats local shells the way that Windows version needs, so text is not lost when resizing.

**SFTP and folder sync**
- A file that exists is replaced only after a question: skip, keep both, replace, also for all. An upload that is
  interrupted leaves no half file on the server.
- A download goes on after a file that fails and lists what was left out. Transfers can be stopped.
- Folder sync never deletes what it could not read or was told to skip, asks before it deletes a large part of the
  files, and keeps local files it did not download. When you cancel its login it waits instead of asking again.

**Imports**
- **OpenSSH config** is read the way `ssh` reads it: every name on a `Host` line, patterns, settings before the first
  `Host`, `ProxyJump` with user, port and several hops. What is left out is listed.
- **MobaXterm**: SFTP and serial sessions with their real settings, chains of gateways, special characters, files
  saved as UTF-8 or UTF-16, single `.moba` files.
- **PuTTY / KiTTY**: names with brackets and national characters, port forwards, the remote command.
- **CSV**: quotes inside a field, the code page of Windows, protocols by whole words. **mRemoteNG**: SSH tunnels.
- Importing again asks before it replaces a password that is different in the vault. The export password is checked
  before anything is imported.

**Data folder**
- Moving it to another drive compares the copies before the old folder is deleted, never replaces newer files, and
  names the files that could not be deleted.
- When the folder is on a drive or a share that is not connected, Vytty says so and keeps your choice.
- Settings → About → Change… can also switch to a folder that already holds Vytty's data.
- The web view's caches moved out of the data folder (Windows: `%LOCALAPPDATA%\Vytty\WebView`).

**Settings and accessibility**
- Number fields count when they are complete, and show the value in use. "Default profile for new sessions", auto-login
  for Telnet and serial, the NetBox token and its filter for virtual machines now do what they say.
- Menus, lists, theme cards and the status bar work with the keyboard; messages and form errors are read by screen
  readers. Texts and buttons have enough contrast in every theme.
- **NetBox**: a sync has a time limit, never works with part of the list, and updates all copies of a session.

**Safety**
- Many checks were tightened: names and texts that come from files or servers, the vault, updates and the release
  process. Update when you can.
- The vault and the records of folder sync, once saved by this version, cannot be read by older versions.
- Rust libraries updated; known vulnerabilities in dependencies are checked every week.

## 0.19.1 - 2026-12-29

**Move settings between copies of Vytty** (#14)
- In Settings → Import / export, choose which preferences to include with your sessions. You can select appearance
  and terminal, mouse and keyboard, highlighting and custom rules, snippets, or connections and logging.
- Preview the file before importing. Settings start unchecked. Clear **Add sessions** to restore just the settings
  you select, without duplicating sessions. Selected lists replace your current lists.
- Local log paths, folder sync, external tools, integrations, sidebar layout and update preferences stay on this computer.
- Existing Vytty files still work. An export password encrypts vault entries. Session details, settings and snippets
  remain readable in the JSON file.
- Fixed overlapping saves when closing Settings or importing preferences while an automatic save is in progress.

## 0.18.0 - 2026-12-16

**Copy, paste and keys the way you are used to** (#12)
- Settings → Mouse & clipboard:
  - **Ctrl+C copies the selection, Ctrl+V pastes**: as in Windows Terminal. Ctrl+C copies selected text and clears
    the selection; with nothing selected it interrupts as before (^C). Ctrl+V pastes (with the usual questions)
    instead of sending ^V. Off by default; Ctrl+Shift+C / Ctrl+Shift+V keep working either way.
  - Right click has two more choices: **Copy the selection, otherwise paste** (Windows Terminal, the classic
    console) and **Copy the selection, otherwise show the menu**.
  - **Ask before pasting text that ends with Enter**: a single line with a line break at the end runs at once,
    so an accidental right click can start a command. The question (also the one for several lines) offers
    "Paste without Enter".
  - **Presets**: PuTTY / MobaXterm (the defaults: copy on select, right click pastes), Windows Terminal, Linux
    (GNOME Terminal, Konsole: right click opens the menu, middle click pastes). A preset only sets the options
    below it; each can still be changed.
- New **Settings → Keyboard**: every shortcut can be changed. Add keys to an action (click +, press the keys),
  remove them, or restore the defaults; a key already used by another action moves to the new one. Keys that
  would get in the way of typing are refused (plain letters, Ctrl+Alt = AltGr for ą, ę, @...). Menus, the welcome
  page and button tooltips show the keys in use.
- The Tabby import maps Tabby's "copy a selection, else paste" right click to the new right click mode.
- Nothing changes unless you change it: the defaults are the same as in 0.17.

## 0.17.0 - 2026-12-10

**Windows installer (MSI)**
- New `Vytty-0.17.0.msi` next to the portable `.exe`: installs the same program into `C:\Program Files\Vytty`, adds
  a Start menu entry (so Windows search and launchers such as Fluent Search or PowerToys Run find it) and an entry in
  Settings → Apps to uninstall it. Sessions, settings, the vault and logs stay in the same data folder
  (`Documents\Vytty`), so switching between the portable copy and the installed one needs nothing else. IT can
  roll it out silently: `msiexec /i Vytty-0.17.0.msi /qn`.
- The in-app updater works for the installed copy: it downloads the new `.msi`, checks it against the signed
  checksums like every other update, and hands it to Windows Installer; Windows asks for administrator permission,
  replaces the old version and Vytty starts again (if the permission prompt is cancelled, the old version starts
  again). Settings → About shows "Installed (MSI, Program Files)".
- The installed copy groups its window under a Vytty icon pinned to the taskbar, also after an update.
- The release workflow builds the package from the same `Vytty.exe` as the portable file and tests it on Windows:
  an older version is installed, upgraded the way the updater does it, started and uninstalled again.

## 0.16.0 - 2026-12-09

**For any kind of work, not just network gear**
- Highlighting **Auto** (the default) now uses general rules everywhere: dates, addresses, `user@host`, service and
  log words, disk usage, and container states (`CrashLoopBackOff`, `OOMKilled`, `ContainerCreating`...). The
  network device rules (interfaces, up/down, syslog messages, CLI errors) are added only while a router or switch
  prompt is on screen (`R1#`, `core-sw01(config)#`) and dropped again at a shell prompt, so jump host -> device ->
  back is followed. On servers, words like "Active", "master" or "backup" are no longer painted as switch states.
  The status bar shows "Auto · network device" while those rules are on.
- The profile list starts with Auto and General (the former "Linux"); Cisco IOS / IOS-XE and Cisco NX-OS come
  after them.
- Neutral examples throughout: the highlighting preview, theme previews, placeholders (session name, folder,
  startup commands, notes, snippets, custom rules, NetBox filter, bulk passwords), the logging hint (now behind its
  "?"), the host key warning and the "Legacy algorithms" hint.
- New screenshots, README and package descriptions without the Cisco-only angle.

## 0.15.0 - 2026-12-04

**Split view**
- Drag a tab onto the left, right, top or bottom half of the terminal area and the two sessions sit side by side
  (or one above the other). Drag the divider to resize (double-click resets it), click a pane to type into it,
  "Split right" / "Split down" / "Unsplit" in the tab menu. Dropping a tab in the middle shows it alone again.

**Window and data folder**
- The window opens with the size, position and maximized state it was closed with (a monitor that is gone puts it
  back on the main one).
- The data folder is `Documents\Vytty` (`~/Documents/Vytty` on Linux): the `.exe` no longer creates a `VyttyData`
  folder next to itself. An existing `VyttyData` (next to the program, or from winget) is moved there on the first
  start - checked file by file before the old folder is removed.
- **Settings → About → Change…** moves the data folder somewhere else or gives it another name; Vytty restarts and
  takes everything along.

**Logs**
- Connection events in the terminal (`[Vytty HH:MM:SS]`, yellow for warnings, red for errors) and in a daily events
  log of all sessions, `logs/Vytty-events#YYYY-MM-DD.log`: name lookup and the address that answered, server version
  and algorithms, host key, every login method tried and why it was refused, the shell, the end of the session with
  its duration. Errors say what happened in plain words with a hint (connection refused, timeout, no route, DNS,
  wrong password, key not accepted, agent without keys...). Passwords never go into a log.

**Settings and dialogs**
- Bell: Off / Flash / Sound / Sound and flash - e.g. Backspace on an empty line no longer has to flash the area
  around the terminal.
- "Do not ask again" when closing a connected session or quitting; the question can be turned back on in
  Settings → Mouse & clipboard ("Ask before closing a connected session").
- Hints next to form fields sit behind a small "?" (point at it) instead of showing as text.
- Import: one checkbox turns on "Use SSH agent" for all imported SSH sessions; Tabby profiles with agent login
  get it by themselves.

**Look**
- Title bar: no gap between the logo and the side panel button, and no "+" (the side panel has it).
- Dates and times in the highlighting are readable (light blue instead of dark grey).
- Neutral texts and examples instead of Cisco-only ones (quick connect, welcome page, highlighting profile "Auto").

**Fixes**
- CSV export: SSH and Telnet sessions no longer carry a serial port and baud rate, serial sessions no host; the
  session editor stops saving serial settings on other protocols.

**Releases**
- A release takes minutes instead of most of an hour: all builds and tests run at the same time with cached
  packages, and the tag run reuses the tests of the same commit on `main`.

## 0.14.1 - 2026-12-03

**Fixes**
- Logging in with the SSH agent on Windows works with the OpenSSH agent built into Windows (service `ssh-agent`)
  ([#7](https://github.com/mtgmz14/vytty/issues/7)). Vytty used to pick Pageant even when Pageant was not running and
  never asked the OpenSSH agent, so the login failed with "All configured authentication methods failed". Now it asks
  `SSH_AUTH_SOCK`, the OpenSSH agent and Pageant in turn and uses the keys of every agent that has some.
- When the agent does not log you in, the terminal and the session log say why: agent not running, no keys loaded
  (`ssh-add`), a key the server did not accept, or a failed signature.

**Releases**
- The Windows download is the `.exe` alone: no more `.zip` with the same file inside. Copies unpacked from an older
  zip keep updating themselves from the `.exe`.

## 0.14.0 - 2026-12-03

**Import from Tabby: sessions and settings**
- **Settings → Import / export → Tabby…** reads Tabby's `config.yaml` (`%APPDATA%\tabby` on Windows,
  `~/.config/tabby` on Linux): SSH, Telnet, Serial and local-shell profiles, groups as folders (nested groups too),
  jump hosts, local and dynamic port forwards, private keys, legacy algorithms and Tabby's profile and group defaults.
  Built-in profiles and saved layouts are skipped.
- Passwords come along: from Tabby's vault (Vytty asks for its passphrase; private keys stored in the vault go into
  Vytty's vault, with their passphrases) or, without a vault, from the Windows Credential Manager where Tabby keeps
  them. A config encrypted as a whole by Tabby is opened with the same passphrase.
- Tabby's terminal settings can be applied in the same step: font, size, cursor, blink, copy on select, right and
  middle click, bell, scrollback, multi-line paste warning, word separators and the colour scheme (as a new theme).

**Side panel**
- A button next to the Vytty logo hides or shows the side panel (Sessions, SFTP, Snippets, Sync); `Ctrl+Shift+B`
  still works.

**Less text**
- Feature descriptions next to buttons and panels are gone (Sync, Snippets, SFTP, Settings, Credentials);
  hints for form fields show when you point at them.

## 0.13.0 - 2026-12-03

**Folder sync: server → this computer, as files appear**
- New **Sync** panel in the sidebar: pick a saved SSH session, a folder on the server and a folder on this computer.
  New and changed files there are copied here right away - for example the reports and files Claude Code writes on
  a server, build output or logs. Also from the SFTP panel: right-click → *Sync this folder to this computer…*.
- Each sync keeps its own background connection (no terminal, no session log) with the session's saved login, so no
  tab has to stay open; it starts with Vytty and reconnects on its own.
- Changes are noticed instantly when the server has `inotifywait` (package `inotify-tools`), otherwise the folder is
  checked every 2 seconds. Files are downloaded to a temporary name and renamed when complete, with the server's
  modification time.
- Nothing is lost here: a file changed on this computer is kept as `name (local <time>).ext` before the server version
  replaces it, and deletions are mirrored only when you tick the option, and only for files nobody changed here.
- Skip list (default `.git; node_modules; __pycache__; .venv; *.swp; *~`), pause / resume, open the local folder.

**Fixes**
- SFTP on a server that does not offer it (network gear, restricted accounts) now fails at once with "The server
  does not offer SFTP" instead of waiting without end.

## 0.12.0 - 2026-12-01

**Vault: enter the master password once**
- "Remember on this computer" (ticked by default in the unlock and setup dialogs): later starts unlock the vault
  without asking. The vault key - never the password - is protected by the system for the signed-in user: DPAPI on
  Windows (the protected key sits next to `vault.json`, so a copy of the portable folder on another PC or for another
  Windows account still asks, and deleting the folder leaves nothing behind), the desktop keyring (GNOME Keyring,
  KWallet) on Linux.
- "Forget on this computer" in the vault menu (status bar) and in Settings → Vault & security. Changing the master
  password keeps it remembered; a new or reset vault forgets it.

**Copying from tmux**
- Programs on the server can now put text on the clipboard (OSC 52). With tmux `set -g mouse on` a mouse selection
  belongs to tmux, not to the terminal, so nothing could be copied; now what tmux copies lands on the Windows / Linux
  clipboard (also vim / neovim yanks with an OSC 52 clipboard). Requests to read the clipboard are never answered.
  Switch it off in Settings → Mouse & clipboard. Holding Shift still selects in Vytty instead of in tmux.
- Long escape sequences split over several packets (a large tmux copy, long window titles) are no longer coloured by
  the syntax highlighting, which could break them.

**SFTP follows the terminal**
- The SFTP panel moves along when you change folders in the terminal: `cd`, the active tmux pane, a nested shell.
  Vytty asks the server on a separate channel (nothing is typed into the terminal); shells that report their folder
  (OSC 7) are followed directly. Browsing in the panel is left alone until the terminal's folder changes again.
  Toggle it with the terminal button in the SFTP toolbar. Works on Linux servers (it reads `/proc`); elsewhere the
  panel behaves as before.

## 0.11.0 - 2026-11-26

**Rewritten in Rust**
- The whole backend - SSH, Telnet, serial and local shells, SFTP, the session store, the vault, logging, the importers
  and exporters, NetBox, ssh:// links and the updater - is now Rust instead of Electron / Node.js. The window is
  [Tauri 2](https://tauri.app) on the system web view (WebView2 on Windows, WebKitGTK on Linux); the interface is the
  same.
- Windows: **one executable of about 21 MB** instead of a 140 MB self-extracting launcher that unpacked 275 MB to
  `%LOCALAPPDATA%\Vytty\app` for every version. Nothing is unpacked or installed, it starts in about a second, and
  the portable `.exe` and the `Vytty.exe` in the zip are the same file. No launcher also means one pattern less that
  endpoint protection (CrowdStrike, Defender) reacts to.
- Needs the Microsoft Edge WebView2 Runtime, which is part of Windows 10 and 11; if it is missing or blocked, Vytty
  says so instead of failing silently.
- SSH uses [russh](https://github.com/Eugeny/russh): keys in OpenSSH, PEM and PuTTY `.ppk` format, the SSH agent /
  Pageant, keyboard-interactive, the legacy algorithms older network gear needs (DH group 1/14 SHA-1, CBC, 3DES,
  `ssh-rsa`, DSA), jump hosts, local and SOCKS5 forwards, and SFTP with pipelined transfers.
- Everything is read as it is: `VyttyData` (settings, sessions, `vault.json`, known host keys, logs), exported session
  files and their encrypted passwords. Nothing to migrate.
- Updating from 0.10 works with the in-app updater (the same signed checksums). The first start of 0.11 then removes
  what the Electron version left behind: the old portable `.exe`, the unpacked copies in `%LOCALAPPDATA%\Vytty\app`,
  the Electron files of an updated zip folder and the old browser profile in `VyttyData\.chromium`. Only files that
  are recognisably Vytty's are deleted.

**Fixes**
- Icons are centred on the text next to them (the quick connect bar, the session tree, the settings navigation and the
  new-tab button in the Rounded style were 2-9 px off). The end-to-end test now measures every icon against its text
  in all three interface styles.
- Linux AppImage: the data folder is next to the `.AppImage` file. 0.10 kept it in the AppImage's temporary folder,
  so sessions, settings and the vault were gone after a restart.
- Settings navigation labels no longer wrap with wider fonts.

**Notes**
- Two small interface preferences that lived in the old browser profile (collapsed folders, the last sidebar panel)
  are reset once.
- The tests are Rust now: SSH and Telnet against test servers (host key prompt, stored and asked passwords, jump host
  without leftover connections), local shells, the importers on the same fixtures, vault files written by 0.10, and
  the updater against a fake GitHub (tampered file, forged signature, clean-up after the Electron version). The
  end-to-end test drives the real app on a virtual display.

## 0.10.0 - 2026-11-17

**Safer updates and fewer endpoint-protection alarms**
- Updates are verified before they are installed: every release carries `SHA256SUMS.txt` signed with an Ed25519
  key whose public half is built into Vytty. A file that does not match, or a signature that does not verify, is
  refused - including a corrupted download or a tampering proxy.
- No helper programs any more: the zip build is unpacked inside Vytty (it used to run `tar.exe`), and dragging large
  files out of the SFTP panel no longer starts a hidden PowerShell to look at Explorer windows. Both are patterns that
  endpoint protection (CrowdStrike, Defender for Endpoint) flags in unsigned software.
- The portable `.exe` is no longer replaced while in use: the new version is saved next to the old one and started;
  the old file is deleted only after the new version has started successfully.
- New update setting *Only tell me*: Vytty never downloads anything and only points to the release page - the
  natural choice on managed work PCs. Copies installed with winget are told to use `winget upgrade`.
- The portable launcher uses no NSIS plugins (the System plugin was unpacked to `%TEMP%` on every start).
- Electron fuses: the packaged app can no longer be started as a Node.js interpreter (`ELECTRON_RUN_AS_NODE`,
  `NODE_OPTIONS`, `--inspect`), and the `app.asar` integrity is checked on Windows.
- Electron 44.11.3 (security fixes), electron-builder 26.18.1.
- Releases come with build provenance attestations (`gh attestation verify`) and the build pipeline is ready for
  code signing (SignPath, a certificate file or Azure Artifact Signing) - see `docs/PODPISYWANIE.md`.

**Integrations**
- Import sessions from **PuTTY / KiTTY** (`.reg` export), **SecureCRT** (XML export or the session folder),
  **mRemoteNG** (`confCons.xml`, including passwords), **OpenSSH** `~/.ssh/config` (ProxyJump, forwards) and **CSV**
  (Excel, CMDB/IPAM exports). Importing the same file again does not duplicate sessions.
- MobaXterm import: SSH gateways become jump host sessions; `_ProfileDir_` key paths are resolved.
- Export to an OpenSSH config, CSV and an Ansible inventory (groups from folders, `ansible_network_os` from the
  highlighting profile).
- **NetBox** sync: devices (and optionally VMs) become sessions in folders by site / role / tenant; syncing again
  updates them; the API token is kept in the vault.
- **ssh:// and telnet:// links** (opt-in, Windows): links in NetBox, Zabbix, LibreNMS or a wiki open a tab in Vytty.
- **Open with** external tools from a session or tab menu: WinSCP, FileZilla, PuTTY, Windows Terminal, Remote
  Desktop, VNC, a web UI, or any program; plus ping and traceroute in a tab.

**Interface**
- New interface styles: **Minimal** (default - flat, square, hairline borders), **Compact** (denser) and
  **Rounded** (the previous look).
- Six calm themes: Graphite (new default), Paper, Mono Dark, Mono Light, Classic and Amber.
- A plain start page and a flat icon.

**Fixes**
- An SSH connection through a jump host left the jump connection open when the target could not be reached.
- Closing a tab while it was still connecting left the SSH connection running in the background.
- Telnet waited for the operating system's TCP timeout on unreachable hosts; it now uses the connect timeout.
- Closing a connected tab twice quickly could close another tab instead.
- "Save as session" saved the session even when the dialog was cancelled.
- Importing a Vytty file could re-point jump hosts of existing sessions.
- A session with an unknown protocol in `sessions.json` broke the session tree.
- After dragging a file out of the SFTP panel, "Choose a folder" downloaded from the active tab instead of the tab
  the file came from.
- Settings, sessions and the vault are written with retries when an antivirus briefly locks the file, and flushed
  to disk.
- Temporary copies made for SFTP drag-out are removed when their connection closes.
- A dark strip below the last terminal row (xterm 6).

**Tests**
- 47 unit and integration tests (`npm test`), including SSH, jump host and Telnet sessions against real test
  servers, and an end-to-end run of the app (`npm run test:e2e`).

## 0.9.1 and earlier

See the [git history](https://github.com/mtgmz14/vytty/commits/main) and the
[releases](https://github.com/mtgmz14/vytty/releases).
