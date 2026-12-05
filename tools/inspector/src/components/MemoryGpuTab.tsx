import { Canvas, Scroll, Text, View, signal } from "nsh";
import { drawTimeSeriesChart } from "../charts";
import type { InspectorState } from "../types";

export interface MemoryGpuTabProps {
  state: () => InspectorState;
}

export function MemoryGpuTab(props: MemoryGpuTabProps) {
  const showPss = signal(true);
  const showGl = signal(true);
  const showVkImage = signal(true);
  const showNativeHeap = signal(true);
  const showGraph = signal(false);

  const mem = () => props.state().latestMem;
  const audit = () => props.state().latestGpuAudit;

  const memSeries = () => {
    const hist = props.state().metricsHistory;
    const out = [];
    if (showPss()) {
      out.push({
        label: "Total PSS",
        color: "#38bdf8",
        fill: "#38bdf818",
        values: hist.map((m) => m.totalPssMb),
      });
    }
    if (showGl()) {
      out.push({
        label: "GL / GPU",
        color: "#f59e0b",
        fill: "#f59e0b22",
        values: hist.map((m) => m.glMb),
      });
    }
    if (showVkImage()) {
      out.push({
        label: "VkImage",
        color: "#a855f7",
        values: hist.map((m) => m.vkImageMb),
      });
    }
    if (showNativeHeap()) {
      out.push({
        label: "Native Heap",
        color: "#10b981",
        values: hist.map((m) => m.nativeHeapMb),
      });
    }
    if (showGraph()) {
      out.push({
        label: "Graph / DMA",
        color: "#f43f5e",
        values: hist.map((m) => m.graphMb),
      });
    }
    return out;
  };

  const liveImages = () => {
    const a = audit();
    return Math.max(0, (a.imagesMade ?? 0) - (a.imagesDestroyed ?? 0));
  };

  const latestCpu = () => {
    const h = props.state().metricsHistory;
    return h.length > 0 ? h[h.length - 1]! : null;
  };

  return (
    <Scroll class="flex-1 bg-[#090d14]" contentClass="p-4 gap-4">
      {/* Memory & GPU Summary Cards */}
      <View class="flex-row gap-3">
        <View class="flex-1 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-1">
          <Text class="text-[11px] text-slate-400">Total PSS</Text>
          <Text class="text-2xl font-bold text-sky-400">{`${(mem().totalPssMb ?? 0).toFixed(1)} MB`}</Text>
          <Text class="text-[11px] text-slate-500">{`Native Heap: ${(mem().nativeHeapMb ?? 0).toFixed(1)} MB`}</Text>
        </View>

        <View class="flex-1 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-1">
          <Text class="text-[11px] text-slate-400">GL / Vulkan Device</Text>
          <Text class="text-2xl font-bold text-amber-400">{`${(mem().glMb ?? 0).toFixed(1)} MB`}</Text>
          <Text class="text-[11px] text-slate-500">
            {`Used ${(mem().gpuUsedMb ?? 0).toFixed(1)} / Alloc ${(mem().gpuAllocMb ?? 0).toFixed(1)} MB`}
          </Text>
        </View>

        <View class="flex-1 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-1">
          <Text class="text-[11px] text-slate-400">Vulkan Image / Buffer</Text>
          <Text class="text-2xl font-bold text-purple-400">
            {`${(mem().vkImageMb ?? 0).toFixed(0)} / ${(mem().vkBufferMb ?? 0).toFixed(0)} MB`}
          </Text>
          <Text class="text-[11px] text-slate-500">{`Graph/DMA: ${(mem().graphMb ?? 0).toFixed(1)} MB`}</Text>
        </View>

        <View class="flex-1 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-1">
          <Text class="text-[11px] text-slate-400">Host Process CPU</Text>
          <Text class="text-2xl font-bold text-emerald-400">
            {`${(latestCpu()?.procCpu ?? 0).toFixed(1)}%`}
          </Text>
          <Text class="text-[11px] text-slate-500">
            {`System: ${(latestCpu()?.sysCpu ?? 0).toFixed(1)}% · ${latestCpu()?.threads ?? 0} threads`}
          </Text>
        </View>
      </View>

      {/* Memory & GPU Curve */}
      <View class="bg-[#111827] border border-slate-800 rounded-lg p-3 gap-2">
        <View class="flex-row flex-wrap items-center justify-between gap-2">
          <Text class="text-sm font-semibold text-slate-100">Memory & Vulkan GPU Timeline (MB)</Text>
          <View class="flex-row items-center gap-1.5">
            <View
              role="button"
              onPress={() => showPss.update((v) => !v)}
              class={`px-2 py-0.5 rounded border ${showPss() ? "bg-sky-500/20 border-sky-500" : "bg-slate-900 border-slate-700"}`}
            >
              <Text class={`text-[11px] ${showPss() ? "text-sky-300" : "text-slate-500"}`}>Total PSS</Text>
            </View>
            <View
              role="button"
              onPress={() => showGl.update((v) => !v)}
              class={`px-2 py-0.5 rounded border ${showGl() ? "bg-amber-500/20 border-amber-500" : "bg-slate-900 border-slate-700"}`}
            >
              <Text class={`text-[11px] ${showGl() ? "text-amber-300" : "text-slate-500"}`}>GL/GPU</Text>
            </View>
            <View
              role="button"
              onPress={() => showVkImage.update((v) => !v)}
              class={`px-2 py-0.5 rounded border ${showVkImage() ? "bg-purple-500/20 border-purple-500" : "bg-slate-900 border-slate-700"}`}
            >
              <Text class={`text-[11px] ${showVkImage() ? "text-purple-300" : "text-slate-500"}`}>VkImage</Text>
            </View>
            <View
              role="button"
              onPress={() => showNativeHeap.update((v) => !v)}
              class={`px-2 py-0.5 rounded border ${showNativeHeap() ? "bg-emerald-500/20 border-emerald-500" : "bg-slate-900 border-slate-700"}`}
            >
              <Text class={`text-[11px] ${showNativeHeap() ? "text-emerald-300" : "text-slate-500"}`}>Native Heap</Text>
            </View>
            <View
              role="button"
              onPress={() => showGraph.update((v) => !v)}
              class={`px-2 py-0.5 rounded border ${showGraph() ? "bg-rose-500/20 border-rose-500" : "bg-slate-900 border-slate-700"}`}
            >
              <Text class={`text-[11px] ${showGraph() ? "text-rose-300" : "text-slate-500"}`}>Graph/DMA</Text>
            </View>
          </View>
        </View>
        <View class="h-48 rounded overflow-hidden border border-slate-800">
          <Canvas
            class="flex-1"
            draw={(cx, size) => drawTimeSeriesChart(cx, size, memSeries(), { unit: "M", minMax: 100 })}
          />
        </View>
      </View>

      {/* CPU Curve + Thread Breakdown */}
      <View class="flex-row gap-3">
        <View class="flex-1 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-2">
          <View class="flex-row items-center justify-between">
            <Text class="text-sm font-semibold text-slate-100">CPU Utilization Curve</Text>
            <View class="flex-row gap-3">
              <Text class="text-[11px] text-emerald-400">Process %</Text>
              <Text class="text-[11px] text-indigo-400">System %</Text>
            </View>
          </View>
          <View class="h-48 rounded overflow-hidden border border-slate-800">
            <Canvas
              class="flex-1"
              draw={(cx, size) =>
                drawTimeSeriesChart(
                  cx,
                  size,
                  [
                    {
                      label: "Process CPU",
                      color: "#34d399",
                      fill: "#10b98126",
                      values: props.state().metricsHistory.map((m) => m.procCpu),
                    },
                    {
                      label: "System CPU",
                      color: "#818cf8",
                      values: props.state().metricsHistory.map((m) => m.sysCpu),
                    },
                  ],
                  { unit: "%", minMax: 100 },
                )
              }
            />
          </View>
        </View>

        <View class="w-80 bg-[#111827] border border-slate-800 rounded-lg p-3 gap-2">
          <Text class="text-sm font-semibold text-slate-100">Active Host Threads</Text>
          <View class="flex-row border-b border-slate-800 pb-1">
            <Text class="w-16 text-[10px] font-semibold text-slate-400">TID</Text>
            <Text class="flex-1 text-[10px] font-semibold text-slate-400">Name</Text>
            <Text class="w-14 text-[10px] font-semibold text-slate-400 text-right">CPU %</Text>
          </View>
          <Each of={props.state().threads.slice(0, 10)} key={(t) => t.tid}>
            {(t) => (
              <View class="flex-row items-center py-0.5 border-b border-slate-800/50">
                <Text class="w-16 text-[11px] text-slate-400">{t().tid}</Text>
                <Text class="flex-1 text-[11px] text-slate-200 line-clamp-1">{t().name}</Text>
                <Text class={`w-14 text-[11px] font-semibold text-right ${t().cpu > 30 ? "text-amber-300" : "text-emerald-400"}`}>
                  {`${t().cpu.toFixed(1)}%`}
                </Text>
              </View>
            )}
          </Each>
        </View>
      </View>

      {/* Vulkan / GPU Leak Audit Panel */}
      <View class="bg-[#111827] border border-slate-800 rounded-lg p-3 gap-2">
        <View class="flex-row items-center justify-between">
          <Text class="text-sm font-semibold text-slate-100">Harmonios GPU Resource Audit</Text>
          <View class={`px-2 py-0.5 rounded border ${liveImages() > 64 || (mem().vkImageMb ?? 0) > 400 ? "bg-rose-500/20 border-rose-500" : "bg-emerald-500/20 border-emerald-500/60"}`}>
            <Text class={`text-[11px] font-semibold ${liveImages() > 64 || (mem().vkImageMb ?? 0) > 400 ? "text-rose-300" : "text-emerald-300"}`}>
              {liveImages() > 64 || (mem().vkImageMb ?? 0) > 400 ? "Leak Warning" : "Bounded / Healthy"}
            </Text>
          </View>
        </View>
        <View class="flex-row flex-wrap gap-2">
          {[
            { k: "Images Made", v: `${audit().imagesMade ?? 0}` },
            { k: "Images Destroyed", v: `${audit().imagesDestroyed ?? 0}` },
            { k: "Live Images", v: `${liveImages()}` },
            { k: "Recycled", v: `${audit().recycled ?? 0}` },
            { k: "Mem Alloc / Freed", v: `${audit().memAllocated ?? 0} / ${audit().memFreed ?? 0}` },
            { k: "Kept / Pooled", v: `${audit().kept ?? 0} / ${audit().pooled ?? 0}` },
            { k: "VkDefault", v: `${(mem().vkDefaultMb ?? 0).toFixed(1)} MB` },
            { k: "Shader Modules", v: `${(mem().vkShaderMb ?? 0).toFixed(1)} MB` },
            { k: "Anon / .so", v: `${(mem().anonOtherMb ?? 0).toFixed(0)} / ${(mem().soMb ?? 0).toFixed(0)} MB` },
          ].map((item) => (
            <View class="bg-[#0b0f17] border border-slate-800 rounded px-3 py-2 min-w-36">
              <Text class="text-[10px] text-slate-500">{item.k}</Text>
              <Text class="text-xs font-semibold text-slate-200">{item.v}</Text>
            </View>
          ))}
        </View>
      </View>
    </Scroll>
  );
}
