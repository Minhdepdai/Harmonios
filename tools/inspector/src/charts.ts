import type { CanvasRenderingContext2D, CanvasSize } from "nsh";
import type { FlameRect, FramePoint } from "./types";

export interface SeriesConfig {
  label: string;
  color: string;
  fill?: string;
  values: number[];
}

export function drawTimeSeriesChart(
  cx: CanvasRenderingContext2D,
  size: CanvasSize,
  series: SeriesConfig[],
  options: {
    unit: string;
    minMax?: number;
    fixedMax?: number;
    refLines?: { value: number; label: string; color: string }[];
  },
): void {
  const w = size.width;
  const h = size.height;
  if (w < 20 || h < 20) return;

  const padL = 48;
  const padR = 12;
  const padT = 12;
  const padB = 22;
  const plotW = Math.max(10, w - padL - padR);
  const plotH = Math.max(10, h - padT - padB);

  // Dark canvas backdrop
  cx.fillStyle = "#0b0f17";
  cx.fillRect(0, 0, w, h);

  let maxVal = options.minMax ?? 10;
  for (const s of series) {
    for (const v of s.values) {
      if (Number.isFinite(v) && v > maxVal) maxVal = v;
    }
  }
  if (options.fixedMax !== undefined) {
    maxVal = options.fixedMax;
  } else {
    // Round up nicely
    const step = maxVal > 200 ? 100 : maxVal > 50 ? 25 : 10;
    maxVal = Math.ceil((maxVal * 1.12) / step) * step;
  }

  // Horizontal grid lines + Y axis ticks
  cx.font = "10px Menlo, Monaco, monospace";
  cx.textAlign = "right";
  cx.textBaseline = "middle";
  const ticks = 4;
  for (let i = 0; i <= ticks; i++) {
    const frac = i / ticks;
    const y = padT + plotH * (1 - frac);
    const val = maxVal * frac;
    cx.strokeStyle = i === 0 ? "#243045" : "#182131";
    cx.lineWidth = 1;
    cx.beginPath();
    cx.moveTo(padL, y);
    cx.lineTo(w - padR, y);
    cx.stroke();

    cx.fillStyle = "#64748b";
    const text = val >= 100 ? `${Math.round(val)}` : val.toFixed(val % 1 === 0 ? 0 : 1);
    cx.fillText(`${text}${options.unit}`, padL - 6, y);
  }

  // Optional reference lines (e.g., 60 FPS / 120 FPS)
  if (options.refLines) {
    for (const ref of options.refLines) {
      if (ref.value <= 0 || ref.value > maxVal) continue;
      const y = padT + plotH * (1 - ref.value / maxVal);
      cx.save();
      cx.setLineDash([4, 4]);
      cx.strokeStyle = ref.color;
      cx.lineWidth = 1;
      cx.beginPath();
      cx.moveTo(padL, y);
      cx.lineTo(w - padR, y);
      cx.stroke();
      cx.restore();
      cx.fillStyle = ref.color;
      cx.textAlign = "left";
      cx.fillText(ref.label, padL + 4, y - 7);
    }
  }

  // Draw each series
  for (const s of series) {
    const vals = s.values;
    if (vals.length < 2) continue;
    const stepX = plotW / Math.max(1, vals.length - 1);

    if (s.fill) {
      cx.beginPath();
      for (let i = 0; i < vals.length; i++) {
        const x = padL + i * stepX;
        const clamped = Math.max(0, Math.min(maxVal, vals[i] ?? 0));
        const y = padT + plotH * (1 - clamped / maxVal);
        if (i === 0) cx.moveTo(x, y);
        else cx.lineTo(x, y);
      }
      cx.lineTo(padL + (vals.length - 1) * stepX, padT + plotH);
      cx.lineTo(padL, padT + plotH);
      cx.closePath();
      cx.fillStyle = s.fill;
      cx.fill();
    }

    cx.beginPath();
    for (let i = 0; i < vals.length; i++) {
      const x = padL + i * stepX;
      const clamped = Math.max(0, Math.min(maxVal, vals[i] ?? 0));
      const y = padT + plotH * (1 - clamped / maxVal);
      if (i === 0) cx.moveTo(x, y);
      else cx.lineTo(x, y);
    }
    cx.strokeStyle = s.color;
    cx.lineWidth = 1.75;
    cx.lineJoin = "round";
    cx.stroke();

    // Live terminal dot
    const lastVal = Math.max(0, Math.min(maxVal, vals[vals.length - 1] ?? 0));
    const lx = padL + (vals.length - 1) * stepX;
    const ly = padT + plotH * (1 - lastVal / maxVal);
    cx.fillStyle = s.color;
    cx.beginPath();
    cx.arc(lx, ly, 3, 0, Math.PI * 2);
    cx.fill();
  }

  // Bottom time label
  cx.fillStyle = "#475569";
  cx.textAlign = "left";
  cx.textBaseline = "bottom";
  cx.fillText(`-${Math.max(1, series[0]?.values.length ?? 0)}s`, padL, h - 4);
  cx.textAlign = "right";
  cx.fillText("now", w - padR, h - 4);
}

export function drawFrameTimelineChart(
  cx: CanvasRenderingContext2D,
  size: CanvasSize,
  frames: FramePoint[],
  selectedSeq: number | null,
): void {
  const w = size.width;
  const h = size.height;
  if (w < 20 || h < 20) return;

  const padL = 44;
  const padR = 12;
  const padT = 14;
  const padB = 22;
  const plotW = Math.max(10, w - padL - padR);
  const plotH = Math.max(10, h - padT - padB);

  cx.fillStyle = "#0b0f17";
  cx.fillRect(0, 0, w, h);

  const visible = frames.slice(-90);
  const maxDt = Math.max(50, ...visible.map((f) => Math.min(120, f.dtMs)));

  // Grid + budget lines
  cx.font = "10px Menlo, Monaco, monospace";
  cx.textAlign = "right";
  cx.textBaseline = "middle";
  for (const ms of [0, 16.7, 33.3, Math.round(maxDt)]) {
    if (ms > maxDt) continue;
    const y = padT + plotH * (1 - ms / maxDt);
    cx.save();
    if (ms === 16.7 || ms === 33.3) {
      cx.setLineDash([4, 3]);
      cx.strokeStyle = ms === 16.7 ? "#10b98188" : "#f59e0b88";
    } else {
      cx.strokeStyle = "#1e293b";
    }
    cx.lineWidth = 1;
    cx.beginPath();
    cx.moveTo(padL, y);
    cx.lineTo(w - padR, y);
    cx.stroke();
    cx.restore();

    cx.fillStyle = ms === 16.7 ? "#34d399" : ms === 33.3 ? "#fbbf24" : "#64748b";
    cx.fillText(`${ms}ms`, padL - 5, y);
  }

  if (visible.length === 0) {
    cx.fillStyle = "#64748b";
    cx.textAlign = "center";
    cx.fillText("Waiting for presented frames (interact with device)...", w / 2, h / 2);
    return;
  }

  const slotW = plotW / Math.max(30, visible.length);
  const barW = Math.max(2, slotW - 2);
  const startX = w - padR - visible.length * slotW;

  for (let i = 0; i < visible.length; i++) {
    const f = visible[i]!;
    const x = startX + i * slotW;
    const clamped = Math.min(maxDt, f.dtMs);
    const barH = Math.max(2, (clamped / maxDt) * plotH);
    const y = padT + plotH - barH;

    let color = "#10b981"; // <= 16.7ms (60fps+)
    if (f.dtMs > 33.4) color = "#f43f5e"; // jank (<30fps)
    else if (f.dtMs > 16.8) color = "#f59e0b"; // 30-60fps

    const isSelected = selectedSeq !== null && f.seq === selectedSeq;
    cx.fillStyle = isSelected ? "#38bdf8" : color;
    cx.fillRect(x, y, barW, barH);

    if (f.presentMode === "sync") {
      // Top red cap marks synchronous getBytes fallback
      cx.fillStyle = "#fda4af";
      cx.fillRect(x, Math.max(padT, y - 2), barW, 2);
    }
  }

  cx.fillStyle = "#64748b";
  cx.textAlign = "left";
  cx.textBaseline = "bottom";
  cx.fillText(`#${visible[0]?.seq ?? 0}`, padL, h - 4);
  cx.textAlign = "right";
  cx.fillText(`#${visible[visible.length - 1]?.seq ?? 0}  (click bar to inspect)`, w - padR, h - 4);
}

export function hitTestFrameBar(
  x: number,
  width: number,
  frames: FramePoint[],
): FramePoint | null {
  const visible = frames.slice(-90);
  if (visible.length === 0 || width < 60) return null;
  const padL = 44;
  const padR = 12;
  const plotW = Math.max(10, width - padL - padR);
  const slotW = plotW / Math.max(30, visible.length);
  const startX = width - padR - visible.length * slotW;
  const idx = Math.floor((x - startX) / slotW);
  if (idx < 0 || idx >= visible.length) return null;
  return visible[idx] ?? null;
}

export function drawPipelineWaterfall(
  cx: CanvasRenderingContext2D,
  size: CanvasSize,
  stages: { label: string; ms: number; color: string; thread: string }[],
): void {
  const w = size.width;
  const h = size.height;
  if (w < 40 || h < 40) return;

  cx.fillStyle = "#0b0f17";
  cx.fillRect(0, 0, w, h);

  const labelW = 118;
  const valW = 54;
  const barAreaW = Math.max(20, w - labelW - valW - 12);
  const rowH = Math.min(22, Math.floor((h - 14) / Math.max(1, stages.length)));
  const maxMs = Math.max(20, ...stages.map((s) => s.ms));

  cx.font = "11px Menlo, Monaco, monospace";
  cx.textBaseline = "middle";

  for (let i = 0; i < stages.length; i++) {
    const s = stages[i]!;
    const y = 8 + i * rowH;
    const cy = y + rowH / 2;

    cx.fillStyle = "#94a3b8";
    cx.textAlign = "left";
    cx.fillText(s.label, 8, cy);

    // Track background
    cx.fillStyle = "#141b29";
    cx.fillRect(labelW, y + 3, barAreaW, Math.max(6, rowH - 6));

    // Filled bar
    const bw = Math.max(s.ms > 0 ? 3 : 0, (Math.min(maxMs, s.ms) / maxMs) * barAreaW);
    cx.fillStyle = s.color;
    cx.fillRect(labelW, y + 3, bw, Math.max(6, rowH - 6));

    // Duration text
    cx.fillStyle = s.ms > 15 ? "#fda4af" : "#e2e8f0";
    cx.textAlign = "right";
    cx.fillText(`${s.ms.toFixed(1)}ms`, w - 8, cy);
  }
}

export const CATEGORY_COLORS: Record<string, string> = {
  harmonios: "#2563eb",
  ios: "#9333ea",
  gpu: "#d97706",
  system: "#475569",
};

export function drawFlameChart(
  cx: CanvasRenderingContext2D,
  size: CanvasSize,
  rects: FlameRect[],
  selected: FlameRect | null,
  zoomX0: number,
  zoomX1: number,
): void {
  const w = size.width;
  const h = size.height;
  if (w < 20 || h < 20) return;

  cx.fillStyle = "#0b0f17";
  cx.fillRect(0, 0, w, h);

  if (rects.length === 0) {
    cx.fillStyle = "#64748b";
    cx.font = "12px -apple-system, sans-serif";
    cx.textAlign = "center";
    cx.textBaseline = "middle";
    cx.fillText("Click 'Record CPU Profile' to capture a live hiperf flame chart", w / 2, h / 2);
    return;
  }

  const rowH = 20;
  const span = Math.max(0.0001, zoomX1 - zoomX0);
  cx.font = "10px Menlo, Monaco, monospace";
  cx.textAlign = "left";
  cx.textBaseline = "middle";

  for (const r of rects) {
    if (r.x1 <= zoomX0 || r.x0 >= zoomX1) continue;
    const px0 = Math.max(0, ((r.x0 - zoomX0) / span) * w);
    const px1 = Math.min(w, ((r.x1 - zoomX0) / span) * w);
    const rw = px1 - px0;
    if (rw < 1.5) continue;
    const y = 6 + r.depth * (rowH + 2);
    if (y > h) continue;

    const isSelected =
      selected !== null &&
      selected.depth === r.depth &&
      selected.x0 === r.x0 &&
      selected.name === r.name;

    cx.fillStyle = isSelected ? "#06b6d4" : (CATEGORY_COLORS[r.category] ?? "#475569");
    cx.fillRect(px0 + 0.5, y, Math.max(1, rw - 1), rowH);

    if (isSelected) {
      cx.strokeStyle = "#ffffff";
      cx.lineWidth = 1.2;
      cx.strokeRect(px0 + 0.5, y, Math.max(1, rw - 1), rowH);
    }

    if (rw > 38) {
      const maxChars = Math.max(3, Math.floor((rw - 8) / 6.2));
      const fullLabel = `${r.name} (${r.pct.toFixed(1)}%)`;
      const label = fullLabel.length > maxChars ? fullLabel.slice(0, maxChars - 1) + "…" : fullLabel;
      cx.fillStyle = "#f8fafc";
      cx.fillText(label, px0 + 4, y + rowH / 2);
    }
  }
}

export function hitTestFlameRect(
  x: number,
  y: number,
  width: number,
  rects: FlameRect[],
  zoomX0: number,
  zoomX1: number,
): FlameRect | null {
  if (width <= 0) return null;
  const rowH = 20;
  const depth = Math.floor((y - 6) / (rowH + 2));
  if (depth < 0) return null;
  const normX = zoomX0 + (x / width) * Math.max(0.0001, zoomX1 - zoomX0);
  for (const r of rects) {
    if (r.depth === depth && normX >= r.x0 && normX <= r.x1) {
      return r;
    }
  }
  return null;
}
