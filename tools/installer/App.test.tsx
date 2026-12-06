import { expect, open, test } from "nsh/test";

test("Harmonios Installer 4-step guided flow: device + wifi, environment + signing guide, iOS 27 firmware + Others, dashed IPA dropzone", async () => {
  const app = await open("./App.tsx", { width: 820, height: 640, platform: "macos" });

  // Step 1: Minimal device screen without studio hero or fake icon
  expect(app.texts()).toContain("Harmonios Installer");
  await app.press("id:btn-toggle-wifi");
  expect(app.texts()).toContain("连接");

  // Enter demo mode -> Step 2: Environment Check
  await app.press("id:btn-demo-mode");
  expect(app.texts()).toContain("检查运行环境");
  expect(app.texts()).toContain("鸿蒙调试签名");

  // Open 3-step simplified signing guide
  await app.press("id:btn-toggle-signing-guide");
  expect(app.texts()).toContain("一键生成密钥与 CSR");
  expect(app.texts()).toContain("打开华为 AGC");

  // Advance to Step 3: iOS Firmware list (iOS 27) + Others local file picker
  await app.press("id:btn-next-firmware");
  expect(app.texts()).toContain("下载或选择 iOS 镜像");
  expect(app.texts()).toContain("iOS 27.0");
  expect(app.texts()).toContain("Others（选择本地镜像文件…）");

  // Click iOS 27 item -> verifies & transitions to Step 4 dashed dropbox main screen
  await app.press("id:btn-download-ios-27.0-24A437");
  expect(app.texts()).toContain("点击选择文件，或拖拽 IPA / TIPA / APP 到此处安装");

  // Clicking dashed dropzone in demo mode queues an app ready to install
  await app.press("id:ipa-dropzone");
  expect(app.texts()).toContain("DemoSwiftUI");

  // Toggle optional logs drawer & theme
  await app.press("id:btn-toggle-logs");
  expect(app.texts().some((t) => t.startsWith("运行日志"))).toBe(true);
  await app.press("id:btn-toggle-theme");
});
