import { Text, View, cleanup, effect, mount, setColorScheme, signal } from "nsh";
import { Window } from "nsh/desktop";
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

const TABS: { id: TabId; label: string }[] = [
  { id: "performance", label: "Performance" },
  { id: "profiler", label: "CPU Profiler" },
  { id: "memory", label: "Memory & GPU" },
  { id: "mirror", label: "Screen Mirror" },
  { id: "apps", label: "Apps & Flags" },
  { id: "logs", label: "Logs" },
];

function safeJson<T>(raw: string, fallback: T): T {
  try {
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

export function App() {
  setColorScheme("dark");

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
  const mirrorDocked = signal(true);
  const liveMirror = signal(true);
  const mirrorSeq = signal(1);
  const logTag = signal("All");
  const logSearch = signal("");
  const statusBanner = signal("Connected via embedded Rust HDC backend");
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
          ? `Found ${list.length} device${list.length > 1 ? "s" : ""}. Select one to start inspecting.`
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
      statusBanner.set(`Inspecting ${target} (embedded Rust backend)`);
      pollLiveState();
      screen.set("inspector");
    } else {
      pickerStatus.set(`Failed to attach to ${target}`);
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
    statusBanner.set("Demo Mode — click Switch Device to attach to real hardware");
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

  // Scan devices on initial mount; run live polling while inspecting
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
      statusBanner.set(`Demo mode: ${label}`);
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(fn(), { ok: false });
    statusBanner.set(`${label}: ${res.message || (res.ok ? "ok" : "failed")}`);
    pollLiveState();
  };

  const latestMetric = () => {
    const hist = state().metricsHistory;
    return hist.length > 0 ? hist[hist.length - 1]! : null;
  };

  return (
    <View class="flex-1 flex-col bg-[#090d14] text-slate-100">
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
        <View class="flex-1 flex-col">
          {/* Top DevTools Header Bar */}
          <View class="flex-row flex-wrap items-center justify-between px-3 py-2 bg-[#0f1623] border-b border-slate-800 gap-2">
            <View class="flex-row flex-wrap items-center gap-2">
              <View class="px-2 py-1 rounded bg-blue-600/20 border border-blue-500/50">
                <Text class="text-xs font-bold text-blue-300">Harmonios Inspector</Text>
              </View>
              <View class={`flex-row items-center gap-1.5 px-2 py-0.5 rounded-full border ${state().connected ? "bg-emerald-500/15 border-emerald-500/50" : "bg-amber-500/15 border-amber-500/50"}`}>
                <View class={`w-2 h-2 rounded-full ${state().connected ? "bg-emerald-400" : "bg-amber-400"}`} />
                <Text class={`text-[11px] font-medium ${state().connected ? "text-emerald-300" : "text-amber-300"}`}>
                  {state().connected ? `Live · ${state().target}` : "Demo / Offline"}
                </Text>
              </View>
              <Text class="text-[11px] text-slate-400">
                {`PID ${state().hostPid ?? "-"}`}
              </Text>
              <View
                role="button"
                onPress={leaveDevice}
                class="px-2 py-0.5 rounded bg-slate-800 border border-slate-700 active:bg-slate-700"
              >
                <Text class="text-[11px] text-slate-200">Switch Device</Text>
              </View>
            </View>

            {/* Quick Live Telemetry Pills */}
            <View class="flex-row flex-wrap items-center gap-2">
              <View class="px-2 py-0.5 rounded bg-slate-900 border border-slate-800">
                <Text class={`text-[11px] font-semibold ${state().liveFps >= 55 ? "text-emerald-400" : "text-amber-300"}`}>
                  {`${state().liveFps.toFixed(1)} FPS`}
                </Text>
              </View>
              <View class="px-2 py-0.5 rounded bg-slate-900 border border-slate-800">
                <Text class="text-[11px] font-semibold text-cyan-300">
                  {`CPU ${(latestMetric()?.procCpu ?? 0).toFixed(0)}%`}
                </Text>
              </View>
              <View class="px-2 py-0.5 rounded bg-slate-900 border border-slate-800">
                <Text class="text-[11px] font-semibold text-sky-300">
                  {`PSS ${(state().latestMem.totalPssMb ?? 0).toFixed(0)}M`}
                </Text>
              </View>
              <View class="px-2 py-0.5 rounded bg-slate-900 border border-slate-800">
                <Text class="text-[11px] font-semibold text-purple-300">
                  {`GPU ${(state().latestMem.glMb ?? 0).toFixed(0)}M`}
                </Text>
              </View>

              <View
                role="button"
                onPress={() => paused.update((v) => !v)}
                class={`px-2 py-1 rounded border ${paused() ? "bg-amber-500/20 border-amber-500" : "bg-slate-800 border-slate-700"}`}
              >
                <Text class={`text-[11px] ${paused() ? "text-amber-300" : "text-slate-200"}`}>
                  {paused() ? "Paused" : "Live"}
                </Text>
              </View>

              <View
                role="button"
                onPress={() => mirrorDocked.update((v) => !v)}
                class={`px-2 py-1 rounded border ${mirrorDocked() ? "bg-cyan-500/20 border-cyan-500/60" : "bg-slate-800 border-slate-700"}`}
              >
                <Text class={`text-[11px] ${mirrorDocked() ? "text-cyan-300" : "text-slate-300"}`}>
                  {mirrorDocked() ? "Hide Mirror" : "Show Mirror"}
                </Text>
              </View>
            </View>
          </View>

          {/* Flutter-DevTools Navigation Tab Bar */}
          <View class="flex-row flex-wrap items-center justify-between px-3 bg-[#0c111b] border-b border-slate-800 gap-1">
            <View class="flex-1 flex-row flex-wrap items-center gap-1">
              {TABS.map((tab) => (
                <View
                  role="button"
                  onPress={() => {
                    activeTab.set(tab.id);
                    if (tab.id === "logs") pollLiveState();
                  }}
                  class={`px-2.5 py-2 border-b-2 ${activeTab() === tab.id ? "border-blue-500 bg-blue-500/10" : "border-transparent"}`}
                >
                  <Text class={`text-xs font-medium ${activeTab() === tab.id ? "text-blue-300" : "text-slate-400"}`}>
                    {tab.label}
                  </Text>
                </View>
              ))}
            </View>
            <Text class="text-[11px] text-slate-500 line-clamp-1">
              {statusBanner()}
            </Text>
          </View>

          {/* Main Content + Docked Live Screen Mirror */}
          <View class="flex-1 flex-row overflow-hidden">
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

            {/* Right Docked Live Mirror Sidebar */}
            <If when={mirrorDocked() && activeTab() !== "mirror"}>
              <View class="w-72 flex-col">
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
              </View>
            </If>
          </View>
        </View>
      </If>
    </View>
  );
}

mount(() => <Window id="main">{App}</Window>);
