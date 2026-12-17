# PZap

A small Windows app for finding and ending a running process from the keyboard. Built in Rust with native Windows controls.

<p align="center">
  <img src="docs/pzap.png" width="612" alt="PZap showing seven fictional processes with PID, CPU and memory usage. RippleDeck.exe is selected.">
</p>

Press **Ctrl+Alt+K** by default to open the picker on the monitor under your pointer. Type part of a process name or a PID, check the highlighted row, and press **Enter**.

> **Warning**
> Enter immediately force-ends the selected process. Unsaved work can be lost.

## Controls

| Key | Action |
| --- | --- |
| Ctrl+Alt+K (customizable) | Show or hide the picker |
| ↑ / ↓ | Select a process |
| Page Up / Page Down | Move a page at a time |
| Enter | End the selected process |
| Esc | Hide the picker |

A name search selects the best fuzzy match. For example, `ntpd` matches `notepad.exe`. A numeric search selects a process only when the PID matches exactly. You can still use the arrow keys to choose a partial match.

On open, nothing is selected. The list starts in memory order and switches to CPU usage after the first sample, about 250 ms later. Working set breaks ties. Scrolling or selecting freezes the order while the numbers continue updating once per second. Clear the search or reopen the picker to resume live sorting.

The app checks the process creation time before ending it, refuses critical Windows processes, and runs without requesting administrator privileges. Some processes may deny access.

## Change the shortcut

Right-click the PZap tray icon and choose **Change shortcut…**. Press the new combination and select **Save**. Use Ctrl, Alt or Shift with a key, or use a function key other than F12. Choose **Use default** and then **Save** to restore Ctrl+Alt+K.

PZap saves your choice in `HKEY_CURRENT_USER\Software\PZap`. If a shortcut is unavailable, the current one stays active.

## Build and run

Use Windows 10 or 11 with stable Rust, the MSVC C++ build tools, and the Windows SDK.

```powershell
cargo build --release --locked
.\target\release\pzap.exe
```

The executable runs on its own. Pass `--tray` to start hidden. Right-click the tray icon to quit. Process sampling pauses while the picker is hidden.

## Tests

Run `cargo test --locked`. The tests cover shortcut validation, PID selection, fuzzy search, CPU ordering, and termination of a temporary `ping.exe` process that targets localhost.

## License

[Apache License 2.0](LICENSE)
