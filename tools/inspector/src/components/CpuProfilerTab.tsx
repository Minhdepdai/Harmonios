import { Canvas, Scroll, Text, View, signal } from "nsh";
import { CATEGORY_COLORS, drawFlameChart, hitTestFlameRect } from "../charts";
import type { FlameRect, InspectorState, ProfilerResult } from "../types";

export interface CpuProfilerTabProps {
  state: () => InspectorState;
  profile: () => ProfilerResult | null;
  onStartRecord: (duration: number, tid: number | null) => void;
}

export function CpuProfilerTab(props: CpuProfilerTabProps) {
  const duration = signal(5);
  const selectedTid = signal<number | null>(null);
  const viewMode = signal<"bottomUp" | "topDown">("bottomUp");
  const selectedRect = signal<FlameRect | null>(null);
  const zoomRange = signal<{ x0: number; x1: number }>({ x0: 0, x1: 1 });
  const flameWidth = signal(700);

  const isBusy = () => {
    const s = props.state().profiler.status;
    return s === "recording" || s === "analyzing";
  };

  const hotspots = () => {
    const p = props.profile();
    if (!p) return [];
    return viewMode() === "bottomUp" ? p.bottomUp : p.topDown;
  };

  const handleFlamePress = (x: number, y: number) => {
    const p = props.profile();
    if (!p) return;
    const z = zoomRange();
    const hit = hitTestFlameRect(x, y, flameWidth(), p.flame, z.x0, z.x1);
    if (!hit) return;
    if (selectedRect() && selectedRect()!.name === hit.name && selectedRect()!.depth === hit.depth && selectedRect()!.x0 === hit.x0) {
      // Second click zooms into subtree
      zoomRange.set({ x0: hit.x0, x1: hit.x1 });
    } else {
      selectedRect.set(hit);
    }
  };

  return (
    <Scroll class="flex-1 bg-[#090d14]" contentClass="p-4 gap-4">
      {/* Control Bar */}
      <View class="flex-row flex-wrap items-center justify-between gap-2 bg-[#111827] border border-slate-800 rounded-lg p-3">
        <View class="flex-row items-center gap-2">
          <View
            role="button"
            onPress={() => {
              if (!isBusy()) {
                zoomRange.set({ x0: 0, x1: 1 });
                selectedRect.set(null);
                props.onStartRecord(duration(), selectedTid());
              }
            }}
            class={`px-3 py-1.5 rounded font-medium ${isBusy() ? "bg-rose-600/40 border border-rose-500" : "bg-rose-600 active:bg-rose-500"}`}
          >
            <Text class="text-xs font-semibold text-white">
              {props.state().profiler.status === "recording"
                ? `Recording ${props.state().profiler.elapsedSec.toFixed(1)}s / ${props.state().profiler.duration}s...`
                : props.state().profiler.status === "analyzing"
                  ? "Symbolicating & Building Flame Chart..."
                  : `Record CPU Profile (${duration()}s)`}
            </Text>
          </View>

          {/* Duration selector */}
          <View class="flex-row items-center gap-1">
            {[3, 5, 10].map((sec) => (
              <View
                role="button"
                onPress={() => duration.set(sec)}
                class={`px-2 py-1 rounded border ${duration() === sec ? "bg-blue-600/30 border-blue-500" : "bg-slate-900 border-slate-700"}`}
              >
                <Text class={`text-[11px] ${duration() === sec ? "text-blue-300" : "text-slate-400"}`}>
                  {`${sec}s`}
                </Text>
              </View>
            ))}
          </View>

          {/* Thread scope selector */}
          <View class="flex-row items-center gap-1 ml-2">
            <View
              role="button"
              onPress={() => selectedTid.set(null)}
              class={`px-2 py-1 rounded border ${selectedTid() === null ? "bg-cyan-500/20 border-cyan-500/60" : "bg-slate-900 border-slate-700"}`}
            >
              <Text class={`text-[11px] ${selectedTid() === null ? "text-cyan-300" : "text-slate-400"}`}>
                All Threads
              </Text>
            </View>
            <Each of={props.state().threads.slice(0, 3)} key={(t) => t.tid}>
              {(t) => (
                <View
                  role="button"
                  onPress={() => selectedTid.set(t().tid)}
                  class={`px-2 py-1 rounded border ${selectedTid() === t().tid ? "bg-cyan-500/20 border-cyan-500/60" : "bg-slate-900 border-slate-700"}`}
                >
                  <Text class={`text-[11px] ${selectedTid() === t().tid ? "text-cyan-300" : "text-slate-400"}`}>
                    {`${t().name.slice(0, 12)} (${t().tid})`}
                  </Text>
                </View>
              )}
            </Each>
          </View>
        </View>

        <View class="flex-row items-center gap-2">
          <If when={props.state().profiler.error}>
            <Text class="text-xs text-rose-400">{props.state().profiler.error}</Text>
          </If>
          <If when={props.profile()}>
            {(p) => (
              <Text class="text-xs text-slate-400">
                {`${p().totalSamples} samples · ${p().recordedAt ?? ""} · ${p().frequency ?? 1000} Hz`}
              </Text>
            )}
          </If>
        </View>
      </View>

      {/* Subsystem Category Distribution */}
      <If when={props.profile()}>
        {(p) => (
          <View class="bg-[#111827] border border-slate-800 rounded-lg p-3 gap-2">
            <View class="flex-row items-center justify-between">
              <Text class="text-xs font-semibold text-slate-200">Subsystem Attribution</Text>
              <View class="flex-row items-center gap-3">
                <Text class="text-[11px] text-blue-400">{`Harmonios: ${p().categories.harmonios ?? 0}%`}</Text>
                <Text class="text-[11px] text-purple-400">{`iOS Guest: ${p().categories.ios ?? 0}%`}</Text>
                <Text class="text-[11px] text-amber-400">{`Vulkan/GPU: ${p().categories.gpu ?? 0}%`}</Text>
                <Text class="text-[11px] text-slate-400">{`System: ${p().categories.system ?? 0}%`}</Text>
              </View>
            </View>
            <View class="h-3 flex-row rounded overflow-hidden bg-slate-900">
              <View style={{ flexGrow: Math.max(0.1, p().categories.harmonios ?? 0), backgroundColor: CATEGORY_COLORS.harmonios }} />
              <View style={{ flexGrow: Math.max(0.1, p().categories.ios ?? 0), backgroundColor: CATEGORY_COLORS.ios }} />
              <View style={{ flexGrow: Math.max(0.1, p().categories.gpu ?? 0), backgroundColor: CATEGORY_COLORS.gpu }} />
              <View style={{ flexGrow: Math.max(0.1, p().categories.system ?? 0), backgroundColor: CATEGORY_COLORS.system }} />
            </View>
          </View>
        )}
      </If>

      {/* Interactive Flame / Icicle Chart */}
      <View class="bg-[#111827] border border-slate-800 rounded-lg p-3 gap-2">
        <View class="flex-row items-center justify-between">
          <View class="flex-row items-center gap-2">
            <Text class="text-sm font-semibold text-slate-100">CPU Flame Chart (Top-Down Call Tree)</Text>
            <Text class="text-[11px] text-slate-500">Click frame to inspect · Click again to zoom</Text>
          </View>
          <If when={zoomRange().x0 > 0 || zoomRange().x1 < 1}>
            <View
              role="button"
              onPress={() => zoomRange.set({ x0: 0, x1: 1 })}
              class="px-2 py-1 rounded bg-slate-800 border border-slate-700"
            >
              <Text class="text-[11px] text-cyan-300">Reset Zoom</Text>
            </View>
          </If>
        </View>

        <View
          class="h-72 rounded overflow-hidden border border-slate-800"
          onLayout={(e) => flameWidth.set(e.bounds.size.width)}
          onPress={(e) => handleFlamePress(e.position.x, e.position.y)}
        >
          <Canvas
            class="flex-1"
            draw={(cx, size) =>
              drawFlameChart(
                cx,
                size,
                props.profile()?.flame ?? [],
                selectedRect(),
                zoomRange().x0,
                zoomRange().x1,
              )
            }
          />
        </View>

        {/* Selected Frame Inspector Card */}
        <If when={selectedRect()}>
          {(sel) => (
            <View class="flex-row items-center justify-between bg-[#0b0f17] border border-cyan-500/40 rounded p-2.5">
              <View class="flex-1 gap-0.5 pr-3">
                <Text class="text-xs font-semibold text-cyan-300">{sel().name}</Text>
                <Text class="text-[11px] text-slate-400">
                  {`Image: ${sel().image} · Category: ${sel().category} · Depth: ${sel().depth}`}
                </Text>
              </View>
              <View class="flex-row items-center gap-4">
                <View class="items-end">
                  <Text class="text-xs font-bold text-slate-100">{`${sel().pct.toFixed(2)}%`}</Text>
                  <Text class="text-[10px] text-slate-500">{`Total (${sel().samples})`}</Text>
                </View>
                <View class="items-end">
                  <Text class="text-xs font-bold text-amber-300">{`${sel().selfPct.toFixed(2)}%`}</Text>
                  <Text class="text-[10px] text-slate-500">{`Self (${sel().selfSamples})`}</Text>
                </View>
                <View
                  role="button"
                  onPress={() => zoomRange.set({ x0: sel().x0, x1: sel().x1 })}
                  class="px-2 py-1 rounded bg-cyan-500/20 border border-cyan-500/50"
                >
                  <Text class="text-[11px] text-cyan-300">Zoom</Text>
                </View>
              </View>
            </View>
          )}
        </If>
      </View>

      {/* Bottom-Up / Top-Down Hotspots + Thread Samples */}
      <View class="flex-row gap-3">
        <View class="flex-1 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-2">
          <View class="flex-row items-center justify-between">
            <Text class="text-sm font-semibold text-slate-100">Function Hotspots</Text>
            <View class="flex-row gap-1">
              <View
                role="button"
                onPress={() => viewMode.set("bottomUp")}
                class={`px-2 py-1 rounded border ${viewMode() === "bottomUp" ? "bg-blue-600/30 border-blue-500" : "bg-slate-900 border-slate-700"}`}
              >
                <Text class={`text-[11px] ${viewMode() === "bottomUp" ? "text-blue-300" : "text-slate-400"}`}>
                  Bottom-Up (Self)
                </Text>
              </View>
              <View
                role="button"
                onPress={() => viewMode.set("topDown")}
                class={`px-2 py-1 rounded border ${viewMode() === "topDown" ? "bg-blue-600/30 border-blue-500" : "bg-slate-900 border-slate-700"}`}
              >
                <Text class={`text-[11px] ${viewMode() === "topDown" ? "text-blue-300" : "text-slate-400"}`}>
                  Top-Down (Total)
                </Text>
              </View>
            </View>
          </View>

          {/* Table Header */}
          <View class="flex-row border-b border-slate-800 pb-1.5">
            <Text class="w-16 text-[11px] font-semibold text-slate-400">Self %</Text>
            <Text class="w-16 text-[11px] font-semibold text-slate-400">Total %</Text>
            <Text class="flex-1 text-[11px] font-semibold text-slate-400">Symbol</Text>
            <Text class="w-32 text-[11px] font-semibold text-slate-400 text-right">Binary</Text>
          </View>

          <Each of={hotspots().slice(0, 18)} key={(r, idx) => `${idx}-${r.symbol}`}>
            {(row) => (
              <View class="flex-row items-center py-1 border-b border-slate-800/60">
                <Text class="w-16 text-[11px] font-semibold text-amber-300">
                  {`${row().selfPct.toFixed(1)}%`}
                </Text>
                <Text class="w-16 text-[11px] text-cyan-300">
                  {`${row().totalPct.toFixed(1)}%`}
                </Text>
                <Text class="flex-1 text-[11px] text-slate-200 pr-2 line-clamp-1">
                  {row().symbol}
                </Text>
                <Text class="w-32 text-[10px] text-slate-500 text-right line-clamp-1">
                  {row().image}
                </Text>
              </View>
            )}
          </Each>
        </View>

        <View class="w-60 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-2">
          <Text class="text-sm font-semibold text-slate-100">Sampled Threads</Text>
          <Each of={props.profile()?.threads ?? []} key={(t) => t.tid}>
            {(t) => (
              <View class="gap-1 py-1">
                <View class="flex-row justify-between">
                  <Text class="text-[11px] text-slate-300">{`TID ${t().tid}`}</Text>
                  <Text class="text-[11px] font-semibold text-cyan-300">{`${t().pct.toFixed(1)}%`}</Text>
                </View>
                <View class="h-1.5 rounded bg-slate-800 overflow-hidden">
                  <View
                    style={{ width: `${Math.min(100, t().pct)}%` }}
                    class="h-1.5 bg-cyan-500 rounded"
                  />
                </View>
              </View>
            )}
          </Each>
        </View>
      </View>
    </Scroll>
  );
}
