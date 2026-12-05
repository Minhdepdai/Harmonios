import { expect, open, test } from "nsh/test";

test("lands on Device Picker, enters Demo Mode, exercises Gallery components & tabs, and switches back", async () => {
  const app = await open("./App.tsx", { width: 1440, height: 900, platform: "macos" });

  // Landing screen must be the Device Picker
  expect(app.texts()).toContain("Select a HarmonyOS Device");
  expect(app.texts()).toContain("Demo Mode");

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

  // Toggle left navigation sidebar (ResizablePanel)
  await app.press("Hide Nav");
  expect(app.texts()).toContain("Show Nav");
  await app.press("Show Nav");
  expect(app.texts()).toContain("Hide Nav");

  // CPU Profiler tab via Tabs bar (ToggleGroup, Table, Progress)
  await app.press("id:inspector-tabs >> CPU Profiler");
  expect(app.texts()).toContain("CPU Flame Chart (Top-Down Call Tree)");
  await app.press("Top-Down (Total)");
  expect(app.texts()).toContain("Sampled Threads");

  // Memory & GPU tab via Sidebar (Checkbox, Table, Progress)
  await app.press("id:inspector-sidebar >> Memory & GPU");
  expect(app.texts()).toContain("Memory & Vulkan GPU Timeline (MB)");
  expect(app.texts()).toContain("CPU Utilization Curve");
  expect(app.texts()).toContain("Harmonios GPU Resource Audit");

  // Apps & Flags tab (ToggleGroup, Button)
  await app.press("id:inspector-tabs >> Apps & Flags");
  expect(app.texts()).toContain("Installed Harmonios Guest Modules");
  expect(app.texts()).toContain("Runtime Control Flags");

  // Logs tab (Table, Input, ToggleGroup)
  await app.press("id:inspector-sidebar >> Logs");
  expect(app.texts()).toContain("Clear");
  await app.press("Clear");
  expect(app.texts()).toContain("No matching hilog entries yet.");

  // Toggle docked mirror sidebar (ResizablePanel)
  await app.press("Hide Mirror");
  expect(app.texts()).toContain("Show Mirror");
  await app.press("Show Mirror");
  expect(app.texts()).toContain("Hide Mirror");

  // Return to Device Picker via Switch Device
  await app.press("Switch Device");
  expect(app.texts()).toContain("Select a HarmonyOS Device");
});
