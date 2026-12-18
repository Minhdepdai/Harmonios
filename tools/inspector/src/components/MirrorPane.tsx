import type { GestureResponderEvent } from "nsh";
import { Canvas, Easing, Image, Text, View, createMotion, effect, signal } from "nsh";
import { Toolbar, ToolbarGroup, ToolbarSeparator } from "nsh/base";
import { Icon } from "../icons";
import {
  GBadge,
  GButton,
  GIconButton,
  GInput,
  GProgress,
  GSlider,
  GSwitch,
  colors,
  finish,
} from "../ui";

export type MirrorKey =
  | "home"
  | "back"
  | "power"
  | "app_switch"
  | "enter"
  | "delete"
  | "vol_up"
  | "vol_down";

export interface MirrorMeta {
  width: number;
  height: number;
  seq: number;
  bytes: number;
  captureMs: number;
  fps: number;
  active: boolean;
  error: string;
  baseUrl: string;
}

export interface MirrorPaneProps {
  meta: () => MirrorMeta;
  connected: () => boolean;
  liveMirror: () => boolean;
  mirrorIntervalMs?: () => number;
  compact?: boolean;
  onToggleLive: () => void;
  onIntervalChange?: (ms: number) => void;
  onManualRefresh: () => void;
  onSaveScreenshot?: () => void;
  onEnterMirroring?: () => void;
  onTap: (x: number, y: number) => void;
  onLongPress?: (x: number, y: number) => void;
  onSwipe: (x1: number, y1: number, x2: number, y2: number, durationMs: number) => void;
  onKey: (key: MirrorKey) => void;
  onText: (text: string) => void;
}

interface DragState {
  startLx: number;
  startLy: number;
  startPageX: number;
  startPageY: number;
  startDevX: number;
  startDevY: number;
  currLx: number;
  currLy: number;
  currDevX: number;
  currDevY: number;
  startedAt: number;
}

export function MirrorPane(props: MirrorPaneProps) {
  const stageSize = signal({ width: 280, height: 540 });
  const settledSeq = signal(0);
  const imgError = signal("");
  const drag = signal<DragState | null>(null);
  const lastFeedback = signal<{ kind: string; text: string; px: number; py: number } | null>(null);
  const textDraft = signal("");
  const tapMotion = createMotion({ initial: { opacity: 0, scale: 0.4 } });

  // Reset settled frame when device disconnects or mirror resets to seq 0
  effect(() => {
    const seq = props.meta().seq;
    if (seq === 0 || !props.connected()) {
      settledSeq.set(0);
    }
  });

  // Compute exact aspect-preserving screen dimensions that fit inside the stage
  const screenDims = () => {
    const fw = Math.max(1, props.meta().width || 1272);
    const fh = Math.max(1, props.meta().height || 2860);
    const ratio = fh / fw;
    const st = stageSize();
    // Leave room for the 8px dark bezel + subtle stage padding
    const availW = Math.max(120, st.width - 28);
    const availH = Math.max(200, st.height - 28);
    const h = Math.min(availH, availW * ratio);
    const w = h / ratio;
    return { width: Math.round(w), height: Math.round(h), fw, fh };
  };

  const toDeviceCoords = (lx: number, ly: number) => {
    const d = screenDims();
    const clampedX = Math.max(0, Math.min(d.width, lx));
    const clampedY = Math.max(0, Math.min(d.height, ly));
    const devX = Math.max(0, Math.min(d.fw - 1, Math.round((clampedX / Math.max(1, d.width)) * d.fw)));
    const devY = Math.max(0, Math.min(d.fh - 1, Math.round((clampedY / Math.max(1, d.height)) * d.fh)));
    return { lx: clampedX, ly: clampedY, devX, devY };
  };

  const playRipple = (px: number, py: number, kind: string, text: string, big = false) => {
    lastFeedback.set({ kind, text, px, py });
    tapMotion.play({
      duration: big ? 480 : 340,
      easing: Easing.out(Easing.cubic),
      keyframes: { opacity: [0.95, 0], scale: [0.45, big ? 2.4 : 1.75] },
    });
  };

  const onResponderGrant = (e: GestureResponderEvent) => {
    const p = toDeviceCoords(e.locationX, e.locationY);
    drag.set({
      startLx: p.lx,
      startLy: p.ly,
      startPageX: e.pageX,
      startPageY: e.pageY,
      startDevX: p.devX,
      startDevY: p.devY,
      currLx: p.lx,
      currLy: p.ly,
      currDevX: p.devX,
      currDevY: p.devY,
      startedAt: Date.now(),
    });
  };

  const onResponderMove = (e: GestureResponderEvent) => {
    const s = drag();
    if (!s) return;
    const nextLx = s.startLx + (e.pageX - s.startPageX);
    const nextLy = s.startLy + (e.pageY - s.startPageY);
    const p = toDeviceCoords(nextLx, nextLy);
    drag.set({
      ...s,
      currLx: p.lx,
      currLy: p.ly,
      currDevX: p.devX,
      currDevY: p.devY,
    });
  };

  const onResponderRelease = (e: GestureResponderEvent) => {
    const s = drag();
    drag.set(null);
    if (!s) return;
    const nextLx = s.startLx + (e.pageX - s.startPageX);
    const nextLy = s.startLy + (e.pageY - s.startPageY);
    const end = toDeviceCoords(nextLx, nextLy);
    const elapsed = Math.max(60, Date.now() - s.startedAt);
    const movedDev = Math.abs(end.devX - s.startDevX) + Math.abs(end.devY - s.startDevY);

    if (movedDev > 24) {
      const dur = Math.max(120, Math.min(1200, elapsed));
      playRipple(end.lx, end.ly, "swipe", `Swipe (${s.startDevX},${s.startDevY}) → (${end.devX},${end.devY})`);
      props.onSwipe(s.startDevX, s.startDevY, end.devX, end.devY, dur);
    } else if (elapsed >= 520 && props.onLongPress) {
      playRipple(end.lx, end.ly, "long", `Long Press (${end.devX}, ${end.devY})`, true);
      props.onLongPress(end.devX, end.devY);
    } else {
      playRipple(end.lx, end.ly, "tap", `Tap (${end.devX}, ${end.devY})`);
      props.onTap(end.devX, end.devY);
    }
  };

  const sendText = () => {
    const t = textDraft().trim();
    if (!t) return;
    textDraft.set("");
    props.onText(t);
  };

  const frameUrl = (seq: number) => {
    const base = props.meta().baseUrl;
    return base && seq > 0 ? `${base}/mirror.jpg?seq=${seq}` : "";
  };

  const currentSeq = () => props.meta().seq;
  const hasStream = () => props.connected() && Boolean(props.meta().baseUrl);
  const statusLine = () => {
    const m = props.meta();
    if (m.error) return m.error;
    if (imgError()) return `Image error: ${imgError()}`;
    if (lastFeedback()) return lastFeedback()!.text;
    if (m.seq > 0) {
      const kb = (m.bytes / 1024).toFixed(0);
      return `Frame #${m.seq} · ${kb} KB · ${m.captureMs}ms${m.fps > 0 ? ` · ${m.fps.toFixed(1)} fps` : ""}`;
    }
    return "Tap, hold, or drag on screen to control device";
  };

  return (
    <View class="flex-1 flex-col bg-sidebar p-3 gap-2.5">
      {/* Mirror Header */}
      <View class="flex-row flex-wrap items-center justify-between gap-2">
        <View class="flex-row items-center gap-2">
          <Icon name="mobile" size={14} tint={colors.muted} />
          <Text class="text-xs font-semibold text-sidebar-foreground">Device Mirror</Text>
          <GBadge label={`${props.meta().width}×${props.meta().height}`} tone="neutral" />
          <If when={props.meta().fps > 0}>
            <GBadge label={`${props.meta().fps.toFixed(1)} fps`} tone="up" dot={true} />
          </If>
        </View>
        <View class="flex-row items-center gap-1.5">
          <GSwitch
            checked={props.liveMirror()}
            label={props.liveMirror() ? "Live" : "Paused"}
            onChange={() => props.onToggleLive()}
          />
          <GIconButton
            icon="refresh"
            label="Capture Frame Now"
            variant="secondary"
            onPress={props.onManualRefresh}
          />
          <If when={Boolean(props.onSaveScreenshot)}>
            <GIconButton
              icon="camera"
              label="Save Screenshot to Downloads"
              variant="secondary"
              disabled={!hasStream() || currentSeq() === 0}
              onPress={() => props.onSaveScreenshot?.()}
            />
          </If>
          <If when={Boolean(props.onEnterMirroring)}>
            <GIconButton
              icon="pip"
              label="Shrink to Mirroring Mode (⌘M)"
              variant="secondary"
              onPress={() => props.onEnterMirroring?.()}
            />
          </If>
        </View>
      </View>

      {/* Mirror Capture Cadence Slider (controls Rust hm-mirror-capture sleep directly) */}
      <If when={Boolean(props.mirrorIntervalMs && props.onIntervalChange)}>
        <View class="flex-row items-center gap-2 px-1">
          <Text class="text-[10px] font-medium text-muted-foreground">Gap</Text>
          <View class="flex-1">
            <GSlider
              value={(props.mirrorIntervalMs?.() ?? 150) / 1000}
              min={0.1}
              max={2.0}
              step={0.05}
              label="Mirror capture gap"
              format={(v) => `${v.toFixed(2)}s`}
              onChange={(sec) => props.onIntervalChange?.(Math.round(sec * 1000))}
            />
          </View>
        </View>
      </If>

      {/* Aspect-Preserving Phone Bezel Stage */}
      <View
        class="flex-1 items-center justify-center p-2 overflow-hidden"
        style={{
          backgroundColor: colors.inset,
          borderRadius: 12,
          borderCurve: "continuous",
          borderWidth: 1,
          borderColor: colors.line,
          ...finish.inset,
        }}
        onLayout={(e) => {
          const { width, height } = e.bounds.size;
          if (width > 60 && height > 100) {
            stageSize.set({ width, height });
          }
        }}
      >
        <If
          when={hasStream()}
          else={
            <View class="items-center justify-center p-4 gap-2">
              <GBadge label="Demo Mode" tone="warn" dot={true} />
              <Text class="text-xs font-semibold text-foreground">No Live Device Attached</Text>
              <Text class="text-[11px] text-muted-foreground text-center">
                Use "Switch Device" in the title bar to connect a HarmonyOS device for live mirroring and direct touch/drag control.
              </Text>
            </View>
          }
        >
          {/* Sleek Dark Phone Bezel (inspired by harmony-workbench-dsh) */}
          <View
            style={{
              padding: 6,
              borderRadius: 26,
              borderCurve: "continuous",
              backgroundColor: "#14161a",
              borderWidth: 1,
              borderColor: "rgba(255,255,255,0.12)",
              boxShadow: "0 14px 36px rgba(0,0,0,0.42)",
            }}
          >
            <View
              style={{
                width: screenDims().width,
                height: screenDims().height,
                borderRadius: 20,
                borderCurve: "continuous",
                overflow: "hidden",
                backgroundColor: "#000000",
                position: "relative",
              }}
              onStartShouldSetResponder={() => true}
              onMoveShouldSetResponder={() => true}
              onResponderGrant={onResponderGrant}
              onResponderMove={onResponderMove}
              onResponderRelease={onResponderRelease}
              onResponderTerminate={() => drag.set(null)}
            >
              {/* Waiting Overlay before Frame #1 arrives */}
              <If when={currentSeq() === 0}>
                <View class="flex-1 items-center justify-center p-5 gap-2.5">
                  <Icon name="mobile" size={24} tint="#9a9ea5" />
                  <Text class="text-xs font-medium text-[#eeeff1] text-center">
                    Capturing first frame…
                  </Text>
                  <View class="w-32">
                    <GProgress value={0} indeterminate={true} label="Waiting for mirror frame" />
                  </View>
                </View>
              </If>

              {/* Double-Buffered Images: settled frame stays rock-solid underneath while next seq decodes */}
              <If when={settledSeq() > 0}>
                <Image
                  src={frameUrl(settledSeq())}
                  fadeDuration={0}
                  style={{
                    position: "absolute",
                    top: 0,
                    left: 0,
                    width: screenDims().width,
                    height: screenDims().height,
                    pointerEvents: "none",
                  }}
                />
              </If>
              <If when={currentSeq() > 0}>
                <Image
                  src={frameUrl(currentSeq())}
                  fadeDuration={0}
                  onLoad={() => {
                    imgError.set("");
                    const s = currentSeq();
                    if (s > settledSeq()) settledSeq.set(s);
                  }}
                  onError={(e) => {
                    imgError.set(e.code ? `${e.code}: ${e.message}` : e.message);
                  }}
                  style={{
                    position: "absolute",
                    top: 0,
                    left: 0,
                    width: screenDims().width,
                    height: screenDims().height,
                    pointerEvents: "none",
                  }}
                />
              </If>

              {/* Live Drag-to-Swipe Trajectory Overlay */}
              <If when={Boolean(drag())}>
                <Canvas
                  style={{
                    position: "absolute",
                    top: 0,
                    left: 0,
                    width: screenDims().width,
                    height: screenDims().height,
                    pointerEvents: "none",
                  }}
                  draw={(cx) => {
                    const d = drag();
                    if (!d) return;
                    const dist = Math.hypot(d.currLx - d.startLx, d.currLy - d.startLy);
                    cx.save();
                    // Start anchor
                    cx.fillStyle = "rgba(198, 239, 106, 0.92)";
                    cx.beginPath();
                    cx.arc(d.startLx, d.startLy, 5, 0, Math.PI * 2);
                    cx.fill();
                    if (dist > 6) {
                      // Trajectory line
                      cx.strokeStyle = "rgba(198, 239, 106, 0.95)";
                      cx.lineWidth = 2.5;
                      cx.setLineDash([5, 4]);
                      cx.beginPath();
                      cx.moveTo(d.startLx, d.startLy);
                      cx.lineTo(d.currLx, d.currLy);
                      cx.stroke();
                      cx.setLineDash([]);
                      // End ring
                      cx.fillStyle = "rgba(198, 239, 106, 0.28)";
                      cx.beginPath();
                      cx.arc(d.currLx, d.currLy, 9, 0, Math.PI * 2);
                      cx.fill();
                      cx.strokeStyle = "#c6ef6a";
                      cx.lineWidth = 2;
                      cx.stroke();
                    }
                    cx.restore();
                  }}
                />
              </If>

              {/* Tap / Long-Press Animated Ripple */}
              <If when={lastFeedback()}>
                {(fb) => (
                  <View
                    style={{
                      position: "absolute",
                      left: Math.max(0, fb().px - 11),
                      top: Math.max(0, fb().py - 11),
                      width: 22,
                      height: 22,
                      pointerEvents: "none",
                      ...tapMotion.style,
                    }}
                    class="rounded-full border-2 border-primary bg-primary/30"
                  />
                )}
              </If>
            </View>
          </View>
        </If>
      </View>

      {/* Hardware Key Toolbar (uitest uiInput keyEvent) */}
      <View class="gap-1.5">
        <Text
          class={`text-[10px] tabular-nums line-clamp-1 ${
            props.meta().error || imgError() ? "text-destructive" : "text-muted-foreground"
          }`}
        >
          {statusLine()}
        </Text>
        <Toolbar class="flex-row flex-wrap items-center gap-1">
          <ToolbarGroup class="flex-row flex-wrap items-center gap-1 flex-1">
            <GButton label="Back" icon="back" variant="secondary" size="xs" onPress={() => props.onKey("back")} />
            <GButton label="Home" icon="home" variant="secondary" size="xs" onPress={() => props.onKey("home")} />
            <GButton label="Apps" icon="app-switcher" variant="secondary" size="xs" onPress={() => props.onKey("app_switch")} />
            <GButton label="Power" icon="power" variant="secondary" size="xs" onPress={() => props.onKey("power")} />
            <ToolbarSeparator class="w-px h-3.5 bg-border" />
            <GButton label="Del" variant="secondary" size="xs" onPress={() => props.onKey("delete")} />
            <GButton label="Done" icon="check" variant="primary" size="xs" onPress={() => props.onKey("enter")} />
          </ToolbarGroup>
        </Toolbar>
      </View>

      {/* Text Injection (uitest uiInput text into focused field) */}
      <View class="flex-row items-center gap-1.5">
        <GInput
          value={textDraft()}
          placeholder="Focus field on phone, then type…"
          onChange={(v) => textDraft.set(v)}
          onSubmit={sendText}
          class="flex-1 min-w-0"
        />
        <GButton label="Send" variant="primary" size="xs" onPress={sendText} />
      </View>
    </View>
  );
}
