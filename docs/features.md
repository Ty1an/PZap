# PZap feature checklist

The first eight rows correspond to the base tools on [Raycast for Windows](https://www.raycast.com/windows). The remaining rows cover other Windows tools and PZap features. AI and extensions are outside this build.

| Tool | Try in PZap | Scope |
| --- | --- | --- |
| App launcher | Type an app name. Pin with Ctrl+D | Windows Applications folder, fuzzy matching, local learning |
| File search | Ctrl+F, then type part of a name | Six local folders, up to 75,000 entries, image and text previews, open, reveal and copy path. F3 continues in Windows Search |
| Clipboard history | `clipboard` | On-demand Windows history, text filtering, paste or copy. Windows manages retention and pinning. Images have numbered labels |
| Snippets | `!stamp` or `snippets` | Insert from PZap with date and time placeholders. No background typing monitor |
| Quicklinks | `quicklinks` | HTTP, HTTPS and Windows Settings links with optional search arguments |
| Calculator | `what is 15% of 80?`, `10 km to mi`, `€120 x 4 - 28` | Live offline calculations and unit conversions. No live exchange rates |
| Emoji and symbols | `:rocket`, `symbol infinity` | Search names and shortcodes, pin with Ctrl+D, add keywords with aliases. Compound emoji may show only the first glyph |
| Hotkeys and aliases | `edit quicklinks` | Local shortcuts file for aliases and global key combinations. See the [syntax](../README.md#quicklinks-snippets-and-command-shortcuts) |
| Window management | `left half`, `right half`, `center window`, `maximize window`, `restore window` | Acts on the previously active window. Fixed layouts |
| Focus | `focus 25` | Local timer with a Windows tray notification. No site or app blocking |
| Notes | `note Buy coffee`, `open notes` | One plain-text scratchpad edited in Notepad |
| Calendar | `calendar` | Browse months and copy dates. No event integration |
| System commands | `screenshot`, `Bluetooth`, `display settings` | Opens the corresponding Windows tools |
| Volume | `sound mixer` | In-app output and session volume, mute, keyboard and pointer controls |
| Zap | `kill` | Live CPU and memory, fuzzy process search, termination by verified process identity |
