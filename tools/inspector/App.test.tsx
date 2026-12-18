import { expect, open, test } from "nsh/test";

test("lands on Device Picker, enters Demo Mode, exercises Gallery components, animations & tabs, and switches back", async () => {
  const app = await open("./App.tsx", { width: 1440, height: 900, platform: "macos" });

  // Landing screen must be the Device Picker with Gallery Halftone Banner & Collapsible
  expect(app.texts()).toContain("Select a HarmonyOS Device");
  expect(app.texts()).toContain("Demo Mode");
  await app.press("Wireless Debugging & Quick Shortcuts");
  expect(app.texts().some((t) => t.includes("Wireless debugging"))).toBe(true);

  // Toggle theme (Light <-> Dark)
  const initialHasDarkBtn = app.texts().includes("Dark");
  await app.press(initialHasDarkBtn ? "Dark" : "Light");
  expect(app.texts()).toContain(initialHasDarkBtn ? "Light" : "Dark");

  // Enter Demo Mode to exercise all 6 DevTools tabs + nsh/base components
  await app.press("Demo Mode");
  expect(app.texts()).toContain("Frame Timing Chart");
  expect(app.texts()).toContain("Render Pipeline Breakdown");
  expect(app.texts()).toContain("Metal2Vulkan Backend Counters");
  expect(app.texts()).toContain("Device Mirror");

  // Toggle AccordionPanel reveal on Performance tab
  await app.press("id:accordion-metal");
  await app.press("id:accordion-metal");
  expect(app.texts().some((t) => t.startsWith("Draws:"))).toBe(true);

  // Open & use Command Palette (nsh/base Command inside Dialog)
  await app.press("id:command-palette-trigger");
  expect(app.texts()).toContain("Open CPU Profiler");
  await app.press("Open CPU Profiler");
  expect(app.texts()).toContain("CPU Flame Chart (Top-Down Call Tree)");

  // Exercise Gallery Segmented (spring Tabs), Select & Slider on CPU Profiler
  expect(app.texts()).toContain("All Host Threads");
  await app.press("Top-Down (Total)");
  expect(app.texts()).toContain("Sampled Threads");

  // Toggle left navigation sidebar (ResizablePanel)
  await app.press("Hide Nav");
  expect(app.texts()).toContain("Show Nav");
  await app.press("Show Nav");
  expect(app.texts()).toContain("Hide Nav");

  // Memory & GPU tab via Sidebar (Spring Checkbox, Collapsible reveal, Table, Progress)
  await app.press("id:inspector-sidebar >> Memory & GPU");
  expect(app.texts()).toContain("Memory & Vulkan GPU Timeline (MB)");
  expect(app.texts()).toContain("CPU Utilization Curve");
  expect(app.texts()).toContain("Harmonios GPU Resource Audit");

  // Network tab (F12-style request table, waterfall, detail drawer, filters & clear)
  await app.press("id:inspector-sidebar >> Network");
  expect(app.texts()).toContain("WATERFALL");
  expect(app.texts()).toContain("6 / 6 requests");
  await app.press("id:net-row-http-8");
  expect(app.texts()).toContain("GENERAL");
  expect(app.texts()).toContain("Copy cURL");
  await app.press("Response");
  expect(app.texts()).toContain("RESPONSE BODY");
  await app.press("Timing");
  expect(app.texts()).toContain("REQUEST TIMING");
  await app.press("Errors");
  expect(app.texts()).toContain("1 / 6 requests");
  await app.press("All");
  await app.press("id:network-clear-btn");
  expect(app.texts()).toContain("No network requests captured yet");

  // Apps & Flags tab via Sidebar (Spring Segmented, Button)
  await app.press("id:inspector-sidebar >> Apps & Flags");
  expect(app.texts()).toContain("Installed Harmonios Guest Modules");
  expect(app.texts()).toContain("Runtime Control Flags");

  // Logs tab (Select level filter, Segmented tags, Input, Table)
  await app.press("id:inspector-sidebar >> Logs");
  expect(app.texts()).toContain("All Levels");
  expect(app.texts()).toContain("Clear");
  await app.press("Clear");
  expect(app.texts()).toContain("No matching hilog entries yet.");

  // Device Mirror is always visible alongside non-Mirror tabs
  expect(app.texts()).toContain("Device Mirror");

  // Shrink into floating Mirroring mode and verify non-overlapping header + More menu + expand back
  await app.press("id:toggle-mirroring-btn");
  expect(app.texts()).toContain("Demo Device (MRT-AL10)");
  await app.press("id:mirroring-home-btn");
  await app.press("id:mirroring-more-btn");
  expect(app.texts()).toContain("Spotlight Search");
  await app.press("Spotlight Search");
  await app.press("id:mirroring-expand-btn");
  expect(app.texts()).toContain("Device Mirror");

  // Return to Device Picker via Switch Device
  await app.press("Switch Device");
  expect(app.texts()).toContain("Select a HarmonyOS Device");
});
