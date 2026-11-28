<div align="center">

<img src="assets/ez-droid-share.svg" width="112" alt="ez-droid-share icon">

# ez-droid-share

**Quick Share for Linux.** Send and receive files between your PC and your Android phone —
no cables, no cloud, nothing to install on the phone.

[![License: MIT](https://img.shields.io/badge/license-MIT-10b981.svg)](LICENSE)
![Rust](https://img.shields.io/badge/made%20with-Rust-dea584.svg)
![Linux](https://img.shields.io/badge/platform-Linux-0ea5e9.svg)
![Languages](https://img.shields.io/badge/languages-9-8b5cf6.svg)
![Status](https://img.shields.io/badge/status-beta-f59e0b.svg)

<img src="docs/screenshots/send.png" width="31%" alt="Send tab">&nbsp;
<img src="docs/screenshots/request.png" width="31%" alt="Incoming request with PIN">&nbsp;
<img src="docs/screenshots/settings.png" width="31%" alt="Settings tab">

</div>

---

## What is it?

Android ships **Quick Share** (formerly *Nearby Share*) to send photos, videos and
documents to nearby devices, but Google only makes the desktop app for Windows and
ChromeOS. **ez-droid-share** implements the same protocol from scratch in Rust, so
your Linux PC shows up in Android's *Share* sheet like any other device, and you can
send files from the PC to your phone.

Everything travels directly over your local network, **end-to-end encrypted**
(UKEY2 + AES-256-CBC + HMAC-SHA256, the same scheme Android uses). Nothing goes
through Google's servers or anyone else's.

## Features

- 📥 **Receive** files, links and text from any Android phone with Quick Share.
- 📤 **Send** files from the PC to the phone: drag them onto the window or use the file picker.
- 🔔 **Notifications** with *Accept* / *Decline* buttons, so you can answer without opening the window.
- 🔐 **4-digit PIN**, the same one the phone shows, so you know who you're talking to.
- 📡 **Wakes nearby phones up** with the same Bluetooth LE signal Android uses, so they show up without having to open "Receive" on them.
- 📶 **Works even if your router blocks multicast.** Many routers don't pass mDNS from the wired network to Wi-Fi, which makes the PC "disappear" from Quick Share. ez-droid-share also answers directly (unicast) to the phone that asks.
- 🌍 **Multilingual**: follows your system language, and you can pick another one in Settings (see [Languages](#languages)).
- 🧭 **System tray**: closing the window keeps it listening in the background.
- 🚀 **Starts at login** (on by default, can be turned off).
- ⚙️ **Configurable**: visible name, download folder (*Downloads* by default), fixed port, visibility and language.
- 🛡️ **Careful with what it receives**: sanitizes file names (no `../../`), never overwrites (`photo (1).jpg`) and deletes half-written files if a transfer is cancelled.
- 🐳 **Ignores virtual interfaces** (Docker, VPNs, VMs) when announcing itself, so the phone doesn't try unreachable IPs.

## Languages

The interface is available in **English, Español, Português, Français, Deutsch,
Italiano, Русский, 简体中文 and 日本語**. It uses your system language
automatically (`LANGUAGE` / `LANG`) and falls back to English; you can also choose
one in **Settings → 🌐 Language**. The picker always shows the globe icon, the word
"Language" and each language's English name (e.g. *日本語 (Japanese)*), so you can find
your way back even after switching to a language you can't read.

<p align="center"><img src="docs/screenshots/languages.png" alt="The app in Spanish, Japanese and Chinese"></p>

Translations live in [`crates/ez-droid-share/src/i18n.rs`](crates/ez-droid-share/src/i18n.rs).
Each language is a complete table, so a missing string is a compile error. Fixes and
new languages are welcome.

## Installation

### 1. Build dependencies

| Distro | Command |
|---|---|
| Arch / CachyOS / Manjaro | `sudo pacman -S --needed rust protobuf dbus pkgconf` |
| Debian / Ubuntu | `sudo apt install cargo protobuf-compiler libdbus-1-dev pkg-config` |
| Fedora | `sudo dnf install cargo protobuf-compiler dbus-devel pkgconf-pkg-config` |

At runtime it uses **BlueZ** (Bluetooth, optional) and **xdg-desktop-portal** (for the
file picker), which every modern desktop already has. For Chinese and Japanese, a CJK
font such as *Noto Sans CJK* is recommended.

### 2. Build and install

```bash
git clone https://github.com/Epictrolloleante/ez-droid-share.git
cd ez-droid-share
./install.sh
```

The installer **doesn't need sudo**. It:

1. builds in release mode and installs the binary to `~/.local/bin/ez-droid-share`;
2. adds the icon and launcher to your application menu;
3. enables **start at login**;
4. starts the app in the system tray.

To uninstall: `./install.sh --uninstall`.

### 3. Open the port in your firewall (only if you use one)

To **receive**, the phone has to connect to your PC. If `ufw` or `firewalld` is
active, open the port (**9310** by default) and mDNS:

```bash
# ufw
sudo ufw allow 9310/tcp && sudo ufw allow 5353/udp

# firewalld
sudo firewall-cmd --permanent --add-port=9310/tcp --add-service=mdns && sudo firewall-cmd --reload
```

Sending doesn't need anything opened.

## Usage

### Receiving from the phone

1. Keep ez-droid-share open or in the tray, with the **● Visible** badge on.
2. On the phone: **Share → Quick Share** and pick your PC (it shows up with your computer's name).
3. The PC shows a notification and a card with the **PIN**. Check it matches the phone's and press **Accept**.
4. Files land in your **Downloads** folder (or the one you choose in Settings). Links and text appear under *Activity* with buttons to copy or open them.

<p align="center"><img src="docs/screenshots/request.png" width="360" alt="Incoming request"></p>

### Sending to the phone

1. Open the **Send** tab.
2. **Drag files** onto the window or press **Choose files…**.
3. Your phone appears under *Nearby devices*. Press **Send ➜**.
4. Accept on the phone. Progress is shown in the **Activity** tab.

> If the phone doesn't show up, open Quick Share on it and tap **Receive**, or set its
> visibility to **Everyone**. In *Contacts only* mode Android announces itself without a
> name, and there's no way to know who it is without a Google account.

<p align="center"><img src="docs/screenshots/activity.png" width="360" alt="Activity tab"></p>

### Settings

| Setting | Default | What it does |
|---|---|---|
| Visible name | your computer's name | How others see you in Quick Share. |
| Visible to others | on | When off, nobody can send you files (you can still send). |
| Language | automatic | Interface language; *Automatic* follows the system. |
| Save to | your *Downloads* folder | Where received files go. |
| Share via | Wi-Fi | Transfer medium. *Bluetooth only* is shown as "coming soon" (see [limitations](#limitations)). |
| Port | 9310 | Fixed TCP port for receiving, so you can open it in your firewall. |
| Open at login | on | Starts hidden in the tray when you log in. |
| Minimize to the tray | on | Closing the window hides it in the tray instead of quitting. |

Settings are stored in `~/.config/ez-droid-share/config.toml`.

### From the terminal

```bash
ez-droid-share               # opens the window (or shows the one already running)
ez-droid-share --background  # starts hidden in the tray
RUST_LOG=ez_droid_share_core=debug ez-droid-share   # detailed protocol log
```

## Troubleshooting

<details>
<summary><b>The phone doesn't see my PC</b></summary>

- PC and phone must be on the **same network** (watch out for guest networks and the router's "client isolation").
- Is the PC on **cable** and the phone on **Wi-Fi**? Many routers don't pass multicast from cable to Wi-Fi. ez-droid-share also answers over unicast for exactly this; if you use another Quick Share app and "it used to work", this is probably why.
- Check the firewall (see above): the **TCP port** and **5353/udp** (mDNS) must be open.
- On the phone: **Bluetooth and Location on**. Android doesn't look for devices without them, even though the transfer goes over Wi-Fi.
- In the phone's Quick Share → *Data usage*: if it's set to **"No internet"** it doesn't search the Wi-Fi network. Change it to "Wi-Fi only".
- If another Quick Share app (Packet, RQuickShare) is open at the same time, the phone may see both; close it to avoid confusion.

</details>

<details>
<summary><b>My PC doesn't see the phone</b></summary>

- Open Quick Share on the phone and tap **Receive**: that makes it announce itself even if it doesn't pick up the Bluetooth signal.
- The BLE signal needs **Bluetooth on in the PC** (`bluetoothctl show` → `Powered: yes`). If it isn't, the app tells you at the bottom of the window.

</details>

<details>
<summary><b>I don't see the tray icon</b></summary>

The tray uses the *StatusNotifierItem* standard. KDE Plasma, XFCE, Cinnamon and
others support it out of the box. On GNOME, install the
[AppIndicator](https://extensions.gnome.org/extension/615/appindicator-support/) extension.

</details>

<details>
<summary><b>Why does the window use XWayland?</b></summary>

On Wayland an application can't hide its own window, and that's needed for
"minimize to the tray". If you prefer native Wayland (and don't use the tray),
start it with `EDS_FORCE_WAYLAND=1 ez-droid-share`.

</details>

## How it works

```
 Phone (sender)                                       PC (receiver)
 ──────────────                                       ─────────────
  BLE 0xFE2C  ··· "someone nearby is sharing" ···▶    (optional)
  mDNS        ◀── _FC9F5ED42C8A._tcp (name, type, port) ── multicast + unicast
  TCP connect ───────────────────────────────────────▶ :9310
  ConnectionRequest + UKEY2 (ECDH P-256)  ◀─────────▶  same PIN on both sides
  ══════════════ everything else is encrypted (AES-256-CBC + HMAC) ══════════════
  PairedKeyEncryption / Result            ◀─────────▶
  Introduction (file list) ──────────────────────────▶ notification → Accept
                                    ◀───────────────── Response: ACCEPT
  512 KiB payload chunks ────────────────────────────▶ ~/Downloads/…
  Disconnection ─────────────────────────────────────▶
```

The code is split into two crates:

| Crate | Contents |
|---|---|
| [`ez-droid-share-core`](crates/ez-droid-share-core) | The protocol, no UI: mDNS (multicast and unicast), BLE, UKEY2, SecureMessage, payloads, receiving and sending. Usable as a library. |
| [`ez-droid-share`](crates/ez-droid-share) | The desktop app ([egui](https://github.com/emilk/egui)), tray ([ksni](https://github.com/iovxw/ksni)), notifications, settings and translations. |

## Limitations

- **Transfers over Wi-Fi / local network only.** Android can also transfer over
  classic Bluetooth, Wi-Fi Direct or a hotspot, but that part of the protocol isn't
  publicly documented, which is why "Bluetooth only" appears in Settings as *coming
  soon*. Bluetooth *is* used to wake up nearby phones.
- **"Contacts only" visibility** isn't supported: it requires certificates tied to a
  Google account.
- It doesn't send whole **folders** or plain text yet, only files.
- Tested in both directions with Android 16 (Honor 200) on KDE Plasma 6 / CachyOS, with
  the PC on cable and the phone on Wi-Fi. Reports with other devices are welcome in *Issues*.

## Development

```bash
cargo test                                   # unit tests + an end-to-end transfer over localhost
cargo run -p ez-droid-share                  # the app
cargo run -p ez-droid-share-core --example cli -- discover          # find devices
cargo run -p ez-droid-share-core --example cli -- send pixel photo.jpg # send
cargo run -p ez-droid-share-core --example cli -- receive 9310        # receive, auto-accepting
```

`tests/loopback.rs` starts two instances that send files to each other with the full
protocol, and checks the content, the PIN and the decline case.

## Credits

- [**NearDrop**](https://github.com/grishka/NearDrop) by *grishka*: the protocol write-up
  ([PROTOCOL.md](https://github.com/grishka/NearDrop/blob/master/PROTOCOL.md)) and the
  collected `.proto` files — this project wouldn't exist without them.
- [**RQuickShare**](https://github.com/Martichou/rquickshare) and [**Packet**](https://github.com/nozwock/packet):
  the inspiration to bring Quick Share to Linux.
- The files in [`proto/`](proto) come from Chromium and are © Google LLC under Apache-2.0.

ez-droid-share is an independent project, not affiliated with Google.
"Quick Share" and "Android" are trademarks of Google LLC.

## License

[MIT](LICENSE) © 2026 Pedro Reyes
