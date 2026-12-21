# Building PZap

Use Windows 10 or 11 with stable Rust, the MSVC C++ build tools, and the Windows SDK.

```powershell
cargo build --release --locked
.\target\release\pzap.exe
```

The executable runs on its own. Pass `--tray` to start hidden. Right-click the tray icon to quit. Process and audio polling run only while their panels are open.

## Tests

Run `cargo test --locked`. The tests cover arithmetic, command matching, slider bounds, calendar navigation, startup, shortcut validation, PID selection, CPU ordering, and termination of a temporary `ping.exe` process that targets localhost.

## Public releases

From the project folder, run `.\release.ps1` in PowerShell. It builds the portable EXE, checks for embedded Windows profile and project paths, and prints the SHA-256 checksum. Review any images for personal information before sharing them.
