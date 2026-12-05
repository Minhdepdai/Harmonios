import { Canvas, Scroll, Text, View, signal } from "nsh";
import {
  Collapsible,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "nsh/base";
import { drawTimeSeriesChart } from "../charts";
import type { InspectorState } from "../types";
import {
  DisclosureChevron,
  GAppear,
  GBadge,
  GCard,
  GCheckbox,
  GKpiCard,
  GProgress,
  chartPalette,
  colors,
  finish,
} from "../ui";

export interface MemoryGpuTabProps {
  state: () => InspectorState;
}

export function MemoryGpuTab(props: MemoryGpuTabProps) {
  const showPss = signal(true);
  const showGl = signal(true);
  const showVkImage = signal(true);
  const showNativeHeap = signal(true);
  const showGraph = signal(false);
  const auditExpanded = signal(true);

  const mem = () => props.state().latestMem;
  const audit = () => props.state().latestGpuAudit;

  const memSeries = () => {
    const hist = props.state().metricsHistory;
    const pal = chartPalette();
    const out = [];
    if (showPss()) {
      out.push({
        label: "Total PSS",
        color: pal.info,
        fill: pal.infoFill,
        values: hist.map((m) => m.totalPssMb),
      });
    }
    if (showGl()) {
      out.push({
        label: "GL / GPU",
        color: pal.warn,
        fill: pal.warnFill,
        values: hist.map((m) => m.glMb),
      });
    }
    if (showVkImage()) {
      out.push({
        label: "VkImage",
        color: pal.violet,
        values: hist.map((m) => m.vkImageMb),
      });
    }
    if (showNativeHeap()) {
      out.push({
        label: "Native Heap",
        color: pal.up,
        values: hist.map((m) => m.nativeHeapMb),
      });
    }
    if (showGraph()) {
      out.push({
        label: "Graph / DMA",
        color: pal.down,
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

  const isLeaking = () => liveImages() > 64 || (mem().vkImageMb ?? 0) > 400;

  return (
    <Scroll class="flex-1 bg-background" contentClass="p-4 gap-4">
      {/* Memory & GPU Summary Cards */}
      <GAppear index={0}>
        <View class="flex-row flex-wrap gap-3">
          <GKpiCard
            label="Total PSS"
            value={`${(mem().totalPssMb ?? 0).toFixed(1)} MB`}
            hint={`Native Heap: ${(mem().nativeHeapMb ?? 0).toFixed(1)} MB`}
            tone="info"
          />
          <GKpiCard
            label="GL / Vulkan Device"
            value={`${(mem().glMb ?? 0).toFixed(1)} MB`}
            hint={`Used ${(mem().gpuUsedMb ?? 0).toFixed(1)} / Alloc ${(mem().gpuAllocMb ?? 0).toFixed(1)} MB`}
            tone="warn"
          />
          <GKpiCard
            label="Vulkan Image / Buffer"
            value={`${(mem().vkImageMb ?? 0).toFixed(0)} / ${(mem().vkBufferMb ?? 0).toFixed(0)} MB`}
            hint={`Graph/DMA: ${(mem().graphMb ?? 0).toFixed(1)} MB`}
            tone="violet"
          />
          <GKpiCard
            label="Host Process CPU"
            value={`${(latestCpu()?.procCpu ?? 0).toFixed(1)}%`}
            hint={`System: ${(latestCpu()?.sysCpu ?? 0).toFixed(1)}% · ${latestCpu()?.threads ?? 0} threads`}
            tone="brand"
          />
        </View>
      </GAppear>

      {/* Memory & GPU Curve with Gallery Spring Checkbox Series Toggles */}
      <GAppear index={1}>
        <GCard
          title="Memory & Vulkan GPU Timeline (MB)"
          subtitle="Sampled from hidumper --mem --show-gpumem"
          icon="memory"
          right={
            <View class="flex-row flex-wrap items-center gap-1.5">
              <GCheckbox checked={showPss()} label="Total PSS" dotColor={chartPalette().info} onChange={(c) => showPss.set(c)} />
              <GCheckbox checked={showGl()} label="GL/GPU" dotColor={chartPalette().warn} onChange={(c) => showGl.set(c)} />
              <GCheckbox checked={showVkImage()} label="VkImage" dotColor={chartPalette().violet} onChange={(c) => showVkImage.set(c)} />
              <GCheckbox checked={showNativeHeap()} label="Native Heap" dotColor={chartPalette().up} onChange={(c) => showNativeHeap.set(c)} />
              <GCheckbox checked={showGraph()} label="Graph/DMA" dotColor={chartPalette().down} onChange={(c) => showGraph.set(c)} />
            </View>
          }
        >
          <View class="h-48 rounded-lg overflow-hidden border border-border">
            <Canvas
              class="flex-1"
              draw={(cx, size) => drawTimeSeriesChart(cx, size, memSeries(), { unit: "M", minMax: 100 })}
            />
          </View>
        </GCard>
      </GAppear>

      {/* CPU Curve + Active Host Threads Table */}
      <GAppear index={2}>
        <View class="flex-row flex-wrap gap-3">
          <GCard
            title="CPU Utilization Curve"
            subtitle="Host process & total system CPU %"
            icon="cpu"
            right={
              <View class="flex-row items-center gap-1.5">
                <GBadge label="Process %" tone="brand" dot={true} />
                <GBadge label="System %" tone="info" dot={true} />
              </View>
            }
            class="flex-1 min-w-72"
          >
            <View class="h-48 rounded-lg overflow-hidden border border-border">
              <Canvas
                class="flex-1"
                draw={(cx, size) => {
                  const pal = chartPalette();
                  drawTimeSeriesChart(
                    cx,
                    size,
                    [
                      {
                        label: "Process CPU",
                        color: pal.brand,
                        fill: pal.brandFill,
                        values: props.state().metricsHistory.map((m) => m.procCpu),
                      },
                      {
                        label: "System CPU",
                        color: pal.info,
                        values: props.state().metricsHistory.map((m) => m.sysCpu),
                      },
                    ],
                    { unit: "%", minMax: 100 }
                  );
                }}
              />
            </View>
          </GCard>

          <GCard title="Active Host Threads" subtitle="Per-thread /proc CPU load" icon="activity" class="w-80">
            <Table accessibilityLabel="Active Host Threads" class="w-full">
              <TableHeader class="border-b border-border">
                <TableRow class="flex-row py-1">
                  <TableHead class="w-16">
                    <Text class="text-[10px] font-semibold text-muted-foreground">TID</Text>
                  </TableHead>
                  <TableHead class="flex-1">
                    <Text class="text-[10px] font-semibold text-muted-foreground">Name</Text>
                  </TableHead>
                  <TableHead class="w-16 items-end">
                    <Text class="text-[10px] font-semibold text-muted-foreground">CPU %</Text>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                <Each of={props.state().threads.slice(0, 10)} key={(t) => t.tid}>
                  {(t) => (
                    <TableRow class="flex-col py-1.5 px-1 rounded-md border-b border-line gap-1 transition-colors duration-100 hover:bg-hover">
                      <View class="flex-row items-center">
                        <TableCell class="w-16">
                          <Text class="text-[11px] text-muted-foreground tabular-nums">{t().tid}</Text>
                        </TableCell>
                        <TableCell class="flex-1 pr-1">
                          <Text class="text-[11px] text-foreground line-clamp-1">{t().name}</Text>
                        </TableCell>
                        <TableCell class="w-16 items-end">
                          <Text class="text-[11px] font-semibold text-foreground tabular-nums">
                            {`${t().cpu.toFixed(1)}%`}
                          </Text>
                        </TableCell>
                      </View>
                      <GProgress
                        value={t().cpu / 100}
                        tone={t().cpu > 50 ? "warn" : "primary"}
                        height={5}
                        label={`CPU for ${t().name}`}
                      />
                    </TableRow>
                  )}
                </Each>
              </TableBody>
            </Table>
          </GCard>
        </View>
      </GAppear>

      {/* Vulkan / GPU Leak Audit Panel with nsh/base Collapsible reveal */}
      <GAppear index={3}>
        <GCard>
          <Collapsible
            open={auditExpanded()}
            reveal={true}
            content={
              <View class="pt-3 flex-row flex-wrap gap-2">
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
                  <View
                    class="px-3 py-2 min-w-36 gap-0.5"
                    style={{
                      backgroundColor: colors.inset,
                      borderWidth: 1,
                      borderColor: colors.line,
                      borderRadius: 9,
                      borderCurve: "continuous",
                      ...finish.inset,
                    }}
                  >
                    <Text class="text-[10px] text-muted-foreground">{item.k}</Text>
                    <Text class="text-xs font-semibold text-foreground tabular-nums">{item.v}</Text>
                  </View>
                ))}
              </View>
            }
          >
            <View
              role="button"
              onPress={() => auditExpanded.update((v) => !v)}
              class="flex-row flex-wrap items-center justify-between gap-2 -mx-1.5 px-1.5 py-1 rounded-lg transition-colors duration-150 hover:bg-hover active:opacity-75"
            >
              <View class="gap-0.5">
                <Text class="text-sm font-semibold text-card-foreground">
                  Harmonios GPU Resource Audit
                </Text>
                <Text class="text-[11px] text-muted-foreground">
                  Live Vulkan image & memory allocation counters
                </Text>
              </View>
              <View class="flex-row items-center gap-2">
                <GBadge
                  label={isLeaking() ? "Leak Warning" : "Bounded / Healthy"}
                  tone={isLeaking() ? "down" : "up"}
                  dot={true}
                  pulse={isLeaking()}
                />
                <DisclosureChevron open={auditExpanded()} />
              </View>
            </View>
          </Collapsible>
        </GCard>
      </GAppear>
    </Scroll>
  );
}
