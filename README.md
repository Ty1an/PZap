# PZap

A keyboard launcher for Windows built in Rust. Find an app, do a calculation, adjust sound or stop a process from one search bar.

**[Download PZap.exe for Windows x64](https://github.com/Ty1an/PZap/releases/latest/download/PZap.exe)** · [All releases](https://github.com/Ty1an/PZap/releases)

Run the downloaded file and press **Ctrl+Alt+K** to toggle PZap. It opens over the active borderless fullscreen app. On the desktop it opens on the monitor under your pointer.

Use **↑ / ↓** to select a result, **Enter** to act and **Esc** to go back or close. Press **Ctrl+K** or type `>` to browse commands.

<p align="center">
  <img src="docs/home.png" width="680" alt="PZap with Search files selected, quick access to processes, calendar and volume, and three recent apps">
</p>

The screenshots use fictional apps and sample data.

## Try a search

| Type | What happens |
| --- | --- |
| `ntpd` | Find Notepad using fuzzy search |
| `2x2`, `2/5`, `2+9`, `10 km to mi` | See a live result. Press Enter to copy it |
| `date` or `time` | Copy the local date or time |
| `calendar` | Browse a month with arrow keys. Page Up and Page Down change months, Home selects today and Enter copies the selected date |
| `volume`, `sound mixer` or `app audio` | Adjust output and application volumes in PZap |
| `audio output` | Open Windows sound settings to choose an output |
| `zap` or `kill` | Open the process picker |
| `file explorer` or `explorer` | Launch Windows File Explorer |
| `files report` | Find files and folders in PZap and preview the selection |
| `clipboard` | Filter Windows clipboard history and paste an item |
| `emoji heart`, `:rocket`, `symbol infinity` | Search emoji and symbols. Ctrl+D pins the selection |
| `screenshot` | Start Windows screen capture |
| `note Buy coffee` or `open notes` | Append a line to the scratchpad or open it in Notepad |
| `focus 15` or `stop focus timer` | Start a timer in minutes or cancel it |
| `left half`, `right half`, `center window`, `maximize window`, `restore window` | Arrange the previously active window |
| `refresh apps` | Rescan the Windows Applications folder immediately |

PZap searches locally. A name prefix like `cla` for Claude ranks above a loose match like Calendar. Related command words are matched with built-in synonyms. See the [feature checklist](docs/features.md) for more examples.

## New and removed apps

PZap refreshes its app list in the background when Windows reports changes to the Start menus or the Applications folder. You can keep typing while it scans. If the selected app disappears, PZap clears the selection so pressing **Enter** won't open another app.

If Windows misses a notification, opening PZap triggers a rescan when the last successful scan is at least a minute old. You can also run **Refresh apps** at any time. Programs that Windows doesn't list in the Applications folder won't appear in app search.

## Files

Press **Ctrl+F** to search for the current text or type `files` and press Enter. Arrow through recent matches to preview local images and short text excerpts. **Tab** cycles the type filter. **Enter** opens a file or browses a folder. With an empty search, **Backspace** goes up a level.

**Ctrl+K** shows file actions. Use **Ctrl+Enter** to reveal the selection in Explorer, **Ctrl+Shift+C** to copy its path, **F5** to refresh or **F3** to send the query to Windows Search.

PZap scans up to 75,000 entries under the local Desktop, Downloads, Documents, Pictures, Music and Videos folders on demand. It shows up to 250 matches and releases the index when you leave Files. Hidden and system files, linked subfolders and common build directories are skipped during recursive search. Previews depend on Windows thumbnail support and local availability.

## Clipboard and emoji

Press Enter on **Clipboard history** or type `clipboard ` followed by a filter. Windows manages the history. PZap loads it on demand, searches the first 512 UTF-16 units of each text item and discards the list when you leave. If history is empty or unavailable, PZap offers the Windows panel.

For clipboard entries, emoji and snippets, **Enter** puts the item on the clipboard and attempts to paste into the previously active window. **Ctrl+Enter** copies only. Use **Win+V** to manage saved clipboard items.

## Learned rankings

**Ctrl+D** pins or unpins an app on the home screen. Pins are stored in `%LOCALAPPDATA%\PZap\pins.txt`.

Choose the same app twice for a search like `ch` and PZap starts prioritizing that app for that search. The most frequent choice wins. Exact names, live answers and the `zap` and `kill` commands keep priority.

PZap stores up to 128 recent successful app choices as plain text in `%LOCALAPPDATA%\PZap\app-choices.tsv`. Each entry pairs the search you used with the app name. Search for **Reset learned app rankings** to clear the history.

## Volume

<p align="center">
  <img src="docs/volume.png" width="680" alt="PZap volume mixer showing speakers at 68%, RippleDeck selected at 74%, and Leafwire muted">
</p>

The mixer lists each active output followed by its audio sessions. Drag a slider or select a row and press **← / →** to adjust it by two percentage points. Click the speaker or press **Space** to toggle mute. Use **Page Up / Page Down** for more rows and **F5** to discover new devices and sessions. An app with multiple sessions may appear more than once.

## Zap processes

<p align="center">
  <img src="docs/pzap.png" width="680" alt="Process picker showing fictional names, PIDs, CPU and memory usage">
</p>

> **Warning**
> Enter immediately force-ends the selected process. Unsaved work can be lost.

The picker opens with no selection. It sorts by memory until the first CPU sample arrives after about 250 ms. CPU then determines the order, with memory breaking ties. Navigating freezes the order while readings continue updating once per second.

Type a name or PID and check the highlighted row. A name search selects the best fuzzy match. A numeric search selects only an exact PID. PZap checks creation time and refuses critical Windows processes. Some processes may deny access.

## Quicklinks, snippets and command shortcuts

Search for **Edit quicklinks and snippets** to open `shortcuts.txt`. Save one entry per line and reopen PZap.

```text
link docs = https://example.org
link lookup = https://example.org/search?q={query}
link display = ms-settings:display
snippet stamp = Reviewed on {date} at {time}
alias vol = volume
alias yay = emoji tada
hotkey Ctrl+Alt+F = Search files
```

Type `lookup project plan` to open a web search with that argument. Use `!stamp` to insert a snippet from PZap. The `snippets` and `quicklinks` commands list saved entries. Aliases expand once when the full keyword matches.

For command hotkeys, combine Ctrl or Alt with a letter, digit or Space. Shift is optional. Exact application names and supported commands open directly. Other queries open for review.

Notes and shortcuts are plain text files in `%LOCALAPPDATA%\PZap`. Keep sensitive information out of these files.

## Change the shortcut

Search for `shortcut` or right-click the tray icon and choose **Change shortcut…**. Select **Ctrl+Space** or press a new combination, then select **Save**. Use Ctrl, Alt or Shift with a key, or use a function key other than F12. Choose **Use default** and then **Save** to restore Ctrl+Alt+K.

PZap saves your choice in `HKEY_CURRENT_USER\Software\PZap`. If a shortcut is unavailable, the current one stays active.

## Start with Windows

Right-click the PZap tray icon and check **Start with Windows** to launch PZap in the tray when you sign in. Uncheck it to stop automatic launches. This setting is off by default and applies only to your Windows account.

Windows starts the copy of PZap you enabled. If you move the executable, open it from the new location and enable **Start with Windows** again.

## Build and run

Use Windows 10 or 11 with stable Rust, the MSVC C++ build tools, and the Windows SDK.

```powershell
cargo build --release --locked
.\target\release\pzap.exe
```

The executable runs on its own. Pass `--tray` to start hidden. Right-click the tray icon to quit. Process and audio polling run only while their panels are open.

## Tests

Run `cargo test --locked`. The tests cover arithmetic, command matching, slider bounds, calendar navigation, startup, shortcut validation, PID selection, CPU ordering, and termination of a temporary `ping.exe` process that targets localhost.

## License

[Apache License 2.0](LICENSE). The bundled [Inter](https://rsms.me/inter/) fonts use the [SIL Open Font License](assets/inter/LICENSE.txt).
