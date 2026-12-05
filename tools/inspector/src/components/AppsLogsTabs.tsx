import { Scroll, Text, View, signal } from "nsh";
import {
  Input,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Toolbar,
  ToolbarGroup,
} from "nsh/base";
import type { GuestApp, InspectorState, LogEntry } from "../types";
import { GBadge, GButton, GCard, GSegmented } from "../ui";

export interface AppsTabProps {
  state: () => InspectorState;
  onLaunchApp: (app: GuestApp) => void;
  onStopHost: () => void;
  onRefreshApps: () => void;
  onSetFlag: (name: string, value: string) => void;
}

const FLAG_PRESETS: { name: string; desc: string; options: { value: string; label: string }[] }[] = [
  {
    name: "harmonios-fast-sigtrap",
    desc: "ARM64 TLS fast breakpoint route",
    options: [
      { value: "0", label: "0" },
      { value: "1:input", label: "1:input" },
      { value: "1:continuous", label: "1:continuous" },
    ],
  },
  {
    name: "harmonios-performance",
    desc: "Render phase instrumentation mode",
    options: [
      { value: "off", label: "off" },
      { value: "baseline", label: "baseline" },
      { value: "skip-layer-layout", label: "skip-layout" },
      { value: "skip-layer-display", label: "skip-display" },
    ],
  },
  {
    name: "harmonios-frame-diag",
    desc: "Pixel hash sampling diagnostics",
    options: [
      { value: "0", label: "0" },
      { value: "1", label: "1" },
      { value: "2", label: "2" },
    ],
  },
  {
    name: "harmonios-skip-display",
    desc: "Skip displayIfNeeded during walk",
    options: [
      { value: "0", label: "0" },
      { value: "1", label: "1" },
    ],
  },
];

export function AppsTab(props: AppsTabProps) {
  return (
    <Scroll class="flex-1 bg-background" contentClass="p-4 gap-4">
      <GCard
        title="Installed Harmonios Guest Modules"
        subtitle={`Bundle: ${props.state().bundle} · Host PID: ${props.state().hostPid ?? "stopped"} · ${props.state().apps.length} modules`}
        right={
          <Toolbar class="flex-row items-center gap-2">
            <ToolbarGroup class="flex-row items-center gap-1.5">
              <GButton label="Refresh" variant="outline" size="sm" onPress={props.onRefreshApps} />
              <GButton label="Force Stop Host" variant="destructive" size="sm" onPress={props.onStopHost} />
            </ToolbarGroup>
          </Toolbar>
        }
      >
        <View class="flex-row flex-wrap gap-2.5">
          <Each of={props.state().apps} key={(a) => a.module}>
            {(app) => (
              <View class="w-60 bg-muted/40 border border-border rounded-xl p-3 gap-2">
                <View class="flex-row items-center justify-between gap-2">
                  <Text class="text-xs font-semibold text-foreground line-clamp-1 flex-1">{app().label}</Text>
                  <GBadge label={app().kind} tone={app().kind === "guest" ? "brand" : "neutral"} />
                </View>
                <Text class="text-[10px] text-muted-foreground line-clamp-1">{app().module}</Text>
                <GButton
                  label="Launch"
                  variant="primary"
                  size="sm"
                  class="w-full"
                  onPress={() => props.onLaunchApp(app())}
                />
              </View>
            )}
          </Each>
        </View>
      </GCard>

      {/* Runtime Control Flags with nsh/base ToggleGroup */}
      <GCard
        title="Runtime Control Flags"
        subtitle="Written to /data/storage/el2/base/files/ (takes effect on next cold host start)"
      >
        <View class="gap-2">
          {FLAG_PRESETS.map((preset) => (
            <View class="flex-row flex-wrap items-center justify-between bg-muted/40 border border-border rounded-xl p-3 gap-2">
              <View class="gap-0.5">
                <Text class="text-xs font-semibold text-foreground">{preset.name}</Text>
                <Text class="text-[11px] text-muted-foreground">
                  {`${preset.desc} · Current: ${props.state().flags[preset.name] ?? "(unset)"}`}
                </Text>
              </View>
              <GSegmented
                options={preset.options}
                value={() => props.state().flags[preset.name] ?? ""}
                onChange={(opt) => props.onSetFlag(preset.name, opt)}
              />
            </View>
          ))}
        </View>
      </GCard>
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

const LOG_TAG_OPTIONS = [
  { value: "All", label: "All" },
  { value: "HarmoniosClock", label: "Clock" },
  { value: "HarmoniosScene", label: "Scene" },
  { value: "HarmoniosGpuAudit", label: "GpuAudit" },
  { value: "HarmoniosRender", label: "Render" },
  { value: "HarmoniosRefresh", label: "Refresh" },
  { value: "HarmoniosPerf", label: "Perf" },
] as const;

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
    <View class="flex-1 flex-col bg-background p-4 gap-3">
      <GCard class="p-3 gap-2">
        <GSegmented
          options={LOG_TAG_OPTIONS}
          value={props.selectedTag}
          onChange={(tag) => props.onSelectTag(tag)}
        />
        <View class="flex-row items-center gap-2">
          <Input
            value={props.searchQuery()}
            placeholder="Filter hilog messages..."
            onChange={(e) => props.onSearchChange(e.value)}
            class="flex-1 min-w-0 h-8 px-2.5 rounded-lg bg-background border border-input text-xs text-foreground"
          />
          <GButton
            label={paused() ? "Resume" : "Pause"}
            variant="outline"
            size="sm"
            onPress={() => paused.update((v) => !v)}
          />
          <GButton label="Clear" variant="secondary" size="sm" onPress={props.onClearLogs} />
        </View>
      </GCard>

      <Scroll class="flex-1 bg-card border border-border rounded-xl" contentClass="p-2.5">
        <If
          when={visibleLogs().length > 0}
          else={<Text class="text-xs text-muted-foreground p-4">No matching hilog entries yet.</Text>}
        >
          <Table accessibilityLabel="Device Logs" class="w-full">
            <TableHeader class="border-b border-border">
              <TableRow class="flex-row py-1">
                <TableHead class="w-24">
                  <Text class="text-[10px] font-semibold text-muted-foreground">Time</Text>
                </TableHead>
                <TableHead class="w-6">
                  <Text class="text-[10px] font-semibold text-muted-foreground">L</Text>
                </TableHead>
                <TableHead class="w-24">
                  <Text class="text-[10px] font-semibold text-muted-foreground">Tag</Text>
                </TableHead>
                <TableHead class="flex-1">
                  <Text class="text-[10px] font-semibold text-muted-foreground">Message</Text>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              <Each of={visibleLogs().slice(-150)} key={(row, idx) => `${idx}-${row.ts}-${row.tid}`}>
                {(row) => (
                  <TableRow class="flex-row items-start py-1 border-b border-border/40">
                    <TableCell class="w-24">
                      <Text class="text-[10px] text-muted-foreground">{row().ts.slice(6)}</Text>
                    </TableCell>
                    <TableCell class="w-6">
                      <Text
                        class={`text-[10px] font-bold ${
                          row().level === "E"
                            ? "text-destructive"
                            : row().level === "W"
                              ? "text-amber-500"
                              : "text-emerald-500"
                        }`}
                      >
                        {row().level}
                      </Text>
                    </TableCell>
                    <TableCell class="w-24 pr-1">
                      <Text class="text-[10px] font-medium text-foreground line-clamp-1">
                        {row().tag.replace("Harmonios", "")}
                      </Text>
                    </TableCell>
                    <TableCell class="flex-1">
                      <Text class="text-[11px] text-foreground">{row().msg}</Text>
                    </TableCell>
                  </TableRow>
                )}
              </Each>
            </TableBody>
          </Table>
        </If>
      </Scroll>
    </View>
  );
}
