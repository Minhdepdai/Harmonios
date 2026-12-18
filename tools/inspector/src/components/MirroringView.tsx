import type { GestureResponderEvent } from "nsh";
import { Canvas, Easing, Image, Text, View, createMotion, effect, signal } from "nsh";
import { titleBar } from "nsh/desktop";
import { Icon, type IconName } from "../icons";
import { GInput, GMenu, GMenuItem, GMenuSeparator, GProgress, pressSink, pressTransition } from "../ui";
import type { MirrorKey, MirrorMeta } from "./MirrorPane";

export interface MirroringViewProps {
  deviceName: () => string;
  meta: () => MirrorMeta;
  connected: () => boolean;
  liveMirror: () => boolean;
  pinnedOnTop: () => boolean;
  onTogglePin: () => void;
  onExpandToHub: () => void;
  onToggleLive: () => void;
  onSaveScreenshot: () => void;
  onSpotlight: () => void;
  onTap: (x: number, y: number) => void;
  onLongPress: (x: number, y: number) => void;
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

function MirrorHudButton(props: {
  icon: IconName;
  label: string;
  active?: boolean;
  onPress?: () => void;
  testID?: string;
}) {
  return (
    <View
      role="button"
      testID={props.testID}
      accessibilityLabel={props.label}
      onPress={props.onPress}
      desktop={{ windowDrag: false }}
      style={{
        width: 26,
        height: 26,
        borderRadius: 6,
        borderCurve: "continuous",
        alignItems: "center",
        justifyContent: "center",
        backgroundColor: props.active ? "rgba(255,255,255,0.20)" : "transparent",
        ...pressTransition("background-color"),
      }}
      hoverStyle={{ backgroundColor: "rgba(255,255,255,0.14)" }}
      activeStyle={pressSink(0.9).activeStyle}
    >
      <Icon name={props.icon} size={14} tint={props.active ? "#ffffff" : "#d4d4d8"} />
    </View>
  );
}

const MIRROR_HEADER_HEIGHT = 38;

/**
 * Compact floating device mirroring window.
 *
 * Uses a dedicated non-overlapping title bar directly ABOVE the phone bezel so
 * macOS traffic lights and controls never obscure the device status bar. When
 * window width is narrow, secondary actions automatically collapse into the
 * overflow More menu (`...`).
 */
export function MirroringView(props: MirroringViewProps) {
  const shellWidth = signal(342);
  const stageSize = signal({ width: 326, height: 680 });
  const settledSeq = signal(0);
  const imgError = signal("");
  const drag = signal<DragState | null>(null);
  const lastFeedback = signal<{ text: string; px: number; py: number } | null>(null);
  const keyboardOpen = signal(false);
  const textDraft = signal("");
  const tapMotion = createMotion({ initial: { opacity: 0, scale: 0.4 } });

  effect(() => {
    const seq = props.meta().seq;
    if (seq === 0 || !props.connected()) {
      settledSeq.set(0);
    }
  });

  const screenDims = () => {
    const fw = Math.max(1, props.meta().width || 1272);
    const fh = Math.max(1, props.meta().height || 2860);
    const ratio = fh / fw;
    const st = stageSize();
    const availW = Math.max(160, st.width - 14);
    const availH = Math.max(280, st.height - 14);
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

  const playRipple = (px: number, py: number, text: string, big = false) => {
    lastFeedback.set({ text, px, py });
    tapMotion.play({
      duration: big ? 460 : 320,
      easing: Easing.out(Easing.cubic),
      keyframes: { opacity: [0.92, 0], scale: [0.45, big ? 2.3 : 1.7] },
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
      playRipple(end.lx, end.ly, `Swipe (${s.startDevX},${s.startDevY}) → (${end.devX},${end.devY})`);
      props.onSwipe(s.startDevX, s.startDevY, end.devX, end.devY, dur);
    } else if (elapsed >= 520) {
      playRipple(end.lx, end.ly, `Long Press (${end.devX}, ${end.devY})`, true);
      props.onLongPress(end.devX, end.devY);
    } else {
      playRipple(end.lx, end.ly, `Tap (${end.devX}, ${end.devY})`);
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
  const trafficLeft = () => Math.max(72, titleBar().left + 8);

  // Responsive overflow breakpoints: collapse secondary actions into the More menu when narrow
  const showWideActions = () => shellWidth() >= 420;
  const showMediumActions = () => shellWidth() >= 330;

  return (
    <View
      testID="mirroring-shell"
      class="flex-1 flex-col relative overflow-hidden"
      style={{ backgroundColor: "#0e1014" }}
      onLayout={(e) => {
        const w = e.bounds.size.width;
        if (w > 120) shellWidth.set(w);
      }}
    >
      {/* Dedicated Non-Overlapping Title Bar ABOVE the Device Screen */}
      <View
        desktop={{ windowDrag: true }}
        style={{
          height: MIRROR_HEADER_HEIGHT,
          flexDirection: "row",
          alignItems: "center",
          paddingLeft: trafficLeft(),
          paddingRight: 8,
          gap: 6,
          backgroundColor: "#14161b",
          borderBottomWidth: 1,
          borderBottomColor: "rgba(255,255,255,0.08)",
        }}
      >
        {/* Draggable Device Label (strictly truncated, never overlaps buttons) */}
        <View class="flex-1 flex-row items-center gap-1.5 min-w-0 overflow-hidden">
          <View
            style={{
              width: 6,
              height: 6,
              borderRadius: 999,
              backgroundColor: props.connected() && props.liveMirror() ? "#34d399" : "#f59e0b",
            }}
          />
          <Text class="text-[11px] font-medium text-[#f4f4f5] line-clamp-1">
            {props.deviceName() || "Mirroring"}
          </Text>
          <If when={showWideActions() && props.meta().fps > 0}>
            <Text class="text-[10px] text-[#a1a1aa] tabular-nums">
              {`${props.meta().fps.toFixed(0)} fps`}
            </Text>
          </If>
        </View>

        {/* Primary Controls + Responsive Overflow More Menu */}
        <View class="flex-row items-center gap-0.5" desktop={{ windowDrag: false }}>
          <MirrorHudButton
            icon="home"
            label="Home Screen (⌘1)"
            onPress={() => props.onKey("home")}
            testID="mirroring-home-btn"
          />
          <If when={showMediumActions()}>
            <MirrorHudButton
              icon="app-switcher"
              label="App Switcher (⌘2)"
              onPress={() => props.onKey("app_switch")}
              testID="mirroring-switcher-btn"
            />
          </If>
          <If when={showWideActions()}>
            <MirrorHudButton
              icon="camera"
              label="Save Screenshot (⌘S)"
              onPress={props.onSaveScreenshot}
            />
            <MirrorHudButton
              icon={props.pinnedOnTop() ? "pin" : "pin-off"}
              label={props.pinnedOnTop() ? "Unpin Floating Window" : "Keep Window on Top"}
              active={props.pinnedOnTop()}
              onPress={props.onTogglePin}
              testID="mirroring-pin-btn"
            />
          </If>

          {/* Overflow More Menu (...) */}
          <GMenu
            placement="bottom"
            align="end"
            minWidth={210}
            trigger={
              <View
                role="button"
                testID="mirroring-more-btn"
                accessibilityLabel="More mirroring controls"
                desktop={{ windowDrag: false }}
                style={{
                  width: 26,
                  height: 26,
                  borderRadius: 6,
                  borderCurve: "continuous",
                  alignItems: "center",
                  justifyContent: "center",
                  ...pressTransition("background-color"),
                }}
                hoverStyle={{ backgroundColor: "rgba(255,255,255,0.14)" }}
                activeStyle={pressSink(0.9).activeStyle}
              >
                <Icon name="more" size={14} tint="#d4d4d8" />
              </View>
            }
          >
            <If when={!showMediumActions()}>
              <GMenuItem
                label="App Switcher"
                icon="app-switcher"
                shortcut="⌘2"
                onSelect={() => props.onKey("app_switch")}
              />
            </If>
            <GMenuItem
              label="Spotlight Search"
              icon="search"
              shortcut="⌘3"
              onSelect={props.onSpotlight}
            />
            <GMenuItem
              label={keyboardOpen() ? "Hide Text Input" : "Text Input Bar"}
              icon="keyboard"
              checked={keyboardOpen()}
              onSelect={() => keyboardOpen.update((v) => !v)}
            />
            <If when={!showWideActions()}>
              <GMenuItem
                label="Save Screenshot"
                icon="camera"
                shortcut="⌘S"
                onSelect={props.onSaveScreenshot}
              />
              <GMenuItem
                label="Keep Window on Top"
                icon={props.pinnedOnTop() ? "pin" : "pin-off"}
                checked={props.pinnedOnTop()}
                onSelect={props.onTogglePin}
              />
            </If>
            <GMenuSeparator />
            <GMenuItem
              label={props.liveMirror() ? "Pause Live Mirror" : "Resume Live Mirror"}
              icon={props.liveMirror() ? "pause" : "play"}
              onSelect={props.onToggleLive}
            />
            <GMenuItem
              label="Back"
              icon="back"
              onSelect={() => props.onKey("back")}
            />
            <GMenuItem
              label="Power / Lock"
              icon="power"
              onSelect={() => props.onKey("power")}
            />
            <GMenuSeparator />
            <GMenuItem
              label="Expand to DeviceHub"
              icon="maximize"
              shortcut="⌘M"
              onSelect={props.onExpandToHub}
            />
          </GMenu>

          <MirrorHudButton
            icon="maximize"
            label="Expand to DeviceHub (⌘M)"
            onPress={props.onExpandToHub}
            testID="mirroring-expand-btn"
          />
        </View>
      </View>

      {/* Unobstructed Device Screen Stage */}
      <View
        class="flex-1 items-center justify-center relative overflow-hidden"
        style={{ padding: 6 }}
        onLayout={(e) => {
          const { width, height } = e.bounds.size;
          if (width > 100 && height > 200) {
            stageSize.set({ width, height });
          }
        }}
      >
        <View
          style={{
            padding: 5,
            borderRadius: 32,
            borderCurve: "continuous",
            backgroundColor: "#14161b",
            borderWidth: 1,
            borderColor: "rgba(255,255,255,0.14)",
            boxShadow: "0 14px 36px rgba(0,0,0,0.55)",
          }}
        >
          <View
            style={{
              width: screenDims().width,
              height: screenDims().height,
              borderRadius: 27,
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
            <If
              when={hasStream()}
              else={
                <View class="flex-1 items-center justify-center p-6 gap-3">
                  <Icon name="mobile" size={28} tint="#71717a" />
                  <Text class="text-xs font-semibold text-[#f4f4f5] text-center">
                    {props.deviceName() || "No Live Device"}
                  </Text>
                  <Text class="text-[11px] text-[#a1a1aa] text-center">
                    Demo / disconnected state. Expand to DeviceHub (⌘M) to attach a HarmonyOS device.
                  </Text>
                </View>
              }
            >
              <If when={currentSeq() === 0}>
                <View class="flex-1 items-center justify-center p-6 gap-2.5">
                  <Icon name="mobile" size={24} tint="#9a9ea5" />
                  <Text class="text-xs font-medium text-[#eeeff1] text-center">
                    Connecting mirror…
                  </Text>
                  <View class="w-28">
                    <GProgress value={0} indeterminate={true} label="Waiting for mirror frame" />
                  </View>
                </View>
              </If>

              {/* Double-Buffered Live Mirror Frames */}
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

              {/* Live Drag-to-Swipe Trajectory */}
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
                    cx.fillStyle = "rgba(198, 239, 106, 0.92)";
                    cx.beginPath();
                    cx.arc(d.startLx, d.startLy, 5, 0, Math.PI * 2);
                    cx.fill();
                    if (dist > 6) {
                      cx.strokeStyle = "rgba(198, 239, 106, 0.95)";
                      cx.lineWidth = 2.5;
                      cx.setLineDash([5, 4]);
                      cx.beginPath();
                      cx.moveTo(d.startLx, d.startLy);
                      cx.lineTo(d.currLx, d.currLy);
                      cx.stroke();
                      cx.setLineDash([]);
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

              {/* Tap Ripple Feedback */}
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
            </If>
          </View>
        </View>
      </View>

      {/* Optional Bottom Keyboard Input Bar (sits cleanly below the screen, never covering content) */}
      <If when={keyboardOpen()}>
        <View
          style={{
            paddingHorizontal: 10,
            paddingVertical: 8,
            backgroundColor: "#14161b",
            borderTopWidth: 1,
            borderTopColor: "rgba(255,255,255,0.08)",
            flexDirection: "row",
            alignItems: "center",
            gap: 6,
          }}
        >
          <GInput
            value={textDraft()}
            placeholder="Type text to send to device…"
            onChange={(v) => textDraft.set(v)}
            onSubmit={sendText}
            class="flex-1 min-w-0"
          />
          <MirrorHudButton icon="back" label="Back" onPress={() => props.onKey("back")} />
          <MirrorHudButton icon="check" label="Send Text" active={true} onPress={sendText} />
        </View>
      </If>
    </View>
  );
}
