import { Clipboard, Text, View, cleanup, computed, effect, keymap, mount, signal } from "nsh";
import {
  AlertDialog,
  ResizablePanel,
  ResizablePanelGroup,
  Toolbar,
  ToolbarGroup,
  ToolbarSeparator,
} from "nsh/base";
import { Window, currentWindow, titleBar, type WindowPlacement } from "nsh/desktop";
import { InspectorNative } from "harmonios-inspector-native";
import { AppsTab, LogsTab } from "./src/components/AppsLogsTabs";
import { CpuProfilerTab } from "./src/components/CpuProfilerTab";
import { DevicePicker, type DeviceCandidate } from "./src/components/DevicePicker";
import { MirroringView } from "./src/components/MirroringView";
import { MemoryGpuTab } from "./src/components/MemoryGpuTab";
import { MirrorPane, type MirrorKey, type MirrorMeta } from "./src/components/MirrorPane";
import { NetworkTab } from "./src/components/NetworkTab";
import { PerformanceTab } from "./src/components/PerformanceTab";
import { Icon, type IconName } from "./src/icons";
import {
  createDemoNetworkRequests,
  createDemoProfile,
  createDemoState,
  type GuestApp,
  type InspectorState,
  type LogEntry,
  type NetworkRequest,
  type ProfilerResult,
  type TabId,
} from "./src/types";
import {
  type AppearanceMode,
  GBadge,
  GButton,
  GCommandPalette,
  GIconButton,
  GInput,
  GMenu,
  GMenuItem,
  GMenuSeparator,
  GPopover,
  GSegmented,
  GSwitch,
  GToaster,
  type InspectorCommand,
  Kbd,
  appearance,
  colors,
  finish,
  hovered,
  initGalleryChrome,
  isDark,
  pressSink,
  pressTransition,
  pushToast,
  resizableHandleLook,
  setAppearance,
  toggleAppearance,
} from "./src/ui";

const TABS: { id: TabId; label: string; group: string; icon: IconName }[] = [
  { id: "performance", label: "Performance", group: "Telemetry", icon: "activity" },
  { id: "profiler", label: "CPU Profiler", group: "Telemetry", icon: "cpu" },
  { id: "memory", label: "Memory & GPU", group: "Telemetry", icon: "memory" },
  { id: "network", label: "Network", group: "Telemetry", icon: "globe" },
  { id: "mirror", label: "Screen Mirror", group: "Device", icon: "mobile" },
  { id: "apps", label: "Apps & Flags", group: "Device", icon: "apps" },
  { id: "logs", label: "Logs", group: "Device", icon: "terminal" },
];

const APPEARANCE_OPTIONS: { value: AppearanceMode; label: string }[] = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

function safeJson<T>(raw: string, fallback: T): T {
  try {
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

export function App() {
  initGalleryChrome();

  const winRef = (() => {
    try {
      return currentWindow();
    } catch {
      return null;
    }
  })();

  // Always land on the Device Picker first (can also switch devices directly from Xcode DeviceHub sidebar)
  const screen = signal<"picker" | "inspector">("picker");
  const windowMode = signal<"hub" | "mirroring">("hub");
  const pinnedOnTop = signal(false);
  const savedHubPlacement = signal<WindowPlacement | null>(null);
  const demoMode = signal(false);

  // Device picker & DeviceHub sidebar state
  const devices = signal<DeviceCandidate[]>([]);
  const hdcPath = signal("auto-detect");
  const scanning = signal(false);
  const pickerStatus = signal("");
  const wirelessAddr = signal("");

  // Inspector state
  const activeTab = signal<TabId>("performance");
  const state = signal<InspectorState>(createDemoState());
  const profile = signal<ProfilerResult | null>(null);
  const logs = signal<LogEntry[]>([]);
  const networkRequests = signal<NetworkRequest[]>([]);
  const networkRecording = signal(true);
  const networkFilterType = signal("all");
  const networkSearch = signal("");
  const networkPreserveLog = signal(false);
  const paused = signal(false);
  const sidebarOpen = signal(true);
  const mirrorDockOpen = signal(true);
  const liveMirror = signal(true);
  const mirrorIntervalMs = signal(150);
  const mirrorMeta = signal<MirrorMeta>({
    width: 1272,
    height: 2860,
    seq: 0,
    bytes: 0,
    captureMs: 0,
    fps: 0,
    active: false,
    error: "",
    baseUrl: "",
  });
  const commandOpen = signal(false);
  const logTag = signal("All");
  const logSearch = signal("");
  const lastFetchedProfileAt = signal("");

  const currentDeviceModel = () => {
    if (demoMode()) return "Demo Device (MRT-AL10)";
    const target = state().target;
    const match = devices().find((d) => d.target === target);
    return match?.model || target || "HarmonyOS Device";
  };

  const enterMirroringMode = () => {
    if (windowMode() === "mirroring") return;
    if (screen() === "picker") {
      const firstOnline = devices().find((d) => d.online);
      if (firstOnline) {
        enterDevice(firstOnline.target);
      } else {
        enterDemo();
      }
    }
    liveMirror.set(true);
    try {
      const st = winRef?.state();
      if (st?.placement) {
        savedHubPlacement.set(st.placement);
      }
      const fw = Math.max(1, mirrorMeta().width || 1272);
      const fh = Math.max(1, mirrorMeta().height || 2860);
      const targetW = 342;
      const targetH = Math.max(690, Math.min(860, Math.round((targetW - 22) * (fh / fw)) + 64));
      winRef?.set({
        title: currentDeviceModel(),
        minSize: { width: 280, height: 580 },
        aspectRatio: targetW / targetH,
        level: pinnedOnTop() ? "floating" : "normal",
      });
      winRef?.setBounds({ size: { width: targetW, height: targetH }, animated: true });
    } catch {
      // Headless test environment
    }
    windowMode.set("mirroring");
  };

  const exitMirroringMode = () => {
    if (windowMode() === "hub") return;
    windowMode.set("hub");
    try {
      winRef?.set({
        title: "Harmonios DeviceHub",
        level: "normal",
        aspectRatio: null,
        minSize: { width: 880, height: 580 },
      });
      const prev = savedHubPlacement();
      if (prev) {
        winRef?.setPlacement(prev);
      } else {
        winRef?.setBounds({ size: { width: 1320, height: 840 }, animated: true });
      }
    } catch {
      // Headless test environment
    }
  };

  const toggleMirroringMode = () => {
    if (windowMode() === "mirroring") {
      exitMirroringMode();
    } else {
      enterMirroringMode();
    }
  };

  const togglePinnedOnTop = () => {
    const next = !pinnedOnTop();
    pinnedOnTop.set(next);
    if (windowMode() === "mirroring") {
      try {
        winRef?.set({ level: next ? "floating" : "normal" });
      } catch {
        // Ignore in headless tests
      }
    }
    pushToast({
      title: next ? "Pinned on Top" : "Unpinned Window",
      tone: "info",
    });
  };

  const scanDevices = () => {
    scanning.set(true);
    pickerStatus.set("Scanning connected HarmonyOS devices...");
    try {
      const resp = safeJson<{ hdcPath?: string; devices?: DeviceCandidate[] }>(
        InspectorNative.listDevices(),
        { hdcPath: "hdc", devices: [] }
      );
      hdcPath.set(resp.hdcPath || "hdc");
      const list = resp.devices ?? [];
      devices.set(list);
      pickerStatus.set(
        list.length > 0
          ? `Found ${list.length} device${list.length > 1 ? "s" : ""}. Select one to inspect.`
          : "No devices detected via HDC. Connect via USB or hdc tconn below."
      );
    } catch (err) {
      pickerStatus.set(`HDC scan error: ${String(err)}`);
    } finally {
      scanning.set(false);
    }
  };

  const connectAddress = (addr: string) => {
    const clean = addr.trim();
    if (!clean) return;
    pickerStatus.set(`Connecting to ${clean}...`);
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InspectorNative.connectAddress(clean),
      { ok: false, message: "invalid response" }
    );
    pickerStatus.set(res.ok ? `Connected ${clean}` : `Connect failed: ${res.message || "unknown"}`);
    pushToast({
      title: res.ok ? `Connected ${clean}` : `Failed to connect ${clean}`,
      description: res.message,
      tone: res.ok ? "success" : "error",
    });
    if (res.ok) wirelessAddr.set("");
    scanDevices();
  };

  const enterDevice = (target: string) => {
    demoMode.set(false);
    profile.set(null);
    logs.set([]);
    if (!networkPreserveLog()) {
      networkRequests.set([]);
    }
    lastFetchedProfileAt.set("");
    const res = safeJson<{ ok?: boolean; target?: string; mirrorBaseUrl?: string }>(
      InspectorNative.selectDevice(target),
      { ok: false }
    );
    if (res.ok) {
      mirrorMeta.set({
        width: 1272,
        height: 2860,
        seq: 0,
        bytes: 0,
        captureMs: 0,
        fps: 0,
        active: true,
        error: "",
        baseUrl: res.mirrorBaseUrl || "",
      });
      pollLiveState();
      screen.set("inspector");
      pushToast({
        title: `Inspecting ${target}`,
        description: "Embedded Rust telemetry & mirror active",
        tone: "success",
      });
    } else {
      pickerStatus.set(`Failed to attach to ${target}`);
      pushToast({ title: `Failed to attach to ${target}`, tone: "error" });
    }
  };

  const enterDemo = () => {
    demoMode.set(true);
    state.set(createDemoState());
    profile.set(createDemoProfile());
    networkRequests.set(createDemoNetworkRequests());
    networkRecording.set(true);
    logs.set([
      {
        ts: "12-05 02:15:48.342",
        pid: 20876,
        tid: 24806,
        level: "I",
        tag: "HarmoniosClock",
        msg: "Paint stages guest=1000 paint=1522 walk=2.4ms flush=1.8ms render=5.8ms regions=0 present=async success=1",
      },
      {
        ts: "12-05 02:15:48.375",
        pid: 20876,
        tid: 24958,
        level: "I",
        tag: "HarmoniosClock",
        msg: "async readback guest=1000 ok=1 getBytes=18.5ms · async present=5.2ms",
      },
    ]);
    screen.set("inspector");
    mirrorMeta.set({
      width: 1272,
      height: 2860,
      seq: 0,
      bytes: 0,
      captureMs: 0,
      fps: 0,
      active: false,
      error: "",
      baseUrl: "",
    });
    pushToast({
      title: "Demo Mode Active",
      description: "Press ⌘M for Mirroring Mode or ⌘K for Command Palette",
      tone: "info",
    });
  };

  const leaveDevice = () => {
    if (windowMode() === "mirroring") {
      exitMirroringMode();
    }
    if (!demoMode()) {
      InspectorNative.disconnectDevice();
    }
    demoMode.set(false);
    screen.set("picker");
    scanDevices();
  };

  const pollLiveState = () => {
    if (screen() !== "inspector" || demoMode() || paused()) return;
    const next = safeJson<InspectorState | null>(InspectorNative.getState(), null);
    if (!next) return;
    state.set(next);
    if (
      next.profiler.status === "ready" &&
      next.profiler.recordedAt &&
      next.profiler.recordedAt !== lastFetchedProfileAt()
    ) {
      const pr = safeJson<{ result?: ProfilerResult | null }>(InspectorNative.getProfileResult(), {});
      if (pr.result) {
        profile.set(pr.result);
        lastFetchedProfileAt.set(next.profiler.recordedAt);
        pushToast({
          title: "CPU Profile Ready",
          description: `${pr.result.totalSamples} samples captured`,
          tone: "success",
        });
      }
    }
    if (activeTab() === "logs") {
      const lg = safeJson<{ logs?: LogEntry[] }>(
        InspectorNative.getLogs(logTag(), "All", logSearch()),
        { logs: [] }
      );
      if (Array.isArray(lg.logs)) logs.set(lg.logs);
    }
    if (activeTab() === "network") {
      const net = safeJson<{ recording?: boolean; requests?: NetworkRequest[] }>(
        InspectorNative.getNetworkRequests("all", ""),
        { recording: true, requests: [] }
      );
      if (typeof net.recording === "boolean") networkRecording.set(net.recording);
      if (Array.isArray(net.requests)) networkRequests.set(net.requests);
    }
  };

  const triggerSpotlight = () => {
    const fw = Math.max(1, mirrorMeta().width || 1272);
    const fh = Math.max(1, mirrorMeta().height || 2860);
    const cx = Math.round(fw * 0.5);
    const y1 = Math.round(fh * 0.35);
    const y2 = Math.round(fh * 0.68);
    runMirrorInput(() => InspectorNative.sendSwipe(cx, y1, cx, y2, 220), "Spotlight");
  };

  const copyTargetIdentifier = () => {
    const target = state().target || "demo";
    try {
      void Clipboard.writeText(target);
      pushToast({ title: "Copied Device Identifier", description: target, tone: "info" });
    } catch {
      pushToast({ title: target, tone: "info" });
    }
  };

  // Telemetry poll loop & keyboard shortcuts (⌘1 Home / ⌘2 Switcher / ⌘3 Spotlight / ⌘M Mirroring)
  effect(() => {
    scanDevices();
    const pollTimer = setInterval(() => {
      pollLiveState();
    }, 1000);

    try {
      keymap.bind("mod+k", () => commandOpen.update((v) => !v));
      keymap.bind("mod+b", () => {
        if (screen() === "inspector" && windowMode() === "hub") sidebarOpen.update((v) => !v);
      });
      keymap.bind("mod+m", () => toggleMirroringMode());
      keymap.bind("mod+s", () => {
        if (screen() === "inspector") handleSaveScreenshot();
      });
      keymap.bind("mod+1", () => {
        if (screen() === "inspector") runMirrorInput(() => InspectorNative.sendKey("home"), "Home");
      });
      keymap.bind("mod+2", () => {
        if (screen() === "inspector") runMirrorInput(() => InspectorNative.sendKey("app_switch"), "App Switcher");
      });
      keymap.bind("mod+3", () => {
        if (screen() === "inspector") triggerSpotlight();
      });
    } catch {
      // Headless environment may omit global keymap
    }

    cleanup(() => {
      clearInterval(pollTimer);
    });
  });

  // Sync Rust background mirror capture thread config whenever visibility/live/cadence changes
  effect(() => {
    const isLive =
      screen() === "inspector" &&
      !demoMode() &&
      (!paused() || windowMode() === "mirroring") &&
      liveMirror();
    const gap = mirrorIntervalMs();
    if (!demoMode()) {
      try {
        InspectorNative.setMirrorConfig(isLive, gap);
      } catch {
        // Ignore in mocked/headless tests
      }
    }
  });

  // Fast non-blocking poll of Rust MirrorCache metadata (0 hdc cost; updates UI only when seq advances)
  effect(() => {
    const metaTimer = setInterval(() => {
      if (screen() !== "inspector" || demoMode()) return;
      const next = safeJson<MirrorMeta | null>(InspectorNative.getMirrorMeta(), null);
      if (!next) return;
      const cur = mirrorMeta();
      if (
        next.seq !== cur.seq ||
        next.error !== cur.error ||
        next.width !== cur.width ||
        next.height !== cur.height ||
        next.baseUrl !== cur.baseUrl ||
        next.active !== cur.active
      ) {
        mirrorMeta.set(next);
      }
    }, 140);
    cleanup(() => clearInterval(metaTimer));
  });

  const runMirrorInput = (fn: () => string, label: string) => {
    if (demoMode()) {
      pushToast({ title: `Demo: ${label}`, tone: "info" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(fn(), { ok: false });
    if (!res.ok) {
      pushToast({
        title: `${label} failed`,
        description: res.message || "device unreachable",
        tone: "error",
      });
    }
  };

  const handleSaveScreenshot = () => {
    if (demoMode()) {
      pushToast({ title: "Demo: Screenshot saved", tone: "info" });
      return;
    }
    const res = safeJson<{ ok?: boolean; path?: string; bytes?: number }>(
      InspectorNative.saveScreenshot(),
      { ok: false }
    );
    pushToast({
      title: res.ok ? "Screenshot Saved" : "Screenshot Failed",
      description: res.ok
        ? `${res.path} (${Math.round((res.bytes ?? 0) / 1024)} KB)`
        : res.path || "no frame captured yet",
      tone: res.ok ? "success" : "error",
    });
  };

  const runAction = (fn: () => string, label: string) => {
    if (demoMode()) {
      pushToast({ title: `Demo: ${label}`, tone: "info" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(fn(), { ok: false });
    pushToast({
      title: label,
      description: res.message || (res.ok ? "ok" : "failed"),
      tone: res.ok ? "success" : "error",
    });
    pollLiveState();
  };

  const confirmForceStop = async () => {
    if (demoMode()) {
      pushToast({ title: "Demo: Force Stop Host", tone: "info" });
      return;
    }
    try {
      const { action } = await AlertDialog.show({
        title: "Force Stop Harmonios Host?",
        description: `This will terminate ${state().bundle} (PID ${state().hostPid ?? "-"}) on ${state().target}.`,
        actions: [
          { label: "Cancel", role: "cancel", id: "cancel" },
          { label: "Force Stop", role: "destructive", id: "stop" },
        ],
        closeOnEscape: true,
      });
      if (action === "stop") {
        runAction(() => InspectorNative.stopHost(), "Force Stop Host");
      }
    } catch {
      runAction(() => InspectorNative.stopHost(), "Force Stop Host");
    }
  };

  const commands = computed<InspectorCommand[]>((): InspectorCommand[] => [
    {
      id: "action:toggle-mirroring",
      label:
        windowMode() === "mirroring"
          ? "Expand to Xcode DeviceHub"
          : "Shrink to Mirroring Mode",
      group: "Workspace",
      icon: (windowMode() === "mirroring" ? "maximize" : "pip") as IconName,
      shortcut: "mod+m",
      keywords: ["mirror", "mini", "compact", "hub", "device"],
      onRun: toggleMirroringMode,
    },
    {
      id: "action:screenshot",
      label: "Take Device Screenshot",
      group: "Actions",
      icon: "camera",
      shortcut: "mod+s",
      onRun: handleSaveScreenshot,
    },
    ...TABS.map((t) => ({
      id: `tab:${t.id}`,
      label: `Open ${t.label}`,
      group: "Navigation",
      icon: t.icon,
      keywords: [t.group, t.id],
      onRun: () => {
        if (windowMode() === "mirroring") exitMirroringMode();
        if (screen() === "picker") enterDemo();
        activeTab.set(t.id);
        if (t.id === "logs" || t.id === "network") pollLiveState();
      },
    })),
    {
      id: "action:profile-5s",
      label: "Record 5s CPU Profile (hiperf)",
      group: "Actions",
      icon: "play",
      keywords: ["cpu", "flame", "hiperf"],
      onRun: () => {
        if (screen() === "inspector") {
          if (windowMode() === "mirroring") exitMirroringMode();
          activeTab.set("profiler");
          runAction(() => InspectorNative.startProfile(5, 1000, 0), "hiperf 5s");
        }
      },
    },
    {
      id: "action:toggle-sidebar",
      label: sidebarOpen() ? "Hide Navigation Sidebar" : "Show Navigation Sidebar",
      group: "Workspace",
      icon: "sidebar",
      shortcut: "mod+b",
      onRun: () => sidebarOpen.update((v) => !v),
    },
    {
      id: "action:toggle-pause",
      label: paused() ? "Resume Live Telemetry" : "Pause Live Telemetry",
      group: "Workspace",
      icon: paused() ? "play" : "pause",
      onRun: () => paused.update((v) => !v),
    },
    {
      id: "action:switch-device",
      label: "Switch HarmonyOS Device",
      group: "Workspace",
      icon: "switch-device",
      onRun: leaveDevice,
    },
    {
      id: "theme:light",
      label: "Switch to Light Appearance",
      group: "Appearance",
      icon: "sun",
      onRun: () => setAppearance("light"),
    },
    {
      id: "theme:dark",
      label: "Switch to Dark Appearance",
      group: "Appearance",
      icon: "moon",
      onRun: () => setAppearance("dark"),
    },
    {
      id: "theme:system",
      label: "Follow System Appearance",
      group: "Appearance",
      icon: "monitor",
      onRun: () => setAppearance("system"),
    },
  ]);

  const latestMetric = () => {
    const hist = state().metricsHistory;
    return hist.length > 0 ? hist[hist.length - 1]! : null;
  };

  const trafficLeft = () => Math.max(12, titleBar().left + 8);

  const titleContent = () => (
    <View
      desktop={{ windowDrag: true }}
      style={{ height: 42, paddingLeft: trafficLeft(), paddingRight: 12 }}
      class="flex-1 flex-row items-center justify-between gap-2"
    >
      <View class="flex-row items-center gap-2" desktop={{ windowDrag: false }}>
        <If
          when={screen() === "inspector"}
          else={
            <View class="flex-row items-center gap-2">
              <Icon name="mobile" size={14} tint={colors.muted} />
              <Text class="text-xs font-semibold text-foreground">Harmonios DeviceHub</Text>
            </View>
          }
        >
          <GButton
            label={sidebarOpen() ? "Hide Nav" : "Show Nav"}
            icon="sidebar"
            variant="ghost"
            size="xs"
            onPress={() => sidebarOpen.update((v) => !v)}
          />
          <GPopover
            placement="bottom"
            align="start"
            width={286}
            trigger={
              <View
                role="button"
                class="flex-row items-center gap-1.5 rounded-full transition-opacity duration-150 hover:opacity-85 active:opacity-70"
              >
                <GBadge
                  label={state().connected ? `${currentDeviceModel()}` : "Demo / Offline"}
                  tone={state().connected ? "up" : "warn"}
                  dot={true}
                  pulse={state().connected && !paused()}
                />
              </View>
            }
          >
            <View class="gap-2">
              <View class="flex-row items-center justify-between">
                <Text class="text-xs font-semibold text-foreground">Device Summary</Text>
                <GBadge
                  label={state().connected ? "Connected" : "Demo"}
                  tone={state().connected ? "up" : "warn"}
                  dot={true}
                />
              </View>
              <View class="gap-1 border-t border-line pt-2">
                <Text class="text-[11px] text-muted-foreground font-mono">{`Identifier: ${state().target}`}</Text>
                <Text class="text-[11px] text-muted-foreground">{`Bundle: ${state().bundle}`}</Text>
                <Text class="text-[11px] text-muted-foreground tabular-nums">
                  {`Host PID: ${state().hostPid ?? "-"} · ${state().nproc} cores`}
                </Text>
                <Text class="text-[11px] text-muted-foreground tabular-nums">
                  {`PSS ${(state().latestMem.totalPssMb ?? 0).toFixed(1)} MB · GL ${(state().latestMem.glMb ?? 0).toFixed(1)} MB · VkImg ${(state().latestMem.vkImageMb ?? 0).toFixed(0)} MB`}
                </Text>
              </View>
              <View class="flex-row gap-1.5">
                <GButton
                  label="Copy ID"
                  icon="copy"
                  variant="secondary"
                  size="xs"
                  class="flex-1"
                  onPress={copyTargetIdentifier}
                />
                <GButton
                  label="Switch Device"
                  icon="switch-device"
                  variant="secondary"
                  size="xs"
                  class="flex-1"
                  onPress={leaveDevice}
                />
              </View>
            </View>
          </GPopover>
          <Text class="text-[11px] text-muted-foreground tabular-nums">{`PID ${state().hostPid ?? "-"}`}</Text>
        </If>
      </View>

      <Toolbar class="flex-row items-center gap-1.5" desktop={{ windowDrag: false }}>
        <If when={screen() === "inspector"}>
          <ToolbarGroup class="flex-row items-center gap-1.5">
            <GButton
              label="Mirroring"
              icon="pip"
              variant="secondary"
              size="xs"
              onPress={enterMirroringMode}
              testID="toggle-mirroring-btn"
            />
            <GIconButton
              icon="camera"
              label="Take Screenshot (⌘S)"
              variant="ghost"
              onPress={handleSaveScreenshot}
            />
            <GIconButton
              icon="panel-right"
              label={mirrorDockOpen() ? "Hide Mirror Dock" : "Show Mirror Dock"}
              variant="ghost"
              onPress={() => mirrorDockOpen.update((v) => !v)}
            />
            <GSwitch checked={!paused()} label={paused() ? "Paused" : "Live"} onChange={(v) => paused.set(!v)} />
            <GButton
              label="Switch Device"
              icon="switch-device"
              variant="secondary"
              size="xs"
              onPress={leaveDevice}
            />
          </ToolbarGroup>
          <ToolbarSeparator class="w-px h-4 bg-border mx-0.5" />
        </If>

        <GIconButton
          icon="search"
          label="Command Palette"
          shortcut="⌘K"
          onPress={() => commandOpen.set(true)}
          testID="command-palette-trigger"
        />

        <GButton
          label={isDark() ? "Light" : "Dark"}
          icon={isDark() ? "sun" : "moon"}
          variant="ghost"
          size="xs"
          onPress={toggleAppearance}
        />

        <GMenu
          placement="bottom"
          align="end"
          minWidth={228}
          trigger={
            <View
              role="button"
              accessibilityLabel="DeviceHub settings"
              style={{
                width: 28,
                height: 28,
                borderRadius: 7,
                alignItems: "center",
                justifyContent: "center",
                ...pressTransition("background-color"),
              }}
              hoverStyle={hovered()}
              activeStyle={pressSink(0.9).activeStyle}
            >
              <Icon name="settings" size={15} tint={colors.muted} />
            </View>
          }
        >
          <View class="px-2 py-1.5 gap-1.5">
            <Text class="text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">
              Appearance
            </Text>
            <GSegmented
              options={APPEARANCE_OPTIONS}
              value={appearance}
              size="small"
              fill={true}
              onChange={(mode) => setAppearance(mode)}
            />
          </View>
          <GMenuSeparator />
          <GMenuItem
            label="Mirroring Mode"
            icon="pip"
            shortcut="⌘M"
            onSelect={toggleMirroringMode}
          />
          <GMenuItem
            label="Command Palette"
            icon="search"
            shortcut="⌘K"
            onSelect={() => commandOpen.set(true)}
          />
          <If when={screen() === "inspector"}>
            <GMenuItem
              label="Navigation Sidebar"
              icon="sidebar"
              shortcut="⌘B"
              checked={sidebarOpen()}
              closeOnSelect={false}
              onSelect={() => sidebarOpen.update((v) => !v)}
            />
            <GMenuItem
              label="Right Mirror Dock"
              icon="panel-right"
              checked={mirrorDockOpen()}
              closeOnSelect={false}
              onSelect={() => mirrorDockOpen.update((v) => !v)}
            />
            <GMenuSeparator />
            <GMenuItem
              label="Switch Device"
              icon="switch-device"
              onSelect={leaveDevice}
            />
          </If>
        </GMenu>
      </Toolbar>
    </View>
  );

  return (
    <View class="flex-1 flex-col bg-background text-foreground">
      <If
        when={windowMode() === "mirroring"}
        else={
          <View class="flex-1 flex-col">
            {/* Unified macOS Hidden Title Bar */}
            <View class="bg-card border-b border-border flex-row flex-wrap items-center">
              {titleContent()}
            </View>

            <If
              when={screen() === "inspector"}
              else={
                <DevicePicker
                  devices={devices}
                  scanning={scanning}
                  hdcPath={hdcPath}
                  statusMessage={pickerStatus}
                  onRefresh={scanDevices}
                  onConnectAddress={connectAddress}
                  onSelectDevice={enterDevice}
                  onOpenDemo={enterDemo}
                />
              }
            >
              {/* Xcode DeviceHub 3-Pane Shell */}
              <ResizablePanelGroup
                axis="horizontal"
                class="flex-1"
                {...resizableHandleLook("horizontal")}
              >
                {/* Left Xcode DeviceHub Sidebar: Devices List + Telemetry/Device Nav + Summary */}
                <ResizablePanel size={228} minSize={188} maxSize={300} fixed={true} visible={sidebarOpen()}>
                  <View testID="inspector-sidebar" class="flex-1 flex-col bg-sidebar border-r border-sidebar-border p-2.5 gap-2.5">
                    {/* Quick Search Trigger (⌘K) */}
                    <View
                      role="button"
                      onPress={() => commandOpen.set(true)}
                      class="flex-row items-center gap-2 px-2.5 h-8 rounded-lg border border-border bg-field transition-colors duration-150 hover:border-faint active:opacity-80"
                    >
                      <Icon name="search" size={13} tint={colors.muted} />
                      <Text class="flex-1 text-xs text-muted-foreground">Search…</Text>
                      <Kbd label="⌘K" />
                    </View>

                    {/* Xcode DeviceHub Connected Devices List */}
                    <View class="gap-1">
                      <View class="flex-row items-center justify-between px-1.5 py-0.5">
                        <Text class="text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">
                          Devices
                        </Text>
                        <View class="flex-row items-center gap-1">
                          <GPopover
                            placement="bottom"
                            align="start"
                            width={250}
                            trigger={
                              <View
                                role="button"
                                accessibilityLabel="Connect wireless device"
                                class="w-5 h-5 rounded items-center justify-center hover:bg-hover"
                              >
                                <Icon name="plus" size={12} tint={colors.muted} />
                              </View>
                            }
                          >
                            <View class="gap-2">
                              <Text class="text-xs font-semibold text-foreground">Connect Wireless Device</Text>
                              <GInput
                                value={wirelessAddr()}
                                placeholder="192.168.x.x:5555"
                                onChange={(v) => wirelessAddr.set(v)}
                                onSubmit={() => connectAddress(wirelessAddr())}
                              />
                              <GButton
                                label="hdc tconn"
                                icon="wifi"
                                variant="primary"
                                size="xs"
                                class="w-full"
                                onPress={() => connectAddress(wirelessAddr())}
                              />
                            </View>
                          </GPopover>
                          <View
                            role="button"
                            accessibilityLabel="Refresh devices"
                            onPress={scanDevices}
                            class="w-5 h-5 rounded items-center justify-center hover:bg-hover"
                          >
                            <Icon name="refresh" size={11} tint={colors.muted} />
                          </View>
                        </View>
                      </View>

                      <If
                        when={devices().length > 0}
                        else={
                          <View
                            role="button"
                            onPress={enterDemo}
                            class={`px-2 py-1.5 rounded-lg flex-row items-center gap-2 ${
                              demoMode()
                                ? "bg-sidebar-accent border border-sidebar-border"
                                : "border border-transparent hover:bg-hover"
                            }`}
                          >
                            <View class="w-2 h-2 rounded-full bg-amber-400" />
                            <View class="flex-1 min-w-0">
                              <Text class="text-[11px] font-medium text-sidebar-foreground line-clamp-1">
                                Demo Simulator
                              </Text>
                              <Text class="text-[10px] text-muted-foreground line-clamp-1">
                                Offline preview
                              </Text>
                            </View>
                          </View>
                        }
                      >
                        {devices().map((dev) => {
                          const isActive = () => !demoMode() && state().target === dev.target;
                          return (
                            <View
                              role="button"
                              onPress={() => {
                                if (!isActive()) enterDevice(dev.target);
                              }}
                              class={`px-2 py-1.5 rounded-lg flex-row items-center gap-2 transition-colors duration-150 ${
                                isActive()
                                  ? "bg-sidebar-accent border border-sidebar-border"
                                  : "border border-transparent hover:bg-hover"
                              }`}
                            >
                              <View
                                style={{
                                  width: 7,
                                  height: 7,
                                  borderRadius: 999,
                                  backgroundColor: dev.online ? "#34d399" : "#71717a",
                                }}
                              />
                              <View class="flex-1 min-w-0">
                                <Text class="text-[11px] font-medium text-sidebar-foreground line-clamp-1">
                                  {dev.model || dev.target}
                                </Text>
                                <Text class="text-[9px] text-muted-foreground font-mono line-clamp-1">
                                  {dev.target}
                                </Text>
                              </View>
                            </View>
                          );
                        })}
                      </If>
                    </View>

                    {/* Telemetry & Device Tool Navigation */}
                    {["Telemetry", "Device"].map((group) => (
                      <View class="gap-0.5">
                        <Text class="text-[10px] font-semibold uppercase tracking-wider text-muted-foreground px-2 py-0.5">
                          {group}
                        </Text>
                        {TABS.filter((t) => t.group === group).map((tab) => {
                          const isSelected = () => activeTab() === tab.id;
                          return (
                            <View
                              role="button"
                              onPress={() => {
                                activeTab.set(tab.id);
                                if (tab.id === "logs" || tab.id === "network") pollLiveState();
                              }}
                              class={`px-2.5 py-1.5 rounded-lg flex-row items-center gap-2 transition-colors duration-150 active:opacity-75 ${
                                isSelected()
                                  ? "bg-sidebar-accent border border-sidebar-border"
                                  : "border border-transparent hover:bg-hover"
                              }`}
                            >
                              <Icon
                                name={tab.icon}
                                size={14}
                                tint={isSelected() ? colors.text : colors.muted}
                              />
                              <Text
                                class={`flex-1 text-xs ${
                                  isSelected()
                                    ? "font-semibold text-sidebar-accent-foreground"
                                    : "text-sidebar-foreground"
                                }`}
                              >
                                {tab.label}
                              </Text>
                              <If when={isSelected()}>
                                <View class="w-1.5 h-1.5 rounded-full bg-primary" />
                              </If>
                            </View>
                          );
                        })}
                      </View>
                    ))}

                    <View class="flex-1" />

                    {/* Compact Xcode DeviceHub Diagnostics Summary Card */}
                    <View
                      class="p-2.5 gap-2"
                      style={{
                        backgroundColor: colors.surface,
                        borderWidth: 1,
                        borderColor: colors.border,
                        borderRadius: 11,
                        borderCurve: "continuous",
                        ...finish.card,
                      }}
                    >
                      <View class="flex-row flex-wrap gap-1">
                        <GBadge
                          label={`${state().liveFps.toFixed(1)} FPS`}
                          tone={state().liveFps >= 55 ? "up" : "warn"}
                        />
                        <GBadge label={`CPU ${(latestMetric()?.procCpu ?? 0).toFixed(0)}%`} tone="brand" />
                        <GBadge label={`PSS ${(state().latestMem.totalPssMb ?? 0).toFixed(0)}M`} tone="info" />
                        <GBadge label={`GPU ${(state().latestMem.glMb ?? 0).toFixed(0)}M`} tone="violet" />
                      </View>
                      <View class="gap-0.5 border-t border-border pt-1.5">
                        <View class="flex-row items-center justify-between gap-1">
                          <Text class="text-[11px] font-semibold text-foreground line-clamp-1 font-mono flex-1">
                            {state().connected ? state().target : "Demo Mode"}
                          </Text>
                          <View
                            role="button"
                            accessibilityLabel="Copy device identifier"
                            onPress={copyTargetIdentifier}
                            class="w-5 h-5 rounded items-center justify-center hover:bg-hover"
                          >
                            <Icon name="copy" size={11} tint={colors.muted} />
                          </View>
                        </View>
                        <Text class="text-[10px] text-muted-foreground tabular-nums">
                          {`Host PID: ${state().hostPid ?? "-"} · ${state().nproc} cores`}
                        </Text>
                      </View>
                      <GButton
                        label="Force Stop Host"
                        icon="stop"
                        variant="destructive"
                        size="xs"
                        class="w-full"
                        onPress={() => void confirmForceStop()}
                      />
                    </View>
                  </View>
                </ResizablePanel>

                {/* Center Main Content Pane */}
                <ResizablePanel minSize={320}>
                  <View class="flex-1 flex-col bg-background overflow-hidden">
                    <View class="flex-1 flex-col overflow-hidden">
                      <If when={activeTab() === "performance"}>
                        <PerformanceTab state={state} />
                      </If>
                      <If when={activeTab() === "profiler"}>
                        <CpuProfilerTab
                          state={state}
                          profile={profile}
                          onStartRecord={(dur, tid) =>
                            runAction(() => InspectorNative.startProfile(dur, 1000, tid ?? 0), `hiperf ${dur}s`)
                          }
                        />
                      </If>
                      <If when={activeTab() === "memory"}>
                        <MemoryGpuTab state={state} />
                      </If>
                      <If when={activeTab() === "network"}>
                        <NetworkTab
                          requests={networkRequests}
                          recording={networkRecording}
                          filterType={networkFilterType}
                          searchQuery={networkSearch}
                          preserveLog={networkPreserveLog}
                          onToggleRecording={() => {
                            const next = !networkRecording();
                            networkRecording.set(next);
                            if (!demoMode()) {
                              InspectorNative.setNetworkRecording(next);
                            }
                          }}
                          onSelectFilterType={(t) => networkFilterType.set(t)}
                          onSearchChange={(q) => networkSearch.set(q)}
                          onTogglePreserveLog={(v) => networkPreserveLog.set(v)}
                          onClear={() => {
                            networkRequests.set([]);
                            if (!demoMode()) InspectorNative.clearNetworkRequests();
                          }}
                        />
                      </If>
                      <If when={activeTab() === "mirror"}>
                        <MirrorPane
                          meta={mirrorMeta}
                          connected={() => state().connected}
                          liveMirror={liveMirror}
                          mirrorIntervalMs={mirrorIntervalMs}
                          onToggleLive={() => liveMirror.update((v) => !v)}
                          onIntervalChange={(ms) => mirrorIntervalMs.set(ms)}
                          onManualRefresh={() => {
                            if (!demoMode()) InspectorNative.triggerMirrorCapture();
                          }}
                          onSaveScreenshot={handleSaveScreenshot}
                          onEnterMirroring={enterMirroringMode}
                          onTap={(x, y) => runMirrorInput(() => InspectorNative.sendTap(x, y), `Tap (${x},${y})`)}
                          onLongPress={(x, y) =>
                            runMirrorInput(() => InspectorNative.sendLongPress(x, y), `Long Press (${x},${y})`)
                          }
                          onSwipe={(x1, y1, x2, y2, d) =>
                            runMirrorInput(() => InspectorNative.sendSwipe(x1, y1, x2, y2, d), "Swipe")
                          }
                          onKey={(k: MirrorKey) => runMirrorInput(() => InspectorNative.sendKey(k), `Key ${k}`)}
                          onText={(t) => runMirrorInput(() => InspectorNative.sendText(t), `Text "${t}"`)}
                        />
                      </If>
                      <If when={activeTab() === "apps"}>
                        <AppsTab
                          state={state}
                          onLaunchApp={(app: GuestApp) =>
                            runAction(() => InspectorNative.launchApp(app.module, app.ability), `Launch ${app.label}`)
                          }
                          onStopHost={() => void confirmForceStop()}
                          onRefreshApps={() => runAction(() => InspectorNative.refreshApps(), "Refresh Apps")}
                          onSetFlag={(name, value) =>
                            runAction(() => InspectorNative.setFlag(name, value), `Flag ${name}=${value}`)
                          }
                        />
                      </If>
                      <If when={activeTab() === "logs"}>
                        <LogsTab
                          logs={logs}
                          selectedTag={logTag}
                          searchQuery={logSearch}
                          onSelectTag={(tag) => {
                            logTag.set(tag);
                            pollLiveState();
                          }}
                          onSearchChange={(q) => {
                            logSearch.set(q);
                            pollLiveState();
                          }}
                          onClearLogs={() => {
                            logs.set([]);
                            if (!demoMode()) InspectorNative.clearLogs();
                          }}
                        />
                      </If>
                    </View>
                  </View>
                </ResizablePanel>

                {/* Docked Right Device Mirror Panel */}
                <ResizablePanel
                  size={310}
                  minSize={260}
                  maxSize={460}
                  fixed={true}
                  visible={activeTab() !== "mirror" && mirrorDockOpen()}
                >
                  <View class="flex-1 border-l border-border">
                    <MirrorPane
                      compact={true}
                      meta={mirrorMeta}
                      connected={() => state().connected}
                      liveMirror={liveMirror}
                      mirrorIntervalMs={mirrorIntervalMs}
                      onToggleLive={() => liveMirror.update((v) => !v)}
                      onIntervalChange={(ms) => mirrorIntervalMs.set(ms)}
                      onManualRefresh={() => {
                        if (!demoMode()) InspectorNative.triggerMirrorCapture();
                      }}
                      onSaveScreenshot={handleSaveScreenshot}
                      onEnterMirroring={enterMirroringMode}
                      onTap={(x, y) => runMirrorInput(() => InspectorNative.sendTap(x, y), `Tap (${x},${y})`)}
                      onLongPress={(x, y) =>
                        runMirrorInput(() => InspectorNative.sendLongPress(x, y), `Long Press (${x},${y})`)
                      }
                      onSwipe={(x1, y1, x2, y2, d) =>
                        runMirrorInput(() => InspectorNative.sendSwipe(x1, y1, x2, y2, d), "Swipe")
                      }
                      onKey={(k: MirrorKey) => runMirrorInput(() => InspectorNative.sendKey(k), `Key ${k}`)}
                      onText={(t) => runMirrorInput(() => InspectorNative.sendText(t), `Text "${t}"`)}
                    />
                  </View>
                </ResizablePanel>
              </ResizablePanelGroup>
            </If>
          </View>
        }
      >
        {/* Compact Floating Mirroring Window */}
        <MirroringView
          deviceName={currentDeviceModel}
          meta={mirrorMeta}
          connected={() => state().connected}
          liveMirror={liveMirror}
          pinnedOnTop={pinnedOnTop}
          onTogglePin={togglePinnedOnTop}
          onExpandToHub={exitMirroringMode}
          onToggleLive={() => liveMirror.update((v) => !v)}
          onSaveScreenshot={handleSaveScreenshot}
          onSpotlight={triggerSpotlight}
          onTap={(x, y) => runMirrorInput(() => InspectorNative.sendTap(x, y), `Tap (${x},${y})`)}
          onLongPress={(x, y) =>
            runMirrorInput(() => InspectorNative.sendLongPress(x, y), `Long Press (${x},${y})`)
          }
          onSwipe={(x1, y1, x2, y2, d) =>
            runMirrorInput(() => InspectorNative.sendSwipe(x1, y1, x2, y2, d), "Swipe")
          }
          onKey={(k: MirrorKey) => runMirrorInput(() => InspectorNative.sendKey(k), `Key ${k}`)}
          onText={(t) => runMirrorInput(() => InspectorNative.sendText(t), `Text "${t}"`)}
        />
      </If>

      {/* Command Palette (⌘K) */}
      <GCommandPalette
        open={commandOpen}
        onClose={() => commandOpen.set(false)}
        commands={commands}
      />

      {/* Animated Toast Stack Overlay */}
      <GToaster />
    </View>
  );
}

mount(() => (
  <Window
    id="main"
    title="Harmonios DeviceHub"
    titleBar={{ style: "hidden", height: 42 }}
    defaultSize={{ width: 1320, height: 840 }}
    minSize={{ width: 880, height: 580 }}
  >
    {App}
  </Window>
));
