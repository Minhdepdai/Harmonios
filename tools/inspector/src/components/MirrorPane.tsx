import { Image, Text, View, signal } from "nsh";
import { Input } from "nsh/base";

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
  const frameW = () => (props.compact ? 248 : 340);
  const frameH = () => {
    const ratio = (props.frameHeight() || 2860) / Math.max(1, props.frameWidth() || 1272);
    return Math.round(frameW() * ratio);
  };

  return (
    <View class="flex-1 flex-col bg-[#0d121c] border-l border-slate-800 p-3 gap-2">
      {/* Mirror Header */}
      <View class="flex-row items-center justify-between">
        <View class="flex-row items-center gap-2">
          <View class={`w-2 h-2 rounded-full ${props.connected() && props.liveMirror() ? "bg-emerald-400" : "bg-slate-600"}`} />
          <Text class="text-xs font-semibold text-slate-200">Device Mirror</Text>
          <Text class="text-[11px] text-slate-500">
            {`${props.frameWidth()}×${props.frameHeight()}`}
          </Text>
        </View>
        <View class="flex-row items-center gap-1.5">
          <View
            role="button"
            onPress={props.onToggleLive}
            class={`px-2 py-1 rounded border ${props.liveMirror() ? "bg-emerald-500/20 border-emerald-500/50" : "bg-slate-800 border-slate-700"}`}
          >
            <Text class={`text-[11px] font-medium ${props.liveMirror() ? "text-emerald-300" : "text-slate-300"}`}>
              {props.liveMirror() ? "Live ON" : "Live OFF"}
            </Text>
          </View>
          <View
            role="button"
            onPress={props.onManualRefresh}
            class="px-2 py-1 rounded bg-slate-800 border border-slate-700 active:bg-slate-700"
          >
            <Text class="text-[11px] text-slate-200">Snap</Text>
          </View>
        </View>
      </View>

      {/* Phone viewport */}
      <View class="flex-1 items-center justify-center bg-[#070a10] rounded-lg border border-slate-800 p-2 overflow-hidden">
        <If
          when={props.connected() && Boolean(props.mirrorBaseUrl())}
          else={
            <View class="items-center justify-center p-4 gap-2">
              <Text class="text-xs font-semibold text-slate-300">Demo Mode (No Device)</Text>
              <Text class="text-[11px] text-slate-500 text-center">
                Click "Switch Device" in the top bar and select a connected HarmonyOS device to enable live mirroring and remote touch.
              </Text>
            </View>
          }
        >
          <View
            style={{ width: frameW(), height: Math.min(frameH(), props.compact ? 540 : 720) }}
            class="relative rounded-xl overflow-hidden border border-slate-700 bg-black"
            onLayout={(e) => layoutSize.set({ width: e.bounds.size.width, height: e.bounds.size.height })}
            onPress={(e) => handleTap(e.position.x, e.position.y)}
          >
            <Image
              src={imageUrl()}
              fadeDuration={0}
              style={{ width: frameW(), height: Math.min(frameH(), props.compact ? 540 : 720) }}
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
                  class="rounded-full border-2 border-cyan-400 bg-cyan-400/20"
                />
              )}
            </If>
          </View>
        </If>
      </View>

      {/* Tap Coordinate Readout + Hardware Keys */}
      <View class="flex-row items-center justify-between gap-1">
        <Text class="text-[11px] text-slate-400">
          {lastTap() ? `Tap: (${lastTap()!.x}, ${lastTap()!.y})` : "Click screen to tap"}
        </Text>
        <View class="flex-row gap-1">
          <View
            role="button"
            onPress={() => {
              props.onKey("back");
              setTimeout(() => props.onManualRefresh(), 260);
            }}
            class="px-2 py-1 rounded bg-slate-800 border border-slate-700 active:bg-slate-700"
          >
            <Text class="text-[11px] text-slate-200">Back</Text>
          </View>
          <View
            role="button"
            onPress={() => {
              props.onKey("home");
              setTimeout(() => props.onManualRefresh(), 260);
            }}
            class="px-2 py-1 rounded bg-slate-800 border border-slate-700 active:bg-slate-700"
          >
            <Text class="text-[11px] text-slate-200">Home</Text>
          </View>
          <View
            role="button"
            onPress={() => {
              props.onKey("enter");
              setTimeout(() => props.onManualRefresh(), 260);
            }}
            class="px-2 py-1 rounded bg-slate-800 border border-slate-700 active:bg-slate-700"
          >
            <Text class="text-[11px] text-slate-200">Done</Text>
          </View>
        </View>
      </View>

      {/* Quick Swipes */}
      <View class="flex-row items-center gap-1">
        <Text class="text-[11px] text-slate-500 mr-1">Swipe:</Text>
        <View role="button" onPress={() => handleSwipe("up")} class="flex-1 items-center py-1 rounded bg-slate-800/80 border border-slate-700">
          <Text class="text-[11px] text-slate-300">Up</Text>
        </View>
        <View role="button" onPress={() => handleSwipe("down")} class="flex-1 items-center py-1 rounded bg-slate-800/80 border border-slate-700">
          <Text class="text-[11px] text-slate-300">Down</Text>
        </View>
        <View role="button" onPress={() => handleSwipe("left")} class="flex-1 items-center py-1 rounded bg-slate-800/80 border border-slate-700">
          <Text class="text-[11px] text-slate-300">Left</Text>
        </View>
        <View role="button" onPress={() => handleSwipe("right")} class="flex-1 items-center py-1 rounded bg-slate-800/80 border border-slate-700">
          <Text class="text-[11px] text-slate-300">Right</Text>
        </View>
      </View>

      {/* Text Injection */}
      <View class="flex-row items-center gap-1.5">
        <Input
          value={textDraft()}
          placeholder="Inject text to focused field..."
          onChange={(e) => textDraft.set(e.value)}
          onSubmit={() => sendText()}
          class="flex-1 min-w-0 h-7 px-2 rounded bg-[#070a10] border border-slate-700 text-xs text-slate-200"
        />
        <View
          role="button"
          onPress={sendText}
          class="px-2.5 h-7 items-center justify-center rounded bg-blue-600 active:bg-blue-500"
        >
          <Text class="text-[11px] font-medium text-white">Send</Text>
        </View>
      </View>
    </View>
  );
}
