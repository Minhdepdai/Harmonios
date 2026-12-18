import { Canvas, Scroll, Text, View, computed, signal } from "nsh";
import {
  type SelectItem,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Toolbar,
  ToolbarGroup,
  ToolbarSeparator,
} from "nsh/base";
import { drawFlameChart, hitTestFlameRect } from "../charts";
import type { FlameRect, InspectorState, ProfilerResult } from "../types";
import {
  GAppear,
  GBadge,
  GButton,
  GCard,
  GProgress,
  GSegmented,
  GSelect,
  GSlider,
  chartPalette,
  colors,
  finish,
} from "../ui";

export interface CpuProfilerTabProps {
  state: () => InspectorState;
  profile: () => ProfilerResult | null;
  onStartRecord: (duration: number, tid: number | null) => void;
}

const DURATION_OPTIONS = [
  { value: 3, label: "3s" },
  { value: 5, label: "5s" },
  { value: 10, label: "10s" },
] as const;

const VIEW_MODE_OPTIONS = [
  { value: "bottomUp" as const, label: "Bottom-Up (Self)" },
  { value: "topDown" as const, label: "Top-Down (Total)" },
];

export function CpuProfilerTab(props: CpuProfilerTabProps) {
  const duration = signal<number>(5);
  const selectedTid = signal<number | null>(null);
  const viewMode = signal<"bottomUp" | "topDown">("bottomUp");
  const selectedRect = signal<FlameRect | null>(null);
  const zoomRange = signal<{ x0: number; x1: number }>({ x0: 0, x1: 1 });
  const flameWidth = signal(700);

  const isBusy = () => {
    const s = props.state().profiler.status;
    return s === "recording" || s === "analyzing";
  };

  const progressRatio = () => {
    const p = props.state().profiler;
    if (p.status === "analyzing") return 0.95;
    if (p.status === "recording" && p.duration > 0) {
      return Math.min(0.92, p.elapsedSec / p.duration);
    }
    return 0;
  };

  const zoomFactor = () => {
    const z = zoomRange();
    const span = Math.max(0.125, z.x1 - z.x0);
    return Math.min(8, Math.max(1, 1 / span));
  };

  const setZoomFactor = (factor: number) => {
    const clamped = Math.max(1, Math.min(8, factor));
    const z = zoomRange();
    const center = (z.x0 + z.x1) / 2;
    const half = 0.5 / clamped;
    let x0 = center - half;
    let x1 = center + half;
    if (x0 < 0) {
      x1 -= x0;
      x0 = 0;
    }
    if (x1 > 1) {
      x0 -= x1 - 1;
      x1 = 1;
    }
    zoomRange.set({ x0: Math.max(0, x0), x1: Math.min(1, x1) });
  };

  const threadSelectItems = computed<SelectItem[]>(() => [
    { value: "all", title: "All Host Threads" },
    ...props.state().threads.slice(0, 12).map((t) => ({
      value: String(t.tid),
      title: `${t.name} (${t.tid}) · ${t.cpu.toFixed(0)}%`,
    })),
  ]);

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
    if (
      selectedRect() &&
      selectedRect()!.name === hit.name &&
      selectedRect()!.depth === hit.depth &&
      selectedRect()!.x0 === hit.x0
    ) {
      zoomRange.set({ x0: hit.x0, x1: hit.x1 });
    } else {
      selectedRect.set(hit);
    }
  };

  return (
    <Scroll class="flex-1 bg-background" contentClass="p-4 gap-4">
      {/* Control Toolbar Card */}
      <GAppear index={0}>
        <GCard>
          <Toolbar class="flex-row flex-wrap items-center justify-between gap-2">
            <ToolbarGroup class="flex-row flex-wrap items-center gap-2">
              <GButton
                label={
                  props.state().profiler.status === "recording"
                    ? `Recording ${props.state().profiler.elapsedSec.toFixed(1)}s / ${props.state().profiler.duration}s...`
                    : props.state().profiler.status === "analyzing"
                      ? "Symbolicating & Building Flame Chart..."
                      : `Record CPU Profile (${duration()}s)`
                }
                icon={isBusy() ? "activity" : "play"}
                variant={isBusy() ? "destructive" : "primary"}
                disabled={isBusy()}
                onPress={() => {
                  zoomRange.set({ x0: 0, x1: 1 });
                  selectedRect.set(null);
                  props.onStartRecord(duration(), selectedTid());
                }}
              />

              <GSegmented
                options={DURATION_OPTIONS}
                value={duration}
                onChange={(v) => duration.set(v)}
              />

              <ToolbarSeparator class="w-px h-4 bg-border mx-0.5" />

              <GSelect
                items={threadSelectItems()}
                value={selectedTid() === null ? "all" : String(selectedTid())}
                onChange={(val) => selectedTid.set(!val || val === "all" ? null : Number(val))}
                placeholder="All Host Threads"
                minWidth={190}
                accessibilityLabel="Target CPU thread"
              />
            </ToolbarGroup>

            <View class="flex-row items-center gap-2">
              <If when={props.state().profiler.error}>
                <GBadge label={props.state().profiler.error} tone="down" />
              </If>
              <If when={props.profile()}>
                {(p) => (
                  <GBadge
                    label={`${p().totalSamples} samples · ${p().recordedAt ?? ""} · ${p().frequency ?? 1000} Hz`}
                    tone="neutral"
                  />
                )}
              </If>
            </View>
          </Toolbar>

          <If when={isBusy()}>
            <GProgress
              value={progressRatio()}
              indeterminate={props.state().profiler.status === "analyzing"}
              tone="primary"
              label="CPU profile capture progress"
            />
          </If>
        </GCard>
      </GAppear>

      {/* Subsystem Category Distribution */}
      <If when={props.profile()}>
        {(p) => (
          <GAppear index={1}>
            <GCard
              title="Subsystem Attribution"
              icon="cpu"
              right={
                <View class="flex-row flex-wrap items-center gap-1.5">
                  <GBadge label={`Harmonios ${p().categories.harmonios ?? 0}%`} tone="info" dot={true} />
                  <GBadge label={`iOS Guest ${p().categories.ios ?? 0}%`} tone="violet" dot={true} />
                  <GBadge label={`Vulkan/GPU ${p().categories.gpu ?? 0}%`} tone="warn" dot={true} />
                  <GBadge label={`System ${p().categories.system ?? 0}%`} tone="neutral" dot={true} />
                </View>
              }
            >
              <View class="h-2.5 flex-row rounded-full overflow-hidden bg-muted">
                <View style={{ flexGrow: Math.max(0.1, p().categories.harmonios ?? 0), backgroundColor: chartPalette().info }} />
                <View style={{ flexGrow: Math.max(0.1, p().categories.ios ?? 0), backgroundColor: chartPalette().violet }} />
                <View style={{ flexGrow: Math.max(0.1, p().categories.gpu ?? 0), backgroundColor: chartPalette().warn }} />
                <View style={{ flexGrow: Math.max(0.1, p().categories.system ?? 0), backgroundColor: chartPalette().system }} />
              </View>
            </GCard>
          </GAppear>
        )}
      </If>

      {/* Interactive Flame / Icicle Chart + Gallery Slider Zoom */}
      <GAppear index={2}>
        <GCard
          title="CPU Flame Chart (Top-Down Call Tree)"
          subtitle="Click frame to inspect · Click again to zoom into subtree"
          icon="layers"
          right={
            <View class="flex-row items-center gap-2.5">
              <View class="w-40">
                <GSlider
                  value={zoomFactor()}
                  min={1}
                  max={8}
                  step={0.25}
                  label="Flamechart zoom"
                  format={(v) => `${v.toFixed(1)}x`}
                  onChange={setZoomFactor}
                />
              </View>
              <If when={zoomRange().x0 > 0 || zoomRange().x1 < 1}>
                <GButton
                  label="Reset"
                  variant="secondary"
                  size="xs"
                  onPress={() => zoomRange.set({ x0: 0, x1: 1 })}
                />
              </If>
            </View>
          }
        >
          <View
            class="h-72 rounded-lg overflow-hidden border border-border"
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
                  zoomRange().x1
                )
              }
            />
          </View>

          <If when={selectedRect()}>
            {(sel) => (
              <View
                class="flex-row flex-wrap items-center justify-between p-3 gap-2"
                style={{
                  backgroundColor: colors.inset,
                  borderRadius: 10,
                  borderCurve: "continuous",
                  borderWidth: 1,
                  borderColor: colors.accent,
                  ...finish.inset,
                }}
              >
                <View class="flex-1 gap-0.5 pr-3">
                  <Text class="text-xs font-semibold text-foreground">{sel().name}</Text>
                  <Text class="text-[11px] text-muted-foreground">
                    {`Image: ${sel().image} · Category: ${sel().category} · Depth: ${sel().depth}`}
                  </Text>
                </View>
                <View class="flex-row items-center gap-2">
                  <GBadge label={`Total ${sel().pct.toFixed(2)}% (${sel().samples})`} tone="info" />
                  <GBadge label={`Self ${sel().selfPct.toFixed(2)}% (${sel().selfSamples})`} tone="warn" />
                  <GButton
                    label="Zoom"
                    variant="primary"
                    size="xs"
                    onPress={() => zoomRange.set({ x0: sel().x0, x1: sel().x1 })}
                  />
                </View>
              </View>
            )}
          </If>
        </GCard>
      </GAppear>

      {/* Function Hotspots Table + Sampled Threads */}
      <GAppear index={3}>
        <View class="flex-row flex-wrap gap-3">
          <GCard
            title="Function Hotspots"
            icon="cpu"
            right={
              <GSegmented
                options={VIEW_MODE_OPTIONS}
                value={viewMode}
                size="small"
                onChange={(m) => viewMode.set(m)}
              />
            }
            class="flex-1 min-w-80"
          >
            <Table accessibilityLabel="Function Hotspots" class="w-full">
              <TableHeader class="border-b border-border">
                <TableRow class="flex-row py-1.5">
                  <TableHead class="w-16">
                    <Text class="text-[11px] font-semibold text-muted-foreground">Self %</Text>
                  </TableHead>
                  <TableHead class="w-16">
                    <Text class="text-[11px] font-semibold text-muted-foreground">Total %</Text>
                  </TableHead>
                  <TableHead class="flex-1">
                    <Text class="text-[11px] font-semibold text-muted-foreground">Symbol</Text>
                  </TableHead>
                  <TableHead class="w-32 items-end">
                    <Text class="text-[11px] font-semibold text-muted-foreground">Binary</Text>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                <Each of={hotspots().slice(0, 18)} key={(r, idx) => `${idx}-${r.symbol}`}>
                  {(row) => (
                    <TableRow class="flex-row items-center py-1.5 px-1 rounded-md border-b border-line transition-colors duration-100 hover:bg-hover">
                      <TableCell class="w-16">
                        <Text class="text-[11px] font-semibold text-foreground tabular-nums">
                          {`${row().selfPct.toFixed(1)}%`}
                        </Text>
                      </TableCell>
                      <TableCell class="w-16">
                        <Text class="text-[11px] text-muted-foreground tabular-nums">
                          {`${row().totalPct.toFixed(1)}%`}
                        </Text>
                      </TableCell>
                      <TableCell class="flex-1 pr-2">
                        <Text class="text-[11px] text-foreground line-clamp-1">{row().symbol}</Text>
                      </TableCell>
                      <TableCell class="w-32 items-end">
                        <Text class="text-[10px] text-muted-foreground line-clamp-1">{row().image}</Text>
                      </TableCell>
                    </TableRow>
                  )}
                </Each>
              </TableBody>
            </Table>
          </GCard>

          <GCard title="Sampled Threads" subtitle="Share of hiperf samples" icon="activity" class="w-64">
            <Each of={props.profile()?.threads ?? []} key={(t) => t.tid}>
              {(t) => (
                <View class="gap-1 py-1">
                  <View class="flex-row justify-between">
                    <Text class="text-[11px] font-medium text-foreground">{`TID ${t().tid}`}</Text>
                    <Text class="text-[11px] font-semibold text-muted-foreground tabular-nums">
                      {`${t().pct.toFixed(1)}%`}
                    </Text>
                  </View>
                  <GProgress value={t().pct / 100} tone="primary" label={`Thread ${t().tid}`} />
                </View>
              )}
            </Each>
          </GCard>
        </View>
      </GAppear>
    </Scroll>
  );
}
