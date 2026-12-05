import { expect, open, test } from "nsh/test";

test("Harmonios Installer wizard, health check, drag-drop IPA queue, firmware dual-source, signing & theme toggle", async () => {
  const app = await open("./App.tsx", { width: 1280, height: 840, platform: "macos" });

  // Landing screen: Device Connection Wizard
  expect(app.texts()).toContain("Harmonios Installer");
  expect(app.texts()).toContain("Demo Mode");
  await app.press("Phone Connection Guide (3 Steps)");
  expect(app.texts().some((t) => t.includes("Developer Mode"))).toBe(true);

  // Toggle Light <-> Dark theme
  const hasDark = app.texts().includes("Dark");
  await app.press(hasDark ? "Dark" : "Light");
  expect(app.texts()).toContain(hasDark ? "Light" : "Dark");

  // Enter Demo Mode -> Setup & Check tab
  await app.press("Demo Mode");
  expect(app.texts()).toContain("Environment Health Check & One-Click Setup");
  expect(app.texts()).toContain("Device Runtime Status");
  expect(app.texts()).toContain("Host Standalone Toolchain");
  expect(app.texts()).toContain("One-Click Setup Environment");

  // Navigate to Drag & Drop IPA / .app Installer
  await app.press("Go to Drag & Drop IPA Installer");
  expect(app.texts()).toContain("Drag & Drop .ipa or .app Here");
  expect(app.texts()).toContain("Packing List");
  expect(app.texts()).toContain("FairPlay Encrypted");
  expect(app.texts()).toContain("Unencrypted");
  expect(app.texts()).toContain("Installed iOS Apps in Harmonios (2)");

  // Navigate to iOS Firmware tab (Zero-hdiutil APFS + Simulator dual-source)
  await app.press("id:installer-sidebar >> iOS Firmware");
  expect(app.texts()).toContain("IPSW / Decrypted DMG Extractor (Zero-hdiutil Pure-Rust APFS)");
  expect(app.texts()).toContain("Partial IPSW Range Downloader");
  expect(app.texts().some((t) => t.startsWith("Auto-Detected Xcode Simulators"))).toBe(true);

  // Navigate to Signing & Logs tab
  await app.press("id:installer-sidebar >> Signing & Logs");
  expect(app.texts()).toContain("HarmonyOS Signing Material (hap-sign-tool)");
  expect(app.texts()).toContain("UDID Authorized");
  expect(app.texts()).toContain("Resolved Standalone Toolchains & Templates");

  // Toggle sidebar visibility
  await app.press("Hide Nav");
  expect(app.texts()).toContain("Show Nav");
  await app.press("Show Nav");
  expect(app.texts()).toContain("Hide Nav");

  // Return to Device Wizard
  await app.press("Switch Device");
  expect(app.texts()).toContain("Harmonios Installer");
  expect(app.texts()).toContain("Demo Mode");
});
