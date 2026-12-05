import { Text, View, cleanup, effect, mount, signal } from "nsh";
import {
  ResizablePanel,
  ResizablePanelGroup,
  TitleBar as WindowTitleBar,
  Toolbar,
  ToolbarGroup,
  ToolbarSeparator,
} from "nsh/base";
import { Window, isAvailable as hasWindow, titleBar } from "nsh/desktop";
import { InspectorNative } from "harmonios-inspector-native";
import { AppsTab, LogsTab } from "./src/components/AppsLogsTabs";
import { CpuProfilerTab } from "./src/components/CpuProfilerTab";
import { DevicePicker, type DeviceCandidate } from "./src/components/DevicePicker";
import { MemoryGpuTab } from "./src/components/MemoryGpuTab";
import { MirrorPane } from "./src/components/MirrorPane";
import { PerformanceTab } from "./src/components/PerformanceTab";
import {
  createDemoProfile,
  createDemoState,
  type GuestApp,
  type InspectorState,
  type LogEntry,
  type ProfilerResult,
  type TabId,
} from "./src/types";
import {
  GBadge,
  GButton,
  GLogo,
  GSwitch,
  GTabs,
  GToaster,
  isDark,
  pushToast,
  toggleAppearance,
} from "./src/ui";

const TABS: { id: TabId; label: string; group: string }[] = [
  { id: "performance", label: "Performance", group: "Telemetry" },
  { id: "profiler", label: "CPU Profiler", group: "Telemetry" },
  { id: "memory", label: "Memory & GPU", group: "Telemetry" },
  { id: "mirror", label: "Screen Mirror", group: "Device" },
  { id: "apps", label: "Apps & Flags", group: "Device" },
  { id: "logs", label: "Logs", group: "Device" },
];

function safeJson<T>(raw: string, fallback: T): T {
  try {
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

export function App() {
  // Always land on the Device Picker first
  const screen = signal<"picker" | "inspector">("picker");
  const demoMode = signal(false);

  // Device picker state
  const devices = signal<DeviceCandidate[]>([]);
  const hdcPath = signal("auto-detect");
  const scanning = signal(false);
  const pickerStatus = signal("");

  // Inspector state
  const activeTab = signal<TabId>("performance");
  const state = signal<InspectorState>(createDemoState());
  const profile = signal<ProfilerResult | null>(null);
  const logs = signal<LogEntry[]>([]);
  const paused = signal(false);
  const sidebarOpen = signal(true);
  const mirrorDocked = signal(true);
  const liveMirror = signal(true);
  const mirrorSeq = signal(1);
  const logTag = signal("All");
  const logSearch = signal("");
  const lastFetchedProfileAt = signal("");

  const scanDevices = () => {
    scanning.set(true);
    pickerStatus.set("Scanning connected HarmonyOS devices...");
    try {
      const resp = safeJson<{ hdcPath?: string; devices?: DeviceCandidate[] }>(
        InspectorNative.listDevices(),
        { hdcPath: "hdc", devices: [] },
      );
      hdcPath.set(resp.hdcPath || "hdc");
      const list = resp.devices ?? [];
      devices.set(list);
      pickerStatus.set(
        list.length > 0
          ? `Found ${list.length} device${list.length > 1 ? "s" : ""}. Select one to inspect.`
          : "No devices detected via HDC. Connect via USB or hdc tconn below.",
      );
    } catch (err) {
      pickerStatus.set(`HDC scan error: ${String(err)}`);
    } finally {
      scanning.set(false);
    }
  };

  const connectAddress = (addr: string) => {
    pickerStatus.set(`Connecting to ${addr}...`);
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InspectorNative.connectAddress(addr),
      { ok: false, message: "invalid response" },
    );
    pickerStatus.set(res.ok ? `Connected ${addr}` : `Connect failed: ${res.message || "unknown"}`);
    pushToast({
      title: res.ok ? `Connected ${addr}` : `Failed to connect ${addr}`,
      description: res.message,
      tone: res.ok ? "success" : "error",
    });
    scanDevices();
  };

  const enterDevice = (target: string) => {
    demoMode.set(false);
    profile.set(null);
    logs.set([]);
    lastFetchedProfileAt.set("");
    const res = safeJson<{ ok?: boolean; target?: string; mirrorBaseUrl?: string }>(
      InspectorNative.selectDevice(target),
      { ok: false },
    );
    if (res.ok) {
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
  };

  const leaveDevice = () => {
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
        { logs: [] },
      );
      if (Array.isArray(lg.logs)) logs.set(lg.logs);
    }
  };

  effect(() => {
    scanDevices();
    const pollTimer = setInterval(() => {
      pollLiveState();
    }, 1000);
    const mirrorTimer = setInterval(() => {
      if (
        screen() === "inspector" &&
        !demoMode() &&
        !paused() &&
        liveMirror() &&
        state().connected &&
        (mirrorDocked() || activeTab() === "mirror")
      ) {
        mirrorSeq.update((n) => n + 1);
      }
    }, 750);
    cleanup(() => {
      clearInterval(pollTimer);
      clearInterval(mirrorTimer);
    });
  });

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

  const latestMetric = () => {
    const hist = state().metricsHistory;
    return hist.length > 0 ? hist[hist.length - 1]! : null;
  };

  const titleContent = () => (
    <View
      style={{ height: (hasWindow ? titleBar().height : 0) || 44 }}
      class="flex-1 flex-row items-center justify-between px-3 gap-2"
    >
      <View class="flex-row items-center gap-2">
        <GLogo size={22} />
        <Text class="text-xs font-semibold text-foreground">Harmonios Inspector</Text>
        <If when={screen() === "inspector"}>
          <GBadge
            label={state().connected ? `Live · ${state().target}` : "Demo / Offline"}
            tone={state().connected ? "up" : "warn"}
            dot={true}
          />
          <Text class="text-[11px] text-muted-foreground">{`PID ${state().hostPid ?? "-"}`}</Text>
        </If>
      </View>

      <Toolbar class="flex-row items-center gap-1.5">
        <If when={screen() === "inspector"}>
          <ToolbarGroup class="flex-row items-center gap-1.5">
            <GBadge
              label={`${state().liveFps.toFixed(1)} FPS`}
              tone={state().liveFps >= 55 ? "up" : "warn"}
            />
            <GBadge label={`CPU ${(latestMetric()?.procCpu ?? 0).toFixed(0)}%`} tone="brand" />
            <GBadge label={`PSS ${(state().latestMem.totalPssMb ?? 0).toFixed(0)}M`} tone="info" />
            <GBadge label={`GPU ${(state().latestMem.glMb ?? 0).toFixed(0)}M`} tone="violet" />
            <ToolbarSeparator class="w-px h-4 bg-border mx-0.5" />
            <GSwitch checked={!paused()} label={paused() ? "Paused" : "Live"} onChange={(v) => paused.set(!v)} />
            <GButton
              label={sidebarOpen() ? "Hide Nav" : "Show Nav"}
              variant="ghost"
              size="xs"
              onPress={() => sidebarOpen.update((v) => !v)}
            />
            <GButton
              label={mirrorDocked() ? "Hide Mirror" : "Show Mirror"}
              variant="outline"
              size="xs"
              onPress={() => mirrorDocked.update((v) => !v)}
            />
            <GButton label="Switch Device" variant="secondary" size="xs" onPress={leaveDevice} />
          </ToolbarGroup>
          <ToolbarSeparator class="w-px h-4 bg-border mx-0.5" />
        </If>
        <GButton
          label={isDark() ? "Light" : "Dark"}
          variant="ghost"
          size="xs"
          onPress={toggleAppearance}
        />
      </Toolbar>
    </View>
  );

  return (
    <View class="flex-1 flex-col bg-background text-foreground">
      {/* Gallery-style integrated macOS TitleBar (falls back cleanly to top bar in headless tests) */}
      <If
        when={hasWindow}
        else={
          <View class="bg-card border-b border-border flex-row flex-wrap items-center">
            {titleContent()}
          </View>
        }
      >
        <WindowTitleBar class="bg-card border-b border-border">
          {titleContent()}
        </WindowTitleBar>
      </If>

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
        {/* Gallery-style Resizable 3-Pane Shell: Sidebar | Main Tabs + Content | Docked Mirror */}
        <ResizablePanelGroup
          axis="horizontal"
          class="flex-1"
          handleClass="w-1 bg-border hover:bg-primary/60"
        >
          {/* Left Navigation Sidebar */}
          <ResizablePanel size={200} minSize={160} maxSize={280} fixed={true} visible={sidebarOpen()}>
            <View testID="inspector-sidebar" class="flex-1 flex-col bg-sidebar border-r border-sidebar-border p-2.5 gap-3">
              {["Telemetry", "Device"].map((group) => (
                <View class="gap-1">
                  <Text class="text-[10px] font-semibold uppercase tracking-wider text-muted-foreground px-2 py-1">
                    {group}
                  </Text>
                  {TABS.filter((t) => t.group === group).map((tab) => (
                    <View
                      role="button"
                      onPress={() => {
                        activeTab.set(tab.id);
                        if (tab.id === "logs") pollLiveState();
                      }}
                      class={`px-2.5 py-1.5 rounded-lg flex-row items-center justify-between ${
                        activeTab() === tab.id
                          ? "bg-sidebar-accent border border-sidebar-border"
                          : "hover:bg-accent/50"
                      }`}
                    >
                      <Text
                        class={`text-xs ${
                          activeTab() === tab.id
                            ? "font-semibold text-sidebar-accent-foreground"
                            : "text-sidebar-foreground"
                        }`}
                      >
                        {tab.label}
                      </Text>
                      <If when={activeTab() === tab.id}>
                        <View class="w-1.5 h-1.5 rounded-full bg-primary" />
                      </If>
                    </View>
                  ))}
                </View>
              ))}

              <View class="flex-1" />

              {/* Compact Device Card at Bottom of Sidebar */}
              <View class="bg-card border border-border rounded-xl p-2.5 gap-1.5">
                <Text class="text-[11px] font-semibold text-foreground line-clamp-1">
                  {state().connected ? state().target : "Demo Mode"}
                </Text>
                <Text class="text-[10px] text-muted-foreground">
                  {`Host PID: ${state().hostPid ?? "-"} · ${state().nproc} cores`}
                </Text>
                <GButton
                  label="Force Stop Host"
                  variant="destructive"
                  size="xs"
                  class="w-full"
                  onPress={() => runAction(() => InspectorNative.stopHost(), "Force Stop Host")}
                />
              </View>
            </View>
          </ResizablePanel>

          {/* Center Main Content Pane with nsh/base Tabs strip */}
          <ResizablePanel minSize={320}>
            <View class="flex-1 flex-col bg-background overflow-hidden">
              <View testID="inspector-tabs" class="px-3 py-1.5 bg-card border-b border-border">
                <GTabs
                  items={TABS}
                  active={activeTab}
                  onSelect={(id) => {
                    activeTab.set(id);
                    if (id === "logs") pollLiveState();
                  }}
                />
              </View>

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
                <If when={activeTab() === "mirror"}>
                  <MirrorPane
                    mirrorBaseUrl={() => state().mirror.baseUrl ?? ""}
                    connected={() => state().connected}
                    frameWidth={() => state().mirror.width}
                    frameHeight={() => state().mirror.height}
                    liveMirror={liveMirror}
                    mirrorSeq={mirrorSeq}
                    onToggleLive={() => liveMirror.update((v) => !v)}
                    onManualRefresh={() => mirrorSeq.update((n) => n + 1)}
                    onTap={(x, y) => runAction(() => InspectorNative.sendTap(x, y), `Tap (${x}, ${y})`)}
                    onSwipe={(x1, y1, x2, y2, dur) =>
                      runAction(() => InspectorNative.sendSwipe(x1, y1, x2, y2, dur), "Swipe")
                    }
                    onKey={(key) => runAction(() => InspectorNative.sendKey(key), `Key ${key}`)}
                    onText={(text) => runAction(() => InspectorNative.sendText(text), `Text "${text}"`)}
                  />
                </If>
                <If when={activeTab() === "apps"}>
                  <AppsTab
                    state={state}
                    onLaunchApp={(app: GuestApp) =>
                      runAction(() => InspectorNative.launchApp(app.module, app.ability), `Launch ${app.label}`)
                    }
                    onStopHost={() => runAction(() => InspectorNative.stopHost(), "Force Stop Host")}
                    onRefreshApps={() => runAction(() => InspectorNative.refreshApps(), "Refresh Apps")}
                    onSetFlag={(name, value) =>
                      runAction(() => InspectorNative.setFlag(name, value), `Set ${name}=${value}`)
                    }
                  />
                </If>
                <If when={activeTab() === "logs"}>
                  <LogsTab
                    logs={logs}
                    selectedTag={logTag}
                    searchQuery={logSearch}
                    onSelectTag={(t) => {
                      logTag.set(t);
                      pollLiveState();
                    }}
                    onSearchChange={(q) => logSearch.set(q)}
                    onClearLogs={() => {
                      logs.set([]);
                      if (!demoMode()) InspectorNative.clearLogs();
                    }}
                  />
                </If>
              </View>
            </View>
          </ResizablePanel>

          {/* Right Resizable Docked Live Mirror Pane */}
          <ResizablePanel
            size={288}
            minSize={240}
            maxSize={420}
            fixed={true}
            visible={mirrorDocked() && activeTab() !== "mirror"}
          >
            <MirrorPane
              mirrorBaseUrl={() => state().mirror.baseUrl ?? ""}
              connected={() => state().connected}
              frameWidth={() => state().mirror.width}
              frameHeight={() => state().mirror.height}
              liveMirror={liveMirror}
              mirrorSeq={mirrorSeq}
              compact={true}
              onToggleLive={() => liveMirror.update((v) => !v)}
              onManualRefresh={() => mirrorSeq.update((n) => n + 1)}
              onTap={(x, y) => runAction(() => InspectorNative.sendTap(x, y), `Tap (${x}, ${y})`)}
              onSwipe={(x1, y1, x2, y2, dur) =>
                runAction(() => InspectorNative.sendSwipe(x1, y1, x2, y2, dur), "Swipe")
              }
              onKey={(key) => runAction(() => InspectorNative.sendKey(key), `Key ${key}`)}
              onText={(text) => runAction(() => InspectorNative.sendText(text), `Text "${text}"`)}
            />
          </ResizablePanel>
        </ResizablePanelGroup>
      </If>

      {/* Gallery-style Toast Notifications Overlay */}
      <GToaster />
    </View>
  );
}

mount(() => <Window id="main">{App}</Window>);
