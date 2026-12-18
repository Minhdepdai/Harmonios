import { Canvas, Scroll, Text, View, signal } from "nsh";
import {
  Accordion,
  AccordionHeader,
  AccordionItem,
  AccordionPanel,
  AccordionTrigger,
} from "nsh/base";
import {
  drawFrameTimelineChart,
  drawPipelineWaterfall,
  drawTimeSeriesChart,
  hitTestFrameBar,
} from "../charts";
import type { FramePoint, InspectorState } from "../types";
import {
  DisclosureChevron,
  GAppear,
  GBadge,
  GCard,
  GKpiCard,
  chartPalette,
  colors,
  finish,
} from "../ui";

export interface PerformanceTabProps {
  state: () => InspectorState;
}

export function PerformanceTab(props: PerformanceTabProps) {
  const selectedFrame = signal<FramePoint | null>(null);
  const barChartWidth = signal(600);
  const openAccordions = signal<string[]>(["metal"]);

  const vpm = () => props.state().vpmPerf;
  const hasVpm = () => Boolean(vpm()?.active);

  const activeFrame = () => {
    const sel = selectedFrame();
    if (sel) return sel;
    const hist = props.state().frameHistory;
    return hist.length > 0 ? hist[hist.length - 1]! : null;
  };

  const inlinePct = () => {
    const v = vpm();
    if (!v) return 0;
    const total = v.m2vInline + v.m2vNonInline;
    return total > 0 ? (v.m2vInline / total) * 100 : 0;
  };

  const pipelineStages = () => {
    const st = props.state();
    const v = st.vpmPerf;
    const pal = chartPalette();
    if (v?.active) {
      const frames = Math.max(1, v.frames1s || 1);
      const encObjc = Math.max(0, v.bbEncMs - v.bbEncRustMs) / frames;
      const encRust = v.bbEncRustMs / frames;
      const drawMs = v.bbDrawMs / frames;
      const endMs = v.bbEndMs / frames;
      const commitMs = v.bbCommitMs / frames;
      const setResMs = (v.bbSetMs + v.bbResMs) / frames;
      const presentMs = v.presentP50Ms;
      return [
        { label: "CBRenderEncoder (ObjC)", ms: encObjc, color: pal.info, thread: "backboardd" },
        { label: "CBRenderEncoder (Rust)", ms: encRust, color: pal.violet, thread: "m2v" },
        { label: "Draw Encoding", ms: drawMs, color: pal.brand, thread: "backboardd" },
        { label: "End Encoding", ms: endMs, color: pal.warn, thread: "m2v" },
        { label: "CB Commit", ms: commitMs, color: pal.down, thread: "vulkan" },
        { label: "Pipeline / Res Bind", ms: setResMs, color: pal.info, thread: "m2v" },
        { label: "GPU Present (P50)", ms: presentMs, color: pal.up, thread: "swapchain" },
      ];
    }
    const p = st.latestPaint;
    const r = st.latestRender;
    return [
      { label: "UI Walk", ms: p.walkMs ?? 0, color: pal.info, thread: "guest-main" },
      { label: "CA Flush", ms: p.flushMs ?? 0, color: pal.violet, thread: "guest-main" },
      { label: "Setup + CopyWait", ms: (r.setupMs ?? 0) + (r.copyWaitMs ?? 0), color: pal.brand, thread: "guest-main" },
      { label: "CARenderer", ms: (r.beginFrameMs ?? 0) + (r.carenderMs ?? 0), color: pal.info, thread: "guest-main" },
      { label: "Sync Fence", ms: r.fenceMs ?? 0, color: pal.warn, thread: "guest-main" },
      {
        label: "getBytes (GPU->CPU)",
        ms: Math.max(r.getBytesMs ?? 0, st.latestAsyncReadbackMs ?? 0),
        color: pal.down,
        thread: "worker/sync",
      },
      {
        label: "Present Window",
        ms: Math.max(p.presentMs ?? 0, st.latestAsyncPresentMs ?? 0),
        color: pal.up,
        thread: "worker",
      },
    ];
  };

  return (
    <Scroll class="flex-1 bg-background" contentClass="p-4 gap-4">
      {/* Top KPI Cards (live VPM telemetry with legacy fallback) */}
      <GAppear index={0}>
        <View class="flex-row flex-wrap gap-3">
          <GKpiCard
            label="Live FPS"
            value={props.state().liveFps.toFixed(1)}
            hint={
              hasVpm()
                ? `VSync: ${vpm()!.vsyncHz || 60} Hz · ${vpm()!.frames1s} frames/s`
                : "Target: 60 / 120 Hz"
            }
            tone={props.state().liveFps >= 55 ? "up" : props.state().liveFps >= 28 ? "warn" : "down"}
          />
          <GKpiCard
            label={hasVpm() ? "Frame P50 / P95" : "Avg / P95 Frame"}
            value={
              hasVpm()
                ? `${vpm()!.dtP50Ms.toFixed(1)} / ${vpm()!.dtP95Ms.toFixed(1)}ms`
                : `${props.state().frameStats.avgMs.toFixed(1)} / ${props.state().frameStats.p95Ms.toFixed(1)}ms`
            }
            hint={
              hasVpm()
                ? `P99: ${vpm()!.dtP99Ms.toFixed(1)}ms · Touch→Present: ${vpm()!.touchToPresentMs > 0 ? `${vpm()!.touchToPresentMs.toFixed(1)}ms` : "-"}`
                : `Jank (>33.4ms): ${props.state().frameStats.jankPct.toFixed(1)}%`
            }
            tone="info"
          />
          <GKpiCard
            label={hasVpm() ? "GPU Scanout & Load" : "Async / Sync Fallback"}
            value={
              hasVpm()
                ? vpm()!.directScanout
                  ? "DirectScanout"
                  : "GpuComposite"
                : `${props.state().frameStats.asyncCount} / ${props.state().frameStats.syncFallbackCount}`
            }
            hint={
              hasVpm()
                ? `Draws: ${vpm()!.drawsPerSec}/s · Passes: ${vpm()!.passesPerSec}/s · Glass: ${vpm()!.glassBatches}`
                : `Latest mode: ${props.state().latestPaint.presentMode ?? "-"}`
            }
            tone={hasVpm() ? (vpm()!.directScanout ? "up" : "brand") : props.state().frameStats.syncFallbackCount > 0 ? "warn" : "brand"}
          />
          <GKpiCard
            label={hasVpm() ? "Darwin Syscalls" : "Guest Counters"}
            value={
              hasVpm() && vpm()!.trapsPerSec > 0
                ? `${(vpm()!.trapsPerSec / 1000).toFixed(1)}k/s`
                : `Paints: ${props.state().latestCounters.paints}`
            }
            hint={
              hasVpm() && vpm()!.trapsPerSec > 0
                ? `Fast: ${(vpm()!.trapsFastPerSec / 1000).toFixed(1)}k · Slow: ${(vpm()!.trapsSlowPerSec / 1000).toFixed(1)}k`
                : `TLS: ${(props.state().latestCounters.tls / 1000).toFixed(1)}k · Sig: ${props.state().latestCounters.signals}`
            }
            tone="neutral"
          />
        </View>
      </GAppear>

      {/* Frame Timing Bar Chart */}
      <GAppear index={1}>
        <GCard
          title="Frame Timing Chart"
          subtitle="Green ≤16.7ms · Amber ≤33.3ms · Red Jank · Click any bar to inspect"
          icon="activity"
          right={
            <If when={activeFrame()}>
              {(f) => (
                <GBadge
                  label={`#${f().seq}: ${f().dtMs.toFixed(1)}ms (${f().fps.toFixed(1)} FPS) · ${f().presentMode}`}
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
      </GAppear>

      {/* Two-Column Detail: Pipeline Waterfall + Live FPS Curve */}
      <GAppear index={2}>
        <View class="flex-row flex-wrap gap-3">
          <GCard
            title="Render Pipeline Breakdown"
            subtitle={hasVpm() ? "Per-frame backboardd Metal→Vulkan CPU cost (ms)" : "Guest main thread vs async presenter"}
            icon="layers"
            class="flex-1 min-w-72"
          >
            <View class="h-44 rounded-lg overflow-hidden border border-border">
              <Canvas
                class="flex-1"
                draw={(cx, size) => drawPipelineWaterfall(cx, size, pipelineStages())}
              />
            </View>

            <Accordion
              value={openAccordions()}
              multiple={true}
              onChange={(e) => openAccordions.set(e.value)}
              style={{
                borderRadius: 10,
                borderCurve: "continuous",
                borderWidth: 1,
                borderColor: colors.line,
                backgroundColor: colors.inset,
                ...finish.inset,
                paddingHorizontal: 10,
              }}
            >
              <AccordionItem value="metal">
                <AccordionHeader>
                  <AccordionTrigger
                    testID="accordion-metal"
                    class="group flex-row items-center justify-between py-2.5 px-1.5 -mx-1.5 rounded-lg transition-colors duration-150 hover:bg-accent active:opacity-70"
                  >
                    <View class="gap-0.5">
                      <Text class="text-xs font-semibold text-foreground">
                        Metal2Vulkan Backend Counters
                      </Text>
                      <Text class="text-[10px] text-muted-foreground">
                        Per-second draws, passes, inline CB ratio & swapchain timing
                      </Text>
                    </View>
                    <DisclosureChevron accordion={true} />
                  </AccordionTrigger>
                </AccordionHeader>
                <AccordionPanel reveal={true} accessibilityLabel="Metal2Vulkan Backend Counters">
                  <View class="pb-3 pt-1 gap-2">
                    <View class="flex-row flex-wrap gap-1.5">
                      <GBadge
                        label={
                          hasVpm()
                            ? `Draws: ${vpm()!.drawsPerSec}/s · Passes: ${vpm()!.passesPerSec}/s`
                            : `Draws: ${props.state().latestRender.drawCount ?? 0} (${((props.state().latestRender.drawUs ?? 0) / 1000).toFixed(1)}ms)`
                        }
                        tone="info"
                      />
                      <If when={hasVpm() && (vpm()!.m2vInline > 0 || vpm()!.m2vNonInline > 0)}>
                        <GBadge
                          label={`Inline CB: ${inlinePct().toFixed(1)}% (${vpm()!.m2vInline}/${vpm()!.m2vInline + vpm()!.m2vNonInline})`}
                          tone={inlinePct() >= 95 ? "up" : "warn"}
                        />
                      </If>
                      <If when={hasVpm()}>
                        <GBadge
                          label={`Swapchain: fence ${vpm()!.swFenceUs}µs · sched ${vpm()!.swSchedUs}µs · acq ${vpm()!.swAcquireUs}µs`}
                          tone="violet"
                        />
                      </If>
                      <If when={!hasVpm()}>
                        <GBadge
                          label={`Pipelines: ${props.state().latestRender.pipelineCount ?? 0} (${((props.state().latestRender.pipelineUs ?? 0) / 1000).toFixed(1)}ms)`}
                          tone="violet"
                        />
                        <GBadge
                          label={`Textures: ${props.state().latestRender.textureCount ?? 0} · Lookups: ${props.state().latestRender.lookupCount ?? 0}`}
                          tone="neutral"
                        />
                      </If>
                    </View>
                    <If when={hasVpm() && (vpm()?.topGpuPids?.length ?? 0) > 0}>
                      <View class="gap-1 border-t border-line pt-1.5">
                        <Text class="text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">
                          Top GPU Guest PIDs (commits / passes / draws / wait)
                        </Text>
                        <View class="flex-row flex-wrap gap-1.5">
                          {(vpm()?.topGpuPids ?? []).map((gp) => (
                            <GBadge
                              label={`PID ${gp.pid}: ${gp.commits}c / ${gp.passes}p / ${gp.draws}d (${gp.waitMs}ms)`}
                              tone="neutral"
                            />
                          ))}
                        </View>
                      </View>
                    </If>
                  </View>
                </AccordionPanel>
              </AccordionItem>
            </Accordion>
          </GCard>

          <GCard
            title="FPS Timeline"
            subtitle="Rolling 180s presented cadence"
            icon="activity"
            right={
              <GBadge
                label={`${props.state().liveFps.toFixed(1)} FPS`}
                tone="brand"
                dot={true}
                pulse={props.state().connected}
              />
            }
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
                      minMax: Math.max(65, vpm()?.vsyncHz ?? 65),
                      refLines: [
                        { value: 60, label: "60 FPS", color: pal.up },
                        { value: 30, label: "30 FPS", color: pal.warn },
                      ],
                    }
                  );
                }}
              />
            </View>
          </GCard>
        </View>
      </GAppear>
    </Scroll>
  );
}
