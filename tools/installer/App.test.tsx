import { expect, open, test } from "nsh/test";

test("Harmonios Installer 6-step guided flow: device, signing, download (progress/speed/size/path/cancel), ioscache, runtime install, IPA dropzone", async () => {
  const app = await open("./App.tsx", { width: 840, height: 640, platform: "macos" });

  // Step 1: Minimal device screen without studio hero or fake icon
  expect(app.texts()).toContain("Harmonios Installer");
  await app.press("id:btn-toggle-wifi");
  expect(app.texts()).toContain("连接");

  // Enter demo mode -> Step 2: Signing only (no ioscache / runtime install here)
  await app.press("id:btn-demo-mode");
  expect(app.texts()).toContain("签名配置");
  expect(app.texts()).toContain("鸿蒙调试签名");
  expect(app.texts()).not.toContain("升级运行时");
  expect(app.texts().some((t) => t.includes("ioscache · iOS 系统框架缓存"))).toBe(false);

  // Open signing radio form: Auto Signing mode ONLY shows Huawei auto-sign (no manual clutter)
  await app.press("id:btn-toggle-signing-guide");
  expect(app.texts()).toContain("自动签名（华为账号）");
  expect(app.texts()).toContain("手动签名 / 已有证书");
  expect(app.texts()).toContain("登录华为账号，一键自动签名");
  expect(app.texts()).not.toContain("生成密钥与 CSR");
  expect(app.texts().some((t) => t.startsWith("已有证书列表"))).toBe(false);

  await app.press("id:btn-huawei-auto-sign");
  expect(app.texts()).toContain("已登录华为账号");
  expect(app.texts()).toContain("一键自动签发调试证书");

  // Switch radio form to Manual / Existing Certificates -> Auto Signing disappears, existing list + dropbox appear
  await app.press("id:radio-signing-manual");
  expect(app.texts()).not.toContain("一键自动签发调试证书");
  expect(app.texts().some((t) => t.startsWith("已有证书列表"))).toBe(true);
  expect(app.texts()).toContain("与手机匹配");
  expect(app.texts()).toContain("生成密钥与 CSR");
  expect(app.texts()).toContain("打开华为 AGC");

  // Selecting a password-required certificate immediately reveals the highlighted password input box below
  await app.press("id:btn-select-profile-demo_deveco_locked");
  expect(app.texts().some((t) => t.includes("请输入密钥库密码"))).toBe(true);
  expect(app.texts()).toContain("保存密码");

  // Switching to a certificate with a different fingerprint triggers the signature mismatch modal
  await app.press("id:btn-select-profile-demo_huawei_new");
  expect(app.texts()).toContain("签名发生变化，需要重新安装环境或切换已有证书");
  expect(app.texts()).toContain("选择已有证书");
  expect(app.texts()).toContain("卸载并重装环境");
  await app.press("id:btn-modal-reinstall-env");

  // Advance to Step 3: Dedicated Download step (progress, volume, speed, save path, cancel & resume)
  expect(app.texts()).toContain("下一步：下载 iOS 镜像");
  await app.press("id:btn-next-firmware");
  expect(app.texts()).toContain("下载或选择 iOS 镜像");
  expect(app.texts()).toContain("下载位置");
  expect(app.texts()).toContain("复制链接");
  expect(app.texts()).toContain("开始下载");
  expect(app.texts()).toContain("选择本地已有镜像文件…");
  await app.press("id:btn-copy-download-url-ios-27.0-24A437");

  // Start download -> verify progress %, size, speed, save path, and cancel button
  await app.press("id:btn-start-download-ios-27.0-24A437");
  expect(app.texts()).toContain("28%");
  expect(app.texts().some((t) => t.startsWith("体积："))).toBe(true);
  expect(app.texts().some((t) => t.startsWith("速度："))).toBe(true);
  expect(app.texts().some((t) => t.startsWith("保存至："))).toBe(true);
  expect(app.texts()).toContain("取消下载");

  // Cancel download -> preserves partial breakpoint and switches action to 继续下载
  await app.press("id:btn-cancel-download");
  expect(app.texts()).toContain("继续下载");

  // Resume download -> completes in demo mode and shows next step button
  await app.press("id:btn-start-download-ios-27.0-24A437");
  expect(app.texts()).toContain("已下载");
  await app.press("id:btn-download-next-firmware");

  // Step 4: Dedicated ioscache generation step
  expect(app.texts()).toContain("生成 ioscache 系统缓存");
  expect(app.texts()).toContain("← 返回下载");
  await app.press("id:btn-build-ioscache-ios-27.0-24A437");

  // Step 5: Install environment in dependency order (ioscache -> runtime -> resources)
  expect(app.texts()).toContain("安装运行环境");
  expect(app.texts()).toContain("① ioscache · iOS 系统框架缓存（由第 4 步的 iOS 镜像生成）");
  expect(app.texts()).toContain("② 基础运行时 · 内核 HSP + 容器 HAP（依赖 ioscache）");
  expect(app.texts()).toContain("③ 系统资源 · 数据包、字体与界面资源");
  expect(app.texts()).toContain("升级运行时");
  await app.press("id:btn-upgrade-runtime");
  expect(app.texts()).not.toContain("升级运行时");

  // Step 5 complete -> Step 6 dashed dropbox main screen
  await app.press("id:btn-runtime-go-install");
  expect(app.texts()).toContain("点击选择文件，或拖拽 IPA / TIPA / APP 到此处安装");

  // Clicking dashed dropzone in demo mode queues an app ready to install
  await app.press("id:ipa-dropzone");
  expect(app.texts()).toContain("DemoSwiftUI");

  // Toggle optional logs drawer & theme
  await app.press("id:btn-toggle-logs");
  expect(app.texts().some((t) => t.startsWith("运行日志"))).toBe(true);
  await app.press("id:btn-toggle-theme");
});

test("About modal shows GitHub @oboard", async () => {
  const app = await open("./App.tsx", { width: 840, height: 640, platform: "macos" });
  await app.press("id:btn-about");
  expect(app.texts()).toContain("@oboard");
  expect(app.texts()).toContain("https://github.com/oboard");
  await app.press("id:btn-about-close");
  expect(app.texts()).not.toContain("关于 Harmonios Installer");
});
