# Mini Monitor

A tiny, always-on-top system monitor for Windows. Park it in a corner of the screen and see at a glance what is slowing the machine down.

![Mini Monitor showing CPU, RAM, disk and network graphs and the five heaviest processes](docs/screenshot.png)

- **CPU, RAM, disk and network** with the last minute as a graph. Graphs turn yellow from 70% and red from 90%.
- **The five heaviest processes**, by CPU, RAM or I/O. Processes with the same name are added up, so 43 Chrome processes take one line.
- **Small and light**: one executable of about 190 KB, around 10 MB of memory and 0.1% CPU. No installer, no runtime, no administrator rights.

## Install

You need 64-bit Windows 10 or 11 and [Rust](https://rustup.rs) with the MSVC toolchain.

```powershell
cargo install --git https://github.com/sieusaya149/mini-monitor
mini-monitor
```

Or build it from a clone; the program is then `target\release\mini-monitor.exe`:

```powershell
git clone https://github.com/sieusaya149/mini-monitor
cd mini-monitor
cargo build --release
```

## Use

| To | Do this |
| --- | --- |
| Move the window | Drag it anywhere except on the column names |
| Sort the processes | Click **CPU**, **RAM** or **I/O** |
| Open the menu | Right-click the window |
| Find a lost window | Start the program again: it moves to the bottom right corner |

The menu has these settings:

- **Group processes by name**: one line per program, or one per process.
- **Always on top**: keep it above other windows. Full-screen games can still cover it.
- **Start with Windows**: open it when you sign in. Off by default. If you move the executable later, turn this on again.

Position and settings are kept in `%APPDATA%\mini-monitor\settings.txt`. *Start with Windows* is a value named `mini-monitor` under `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`.

To uninstall, turn off *Start with Windows*, choose *Exit*, then delete the executable and the `%APPDATA%\mini-monitor` folder.

## What the numbers mean

| Value | Meaning |
| --- | --- |
| CPU | Share of all cores together. One busy thread on a 16-thread machine is about 6%. |
| RAM of a process | Private working set: memory in use that is not shared with other processes. |
| Disk | Bytes per second, and the share of time the disk was busy, over all physical disks. |
| Net | Physical adapters only, so VPN traffic is not counted twice. The graph is relative to the peak of the last minute. |
| I/O | Everything a process reads and writes: files, but also devices and pipes. It can be higher than the disk value. |

## How it works

The program talks to the Windows API directly through [`windows-sys`](https://crates.io/crates/windows-sys) and draws with GDI. Once a second it asks for all processes in a single `NtQuerySystemInformation` call instead of opening each one, which is cheap and includes protected processes. That call is not fully documented by Microsoft, so a future version of Windows could change it.

| File | Role |
| --- | --- |
| `src/sample.rs` | Reads the counters and ranks the processes |
| `src/view.rs` | Draws the window |
| `src/window.rs` | Placement, dragging, menu and timer |
| `src/settings.rs` | Loads and saves the settings |
| `src/autostart.rs` | *Start with Windows* |

## Develop

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## License

[MIT](LICENSE)
