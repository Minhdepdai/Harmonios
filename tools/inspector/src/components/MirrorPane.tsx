import { Image, Text, View, signal } from "nsh";
import { Input, Toolbar, ToolbarGroup, ToolbarSeparator } from "nsh/base";
import { GBadge, GButton, GSwitch } from "../ui";

export interface MirrorPaneProps {
  mirrorBaseUrl: () => string;
  connected: () => boolean;
  frameWidth: () => number;
  frameHeight: () => number;
  liveMirror: () => boolean;
  mirrorSeq: () => number;
  compact?: boolean;
  onToggleLive: () => void;
  onManualRefresh: () => void;
  onTap: (x: number, y: number) => void;
  onSwipe: (x1: number, y1: number, x2: number, y2: number, durationMs: number) => void;
  onKey: (key: "home" | "back" | "enter" | "delete") => void;
  onText: (text: string) => void;
}

export function MirrorPane(props: MirrorPaneProps) {
  const layoutSize = signal({ width: 260, height: 560 });
  const lastTap = signal<{ x: number; y: number; px: number; py: number } | null>(null);
  const textDraft = signal("");

  const handleTap = (posX: number, posY: number) => {
    const box = layoutSize();
    if (box.width <= 0 || box.height <= 0) return;
    const fw = props.frameWidth() || 1272;
    const fh = props.frameHeight() || 2860;
    const devX = Math.max(0, Math.min(fw, Math.round((posX / box.width) * fw)));
    const devY = Math.max(0, Math.min(fh, Math.round((posY / box.height) * fh)));
    lastTap.set({ x: devX, y: devY, px: posX, py: posY });
    props.onTap(devX, devY);
    setTimeout(() => props.onManualRefresh(), 260);
  };

  const handleSwipe = (dir: "up" | "down" | "left" | "right") => {
    const fw = props.frameWidth() || 1272;
    const fh = props.frameHeight() || 2860;
    const cx = Math.round(fw * 0.5);
    const cy = Math.round(fh * 0.5);
    const coords =
      dir === "up"
        ? { x1: cx, y1: Math.round(fh * 0.72), x2: cx, y2: Math.round(fh * 0.28) }
        : dir === "down"
          ? { x1: cx, y1: Math.round(fh * 0.28), x2: cx, y2: Math.round(fh * 0.72) }
          : dir === "left"
            ? { x1: Math.round(fw * 0.8), y1: cy, x2: Math.round(fw * 0.2), y2: cy }
            : { x1: Math.round(fw * 0.2), y1: cy, x2: Math.round(fw * 0.8), y2: cy };
    props.onSwipe(coords.x1, coords.y1, coords.x2, coords.y2, 260);
    setTimeout(() => props.onManualRefresh(), 320);
  };

  const sendText = () => {
    const t = textDraft().trim();
    if (!t) return;
    textDraft.set("");
    props.onText(t);
    setTimeout(() => props.onManualRefresh(), 260);
  };

  const imageUrl = () => {
    const base = props.mirrorBaseUrl();
    return base ? `${base}/mirror.jpg?seq=${props.mirrorSeq()}` : "";
  };
  const frameW = () => (props.compact ? 244 : 336);
  const frameH = () => {
    const ratio = (props.frameHeight() || 2860) / Math.max(1, props.frameWidth() || 1272);
    return Math.round(frameW() * ratio);
  };

  return (
    <View class="flex-1 flex-col bg-sidebar p-3 gap-2.5">
      {/* Mirror Header */}
      <View class="flex-row flex-wrap items-center justify-between gap-2">
        <View class="flex-row items-center gap-2">
          <Text class="text-xs font-semibold text-sidebar-foreground">Device Mirror</Text>
          <GBadge label={`${props.frameWidth()}×${props.frameHeight()}`} tone="neutral" />
        </View>
        <View class="flex-row items-center gap-2">
          <GSwitch
            checked={props.liveMirror()}
            label={props.liveMirror() ? "Live" : "Paused"}
            onChange={() => props.onToggleLive()}
          />
          <GButton label="Snap" variant="outline" size="xs" onPress={props.onManualRefresh} />
        </View>
      </View>

      {/* Phone viewport */}
      <View class="flex-1 items-center justify-center bg-background rounded-xl border border-border p-2 overflow-hidden">
        <If
          when={props.connected() && Boolean(props.mirrorBaseUrl())}
          else={
            <View class="items-center justify-center p-4 gap-2">
              <GBadge label="Demo Mode" tone="warn" dot={true} />
              <Text class="text-xs font-semibold text-foreground">No Live Device Attached</Text>
              <Text class="text-[11px] text-muted-foreground text-center">
                Use "Switch Device" in the title bar to connect a HarmonyOS device for live mirroring and remote touch.
              </Text>
            </View>
          }
        >
          <View
            style={{ width: frameW(), height: Math.min(frameH(), props.compact ? 520 : 700) }}
            class="relative rounded-2xl overflow-hidden border border-border bg-black"
            onLayout={(e) => layoutSize.set({ width: e.bounds.size.width, height: e.bounds.size.height })}
            onPress={(e) => handleTap(e.position.x, e.position.y)}
          >
            <Image
              src={imageUrl()}
              fadeDuration={0}
              style={{ width: frameW(), height: Math.min(frameH(), props.compact ? 520 : 700) }}
            />
            <If when={lastTap()}>
              {(tap) => (
                <View
                  style={{
                    position: "absolute",
                    left: Math.max(0, tap().px - 8),
                    top: Math.max(0, tap().py - 8),
                    width: 16,
                    height: 16,
                  }}
                  class="rounded-full border-2 border-primary bg-primary/25"
                />
              )}
            </If>
          </View>
        </If>
      </View>

      {/* Hardware Key Toolbar */}
      <View class="flex-row flex-wrap items-center justify-between gap-1.5">
        <Text class="text-[11px] text-muted-foreground">
          {lastTap() ? `Tap: (${lastTap()!.x}, ${lastTap()!.y})` : "Click screen to tap"}
        </Text>
        <Toolbar class="flex-row items-center gap-1">
          <ToolbarGroup class="flex-row items-center gap-1">
            <GButton
              label="Back"
              variant="outline"
              size="xs"
              onPress={() => {
                props.onKey("back");
                setTimeout(() => props.onManualRefresh(), 260);
              }}
            />
            <GButton
              label="Home"
              variant="outline"
              size="xs"
              onPress={() => {
                props.onKey("home");
                setTimeout(() => props.onManualRefresh(), 260);
              }}
            />
            <ToolbarSeparator class="w-px h-3.5 bg-border" />
            <GButton
              label="Done"
              variant="primary"
              size="xs"
              onPress={() => {
                props.onKey("enter");
                setTimeout(() => props.onManualRefresh(), 260);
              }}
            />
          </ToolbarGroup>
        </Toolbar>
      </View>

      {/* Quick Swipes */}
      <View class="flex-row items-center gap-1">
        <Text class="text-[11px] text-muted-foreground mr-1">Swipe:</Text>
        <GButton label="Up" variant="secondary" size="xs" class="flex-1" onPress={() => handleSwipe("up")} />
        <GButton label="Down" variant="secondary" size="xs" class="flex-1" onPress={() => handleSwipe("down")} />
        <GButton label="Left" variant="secondary" size="xs" class="flex-1" onPress={() => handleSwipe("left")} />
        <GButton label="Right" variant="secondary" size="xs" class="flex-1" onPress={() => handleSwipe("right")} />
      </View>

      {/* Text Injection */}
      <View class="flex-row items-center gap-1.5">
        <Input
          value={textDraft()}
          placeholder="Inject text to focused field..."
          onChange={(e) => textDraft.set(e.value)}
          onSubmit={() => sendText()}
          class="flex-1 min-w-0 h-7.5 px-2.5 rounded-lg bg-card border border-input text-xs text-foreground"
        />
        <GButton label="Send" variant="primary" size="xs" onPress={sendText} />
      </View>
    </View>
  );
}
