import type { TextStyle } from "nsh";
import { Icon as NshIcon } from "nsh-icon";
import {
  Activity,
  ArrowLeftRight,
  Camera,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  Cpu,
  ExternalLink,
  FolderOpen,
  House,
  Info,
  Layers,
  MemoryStick,
  Minus,
  Monitor,
  Moon,
  Package,
  PanelLeft,
  Pause,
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
  Upload,
  Wifi,
  X,
} from "nsh-icon-lucide";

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
  | "folder"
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
  | "upload"
  | "info"
  | "external-link";

const LUCIDE_MAP: Record<IconName, string> = {
  activity: Activity,
  cpu: Cpu,
  memory: MemoryStick,
  mobile: Smartphone,
  apps: Package,
  terminal: Terminal,
  sidebar: PanelLeft,
  sun: Sun,
  moon: Moon,
  monitor: Monitor,
  settings: Settings,
  folder: FolderOpen,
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
  back: ChevronLeft,
  home: House,
  trash: Trash2,
  sliders: SlidersHorizontal,
  spark: Sparkles,
  layers: Layers,
  "switch-device": ArrowLeftRight,
  wifi: Wifi,
  camera: Camera,
  power: Power,
  upload: Upload,
  info: Info,
  "external-link": ExternalLink,
};

export function Icon(props: {
  name: IconName;
  size?: number;
  tint: string;
  weight?: number;
  label?: string;
  class?: string;
}) {
  return (
    <NshIcon
      icon={LUCIDE_MAP[props.name]}
      size={props.size ?? 16}
      strokeWidth={props.weight ?? 1.8}
      label={props.label}
      class={props.class}
      style={{ pointerEvents: "none", color: props.tint, stroke: props.tint } as TextStyle}
    />
  );
}
