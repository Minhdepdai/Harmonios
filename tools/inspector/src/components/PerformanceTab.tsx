import { Canvas, Scroll, Text, View, signal } from "nsh";
import { Accordion, AccordionItem, AccordionPanel, AccordionTrigger } from "nsh/base";
import { drawFrameTimelineChart, drawPipelineWaterfall, drawTimeSeriesChart, hitTestFrameBar } from "../charts";
import type { FramePoint, InspectorState } from "../types";
import { GBadge, GCard, GKpiCard, chartPalette } from "../ui";

export interface PerformanceTabProps {
  state: () => InspectorState;
}

export function PerformanceTab(props: PerformanceTabProps) {
  const selectedFrame = signal<FramePoint | null>(null);
  const barChartWidth = signal(600);
  const openAccordions = signal<string[]>(["metal"]);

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
    const pal = chartPalette();
    return [
      { label: "UI Walk", ms: p.walkMs ?? 0, color: pal.info, thread: "guest-main" },
      { label: "CA Flush", ms: p.flushMs ?? 0, color: pal.violet, thread: "guest-main" },
      { label: "Setup + CopyWait", ms: (r.setupMs ?? 0) + (r.copyWaitMs ?? 0), color: pal.brand, thread: "guest-main" },
      { label: "CARenderer", ms: (r.beginFrameMs ?? 0) + (r.carenderMs ?? 0), color: pal.info, thread: "guest-main" },
      { label: "Sync Fence", ms: r.fenceMs ?? 0, color: pal.warn, thread: "guest-main" },
      { label: "getBytes (GPU->CPU)", ms: Math.max(r.getBytesMs ?? 0, st.latestAsyncReadbackMs ?? 0), color: pal.down, thread: "worker/sync" },
      { label: "Present Window", ms: Math.max(p.presentMs ?? 0, st.latestAsyncPresentMs ?? 0), color: pal.up, thread: "worker" },
    ];
  };

  return (
    <Scroll class="flex-1 bg-background" contentClass="p-4 gap-4">
      {/* Top KPI Cards */}
      <View class="flex-row flex-wrap gap-3">
        <GKpiCard
          label="Live FPS"
          value={props.state().liveFps.toFixed(1)}
          hint="Target: 60 / 120 Hz"
          tone={props.state().liveFps >= 55 ? "up" : props.state().liveFps >= 28 ? "warn" : "down"}
        />
        <GKpiCard
          label="Avg / P95 Frame"
          value={`${props.state().frameStats.avgMs.toFixed(1)} / ${props.state().frameStats.p95Ms.toFixed(1)}ms`}
          hint={`Jank (>33.4ms): ${props.state().frameStats.jankPct.toFixed(1)}%`}
          tone="info"
        />
        <GKpiCard
          label="Async / Sync Fallback"
          value={`${props.state().frameStats.asyncCount} / ${props.state().frameStats.syncFallbackCount}`}
          hint={`Latest mode: ${props.state().latestPaint.presentMode ?? "-"}`}
          tone={props.state().frameStats.syncFallbackCount > 0 ? "warn" : "brand"}
        />
        <GKpiCard
          label="Guest Counters"
          value={`Paints: ${props.state().latestCounters.paints}`}
          hint={`TLS: ${(props.state().latestCounters.tls / 1000).toFixed(1)}k · Sig: ${props.state().latestCounters.signals}`}
          tone="neutral"
        />
      </View>

      {/* Frame Timing Bar Chart */}
      <GCard
        title="Frame Timing Chart"
        subtitle="Green ≤16.7ms · Amber ≤33.3ms · Red Jank · Top red cap = Sync Fallback"
        right={
          <If when={activeFrame()}>
            {(f) => (
              <GBadge
                label={`Frame #${f().seq}: ${f().dtMs.toFixed(1)}ms (${f().fps.toFixed(1)} FPS) · ${f().presentMode}`}
                tone={f().dtMs <= 16.8 ? "up" : f().dtMs <= 33.4 ? "warn" : "down"}
              />
            )}
          </If>
        }
      >
        <View
          class="h-44 rounded-lg overflow-hidden border border-border"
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
      </GCard>

      {/* Two-Column Detail: Pipeline Waterfall + Live FPS Curve */}
      <View class="flex-row flex-wrap gap-3">
        <GCard title="Render Pipeline Breakdown" subtitle="Guest main thread vs async presenter" class="flex-1 min-w-72">
          <View class="h-44 rounded-lg overflow-hidden border border-border">
            <Canvas
              class="flex-1"
              draw={(cx, size) => drawPipelineWaterfall(cx, size, pipelineStages())}
            />
          </View>
          {/* Collapsible Metal2Vulkan Backend Counters using nsh/base Accordion */}
          <Accordion
            value={openAccordions()}
            multiple={true}
            onChange={(e) => openAccordions.set(e.value)}
            class="border border-border rounded-lg bg-muted/40"
          >
            <AccordionItem value="metal">
              <AccordionTrigger class="flex-row items-center justify-between px-3 py-2">
                <Text class="text-xs font-medium text-foreground">Metal2Vulkan Backend Counters</Text>
                <Text class="text-[11px] text-muted-foreground">
                  {openAccordions().includes("metal") ? "Hide" : "Show"}
                </Text>
              </AccordionTrigger>
              <AccordionPanel class="px-3 pb-2.5">
                <View class="flex-row flex-wrap gap-1.5">
                  <GBadge
                    label={`Draws: ${props.state().latestRender.drawCount ?? 0} (${((props.state().latestRender.drawUs ?? 0) / 1000).toFixed(1)}ms)`}
                    tone="info"
                  />
                  <GBadge
                    label={`Pipelines: ${props.state().latestRender.pipelineCount ?? 0} (${((props.state().latestRender.pipelineUs ?? 0) / 1000).toFixed(1)}ms)`}
                    tone="violet"
                  />
                  <GBadge
                    label={`Textures: ${props.state().latestRender.textureCount ?? 0} · Lookups: ${props.state().latestRender.lookupCount ?? 0}`}
                    tone="neutral"
                  />
                </View>
              </AccordionPanel>
            </AccordionItem>
          </Accordion>
        </GCard>

        <GCard
          title="FPS Timeline"
          subtitle="Rolling 180s presented cadence"
          right={<GBadge label={`${props.state().liveFps.toFixed(1)} FPS`} tone="brand" dot={true} />}
          class="flex-1 min-w-72"
        >
          <View class="h-56 rounded-lg overflow-hidden border border-border">
            <Canvas
              class="flex-1"
              draw={(cx, size) => {
                const pal = chartPalette();
                drawTimeSeriesChart(
                  cx,
                  size,
                  [
                    {
                      label: "FPS",
                      color: pal.brand,
                      fill: pal.brandFill,
                      values: props.state().metricsHistory.map((m) => m.fps),
                    },
                  ],
                  {
                    unit: "",
                    minMax: 65,
                    refLines: [
                      { value: 60, label: "60 FPS", color: pal.up },
                      { value: 30, label: "30 FPS", color: pal.warn },
                    ],
                  },
                );
              }}
            />
          </View>
        </GCard>
      </View>
    </Scroll>
  );
}
