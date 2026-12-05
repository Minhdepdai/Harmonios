import {
  Overlay,
  Text,
  View,
  cleanup,
  colorScheme,
  computed,
  effect,
  setColorScheme,
  signal,
  type JSX,
} from "nsh";
import {
  Button,
  Checkbox,
  Progress,
  Switch,
  Tab,
  Tabs,
  Toast,
  ToastManager,
  ToastStack,
  Toggle,
  ToggleGroup,
  type ToastEntry,
} from "nsh/base";

export type Appearance = "system" | "light" | "dark";
export const appearance = signal<Appearance>("system");
export const isDark = computed(() => {
  const mode = appearance();
  if (mode === "dark") return true;
  if (mode === "light") return false;
  return colorScheme() === "dark";
});

export function toggleAppearance(): void {
  const next: Appearance = isDark() ? "light" : "dark";
  appearance.set(next);
  setColorScheme(next);
}

/** Reactive palette for <Canvas> drawings matching Gallery's light & dark theme.json. */
export interface ChartPalette {
  bg: string;
  grid: string;
  axisLine: string;
  text: string;
  textStrong: string;
  track: string;
  brand: string;
  brandFill: string;
  info: string;
  infoFill: string;
  up: string;
  upFill: string;
  warn: string;
  warnFill: string;
  down: string;
  downFill: string;
  violet: string;
  violetFill: string;
  system: string;
  selected: string;
}

export function chartPalette(): ChartPalette {
  if (isDark()) {
    return {
      bg: "#16191f",
      grid: "#252932",
      axisLine: "#31343a",
      text: "#9a9ea5",
      textStrong: "#eeeff1",
      track: "#25282e",
      brand: "#c8f26d",
      brandFill: "rgba(200, 242, 109, 0.16)",
      info: "#7ea8ff",
      infoFill: "rgba(126, 168, 255, 0.16)",
      up: "#45d49a",
      upFill: "rgba(69, 212, 154, 0.16)",
      warn: "#ffb547",
      warnFill: "rgba(255, 181, 71, 0.16)",
      down: "#ff6170",
      downFill: "rgba(255, 97, 112, 0.18)",
      violet: "#b9a2ff",
      violetFill: "rgba(185, 162, 255, 0.16)",
      system: "#5f6570",
      selected: "#c8f26d",
    };
  }
  return {
    bg: "#f6f6f9",
    grid: "#e4e4e7",
    axisLine: "#cacbcd",
    text: "#5f636a",
    textStrong: "#101319",
    track: "#e9eaed",
    brand: "#4a840a",
    brandFill: "rgba(143, 194, 31, 0.18)",
    info: "#3d63d1",
    infoFill: "rgba(61, 99, 209, 0.14)",
    up: "#138a5a",
    upFill: "rgba(19, 138, 90, 0.14)",
    warn: "#b26a00",
    warnFill: "rgba(178, 106, 0, 0.14)",
    down: "#d43a4a",
    downFill: "rgba(212, 58, 74, 0.14)",
    violet: "#6e56c4",
    violetFill: "rgba(110, 86, 196, 0.14)",
    system: "#7d828b",
    selected: "#4a840a",
  };
}

export type ButtonVariant = "primary" | "secondary" | "outline" | "ghost" | "destructive";

export function GButton(props: {
  label: string;
  variant?: ButtonVariant;
  size?: "xs" | "sm" | "md";
  disabled?: boolean;
  busy?: boolean;
  selected?: boolean;
  class?: string;
  onPress: () => void;
}) {
  const variant = () => props.variant ?? "secondary";
  const size = () => props.size ?? "sm";

  const boxClass = () => {
    const pad =
      size() === "xs"
        ? "px-2 py-1"
        : size() === "md"
          ? "px-4 py-2"
          : "px-3 py-1.5";
    const base = `rounded-lg items-center justify-center flex-row gap-1.5 ${pad}`;
    const style =
      variant() === "primary"
        ? "bg-primary active:opacity-85"
        : variant() === "destructive"
          ? "bg-destructive/15 border border-destructive/40 active:bg-destructive/25"
          : variant() === "outline"
            ? "bg-card border border-border hover:bg-accent active:bg-muted"
            : variant() === "ghost"
              ? "hover:bg-accent active:bg-muted"
              : "bg-secondary border border-border hover:bg-accent active:bg-muted";
    return `${base} ${style} ${props.class ?? ""}`;
  };

  const textClass = () => {
    const sz = size() === "xs" ? "text-[11px]" : "text-xs";
    const color =
      variant() === "primary"
        ? "text-primary-foreground font-semibold"
        : variant() === "destructive"
          ? "text-destructive font-medium"
          : "text-foreground font-medium";
    return `${sz} ${color}`;
  };

  return (
    <Button
      disabled={props.disabled}
      busy={props.busy}
      selected={props.selected}
      class={boxClass()}
      onPress={props.onPress}
    >
      <Text class={textClass()}>{props.label}</Text>
    </Button>
  );
}

export type BadgeTone = "neutral" | "brand" | "up" | "warn" | "down" | "info" | "violet";

export function GBadge(props: { label: string; tone?: BadgeTone; dot?: boolean }) {
  const tone = () => props.tone ?? "neutral";
  const boxStyle = () => {
    switch (tone()) {
      case "brand":
        return "bg-primary/20 border-primary/50";
      case "up":
        return "bg-emerald-500/15 border-emerald-500/40";
      case "warn":
        return "bg-amber-500/15 border-amber-500/40";
      case "down":
        return "bg-destructive/15 border-destructive/40";
      case "info":
        return "bg-blue-500/15 border-blue-500/40";
      case "violet":
        return "bg-purple-500/15 border-purple-500/40";
      default:
        return "bg-muted border-border";
    }
  };
  const dotStyle = () => {
    switch (tone()) {
      case "brand":
        return "bg-primary";
      case "up":
        return "bg-emerald-500";
      case "warn":
        return "bg-amber-500";
      case "down":
        return "bg-destructive";
      case "info":
        return "bg-blue-500";
      case "violet":
        return "bg-purple-500";
      default:
        return "bg-muted-foreground";
    }
  };
  const txtStyle = () => {
    switch (tone()) {
      case "brand":
        return isDark() ? "text-[#c8f26d]" : "text-[#4a840a]";
      case "up":
        return isDark() ? "text-[#45d49a]" : "text-[#138a5a]";
      case "warn":
        return isDark() ? "text-[#ffb547]" : "text-[#b26a00]";
      case "down":
        return "text-destructive";
      case "info":
        return isDark() ? "text-[#7ea8ff]" : "text-[#3d63d1]";
      case "violet":
        return isDark() ? "text-[#b9a2ff]" : "text-[#6e56c4]";
      default:
        return "text-muted-foreground";
    }
  };
  return (
    <View class={`flex-row items-center gap-1.5 px-2 py-0.5 rounded-full border ${boxStyle()}`}>
      <If when={props.dot}>
        <View class={`w-1.5 h-1.5 rounded-full ${dotStyle()}`} />
      </If>
      <Text class={`text-[11px] font-medium ${txtStyle()}`}>{props.label}</Text>
    </View>
  );
}

export function GCard(props: {
  title?: string;
  subtitle?: string;
  right?: JSX.Element;
  class?: string;
  children?: JSX.Element;
}) {
  return (
    <View class={`bg-card border border-border rounded-xl p-3.5 gap-2.5 ${props.class ?? ""}`}>
      <If when={props.title || props.right}>
        <View class="flex-row flex-wrap items-center justify-between gap-2">
          <View class="gap-0.5">
            <If when={props.title}>
              <Text class="text-sm font-semibold text-card-foreground">{props.title}</Text>
            </If>
            <If when={props.subtitle}>
              <Text class="text-[11px] text-muted-foreground">{props.subtitle}</Text>
            </If>
          </View>
          {props.right}
        </View>
      </If>
      {props.children}
    </View>
  );
}

export function GKpiCard(props: {
  label: string;
  value: string;
  hint?: string;
  tone?: BadgeTone;
}) {
  const valColor = () => {
    switch (props.tone) {
      case "brand":
        return isDark() ? "text-[#c8f26d]" : "text-[#4a840a]";
      case "up":
        return isDark() ? "text-[#45d49a]" : "text-[#138a5a]";
      case "warn":
        return isDark() ? "text-[#ffb547]" : "text-[#b26a00]";
      case "down":
        return "text-destructive";
      case "info":
        return isDark() ? "text-[#7ea8ff]" : "text-[#3d63d1]";
      case "violet":
        return isDark() ? "text-[#b9a2ff]" : "text-[#6e56c4]";
      default:
        return "text-foreground";
    }
  };
  return (
    <View class="flex-1 bg-card border border-border rounded-xl p-3.5 gap-1">
      <Text class="text-[11px] font-medium text-muted-foreground">{props.label}</Text>
      <Text class={`text-2xl font-bold ${valColor()}`}>{props.value}</Text>
      <If when={props.hint}>
        <Text class="text-[11px] text-muted-foreground">{props.hint}</Text>
      </If>
    </View>
  );
}

export function GSwitch(props: {
  checked: boolean;
  label?: string;
  onChange: (checked: boolean) => void;
}) {
  return (
    <View class="flex-row items-center gap-2">
      <Switch
        checked={props.checked}
        onChange={(e) => props.onChange(e.checked)}
        accessibilityLabel={props.label ?? "Toggle"}
        trackClass="w-8 h-4.5 rounded-full bg-muted border border-border checked:bg-primary checked:border-primary justify-center px-0.5"
        thumbClass="w-3.5 h-3.5 rounded-full bg-card checked:bg-primary-foreground checked:translate-x-3.5"
      />
      <If when={props.label}>
        <Text class="text-xs text-foreground">{props.label}</Text>
      </If>
    </View>
  );
}

export function GCheckbox(props: {
  checked: boolean;
  label: string;
  dotColor?: string;
  onChange: (checked: boolean) => void;
}) {
  return (
    <Checkbox
      checked={props.checked}
      onChange={(e) => props.onChange(e.checked)}
      class="flex-row items-center gap-1.5 px-2 py-1 rounded-lg border border-border bg-card checked:bg-accent"
      indicatorClass="w-3.5 h-3.5 rounded border border-border bg-background checked:bg-primary checked:border-primary items-center justify-center"
    >
      <If when={props.dotColor}>
        <View style={{ backgroundColor: props.dotColor }} class="w-2 h-2 rounded-full" />
      </If>
      <Text class="text-[11px] font-medium text-foreground">{props.label}</Text>
    </Checkbox>
  );
}

export function GProgress(props: {
  value: number;
  indeterminate?: boolean;
  tone?: "primary" | "info" | "warn" | "up" | "down";
  label?: string;
}) {
  const indColor = () => {
    switch (props.tone) {
      case "info":
        return "bg-blue-500";
      case "warn":
        return "bg-amber-500";
      case "up":
        return "bg-emerald-500";
      case "down":
        return "bg-destructive";
      default:
        return "bg-primary";
    }
  };
  return (
    <Progress
      value={Math.max(0, Math.min(1, props.value))}
      indeterminate={props.indeterminate}
      accessibilityLabel={props.label ?? "Progress"}
      class="w-full"
      trackClass="h-1.5 w-full rounded-full bg-muted overflow-hidden"
      indicatorClass={`h-1.5 rounded-full ${indColor()}`}
    />
  );
}

export function GSegmented<T extends string | number>(props: {
  options: readonly { value: T; label: string }[];
  value: () => T;
  onChange: (val: T) => void;
}) {
  return (
    <ToggleGroup class="flex-row flex-wrap items-center gap-1 bg-muted p-0.5 rounded-lg border border-border">
      {props.options.map((opt) => (
        <Toggle
          pressed={props.value() === opt.value}
          onChange={() => props.onChange(opt.value)}
          class={`px-2.5 py-1 rounded-md ${props.value() === opt.value ? "bg-card border border-border" : ""}`}
        >
          <Text class={`text-[11px] ${props.value() === opt.value ? "font-semibold text-foreground" : "text-muted-foreground"}`}>
            {opt.label}
          </Text>
        </Toggle>
      ))}
    </ToggleGroup>
  );
}

export function GTabs<T extends string>(props: {
  items: readonly { id: T; label: string }[];
  active: () => T;
  onSelect: (id: T) => void;
}) {
  return (
    <Tabs
      orientation="horizontal"
      class="flex-row flex-wrap items-center gap-1"
    >
      {props.items.map((item) => (
        <Tab
          selected={props.active() === item.id}
          onPress={() => props.onSelect(item.id)}
          class={`px-3 py-1.5 rounded-md ${props.active() === item.id ? "bg-accent" : "hover:bg-accent/40"}`}
        >
          <Text class={`text-xs ${props.active() === item.id ? "font-semibold text-foreground" : "text-muted-foreground"}`}>
            {item.label}
          </Text>
        </Tab>
      ))}
    </Tabs>
  );
}

export function GLogo(props: { size?: number }) {
  const s = props.size ?? 22;
  return (
    <View
      style={{ width: s, height: s }}
      class="rounded-md bg-primary items-center justify-center"
    >
      <Text class="text-xs font-extrabold text-primary-foreground">H</Text>
    </View>
  );
}

// ---- Gallery-style Toast Notifications (nsh/base ToastManager + ToastStack + Toast) ----

export interface InspectorToast {
  title: string;
  description?: string;
  tone?: "info" | "success" | "error";
}

const toastManager = new ToastManager();
const toastTick = signal(0);
let toastCounter = 0;

export function pushToast(item: InspectorToast): void {
  toastCounter += 1;
  toastManager.push(`t-${toastCounter}`, item, { timeout: 3200 });
  toastTick.update((n) => n + 1);
}

export function GToaster() {
  const paused = signal(false);
  const entries = computed<ToastEntry[]>(() => {
    toastTick();
    return toastManager.visible(3);
  });

  effect(() => {
    const id = setInterval(() => {
      if (!toastManager.isEmpty()) {
        toastManager.advance(paused());
        toastTick.update((n) => n + 1);
      }
    }, 250);
    cleanup(() => clearInterval(id));
  });

  return (
    <If when={entries().length > 0}>
      <Overlay class="fixed right-4 bottom-4 w-80 pointer-events-none">
        <ToastStack
          placement="bottomRight"
          onExpandedChange={(e) => paused.set(e.expanded)}
          class="gap-2"
        >
          <Each of={entries()} key={(e) => e.id}>
            {(entry) => {
              const data = () => entry().value as InspectorToast;
              return (
                <Toast
                  transitionStatus={entry().status}
                  onDismissRequest={() => {
                    toastManager.dismiss(entry().id);
                    toastTick.update((n) => n + 1);
                  }}
                  class="bg-popover border border-border rounded-xl px-3.5 py-2.5 gap-0.5"
                >
                  <View class="flex-row items-center gap-2">
                    <View
                      class={`w-2 h-2 rounded-full ${
                        data().tone === "error"
                          ? "bg-destructive"
                          : data().tone === "success"
                            ? "bg-primary"
                            : "bg-blue-500"
                      }`}
                    />
                    <Text class="text-xs font-semibold text-popover-foreground">
                      {data().title}
                    </Text>
                  </View>
                  <If when={data().description}>
                    <Text class="text-[11px] text-muted-foreground pl-4">
                      {data().description}
                    </Text>
                  </If>
                </Toast>
              );
            }}
          </Each>
        </ToastStack>
      </Overlay>
    </If>
  );
}
