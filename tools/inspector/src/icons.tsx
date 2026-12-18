import { Icon as NshIcon } from "nsh-icon";
import {
  Activity,
  AppWindow,
  ArrowLeft,
  ArrowLeftRight,
  Camera,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Copy,
  Cpu,
  Globe,
  House,
  Keyboard,
  Layers,
  LayoutGrid,
  Maximize2,
  MemoryStick,
  Minimize2,
  Minus,
  Monitor,
  Moon,
  MoreHorizontal,
  PanelLeft,
  PanelRight,
  Pause,
  PictureInPicture2,
  Pin,
  PinOff,
  Play,
  Plus,
  Power,
  RefreshCw,
  Search,
  Settings,
  SlidersHorizontal,
  Smartphone,
  Sparkles,
  Square,
  Sun,
  Terminal,
  Trash2,
  Wifi,
  X,
} from "nsh-icon-lucide";

/** Semantic icon names backed by `nsh-icon` + `nsh-icon-lucide`. */
export type IconName =
  | "activity"
  | "cpu"
  | "memory"
  | "mobile"
  | "apps"
  | "terminal"
  | "sidebar"
  | "sun"
  | "moon"
  | "monitor"
  | "settings"
  | "search"
  | "play"
  | "pause"
  | "stop"
  | "refresh"
  | "check"
  | "minus"
  | "plus"
  | "close"
  | "chevron"
  | "chevron-down"
  | "chevron-up"
  | "back"
  | "home"
  | "trash"
  | "sliders"
  | "spark"
  | "layers"
  | "switch-device"
  | "wifi"
  | "camera"
  | "power"
  | "globe"
  | "maximize"
  | "minimize"
  | "pip"
  | "pin"
  | "pin-off"
  | "keyboard"
  | "copy"
  | "app-switcher"
  | "panel-right"
  | "more";

const glyphs: Record<IconName, string> = {
  activity: Activity,
  cpu: Cpu,
  memory: MemoryStick,
  mobile: Smartphone,
  apps: LayoutGrid,
  terminal: Terminal,
  sidebar: PanelLeft,
  sun: Sun,
  moon: Moon,
  monitor: Monitor,
  settings: Settings,
  search: Search,
  play: Play,
  pause: Pause,
  stop: Square,
  refresh: RefreshCw,
  check: Check,
  minus: Minus,
  plus: Plus,
  close: X,
  chevron: ChevronRight,
  "chevron-down": ChevronDown,
  "chevron-up": ChevronUp,
  back: ArrowLeft,
  home: House,
  trash: Trash2,
  sliders: SlidersHorizontal,
  spark: Sparkles,
  layers: Layers,
  "switch-device": ArrowLeftRight,
  wifi: Wifi,
  camera: Camera,
  power: Power,
  globe: Globe,
  maximize: Maximize2,
  minimize: Minimize2,
  pip: PictureInPicture2,
  pin: Pin,
  "pin-off": PinOff,
  keyboard: Keyboard,
  copy: Copy,
  "app-switcher": AppWindow,
  "panel-right": PanelRight,
  more: MoreHorizontal,
};

export function Icon(props: { name: IconName; size?: number; tint?: string; weight?: number; class?: string }) {
  const tint = props.tint;
  const cls = props.class ?? (tint && tint.startsWith("#") ? `text-[${tint}]` : undefined);
  return (
    <NshIcon
      icon={glyphs[props.name]}
      size={props.size ?? 16}
      strokeWidth={props.weight ?? 1.85}
      class={cls}
      style={{ stroke: tint, pointerEvents: "none" }}
    />
  );
}
