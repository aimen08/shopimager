<p align="center">
  <img src="docs/assets/logo.svg" width="72" height="72" alt="ShopImager logo">
</p>

<h1 align="center">ShopImager</h1>

<p align="center">
  <b>Install Windows on customer PCs from one store PC, over the shop network.</b><br>
  Plug in a cable, press F12, and the PC shows up on your screen.
</p>

<p align="center">
  <a href="https://github.com/aimen08/shopimager/actions/workflows/ci.yml"><img src="https://github.com/aimen08/shopimager/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/platform-Windows-0078D6" alt="Windows">
  <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-dea584" alt="Rust + GPUI">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-22C55E" alt="MIT license"></a>
</p>

<p align="center">
  <a href="https://aimen08.github.io/shopimager/"><b>Website</b></a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#status">Status</a>
</p>

![ShopImager dashboard](docs/screenshots/dashboard.png)

ShopImager is built for computer repair shops. Instead of walking a USB stick from PC to PC and clicking through
Windows Setup, you run one app on the store PC. Every customer PC you plug into the shop network and boot from the
network appears as a card. Click **Install**, pick the disk, Home or Pro and the apps, and the PC erases the disk,
installs Windows and your apps, and restarts ready to use, with no setup screens.

- **No router changes.** Your router keeps handing out addresses. ShopImager only answers PCs that ask to network-boot (proxy DHCP).
- **Secure Boot stays on.** Client PCs boot Microsoft's signed boot manager and WinPE, served over TFTP from the store PC.
- **Every PC reports in.** Model, serial, CPU, RAM, UEFI/Secure Boot, every disk, and the Windows key stored in the BIOS.
- **Find the right PC.** Each PC shows a big "PC 3" on its screen; **Identify** makes it blink and beep.
- **Install from the dashboard.** Pick the disk (USB sticks can't be picked) and the edition, confirm the erase, and watch each step's progress on the PC's card.
- **Pick the apps.** Chrome, 7-Zip, qBittorrent, VLC, Firefox, Notepad++, Zoom, LibreOffice and more: downloaded once to the store PC with winget, installed silently before anyone signs in.
- **A fresh Windows image.** One script turns Microsoft's ISO into a Home + Pro image with the latest cumulative update merged in.
- **Native and fast.** Rust everywhere. The window is [GPUI](https://www.gpui.rs) (the UI framework behind the Zed editor); the client agent is a 500 KB executable.

## How it works

![How ShopImager works](docs/assets/how-it-works.svg)

```mermaid
sequenceDiagram
    autonumber
    participant PC as Customer PC
    participant R as Shop router
    participant S as Store PC (ShopImager)
    PC->>R: DHCP: I need an address (PXEClient)
    R-->>PC: Address 192.168.1.57
    S-->>PC: Proxy DHCP: boot bootmgfw.efi from 192.168.1.2
    PC->>S: TFTP: bootmgfw.efi, BCD, boot.sdi, boot.wim
    Note over PC: WinPE starts in RAM, the agent runs
    PC->>S: Broadcast: where is the store PC?
    S-->>PC: Here, TCP 47801
    PC->>S: Hello: Dell Latitude 5420, 16 GB, NVMe 512 GB...
    S-->>PC: You are "PC 3"
    S->>PC: Install: disk 0, Windows 11 Pro, Chrome + 7-Zip
    Note over PC: wipe and partition disk 0
    PC->>S: TCP 47802: install.wim, app installers
    Note over PC: apply Windows, bcdboot, unattend.xml, app script
    PC-->>S: Progress: step 4 of 7, 47%
    Note over PC: restarts into Windows, apps install, signs in as "User"
```

1. The customer PC is plugged into the shop network with a cable. You press its boot menu key and pick the network option.
2. The router gives it an address as usual. ShopImager's proxy DHCP adds one thing: "boot `bootmgfw.efi` from the store PC".
3. The PC downloads Microsoft's boot manager and WinPE over TFTP (windowed transfers, block-number rollover, files cached in memory so several PCs can boot at once).
4. WinPE starts the ShopImager agent, which finds the store PC with a broadcast, sends its hardware details and shows its label on screen.
5. The dashboard shows the PC as a card and sends it commands.
6. **Install** erases the chosen disk (GPT: EFI, MSR, Windows), copies the Windows image and app installers from the store PC (resuming if the network drops), applies the edition with DISM, makes the disk bootable with bcdboot, and writes an answer file that names the PC, sets the time zone, creates a local "User" account and skips the setup screens. The apps install silently right after setup, before anyone signs in.

## Installing Windows on a PC

1. **Apps page:** tick the apps you want and click **Download**. The installers are kept on the store PC.
2. **Boot the PC from the network:** plug in a cable, press the boot menu key, pick the network option. It shows up as a card.
3. Click **Install** on the card. Pick the disk to erase (USB sticks are never offered), **Home** or **Pro** (the card shows whether the BIOS has a Windows key; pick the matching edition and Windows activates by itself), and the apps.
4. Tick **I understand, erase this disk** and click **Erase and install**. The card and the PC's screen show each step.
5. The PC restarts into Windows, installs the apps and signs in as **User** (no password). Rename the account or add a password for the customer if needed.

Safety: the agent only installs inside WinPE, re-checks the disk's size right before erasing it (so a renumbered disk is never erased by mistake), and refuses removable and USB disks.

## Screenshots

| Install Windows | Apps |
|---|---|
| ![Install dialog](docs/screenshots/install.png) | ![Apps page](docs/screenshots/apps.png) |

| Activity | Images | Settings |
|---|---|---|
| ![Activity](docs/screenshots/activity.png) | ![Images](docs/screenshots/images.png) | ![Settings](docs/screenshots/settings.png) |

Screenshots use `--demo` data. Start the app with `shopimager.exe --demo` to look around without a network.

## Status

ShopImager is early. What works today and what's next:

| | |
|---|---|
| ✅ Network boot server: proxy DHCP, TFTP (blksize, tsize, windowsize, rollover) | tested with automated tests |
| ✅ WinPE build script with the agent inside | builds a 336 MB boot image |
| ✅ Agent: hardware report, big on-screen label, Identify / Restart / Shut down | tested on Windows |
| ✅ Dashboard: PC cards, boot progress, activity, images, settings | |
| ✅ Windows image build script: editions, latest cumulative update, manifest | built and used: 26H2 Home + Pro with KB5132061 |
| ✅ Apps: catalog, winget downloads, silent install after setup | downloads tested with winget |
| ✅ Install Windows: erase disk, copy and apply image, bcdboot, answer file, apps | tested end to end in dry-run mode |
| 🔜 Driver library per PC model, account name and password per customer | next |

Network boot and installing are new and haven't been tried on many PCs yet. Try them on a PC whose disk you don't need
first. If something fails, please [open an issue](https://github.com/aimen08/shopimager/issues) with the PC model,
`data\logs\server.log` and, from the installed PC, `C:\ShopImager\install.log` and `apps.log`.

## Quick start

You need a Windows 10/11 PC for the store, connected to the shop network **with a cable**.

1. Download **ShopImager.exe** from the [latest release](https://github.com/aimen08/shopimager/releases/latest) and put it in a folder of its own, like `D:\ShopImager\`. It keeps everything in a `data` folder next to itself.
2. Run it. It opens on **Setup**; each step asks for administrator rights:
   1. **Microsoft deployment tools:** installs the Windows ADK Deployment Tools and WinPE add-on with winget, and opens the firewall.
   2. **Network-boot image:** builds WinPE with the ShopImager agent inside (a few minutes).
   3. **Windows image:** click **Download from Microsoft**, get *Windows 11 (multi-edition ISO for x64 devices)*, then **Choose ISO...** and **Build image** (one to two hours with the latest update merged in).
3. **Apps:** tick the apps you want and click **Download**.
4. Boot a customer PC from the network and click **Install** on its card (see below).

ShopImager.exe isn't code-signed yet, so Windows SmartScreen may warn about it: click **More info**, then **Run anyway**.
If Windows asks whether ShopImager may use the network, allow it (step 1 also adds the firewall rules).

![Setup page](docs/screenshots/setup.png)

### Build from source

With [Rust](https://rustup.rs) and the Visual Studio C++ build tools:

```powershell
git clone https://github.com/aimen08/shopimager
cd shopimager
.\scripts\build-release.ps1        # dist\ShopImager.exe: the same single file as the release
```

The scripts in `scripts\` also work on their own (they're what the Setup page runs):

```powershell
.\scripts\setup-store-pc.ps1                                  # as administrator
.\scripts\build-winpe.ps1                                     # asks for administrator rights
.\scripts\build-windows-image.ps1 -Iso D:\Downloads\Win11_x64.iso
```

## Scripts

| Script | What it does |
|---|---|
| `scripts\setup-store-pc.ps1` | Installs the Windows ADK Deployment Tools and WinPE add-on with winget, opens UDP 67, 69, 4011, 47800 and TCP 47801. |
| `scripts\build-winpe.ps1` | Builds the agent, adds it to WinPE (plus any drivers in `drivers\winpe\`), writes `data\tftp\` and the BCD. |
| `scripts\build-windows-image.ps1` | Exports the editions you choose from a Windows 11 ISO, merges the newest cumulative update from the Microsoft Update Catalog, writes `install.wim` and `data\windows-image.json`. Rebuild monthly. |
| `crates\server\apps.json` | The app catalog: winget id, category, logo. Add an app here to offer it. |
| `scripts\build-release.ps1` | Builds the portable `dist\ShopImager.exe` (window, server, agent and scripts in one file). |
| `scripts\run-with-prompt.ps1` | Opens a window that waits for Enter before running a script, so the administrator prompt appears in front. |

## Troubleshooting

- **The PC doesn't show up at all.** Same network as the store PC? Is "UEFI: Network / IPv4" in its boot menu? Network boot ("PXE", "Network stack") may need enabling in the BIOS.
- **"legacy BIOS mode, not supported".** Switch the PC to UEFI boot in the BIOS.
- **It boots WinPE but never reports in.** WinPE has no driver for that network card. Put the driver (a folder with an `.inf`) in `drivers\winpe\` and rerun `build-winpe.ps1`.
- **No disks listed.** Common on Intel laptops with VMD/RST. Add Intel's RST/VMD driver to `drivers\winpe\` and rebuild.
- **Laptop without Ethernet.** Use a USB Ethernet adapter that supports network boot. Some laptops only accept their own brand's adapter.
- **Apps didn't install.** See `C:\ShopImager\apps.log` on the installed PC: one line per app with its exit code.
- **Logs.** `data\logs\server.log` has every boot request, file transfer and connection. `shopimager-server.exe` runs the same services without the window and prints everything; type `apps`, `download` or `install N DISK [EDITION]` in it.
- **Dry run.** Set `SHOPIMAGER_DRY_RUN=1` and run `shopimager-agent.exe` on any PC: an install then copies everything into a temp folder and writes the answer file and app script there, without touching any disk.

## Project layout

```
crates/protocol    messages between the store PC and agents (JSON lines)
crates/server      proxy DHCP, TFTP, discovery, control + headless shopimager-server.exe
crates/agent       shopimager-agent.exe: runs inside WinPE on customer PCs
crates/dashboard   ShopImager.exe: the GPUI window, the Setup page, and the bundled agent and scripts
scripts/           store PC setup, WinPE and Windows image builds
docs/              website (GitHub Pages), screenshots, diagram
docs/design/       the AI-generated mockups the UI was built from
```

Binaries link the C runtime statically (`.cargo/config.toml`): WinPE has no Visual C++ runtime, and the store PC needs no installer.

## Design

Every screen started as a mockup generated with Codex image generation, then was rebuilt in GPUI and checked
against its mockup with pixel overlays. Mockup on the left, the real app on the right.

**Dashboard**

![Dashboard: Codex mockup next to the app](docs/design/dashboard-vs-app.jpg)

**Install Windows**

![Install window: Codex mockup next to the app](docs/design/install-vs-app.jpg)

**Apps**

![Apps page: Codex mockup next to the app](docs/design/apps-vs-app.jpg)

The original mockups are in [docs/design](docs/design).

## Building and testing

```powershell
cargo test -p protocol -p server -p agent   # protocol, DHCP and TFTP tests (including a full windowed download)
cargo build --release                       # target\release\shopimager.exe, shopimager-agent.exe, shopimager-server.exe
```

## License

MIT, see [LICENSE](LICENSE). Bundled: the [Inter](https://rsms.me/inter/) font (SIL Open Font License),
[Lucide](https://lucide.dev) icons (ISC), and app logos from [dashboard-icons](https://github.com/homarr-labs/dashboard-icons)
(Apache-2.0) and [Simple Icons](https://simpleicons.org) (CC0). App names and logos are trademarks of their owners. Windows, WinPE and the Windows ADK are Microsoft products and are not
included; the scripts download them from Microsoft. Each PC you install Windows on needs its own valid license.