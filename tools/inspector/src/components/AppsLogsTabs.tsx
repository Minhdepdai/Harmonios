import { Scroll, Text, View, signal } from "nsh";
import { Input } from "nsh/base";
import type { GuestApp, InspectorState, LogEntry } from "../types";

export interface AppsTabProps {
  state: () => InspectorState;
  onLaunchApp: (app: GuestApp) => void;
  onStopHost: () => void;
  onRefreshApps: () => void;
  onSetFlag: (name: string, value: string) => void;
}

const FLAG_PRESETS: { name: string; desc: string; options: string[] }[] = [
  { name: "harmonios-fast-sigtrap", desc: "ARM64 TLS fast breakpoint route", options: ["0", "1:input", "1:continuous"] },
  { name: "harmonios-performance", desc: "Render phase instrumentation mode", options: ["off", "baseline", "skip-layer-layout", "skip-layer-display"] },
  { name: "harmonios-frame-diag", desc: "Pixel hash sampling diagnostics", options: ["0", "1", "2"] },
  { name: "harmonios-skip-display", desc: "Skip displayIfNeeded during walk", options: ["0", "1"] },
];

export function AppsTab(props: AppsTabProps) {
  return (
    <Scroll class="flex-1 bg-[#090d14]" contentClass="p-4 gap-4">
      <View class="bg-[#111827] border border-slate-800 rounded-lg p-3 gap-3">
        <View class="flex-row items-center justify-between">
          <View>
            <Text class="text-sm font-semibold text-slate-100">Installed Harmonios Guest Modules</Text>
            <Text class="text-[11px] text-slate-400">
              {`Bundle: ${props.state().bundle} · Host PID: ${props.state().hostPid ?? "stopped"} · ${props.state().apps.length} modules`}
            </Text>
          </View>
          <View class="flex-row gap-2">
            <View
              role="button"
              onPress={props.onRefreshApps}
              class="px-2.5 py-1.5 rounded bg-slate-800 border border-slate-700 active:bg-slate-700"
            >
              <Text class="text-xs text-slate-200">Refresh</Text>
            </View>
            <View
              role="button"
              onPress={props.onStopHost}
              class="px-2.5 py-1.5 rounded bg-rose-600/20 border border-rose-500/60 active:bg-rose-600/40"
            >
              <Text class="text-xs font-medium text-rose-300">Force Stop Host</Text>
            </View>
          </View>
        </View>

        <View class="flex-row flex-wrap gap-2.5">
          <Each of={props.state().apps} key={(a) => a.module}>
            {(app) => (
              <View class="w-60 bg-[#0b0f17] border border-slate-800 rounded-lg p-3 gap-2">
                <View class="flex-row items-center justify-between">
                  <Text class="text-xs font-semibold text-slate-100 line-clamp-1">{app().label}</Text>
                  <View class={`px-1.5 py-0.5 rounded ${app().kind === "guest" ? "bg-blue-500/20" : "bg-slate-700"}`}>
                    <Text class={`text-[10px] ${app().kind === "guest" ? "text-blue-300" : "text-slate-300"}`}>
                      {app().kind}
                    </Text>
                  </View>
                </View>
                <Text class="text-[10px] text-slate-500 line-clamp-1">{app().module}</Text>
                <View
                  role="button"
                  onPress={() => props.onLaunchApp(app())}
                  class="items-center py-1.5 rounded bg-blue-600 active:bg-blue-500"
                >
                  <Text class="text-xs font-medium text-white">Launch</Text>
                </View>
              </View>
            )}
          </Each>
        </View>
      </View>

      {/* Runtime Control Flags */}
      <View class="bg-[#111827] border border-slate-800 rounded-lg p-3 gap-3">
        <View>
          <Text class="text-sm font-semibold text-slate-100">Runtime Control Flags</Text>
          <Text class="text-[11px] text-slate-400">
            Written to /data/storage/el2/base/files/ (takes effect on next cold host start)
          </Text>
        </View>
        <View class="gap-2">
          {FLAG_PRESETS.map((preset) => (
            <View class="flex-row items-center justify-between bg-[#0b0f17] border border-slate-800 rounded p-2.5">
              <View class="gap-0.5">
                <Text class="text-xs font-semibold text-slate-200">{preset.name}</Text>
                <Text class="text-[11px] text-slate-500">
                  {`${preset.desc} · Current: ${props.state().flags[preset.name] ?? "(unset)"}`}
                </Text>
              </View>
              <View class="flex-row gap-1.5">
                {preset.options.map((opt) => (
                  <View
                    role="button"
                    onPress={() => props.onSetFlag(preset.name, opt)}
                    class={`px-2 py-1 rounded border ${props.state().flags[preset.name] === opt ? "bg-emerald-500/20 border-emerald-500" : "bg-slate-900 border-slate-700"}`}
                  >
                    <Text class={`text-[11px] ${props.state().flags[preset.name] === opt ? "text-emerald-300" : "text-slate-300"}`}>
                      {opt}
                    </Text>
                  </View>
                ))}
              </View>
            </View>
          ))}
        </View>
      </View>
    </Scroll>
  );
}

export interface LogsTabProps {
  logs: () => LogEntry[];
  selectedTag: () => string;
  searchQuery: () => string;
  onSelectTag: (tag: string) => void;
  onSearchChange: (q: string) => void;
  onClearLogs: () => void;
}

const LOG_TAGS = [
  "All",
  "HarmoniosClock",
  "HarmoniosScene",
  "HarmoniosGpuAudit",
  "HarmoniosRender",
  "HarmoniosRefresh",
  "HarmoniosPerf",
];

export function LogsTab(props: LogsTabProps) {
  const paused = signal(false);

  const visibleLogs = () => {
    const q = props.searchQuery().trim().toLowerCase();
    const tag = props.selectedTag();
    return props.logs().filter((row) => {
      if (tag !== "All" && row.tag !== tag) return false;
      if (q && !row.msg.toLowerCase().includes(q) && !row.tag.toLowerCase().includes(q)) return false;
      return true;
    });
  };

  return (
    <View class="flex-1 flex-col bg-[#090d14] p-4 gap-3">
      {/* Filter Toolbar */}
      <View class="flex-col bg-[#111827] border border-slate-800 rounded-lg p-2.5 gap-2">
        <View class="flex-row flex-wrap items-center gap-1">
          {LOG_TAGS.map((tag) => (
            <View
              role="button"
              onPress={() => props.onSelectTag(tag)}
              class={`px-2 py-1 rounded border ${props.selectedTag() === tag ? "bg-blue-600/30 border-blue-500" : "bg-slate-900 border-slate-700"}`}
            >
              <Text class={`text-[11px] ${props.selectedTag() === tag ? "text-blue-300" : "text-slate-400"}`}>
                {tag.replace("Harmonios", "") || "All"}
              </Text>
            </View>
          ))}
        </View>

        <View class="flex-row items-center gap-2">
          <Input
            value={props.searchQuery()}
            placeholder="Filter logs..."
            onChange={(e) => props.onSearchChange(e.value)}
            class="flex-1 min-w-0 h-7 px-2 rounded bg-[#070a10] border border-slate-700 text-xs text-slate-200"
          />
          <View
            role="button"
            onPress={() => paused.update((v) => !v)}
            class="px-2 py-1 rounded bg-slate-800 border border-slate-700"
          >
            <Text class="text-[11px] text-slate-300">{paused() ? "Resume" : "Pause"}</Text>
          </View>
          <View
            role="button"
            onPress={props.onClearLogs}
            class="px-2 py-1 rounded bg-slate-800 border border-slate-700"
          >
            <Text class="text-[11px] text-slate-300">Clear</Text>
          </View>
        </View>
      </View>

      {/* Log Console */}
      <Scroll class="flex-1 bg-[#070a10] border border-slate-800 rounded-lg" contentClass="p-2.5 gap-1">
        <If
          when={visibleLogs().length > 0}
          else={<Text class="text-xs text-slate-500 p-4">No matching hilog entries yet.</Text>}
        >
          <Each of={visibleLogs().slice(-150)} key={(row, idx) => `${idx}-${row.ts}-${row.tid}`}>
            {(row) => (
              <View class="flex-row items-start gap-2 py-0.5 border-b border-slate-900">
                <Text class="w-24 text-[10px] text-slate-500">{row().ts.slice(6)}</Text>
                <Text class={`w-4 text-[10px] font-bold ${row().level === "E" ? "text-rose-400" : row().level === "W" ? "text-amber-400" : "text-emerald-400"}`}>
                  {row().level}
                </Text>
                <Text class="w-28 text-[10px] text-cyan-400 line-clamp-1">
                  {row().tag.replace("Harmonios", "")}
                </Text>
                <Text class="flex-1 text-[11px] text-slate-200">{row().msg}</Text>
              </View>
            )}
          </Each>
        </If>
      </Scroll>
    </View>
  );
}
