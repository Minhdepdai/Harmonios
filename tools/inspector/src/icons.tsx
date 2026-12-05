import { Canvas, type CanvasRenderingContext2D } from "nsh";

/** Line glyphs drawn in a 20 x 20 box with tint as stroke, matching NSH Gallery UI. */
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
  | "power";

type Draw = (cx: CanvasRenderingContext2D) => void;

const line = (cx: CanvasRenderingContext2D, pts: number[]) => {
  cx.beginPath();
  cx.moveTo(pts[0], pts[1]);
  for (let i = 2; i < pts.length; i += 2) cx.lineTo(pts[i], pts[i + 1]);
  cx.stroke();
};

const rect = (cx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number) => {
  cx.beginPath();
  cx.roundRect(x, y, w, h, r);
  cx.stroke();
};

const circle = (cx: CanvasRenderingContext2D, x: number, y: number, r: number, fill = false) => {
  cx.beginPath();
  cx.arc(x, y, r, 0, Math.PI * 2);
  if (fill) cx.fill();
  else cx.stroke();
};

const glyphs: Record<IconName, Draw> = {
  activity: (c) => {
    line(c, [2.5, 10, 6, 10, 8.2, 4, 11.8, 16, 14, 10, 17.5, 10]);
  },
  cpu: (c) => {
    rect(c, 5.5, 5.5, 9, 9, 2);
    rect(c, 8, 8, 4, 4, 0.8);
    line(c, [8, 2.5, 8, 5.5]);
    line(c, [12, 2.5, 12, 5.5]);
    line(c, [8, 14.5, 8, 17.5]);
    line(c, [12, 14.5, 12, 17.5]);
    line(c, [2.5, 8, 5.5, 8]);
    line(c, [2.5, 12, 5.5, 12]);
    line(c, [14.5, 8, 17.5, 8]);
    line(c, [14.5, 12, 17.5, 12]);
  },
  memory: (c) => {
    rect(c, 3, 5.5, 14, 9, 2);
    line(c, [7, 8.5, 7, 11.5]);
    line(c, [10, 8.5, 10, 11.5]);
    line(c, [13, 8.5, 13, 11.5]);
    line(c, [6, 14.5, 6, 17]);
    line(c, [10, 14.5, 10, 17]);
    line(c, [14, 14.5, 14, 17]);
  },
  mobile: (c) => {
    rect(c, 5.5, 2.5, 9, 15, 2.2);
    line(c, [8.5, 14.8, 11.5, 14.8]);
  },
  apps: (c) => {
    rect(c, 3, 3, 5.8, 5.8, 1.5);
    rect(c, 11.2, 3, 5.8, 5.8, 1.5);
    rect(c, 3, 11.2, 5.8, 5.8, 1.5);
    rect(c, 11.2, 11.2, 5.8, 5.8, 1.5);
  },
  terminal: (c) => {
    rect(c, 2.5, 3.5, 15, 13, 2.5);
    line(c, [6, 8, 8.8, 10.2, 6, 12.4]);
    line(c, [10.5, 12.5, 14, 12.5]);
  },
  sidebar: (c) => {
    rect(c, 2.5, 3.5, 15, 13, 2.5);
    line(c, [7.5, 3.5, 7.5, 16.5]);
  },
  sun: (c) => {
    circle(c, 10, 10, 3.5);
    line(c, [10, 2.5, 10, 4.3]);
    line(c, [10, 15.7, 10, 17.5]);
    line(c, [2.5, 10, 4.3, 10]);
    line(c, [15.7, 10, 17.5, 10]);
    line(c, [4.7, 4.7, 6, 6]);
    line(c, [14, 14, 15.3, 15.3]);
    line(c, [15.3, 4.7, 14, 6]);
    line(c, [6, 14, 4.7, 15.3]);
  },
  moon: (c) => {
    c.beginPath();
    c.arc(10, 10, 6.5, 0.134, Math.PI * 2 - 1.704);
    c.arc(13.2, 6.8, 5.2, Math.PI * 2 - 2.468, 0.898, true);
    c.closePath();
    c.stroke();
  },
  monitor: (c) => {
    rect(c, 2.5, 3.5, 15, 10, 2);
    line(c, [7, 16.5, 13, 16.5]);
    line(c, [10, 13.5, 10, 16.5]);
  },
  settings: (c) => {
    circle(c, 10, 10, 2.8);
    circle(c, 10, 10, 6.2);
  },
  search: (c) => {
    circle(c, 9, 9, 5.2);
    line(c, [13, 13, 16.8, 16.8]);
  },
  play: (c) => {
    c.beginPath();
    c.moveTo(6.5, 4.5);
    c.lineTo(15.5, 10);
    c.lineTo(6.5, 15.5);
    c.closePath();
    c.stroke();
  },
  pause: (c) => {
    line(c, [7.2, 4.8, 7.2, 15.2]);
    line(c, [12.8, 4.8, 12.8, 15.2]);
  },
  stop: (c) => {
    rect(c, 5.5, 5.5, 9, 9, 1.8);
  },
  refresh: (c) => {
    c.beginPath();
    c.arc(10, 10, 6, -0.4, Math.PI * 1.45);
    c.stroke();
    line(c, [13.5, 3.2, 16.2, 6.4, 12.2, 7.2]);
  },
  check: (c) => {
    line(c, [4.5, 10.5, 8.5, 14, 15.5, 6]);
  },
  minus: (c) => {
    line(c, [4.5, 10, 15.5, 10]);
  },
  plus: (c) => {
    line(c, [10, 4.5, 10, 15.5]);
    line(c, [4.5, 10, 15.5, 10]);
  },
  close: (c) => {
    line(c, [5.5, 5.5, 14.5, 14.5]);
    line(c, [14.5, 5.5, 5.5, 14.5]);
  },
  chevron: (c) => {
    line(c, [8, 5.2, 12.8, 10, 8, 14.8]);
  },
  "chevron-down": (c) => {
    line(c, [5.2, 8, 10, 12.8, 14.8, 8]);
  },
  "chevron-up": (c) => {
    line(c, [5.2, 12, 10, 7.2, 14.8, 12]);
  },
  back: (c) => {
    line(c, [12.5, 5, 7.5, 10, 12.5, 15]);
  },
  home: (c) => {
    line(c, [3.5, 9.5, 10, 3.8, 16.5, 9.5]);
    line(c, [5.5, 8.2, 5.5, 16, 14.5, 16, 14.5, 8.2]);
  },
  trash: (c) => {
    line(c, [4, 5.5, 16, 5.5]);
    line(c, [7.5, 5.5, 8, 3.5, 12, 3.5, 12.5, 5.5]);
    line(c, [5.5, 5.5, 6.2, 16.5, 13.8, 16.5, 14.5, 5.5]);
  },
  sliders: (c) => {
    line(c, [3.5, 6, 16.5, 6]);
    line(c, [3.5, 14, 16.5, 14]);
    circle(c, 7.5, 6, 2, true);
    circle(c, 13, 14, 2, true);
  },
  spark: (c) => {
    c.beginPath();
    c.moveTo(10, 3);
    c.quadraticCurveTo(10.8, 9.2, 17, 10);
    c.quadraticCurveTo(10.8, 10.8, 10, 17);
    c.quadraticCurveTo(9.2, 10.8, 3, 10);
    c.quadraticCurveTo(9.2, 9.2, 10, 3);
    c.closePath();
    c.stroke();
  },
  layers: (c) => {
    line(c, [10, 3.5, 17, 7.2, 10, 10.9, 3, 7.2, 10, 3.5]);
    line(c, [3, 11, 10, 14.7, 17, 11]);
    line(c, [3, 14.5, 10, 17.8, 17, 14.5]);
  },
  "switch-device": (c) => {
    line(c, [4, 7.5, 16, 7.5]);
    line(c, [12.5, 4.5, 16, 7.5, 12.5, 10.5]);
    line(c, [16, 13.5, 4, 13.5]);
    line(c, [7.5, 10.5, 4, 13.5, 7.5, 16.5]);
  },
  wifi: (c) => {
    c.beginPath();
    c.arc(10, 14.5, 7.5, -Math.PI * 0.78, -Math.PI * 0.22);
    c.stroke();
    c.beginPath();
    c.arc(10, 14.5, 4.5, -Math.PI * 0.76, -Math.PI * 0.24);
    c.stroke();
    circle(c, 10, 15, 1.2, true);
  },
  camera: (c) => {
    rect(c, 2.5, 5.5, 15, 11, 2.2);
    line(c, [6.5, 5.5, 8, 3.5, 12, 3.5, 13.5, 5.5]);
    circle(c, 10, 11, 2.8);
  },
  power: (c) => {
    line(c, [10, 3.2, 10, 9.5]);
    c.beginPath();
    c.arc(10, 10.5, 5.5, -Math.PI * 0.25, Math.PI * 1.25);
    c.stroke();
  },
};

export function Icon(props: { name: IconName; size?: number; tint: string; weight?: number }) {
  const size = props.size ?? 16;
  return (
    <Canvas
      style={{ pointerEvents: "none", width: size, height: size }}
      draw={(cx, { width }) => {
        cx.scale(width / 20, width / 20);
        cx.strokeStyle = props.tint;
        cx.fillStyle = props.tint;
        cx.lineWidth = props.weight ?? 1.65;
        cx.lineCap = "round";
        cx.lineJoin = "round";
        glyphs[props.name](cx);
      }}
    />
  );
}
