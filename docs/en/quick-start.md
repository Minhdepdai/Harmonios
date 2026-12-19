---
title: Getting Started
description: Download ohos-installer, enable HarmonyOS wireless debugging, handle Huawei signing, and finish setup right on your phone.
---

# Getting Started

Using Harmonios is **really simple** — you don't need to memorize a pile of terminal commands:

> **Install the `ohos-installer` main app on your phone → Open it → Everything else can be completed right on your phone.**

Click through the interactive mock below to preview the full flow in seconds:

<InstallerMock lang="en" />

::: tip Before you begin
- An ARM64 phone running **HarmonyOS 6.0 or newer** (primary platform; steps below follow `ohos-installer`)
- **On Android?** The `android/` host shares the exact same core (Kotlin Material You, `:simulator`, Turnip/Vulkan, `AAudio`) and can be built from source with `cd android && ./gradlew :app:assembleRelease`
- A **Huawei Developer account** (for local personal signing on HarmonyOS)
- Legally obtained iOS firmware or unencrypted ARM64 `.ipa` files (this repository and site do not distribute Apple proprietary assets)
:::

---

## Step 1: Download & Install `ohos-installer`

1. Visit the [Download](/en/download) page and pick the fastest download source (China mirror accelerators like **`ghfast.top`** are built in).
2. Download the latest `Installer-*-unsigned.hap` built by GitHub Actions.
3. Sign it with your personal Huawei developer profile and install it on your phone (for example, via DevEco Studio automatic signing or your local signing tool).

Once installed, open **`ohos-installer`** on your phone. All remaining steps — wireless debugging connection, runtime setup, signing management, and IPA installation — are guided on-device!

---

## Step 2: Enable Developer Options & Wireless Debugging on HarmonyOS

1. Open **Settings** → **About phone**.
2. Tap **Build number** **7 times** rapidly.
   - Enter your lock-screen PIN if prompted until you see "You are now in developer mode."
3. Go back to **Settings** → **System & updates** → **Developer options** (or search "Developer options" in Settings).
4. Enable **USB debugging** (some HarmonyOS builds require this for initial pairing/trust).
5. Enable **Wireless debugging**, and note the displayed **IP address and port** (for example `192.168.3.24:43811`).
6. Open **`ohos-installer`** on your phone and enter the IP/port as prompted to connect.

<InstallerMock lang="en" :step="1" mode="single" />

::: info Tip: Can't find Wireless Debugging?
- Make sure your device is on **HarmonyOS 6.0+** and connected to a **Wi-Fi network**.
- On some firmware builds, **Wireless debugging** appears after turning on **USB debugging** first.
- If connecting from a computer on the same Wi-Fi, you can also run `hdc tconn <IP>:<PORT>`.
:::

---

## Step 3: Huawei App Signing FAQ

HarmonyOS requires every `.hap` / `.hsp` installed on a real device to carry a **valid Huawei signature**.

<InstallerMock lang="en" :step="2" mode="single" />

### 1. Why is the download named `unsigned.hap`?
GitHub Actions publishes an **unsigned HAP** so no private certificates or keys ever live in the open-source repository. Sign it with your own Huawei developer profile before installing.

### 2. What should I watch out for?
- **Personal debug signing**: Sign in with a Huawei Developer account and generate a debug certificate and profile (`.p12` / `.cer` / `.p7b`) with your phone's UDID registered.
- **Expiration**: Debug certificates and profiles expire periodically. Refresh your profile and re-sign when needed.
- **Consistent signing across modules**: Keep the same signing config for `harmonios`, `hmruntime`, and `ioscache` so HarmonyOS allows them to link and update cleanly.

### 3. Troubleshooting Common Errors
| Symptom | Likely Cause | Fix |
| --- | --- | --- |
| Signature verification failed | Unsigned HAP or mismatched signature vs. existing install | Re-sign with one consistent profile; uninstall old build if switching certs |
| Device not included in profile | Phone UDID missing from debug profile | Add your device in Huawei Developer Console / DevEco auto-signing |
| Expired certificate/profile | Debug profile passed its expiry date | Regenerate debug certificate and profile, then re-sign |

::: warning Security Reminder
**Never** share or commit your `.p12`, `.cer`, `.p7b` files, passwords, or OAuth tokens.
:::

---

## Step 4: Import Firmware & Finish Everything On-Device

In step 3 of `ohos-installer`, pick your legally obtained iOS 27 firmware (`.ipsw`). The installer deploys the shared cache, simulator, and system apps in one go:

<InstallerMock lang="en" :step="3" mode="single" />

Once finished, the home screen lets you do everything in one place:

- Tap **Open Harmonios** to launch the iOS desktop and apps;
- Tap **+ Install App** to install `.ipa` / `.tipa` / `.deb` packages;
- Toggle **Performance & Features** (live wallpapers, widgets, simulated device model, etc.).

<InstallerMock lang="en" :step="4" mode="single" />

---

## For Developers: Desktop Toolchain

Want to debug apps, investigate crashes, or contribute to [Swarm It](/en/swarm-it)? Check out the two core tools under `tools/`:

- **`tools/converter` (`harmonios` CLI)**: Desktop CLI for inspecting/converting IPAs, deploying builds, and controlling Harmonios via `harmonios shell` (`open`, `simctl`, `input`, `log`, `wm`, `launchctl`, `vmmap`).
- **`tools/inspector` (Harmonios DeviceHub)**: Live telemetry workbench for **FPS, CPU profiler, memory/PSS/GPU metrics**, and an **interactive touch-enabled HarmonyOS screen mirror**.

```bash
git clone https://github.com/oboard/Harmonios.git
cd Harmonios
git submodule update --init --recursive

cargo install --path tools/converter --locked
harmonios shell
```
