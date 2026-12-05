import { Canvas, Scroll, Text, View, signal } from "nsh";
import { drawFrameTimelineChart, drawPipelineWaterfall, drawTimeSeriesChart, hitTestFrameBar } from "../charts";
import type { FramePoint, InspectorState } from "../types";

export interface PerformanceTabProps {
  state: () => InspectorState;
}

export function PerformanceTab(props: PerformanceTabProps) {
  const selectedFrame = signal<FramePoint | null>(null);
  const barChartWidth = signal(600);

  const activeFrame = () => {
    const sel = selectedFrame();
    if (sel) return sel;
    const hist = props.state().frameHistory;
    return hist.length > 0 ? hist[hist.length - 1]! : null;
  };

  const pipelineStages = () => {
    const st = props.state();
    const p = st.latestPaint;
    const r = st.latestRender;
    return [
      { label: "UI Walk", ms: p.walkMs ?? 0, color: "#38bdf8", thread: "guest-main" },
      { label: "CA Flush", ms: p.flushMs ?? 0, color: "#818cf8", thread: "guest-main" },
      { label: "Setup + CopyWait", ms: (r.setupMs ?? 0) + (r.copyWaitMs ?? 0), color: "#c084fc", thread: "guest-main" },
      { label: "CARenderer", ms: (r.beginFrameMs ?? 0) + (r.carenderMs ?? 0), color: "#22d3ee", thread: "guest-main" },
      { label: "Sync Fence", ms: r.fenceMs ?? 0, color: "#f59e0b", thread: "guest-main" },
      { label: "getBytes (GPU->CPU)", ms: Math.max(r.getBytesMs ?? 0, st.latestAsyncReadbackMs ?? 0), color: "#f43f5e", thread: "worker/sync" },
      { label: "Present Window", ms: Math.max(p.presentMs ?? 0, st.latestAsyncPresentMs ?? 0), color: "#10b981", thread: "worker" },
    ];
  };

  return (
    <Scroll class="flex-1 bg-[#090d14]" contentClass="p-4 gap-4">
      {/* Top KPI Cards */}
      <View class="flex-row gap-3">
        <View class="flex-1 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-1">
          <Text class="text-[11px] text-slate-400">Live FPS</Text>
          <Text class={`text-2xl font-bold ${props.state().liveFps >= 55 ? "text-emerald-400" : props.state().liveFps >= 28 ? "text-amber-400" : "text-rose-400"}`}>
            {props.state().liveFps.toFixed(1)}
          </Text>
          <Text class="text-[11px] text-slate-500">Target: 60 / 120 Hz</Text>
        </View>

        <View class="flex-1 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-1">
          <Text class="text-[11px] text-slate-400">Avg / P95 Frame</Text>
          <Text class="text-2xl font-bold text-cyan-300">
            {`${props.state().frameStats.avgMs.toFixed(1)} / ${props.state().frameStats.p95Ms.toFixed(1)}ms`}
          </Text>
          <Text class="text-[11px] text-slate-500">
            {`Jank (>33.4ms): ${props.state().frameStats.jankPct.toFixed(1)}%`}
          </Text>
        </View>

        <View class="flex-1 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-1">
          <Text class="text-[11px] text-slate-400">Async vs Sync Fallback</Text>
          <Text class="text-2xl font-bold text-amber-300">
            {`${props.state().frameStats.asyncCount} / ${props.state().frameStats.syncFallbackCount}`}
          </Text>
          <Text class="text-[11px] text-slate-500">
            {`Latest mode: ${props.state().latestPaint.presentMode ?? "-"}`}
          </Text>
        </View>

        <View class="flex-1 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-1">
          <Text class="text-[11px] text-slate-400">Guest Counters</Text>
          <Text class="text-xl font-bold text-slate-100">
            {`Paints: ${props.state().latestCounters.paints}`}
          </Text>
          <Text class="text-[11px] text-slate-500">
            {`TLS: ${(props.state().latestCounters.tls / 1000).toFixed(1)}k  Sig: ${props.state().latestCounters.signals}`}
          </Text>
        </View>
      </View>

      {/* Flutter-DevTools Frame Timing Bar Chart */}
      <View class="bg-[#111827] border border-slate-800 rounded-lg p-3 gap-2">
        <View class="flex-row items-center justify-between">
          <View class="flex-row items-center gap-2">
            <Text class="text-sm font-semibold text-slate-100">Frame Timing Chart</Text>
            <Text class="text-[11px] text-slate-400">Green ≤16.7ms · Amber ≤33.3ms · Rose Jank · Pink Cap = Sync Fallback</Text>
          </View>
          <If when={activeFrame()}>
            {(f) => (
              <Text class="text-xs text-cyan-300">
                {`Frame #${f().seq}: ${f().dtMs.toFixed(1)}ms (${f().fps.toFixed(1)} FPS) · ${f().presentMode}`}
              </Text>
            )}
          </If>
        </View>
        <View
          class="h-44 rounded overflow-hidden border border-slate-800"
          onLayout={(e) => barChartWidth.set(e.bounds.size.width)}
          onPress={(e) => {
            const hit = hitTestFrameBar(e.position.x, barChartWidth(), props.state().frameHistory);
            if (hit) selectedFrame.set(hit);
          }}
        >
          <Canvas
            class="flex-1"
            draw={(cx, size) =>
              drawFrameTimelineChart(cx, size, props.state().frameHistory, activeFrame()?.seq ?? null)
            }
          />
        </View>
      </View>

      {/* Two-Column Detail: Pipeline Waterfall + Live FPS Curve */}
      <View class="flex-row gap-3">
        <View class="flex-1 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-2">
          <Text class="text-sm font-semibold text-slate-100">Render Pipeline Breakdown</Text>
          <View class="h-44 rounded overflow-hidden border border-slate-800">
            <Canvas
              class="flex-1"
              draw={(cx, size) => drawPipelineWaterfall(cx, size, pipelineStages())}
            />
          </View>
          {/* Metal2Vulkan Backend Stats */}
          <View class="flex-row flex-wrap gap-2 pt-1">
            <View class="px-2 py-1 rounded bg-slate-900 border border-slate-800">
              <Text class="text-[11px] text-slate-300">
                {`Draws: ${props.state().latestRender.drawCount ?? 0} (${((props.state().latestRender.drawUs ?? 0) / 1000).toFixed(1)}ms)`}
              </Text>
            </View>
            <View class="px-2 py-1 rounded bg-slate-900 border border-slate-800">
              <Text class="text-[11px] text-slate-300">
                {`Pipelines: ${props.state().latestRender.pipelineCount ?? 0} (${((props.state().latestRender.pipelineUs ?? 0) / 1000).toFixed(1)}ms)`}
              </Text>
            </View>
            <View class="px-2 py-1 rounded bg-slate-900 border border-slate-800">
              <Text class="text-[11px] text-slate-300">
                {`Textures: ${props.state().latestRender.textureCount ?? 0} · Lookups: ${props.state().latestRender.lookupCount ?? 0}`}
              </Text>
            </View>
          </View>
        </View>

        <View class="flex-1 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-2">
          <View class="flex-row items-center justify-between">
            <Text class="text-sm font-semibold text-slate-100">FPS Timeline</Text>
            <Text class="text-[11px] text-emerald-400">{`${props.state().liveFps.toFixed(1)} FPS`}</Text>
          </View>
          <View class="h-52 rounded overflow-hidden border border-slate-800">
            <Canvas
              class="flex-1"
              draw={(cx, size) =>
                drawTimeSeriesChart(
                  cx,
                  size,
                  [
                    {
                      label: "FPS",
                      color: "#34d399",
                      fill: "#10b98126",
                      values: props.state().metricsHistory.map((m) => m.fps),
                    },
                  ],
                  {
                    unit: "",
                    minMax: 65,
                    refLines: [
                      { value: 60, label: "60 FPS", color: "#10b98188" },
                      { value: 30, label: "30 FPS", color: "#f59e0b88" },
                    ],
                  },
                )
              }
            />
          </View>
        </View>
      </View>
    </Scroll>
  );
}
