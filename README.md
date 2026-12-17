<div align="center">

<img src="apps/rustcord/assets/rustcord.svg" width="128" alt="Discord+ logo">

# Discord+

**A lightweight Discord client for Windows, written in Rust, that you can make look the way you want.**

[Download](https://github.com/PoatanP/DiscordPlus/releases/latest)

</div>

Discord+ is a personal fork of [RustCord](https://github.com/VRonGitHub/RustCord) by VRonGitHub, who made
the client it is built on.

> [!WARNING]
> Discord+ is unofficial and not made, endorsed by or affiliated with Discord. Third-party clients are
> against Discord's Terms of Service and can get your account flagged or banned. Use it at your own risk.

## What it adds to RustCord

- **Customize page:** accent color, picture, GIF or video wallpapers, any font, corner rounding and saved looks
- **FakeNitro on by default:** emoji and stickers from any of your servers, sent as picture links
- **Hold Shift over a message** for quick actions. The red trash deletes immediately, without asking
- **Voice Isolation and Sound Boost** for each person in a call
- **No Nitro, shop, quest or server boost pages**

Deleted and edited messages stay visible, as in RustCord, until you close the app.

## Install

Windows 10 (1903 or newer) or Windows 11. No administrator rights needed.

1. Download `DiscordPlusSetup-<version>.exe` from the [latest release](https://github.com/PoatanP/DiscordPlus/releases/latest) and run it.
2. If Windows says "Windows protected your PC", that is because the file isn't signed. Choose **More info**, then **Run anyway**.
3. Start **Discord+** from the Start menu.

`DiscordPlus.exe` is the same app as a single file, without installing.

Updates aren't automatic yet: download new versions from the releases page. To remove Discord+, use
**Settings → Apps → Installed apps**.

## Your data

- You log in on Discord's own login page. Your login is kept in Windows Credential Manager and only sent to discord.com.
- There is no telemetry. Discord+ connects to Discord, to the sites whose images, previews and media appear in
  messages, to jsDelivr for emoji pictures, to Spotify if you use its controller, and to GitHub to look for new versions.
- Settings are in `%APPDATA%\Discord+` and the cache is in `%LOCALAPPDATA%\Discord+`. Coming from 1.0.0, the first
  start copies your settings and login over from the old `RustCord` folders, which stay as a backup.

## Build it yourself

In PowerShell, install the tools once, then open a new terminal:

```powershell
winget install -e --id Rustlang.Rustup
winget install -e --id Git.Git
winget install -e --id Kitware.CMake
winget install -e --id LLVM.LLVM
winget install -e --id NASM.NASM
winget install -e --id Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
[Environment]::SetEnvironmentVariable("Path", [Environment]::GetEnvironmentVariable("Path", "User") + ";$env:LOCALAPPDATA\bin\NASM", "User")
```

Then get the code and run it:

```powershell
git clone https://github.com/PoatanP/DiscordPlus.git
cd DiscordPlus
cargo run --release -- --demo   # simulated servers, no account needed
cargo run --release             # log in with your Discord account
.\build-installer.cmd           # writes dist\DiscordPlusSetup-<version>.exe
```

Cargo's build is `target\release\DiscordPlus.exe`. Inside the code, folders and modules keep RustCord's names.

## License

[PolyForm Noncommercial License 1.0.0](LICENSE): you may use, change and share Discord+ for free, but not sell it or
use it to make money. Every copy must keep this line:

`Required Notice: Copyright (c) 2026 VRonGitHub (https://github.com/VRonGitHub/RustCord)`

The voice crate (`crates/voice`) is under MIT OR Apache-2.0 (see its [NOTICE](crates/voice/NOTICE.md)), and other
code and assets keep their own licenses (see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)). Discord's name, logo,
artwork and fonts belong to Discord Inc. and its licensors.
