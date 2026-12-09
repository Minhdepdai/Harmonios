import { Scroll, Text, View, computed, signal } from "nsh";
import { ResizablePanel, ResizablePanelGroup } from "nsh/base";
import { Icon } from "../icons";
import type { NetworkRequest } from "../types";
import {
  GBadge,
  GButton,
  GIconButton,
  GInput,
  GSegmented,
  GSwitch,
  colors,
  finish,
  pushToast,
  resizableHandleLook,
} from "../ui";

export interface NetworkTabProps {
  requests: () => NetworkRequest[];
  recording: () => boolean;
  filterType: () => string;
  searchQuery: () => string;
  preserveLog: () => boolean;
  onToggleRecording: () => void;
  onSelectFilterType: (t: string) => void;
  onSearchChange: (q: string) => void;
  onTogglePreserveLog: (v: boolean) => void;
  onClear: () => void;
}

type DetailTab = "headers" | "payload" | "response" | "timing";

const FILTER_TYPE_OPTIONS = [
  { value: "all", label: "All" },
  { value: "xhr", label: "Fetch/XHR" },
  { value: "doc", label: "Doc" },
  { value: "dns", label: "DNS" },
  { value: "err", label: "Errors" },
] as const;

const DETAIL_TAB_OPTIONS: { value: DetailTab; label: string }[] = [
  { value: "headers", label: "Headers" },
  { value: "payload", label: "Payload" },
  { value: "response", label: "Response" },
  { value: "timing", label: "Timing" },
];

function formatBytes(n: number): string {
  if (!n || n <= 0) return "0 B";
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / (1024 * 1024)).toFixed(2)} MB`;
}

function formatDuration(ms: number, state: string): string {
  if (state === "pending") return "Pending";
  if (ms < 1) return "<1 ms";
  if (ms < 1000) return `${Math.round(ms)} ms`;
  return `${(ms / 1000).toFixed(2)} s`;
}

function tryPrettyJson(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "";
  if (trimmed.startsWith("{") || trimmed.startsWith("[")) {
    try {
      return JSON.stringify(JSON.parse(trimmed), null, 2);
    } catch {
      return raw;
    }
  }
  return raw;
}

function buildCurlCommand(req: NetworkRequest): string {
  const parts: string[] = [`curl -X ${req.method || "GET"} '${req.url.replace(/'/g, "'\\''")}'`];
  for (const [k, v] of Object.entries(req.reqHeaders || {})) {
    parts.push(`-H '${k}: ${v.replace(/'/g, "'\\''")}'`);
  }
  if (req.reqBody && !req.reqBodyBinary) {
    parts.push(`--data-raw '${req.reqBody.replace(/'/g, "'\\''")}'`);
  }
  return parts.join(" \\\n  ");
}

function statusBadgeTone(req: NetworkRequest): "up" | "info" | "warn" | "down" | "neutral" {
  if (req.state === "pending") return "neutral";
  if (req.state === "error" || req.errorCode !== 0 || req.status >= 500) return "down";
  if (req.status >= 400) return "warn";
  if (req.status >= 300) return "info";
  if (req.status >= 200) return "up";
  return "neutral";
}

function statusShortLabel(req: NetworkRequest): string {
  if (req.state === "pending") return "···";
  if (req.errorCode !== 0) return `ERR ${req.errorCode}`;
  if (req.status > 0) return String(req.status);
  return "ERR";
}

function waterfallBarColor(req: NetworkRequest): string {
  if (req.state === "error" || req.errorCode !== 0 || req.status >= 400) return "#ef4444";
  if (req.state === "pending") return "#9ca3af";
  if (req.resourceType === "doc") return "#3b82f6";
  if (req.resourceType === "dns") return "#a855f7";
  return "#22c55e";
}

function shortDisplayName(req: NetworkRequest): string {
  if (req.resourceType === "dns") return req.host || req.url;
  const p = req.path || "/";
  if (p === "/") return req.host || req.url;
  const noQuery = p.split("?")[0];
  const seg = noQuery.split("/").filter(Boolean).pop();
  return seg ? (p.includes("?") ? `${seg}?${p.split("?")[1]}` : seg) : p;
}

export function NetworkTab(props: NetworkTabProps) {
  const selectedId = signal<string | null>(null);
  const detailTab = signal<DetailTab>("headers");

  const filteredRequests = computed(() => {
    const q = props.searchQuery().trim().toLowerCase();
    const ftype = props.filterType();
    return props.requests().filter((r) => {
      if (ftype === "xhr" && r.resourceType !== "xhr") return false;
      if (ftype === "doc" && r.resourceType !== "doc") return false;
      if (ftype === "dns" && r.resourceType !== "dns") return false;
      if (ftype === "err" && r.state !== "error") return false;
      if (q) {
        const hay = `${r.url} ${r.host} ${r.method} ${r.status} ${r.statusText} ${r.mimeType}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  });

  const selectedRequest = computed<NetworkRequest | null>(() => {
    const id = selectedId();
    if (!id) return null;
    return props.requests().find((r) => r.id === id) ?? null;
  });

  const waterfallBounds = computed(() => {
    const list = filteredRequests();
    if (list.length === 0) return { minStart: 0, spanMs: 1000 };
    let minStart = list[0].startedAt;
    let maxEnd = list[0].finishedAt ?? list[0].startedAt + Math.max(list[0].durationMs, 10) / 1000;
    for (const r of list) {
      if (r.startedAt < minStart) minStart = r.startedAt;
      const end = r.finishedAt ?? r.startedAt + Math.max(r.durationMs, 10) / 1000;
      if (end > maxEnd) maxEnd = end;
    }
    const spanMs = Math.max((maxEnd - minStart) * 1000, 100);
    return { minStart, spanMs };
  });

  const summaryStats = computed(() => {
    const all = props.requests();
    const vis = filteredRequests();
    let totalBytes = 0;
    let errCount = 0;
    let durSum = 0;
    let doneCount = 0;
    for (const r of vis) {
      totalBytes += r.respSize + r.reqSize;
      if (r.state === "error") errCount += 1;
      if (r.state !== "pending") {
        durSum += r.durationMs;
        doneCount += 1;
      }
    }
    const avgMs = doneCount > 0 ? Math.round(durSum / doneCount) : 0;
    return {
      shown: vis.length,
      total: all.length,
      totalBytes,
      errCount,
      avgMs,
    };
  });

  const renderKeyValueTable = (entries: [string, string][], emptyText: string) => {
    if (entries.length === 0) {
      return <Text class="text-[11px] text-muted-foreground py-2">{emptyText}</Text>;
    }
    return (
      <View class="gap-1">
        {entries.map(([k, v]) => (
          <View class="flex-row items-start gap-2 py-0.5 border-b border-border">
            <Text class="w-40 text-[11px] font-semibold text-muted-foreground font-mono shrink-0">{k}:</Text>
            <Text class="flex-1 text-[11px] text-foreground font-mono">{v}</Text>
          </View>
        ))}
      </View>
    );
  };

  return (
    <View testID="network-tab" class="flex-1 flex-col bg-background overflow-hidden">
      {/* F12 DevTools Top Toolbar */}
      <View class="px-3 py-2 bg-card border-b border-border gap-2">
        <View class="flex-row flex-wrap items-center gap-2">
          <GButton
            testID="network-record-toggle"
            label={props.recording() ? "Recording" : "Paused"}
            icon={props.recording() ? "stop" : "play"}
            variant={props.recording() ? "destructive" : "secondary"}
            size="xs"
            onPress={props.onToggleRecording}
          />
          <GButton
            testID="network-clear-btn"
            label="Clear"
            icon="trash"
            variant="secondary"
            size="xs"
            onPress={() => {
              selectedId.set(null);
              props.onClear();
            }}
          />
          <View class="flex-1 min-w-44">
            <GInput
              value={props.searchQuery()}
              placeholder="Filter URL, host, method, status..."
              onChange={(v) => props.onSearchChange(v)}
              class="w-full"
            />
          </View>
          <GSegmented
            options={FILTER_TYPE_OPTIONS}
            value={props.filterType}
            size="small"
            onChange={(t) => props.onSelectFilterType(t)}
          />
          <View class="flex-row items-center gap-1.5 pl-1">
            <GSwitch
              checked={props.preserveLog()}
              onChange={(v) => props.onTogglePreserveLog(v)}
            />
            <Text class="text-[11px] text-muted-foreground">Preserve log</Text>
          </View>
        </View>
      </View>

      {/* Main Split Pane: Request List + F12 Detail Drawer */}
      <ResizablePanelGroup
        axis="horizontal"
        class="flex-1 overflow-hidden"
        {...resizableHandleLook("horizontal")}
      >
        {/* Left: Request Table with Waterfall */}
        <ResizablePanel minSize={300}>
          <View class="flex-1 flex-col bg-background overflow-hidden">
            {/* Table Header */}
            <View class="flex-row items-center px-3 py-1.5 bg-card border-b border-border gap-2">
              <Text class="flex-1 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">
                Name
              </Text>
              <Text class="w-20 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">
                Status
              </Text>
              <Text class="w-14 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">
                Method
              </Text>
              <Text class="w-14 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">
                Type
              </Text>
              <Text class="w-16 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground text-right">
                Size
              </Text>
              <Text class="w-16 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground text-right">
                Time
              </Text>
              <Text class="w-28 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">
                Waterfall
              </Text>
            </View>

            {/* Request Rows */}
            <Scroll class="flex-1" contentClass="pb-2">
              <If
                when={filteredRequests().length > 0}
                else={
                  <View class="p-8 items-center justify-center gap-2">
                    <Icon name="globe" size={26} tint={colors.muted} />
                    <Text class="text-xs font-semibold text-foreground">No network requests captured yet</Text>
                    <Text class="text-[11px] text-muted-foreground">
                      Trigger NSURLSession, WKWebView, or DNS activity on the device to inspect requests here.
                    </Text>
                  </View>
                }
              >
                <Each of={filteredRequests()} key={(r) => r.id}>
                  {(req) => {
                    const isSel = () => selectedId() === req().id;
                    const isErr = () => req().state === "error" || req().errorCode !== 0 || req().status >= 400;
                    const barMetrics = () => {
                      const b = waterfallBounds();
                      const offsetPct = Math.max(
                        0,
                        Math.min(92, (((req().startedAt - b.minStart) * 1000) / b.spanMs) * 100)
                      );
                      const widthPct = Math.max(
                        4,
                        Math.min(100 - offsetPct, (Math.max(req().durationMs, 8) / b.spanMs) * 100)
                      );
                      return {
                        leftPx: Math.round((offsetPct / 100) * 104),
                        widthPx: Math.max(4, Math.round((widthPct / 100) * 104)),
                      };
                    };
                    return (
                      <View
                        role="button"
                        testID={`net-row-${req().id}`}
                        onPress={() => selectedId.set(req().id)}
                        class={`flex-row items-center px-3 py-1.5 border-b border-border gap-2 transition-colors duration-100 ${
                          isSel() ? "bg-sidebar-accent" : "hover:bg-hover"
                        }`}
                      >
                        <View class="flex-1 min-w-0 gap-0.5">
                          <Text
                            class={`text-xs font-mono line-clamp-1 ${
                              isErr() ? "text-destructive font-semibold" : "text-foreground font-medium"
                            }`}
                          >
                            {shortDisplayName(req())}
                          </Text>
                          <Text class="text-[10px] text-muted-foreground font-mono line-clamp-1">
                            {`${req().host} · ${req().startTs}`}
                          </Text>
                        </View>
                        <View class="w-20">
                          <GBadge label={statusShortLabel(req())} tone={statusBadgeTone(req())} />
                        </View>
                        <Text class="w-14 text-[11px] font-semibold text-foreground font-mono">
                          {req().method}
                        </Text>
                        <Text class="w-14 text-[11px] text-muted-foreground font-mono">
                          {req().resourceType}
                        </Text>
                        <Text class="w-16 text-[11px] text-foreground font-mono tabular-nums text-right">
                          {formatBytes(req().respSize > 0 ? req().respSize : req().reqSize)}
                        </Text>
                        <Text class="w-16 text-[11px] text-muted-foreground font-mono tabular-nums text-right">
                          {formatDuration(req().durationMs, req().state)}
                        </Text>
                        <View
                          class="w-28 h-3 rounded-sm overflow-hidden flex-row items-center"
                          style={{ backgroundColor: colors.inset, borderWidth: 1, borderColor: colors.line }}
                        >
                          <View
                            style={{
                              marginLeft: barMetrics().leftPx,
                              width: barMetrics().widthPx,
                              height: 6,
                              borderRadius: 2,
                              backgroundColor: waterfallBarColor(req()),
                            }}
                          />
                        </View>
                      </View>
                    );
                  }}
                </Each>
              </If>
            </Scroll>
          </View>
        </ResizablePanel>

        {/* Right: Chrome F12 Request Inspector Drawer */}
        <ResizablePanel
          size={420}
          minSize={300}
          maxSize={680}
          fixed={true}
          visible={selectedRequest() !== null}
        >
          <If when={selectedRequest() !== null}>
            {() => {
              const req = () => selectedRequest()!;
              return (
                <View testID="network-detail-drawer" class="flex-1 flex-col bg-card border-l border-border overflow-hidden">
                  {/* Drawer Header */}
                  <View class="px-3 py-2 border-b border-border gap-2">
                    <View class="flex-row items-center justify-between gap-2">
                      <View class="flex-row items-center gap-1.5 flex-1 min-w-0">
                        <GBadge label={req().method} tone="brand" />
                        <GBadge label={req().statusText} tone={statusBadgeTone(req())} />
                        <Text class="text-[11px] text-muted-foreground font-mono line-clamp-1">
                          {req().source}
                        </Text>
                      </View>
                      <View class="flex-row items-center gap-1">
                        <GButton
                          label="Copy cURL"
                          variant="ghost"
                          size="xs"
                          onPress={() => {
                            const curl = buildCurlCommand(req());
                            pushToast({
                              title: "cURL Command Prepared",
                              description: curl.slice(0, 120),
                              tone: "info",
                            });
                          }}
                        />
                        <GIconButton
                          icon="close"
                          variant="ghost"
                          label="Close request details"
                          onPress={() => selectedId.set(null)}
                        />
                      </View>
                    </View>
                    <GSegmented
                      options={DETAIL_TAB_OPTIONS}
                      value={detailTab}
                      size="small"
                      onChange={(t) => detailTab.set(t)}
                    />
                  </View>

                  {/* Drawer Body */}
                  <Scroll class="flex-1 bg-background" contentClass="p-3 gap-3">
                    <If when={detailTab() === "headers"}>
                      <View
                        class="p-3 gap-2"
                        style={{
                          backgroundColor: colors.surface,
                          borderWidth: 1,
                          borderColor: colors.border,
                          borderRadius: 10,
                          ...finish.card,
                        }}
                      >
                        <Text class="text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">
                          General
                        </Text>
                        {renderKeyValueTable(
                          [
                            ["Request URL", req().url],
                            ["Request Method", req().method],
                            ["Status", req().statusText],
                            ["Source", req().source],
                            ["MIME Type", req().mimeType || "-"],
                            ["Started At", req().startTs || "-"],
                            ...(req().errorMsg ? [["Error", req().errorMsg] as [string, string]] : []),
                          ],
                          "No general info"
                        )}
                      </View>

                      <View
                        class="p-3 gap-2"
                        style={{
                          backgroundColor: colors.surface,
                          borderWidth: 1,
                          borderColor: colors.border,
                          borderRadius: 10,
                          ...finish.card,
                        }}
                      >
                        <Text class="text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">
                          {`Response Headers (${Object.keys(req().respHeaders || {}).length})`}
                        </Text>
                        {renderKeyValueTable(
                          Object.entries(req().respHeaders || {}),
                          "No response headers captured."
                        )}
                      </View>

                      <View
                        class="p-3 gap-2"
                        style={{
                          backgroundColor: colors.surface,
                          borderWidth: 1,
                          borderColor: colors.border,
                          borderRadius: 10,
                          ...finish.card,
                        }}
                      >
                        <Text class="text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">
                          {`Request Headers (${Object.keys(req().reqHeaders || {}).length})`}
                        </Text>
                        {renderKeyValueTable(
                          Object.entries(req().reqHeaders || {}),
                          "No request headers captured."
                        )}
                      </View>
                    </If>

                    <If when={detailTab() === "payload"}>
                      <View
                        class="p-3 gap-2"
                        style={{
                          backgroundColor: colors.surface,
                          borderWidth: 1,
                          borderColor: colors.border,
                          borderRadius: 10,
                          ...finish.card,
                        }}
                      >
                        <View class="flex-row items-center justify-between">
                          <Text class="text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">
                            Request Payload
                          </Text>
                          <GBadge
                            label={`${formatBytes(req().reqSize)}${req().reqBodyBinary ? " · binary" : ""}`}
                            tone="neutral"
                          />
                        </View>
                        <Text class="text-[11px] font-mono text-foreground">
                          {req().reqBody
                            ? req().reqBodyBinary
                              ? req().reqBody
                              : tryPrettyJson(req().reqBody)
                            : "(No request body)"}
                        </Text>
                      </View>
                    </If>

                    <If when={detailTab() === "response"}>
                      <View
                        class="p-3 gap-2"
                        style={{
                          backgroundColor: colors.surface,
                          borderWidth: 1,
                          borderColor: colors.border,
                          borderRadius: 10,
                          ...finish.card,
                        }}
                      >
                        <View class="flex-row items-center justify-between">
                          <Text class="text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">
                            Response Body
                          </Text>
                          <GBadge
                            label={`${formatBytes(req().respSize)} · ${req().mimeType || "unknown"}`}
                            tone="neutral"
                          />
                        </View>
                        <Text class="text-[11px] font-mono text-foreground">
                          {req().respBody
                            ? req().respBodyBinary
                              ? req().respBody
                              : tryPrettyJson(req().respBody)
                            : req().errorMsg
                              ? `Request failed: ${req().errorMsg}`
                              : "(No response body captured)"}
                        </Text>
                      </View>
                    </If>

                    <If when={detailTab() === "timing"}>
                      <View
                        class="p-3 gap-3"
                        style={{
                          backgroundColor: colors.surface,
                          borderWidth: 1,
                          borderColor: colors.border,
                          borderRadius: 10,
                          ...finish.card,
                        }}
                      >
                        <Text class="text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">
                          Request Timing
                        </Text>
                        <View class="gap-2">
                          <View class="flex-row items-center justify-between">
                            <Text class="text-xs text-muted-foreground">Queued / Started</Text>
                            <Text class="text-xs font-mono text-foreground">{req().startTs}</Text>
                          </View>
                          <View class="flex-row items-center justify-between">
                            <Text class="text-xs text-muted-foreground">Total Duration</Text>
                            <Text class="text-xs font-mono font-semibold text-foreground">
                              {formatDuration(req().durationMs, req().state)}
                            </Text>
                          </View>
                          <View
                            class="h-4 rounded overflow-hidden flex-row items-center px-1"
                            style={{ backgroundColor: colors.inset, borderWidth: 1, borderColor: colors.line }}
                          >
                            <View
                              style={{
                                width: req().state === "pending" ? 36 : "100%",
                                height: 8,
                                borderRadius: 3,
                                backgroundColor: waterfallBarColor(req()),
                              }}
                            />
                          </View>
                          <View class="flex-row items-center justify-between">
                            <Text class="text-[11px] text-muted-foreground">Upload / Request Size</Text>
                            <Text class="text-[11px] font-mono text-foreground">{formatBytes(req().reqSize)}</Text>
                          </View>
                          <View class="flex-row items-center justify-between">
                            <Text class="text-[11px] text-muted-foreground">Download / Response Size</Text>
                            <Text class="text-[11px] font-mono text-foreground">{formatBytes(req().respSize)}</Text>
                          </View>
                        </View>
                      </View>
                    </If>
                  </Scroll>
                </View>
              );
            }}
          </If>
        </ResizablePanel>
      </ResizablePanelGroup>

      {/* Bottom Chrome DevTools-style Summary Bar */}
      <View class="px-3 py-1.5 bg-card border-t border-border flex-row items-center justify-between gap-3">
        <View class="flex-row items-center gap-3">
          <Text class="text-[11px] text-muted-foreground font-mono tabular-nums">
            {`${summaryStats().shown} / ${summaryStats().total} requests`}
          </Text>
          <Text class="text-[11px] text-muted-foreground font-mono tabular-nums">
            {`${formatBytes(summaryStats().totalBytes)} transferred`}
          </Text>
          <Text class="text-[11px] text-muted-foreground font-mono tabular-nums">
            {`Avg ${summaryStats().avgMs} ms`}
          </Text>
        </View>
        <View class="flex-row items-center gap-2">
          <If when={summaryStats().errCount > 0}>
            <GBadge label={`${summaryStats().errCount} errors`} tone="down" />
          </If>
          <GBadge
            label={props.recording() ? "Live Capture" : "Capture Paused"}
            tone={props.recording() ? "up" : "neutral"}
          />
        </View>
      </View>
    </View>
  );
}
