export interface MetricPoint {
  t: number;
  pid: number;
  fps: number;
  procCpu: number;
  sysCpu: number;
  threads: number;
  totalPssMb: number;
  glMb: number;
  graphMb: number;
  nativeHeapMb: number;
  gpuUsedMb: number;
  vkImageMb: number;
  vkBufferMb: number;
  vkDefaultMb: number;
}

export interface FramePoint {
  seq: number;
  tsNs: number;
  dtMs: number;
  fps: number;
  walkMs: number;
  flushMs: number;
  renderMs: number;
  presentMode: "async" | "sync" | string;
  wall: number;
}

export interface PaintStages {
  guest?: number;
  paint?: number;
  walkMs?: number;
  flushMs?: number;
  renderMs?: number;
  regions?: number;
  presentMode?: string;
  presentMs?: number;
}

export interface RenderStages {
  frame?: number;
  setupMs?: number;
  beginFrameMs?: number;
  carenderMs?: number;
  fenceMs?: number;
  drainMs?: number;
  getBytesMs?: number;
  copyWaitMs?: number;
  copyMs?: number;
  drawUs?: number;
  drawCount?: number;
  bufferUs?: number;
  bufferCount?: number;
  pipelineUs?: number;
  pipelineCount?: number;
  textureUs?: number;
  textureCount?: number;
  lookupUs?: number;
  lookupCount?: number;
}

export interface GpuAudit {
  frame?: number;
  imagesMade?: number;
  imagesDestroyed?: number;
  recycled?: number;
  parked?: number;
  evicted?: number;
  memAllocated?: number;
  memFreed?: number;
  kept?: number;
  pooled?: number;
}

export interface MemSnapshot {
  totalPssMb?: number;
  glMb?: number;
  graphMb?: number;
  nativeHeapMb?: number;
  arkTsHeapMb?: number;
  anonOtherMb?: number;
  soMb?: number;
  gpuUsedMb?: number;
  gpuAllocMb?: number;
  gpuHostMb?: number;
  vkImageMb?: number;
  vkBufferMb?: number;
  vkDefaultMb?: number;
  vkShaderMb?: number;
}

export interface ThreadInfo {
  tid: number;
  name: string;
  state: string;
  cpu: number;
  totalTicks: number;
}

export interface GuestApp {
  module: string;
  ability: string;
  label: string;
  kind: "guest" | "host" | string;
}

export interface FlameRect {
  depth: number;
  x0: number;
  x1: number;
  name: string;
  image: string;
  category: "harmonios" | "ios" | "gpu" | "system" | string;
  samples: number;
  selfSamples: number;
  pct: number;
  selfPct: number;
}

export interface HotspotRow {
  symbol: string;
  image: string;
  category: string;
  samples: number;
  selfSamples: number;
  totalSamples: number;
  selfPct: number;
  totalPct: number;
}

export interface ProfilerResult {
  totalSamples: number;
  maxDepth: number;
  pid?: number;
  tid?: number | null;
  duration?: number;
  frequency?: number;
  recordedAt?: string;
  categories: Record<string, number>;
  threads: { tid: number; samples: number; pct: number }[];
  bottomUp: HotspotRow[];
  topDown: HotspotRow[];
  flame: FlameRect[];
}

export interface LogEntry {
  ts: string;
  pid: number;
  tid: number;
  level: string;
  tag: string;
  msg: string;
}

export interface NetworkRequest {
  id: string;
  seq: number;
  source: "NSURLSession" | "WKWebView" | "DNS" | string;
  resourceType: "xhr" | "doc" | "img" | "dns" | "other" | string;
  method: string;
  url: string;
  host: string;
  path: string;
  status: number;
  statusText: string;
  state: "pending" | "done" | "error" | string;
  mimeType: string;
  reqSize: number;
  respSize: number;
  startedAt: number;
  finishedAt: number | null;
  durationMs: number;
  startTs: string;
  errorCode: number;
  errorMsg: string;
  reqHeaders: Record<string, string>;
  respHeaders: Record<string, string>;
  reqBody: string;
  reqBodyBinary: boolean;
  respBody: string;
  respBodyBinary: boolean;
}

export interface GpuPidStat {
  pid: number;
  commits: number;
  passes: number;
  draws: number;
  waitMs: number;
}

export interface VpmPerfSnapshot {
  active: boolean;
  fps: number;
  frames1s: number;
  vsyncHz: number;
  dtP50Ms: number;
  dtP95Ms: number;
  dtP99Ms: number;
  presentP50Ms: number;
  presentP95Ms: number;
  presentP99Ms: number;
  drawsPerSec: number;
  passesPerSec: number;
  touchToPresentMs: number;
  directScanout: boolean;
  overlays: number;
  glassBatches: number;
  bbEncMs: number;
  bbEncRustMs: number;
  bbDrawMs: number;
  bbEndMs: number;
  bbCommitMs: number;
  bbSetMs: number;
  bbResMs: number;
  swFenceUs: number;
  swSchedUs: number;
  swAcquireUs: number;
  m2vInline: number;
  m2vNonInline: number;
  trapsPerSec: number;
  trapsFastPerSec: number;
  trapsSlowPerSec: number;
  topGpuPids: GpuPidStat[];
  updatedAt: number;
}

export interface InspectorState {
  connected: boolean;
  target: string;
  devices: string[];
  bundle: string;
  hostPid: number | null;
  nproc: number;
  liveFps: number;
  frameStats: {
    count: number;
    avgMs: number;
    p95Ms: number;
    jankPct: number;
    asyncCount: number;
    syncFallbackCount: number;
  };
  latestPaint: PaintStages;
  latestRender: RenderStages;
  latestAsyncReadbackMs: number;
  latestAsyncPresentMs: number;
  latestGpuAudit: GpuAudit;
  latestCounters: {
    guest: number;
    paints: number;
    tls: number;
    signals: number;
    timerReceives: number;
  };
  latestMem: MemSnapshot;
  threads: ThreadInfo[];
  metricsHistory: MetricPoint[];
  frameHistory: FramePoint[];
  mirror: {
    width: number;
    height: number;
    seq: number;
    bytes?: number;
    captureMs?: number;
    fps?: number;
    active?: boolean;
    error: string;
    baseUrl?: string;
  };
  profiler: {
    status: "idle" | "recording" | "analyzing" | "ready" | "error" | string;
    error: string;
    elapsedSec: number;
    duration: number;
    hasResult: boolean;
    totalSamples: number;
    recordedAt: string;
  };
  apps: GuestApp[];
  flags: Record<string, string>;
  vpmPerf?: VpmPerfSnapshot;
}

export type TabId = "performance" | "profiler" | "memory" | "network" | "mirror" | "apps" | "logs";

export function createDemoState(): InspectorState {
  const now = Date.now() / 1000;
  const metricsHistory: MetricPoint[] = [];
  for (let i = 0; i < 45; i++) {
    const wave = Math.sin(i * 0.35);
    metricsHistory.push({
      t: now - (45 - i),
      pid: 20876,
      fps: Math.round((29.5 + wave * 6.5) * 10) / 10,
      procCpu: Math.round((48 + wave * 18) * 10) / 10,
      sysCpu: Math.round((24 + Math.cos(i * 0.25) * 7) * 10) / 10,
      threads: 39,
      totalPssMb: Math.round((560 + i * 0.4 + wave * 4) * 10) / 10,
      glMb: Math.round((204 + (i > 22 ? 64 : 0)) * 10) / 10,
      graphMb: i > 22 ? 83.8 : 41.9,
      nativeHeapMb: Math.round((105 + i * 0.15) * 10) / 10,
      gpuUsedMb: Math.round((198 + (i > 22 ? 64 : 0)) * 10) / 10,
      vkImageMb: 128.0,
      vkBufferMb: 64.0,
      vkDefaultMb: i > 22 ? 64.0 : 0.05,
    });
  }
  const frameHistory: FramePoint[] = [];
  for (let i = 0; i < 64; i++) {
    const isSync = i % 7 === 0;
    const dtMs = isSync ? 36.4 + (i % 4) * 2.1 : 14.2 + (i % 5) * 2.4;
    frameHistory.push({
      seq: 1800 + i,
      tsNs: Math.round((now - (64 - i) * 0.03) * 1e9),
      dtMs: Math.round(dtMs * 10) / 10,
      fps: Math.round((1000 / dtMs) * 10) / 10,
      walkMs: 2.3,
      flushMs: 1.9,
      renderMs: isSync ? 34.2 : 5.1,
      presentMode: isSync ? "sync" : "async",
      wall: now - (64 - i) * 0.03,
    });
  }
  return {
    connected: false,
    target: "demo (start server.py for live HDC)",
    devices: [],
    bundle: "fun.oboard.harmonios",
    hostPid: 20876,
    nproc: 8,
    liveFps: 31.2,
    frameStats: {
      count: frameHistory.length,
      avgMs: 22.8,
      p95Ms: 39.2,
      jankPct: 14.1,
      asyncCount: 55,
      syncFallbackCount: 9,
    },
    latestPaint: {
      guest: 1000,
      paint: 1522,
      walkMs: 2.4,
      flushMs: 1.8,
      renderMs: 5.8,
      regions: 0,
      presentMode: "async",
      presentMs: 0,
    },
    latestRender: {
      frame: 1522,
      setupMs: 0.8,
      beginFrameMs: 0.7,
      carenderMs: 4.1,
      fenceMs: 0.0,
      drainMs: 0.0,
      getBytesMs: 18.5,
      copyWaitMs: 0.2,
      copyMs: 0.5,
      drawUs: 12930,
      drawCount: 160,
      bufferUs: 410,
      bufferCount: 80,
      pipelineUs: 2254,
      pipelineCount: 96,
      textureUs: 532,
      textureCount: 96,
      lookupUs: 1807,
      lookupCount: 2005,
    },
    latestAsyncReadbackMs: 18.5,
    latestAsyncPresentMs: 5.2,
    latestGpuAudit: {
      frame: 1505,
      imagesMade: 34,
      imagesDestroyed: 27,
      recycled: 1420,
      parked: 4,
      evicted: 0,
      memAllocated: 12,
      memFreed: 7,
      kept: 7,
      pooled: 4,
    },
    latestCounters: {
      guest: 1000,
      paints: 1522,
      tls: 5330618,
      signals: 4050,
      timerReceives: 712,
    },
    latestMem: {
      totalPssMb: 560.4,
      glMb: 203.5,
      graphMb: 41.9,
      nativeHeapMb: 105.7,
      arkTsHeapMb: 3.2,
      anonOtherMb: 84.8,
      soMb: 111.0,
      gpuUsedMb: 193.2,
      gpuAllocMb: 197.0,
      gpuHostMb: 5.8,
      vkImageMb: 128.0,
      vkBufferMb: 64.0,
      vkDefaultMb: 0.05,
      vkShaderMb: 3.6,
    },
    threads: [
      { tid: 24806, name: "guest-main", state: "R", cpu: 36.4, totalTicks: 18420 },
      { tid: 24958, name: "PresentWorker", state: "S", cpu: 19.2, totalTicks: 11204 },
      { tid: 20876, name: "board.harmonios", state: "S", cpu: 4.1, totalTicks: 3120 },
      { tid: 24812, name: "vk-submit", state: "S", cpu: 3.5, totalTicks: 2640 },
    ],
    metricsHistory,
    frameHistory,
    mirror: { width: 1272, height: 2860, seq: 0, bytes: 0, captureMs: 0, fps: 0, active: false, error: "" },
    profiler: {
      status: "ready",
      error: "",
      elapsedSec: 0,
      duration: 5,
      hasResult: true,
      totalSamples: 2551,
      recordedAt: "demo",
    },
    apps: [
      { module: "guest_packing_list_4ef9781d", ability: "Guest_f5628232Ability", label: "Packing List", kind: "guest" },
      { module: "guest_controls_demo_d7ab88c0", ability: "Guest_d65ec1f2Ability", label: "Controls Demo", kind: "guest" },
      { module: "guest_swiftui_toggle_56353a56", ability: "Guest_2d2f4efdAbility", label: "Swiftui Toggle", kind: "guest" },
      { module: "guest_keyboard_probe_cc87c07a", ability: "Guest_4264f032Ability", label: "Keyboard Probe", kind: "guest" },
    ],
    flags: {
      "harmonios-fast-sigtrap": "1:input",
      "harmonios-performance": "off",
      "harmonios-frame-diag": "0",
      "harmonios-skip-display": "1",
    },
    vpmPerf: {
      active: true,
      fps: 62.4,
      frames1s: 62,
      vsyncHz: 120,
      dtP50Ms: 8.6,
      dtP95Ms: 16.4,
      dtP99Ms: 24.1,
      presentP50Ms: 0.41,
      presentP95Ms: 0.85,
      presentP99Ms: 1.2,
      drawsPerSec: 4950,
      passesPerSec: 1549,
      touchToPresentMs: 4.1,
      directScanout: true,
      overlays: 0,
      glassBatches: 18,
      bbEncMs: 120,
      bbEncRustMs: 45,
      bbDrawMs: 35,
      bbEndMs: 28,
      bbCommitMs: 40,
      bbSetMs: 15,
      bbResMs: 12,
      swFenceUs: 6,
      swSchedUs: 12,
      swAcquireUs: 18,
      m2vInline: 3193,
      m2vNonInline: 4,
      trapsPerSec: 8420,
      trapsFastPerSec: 6568,
      trapsSlowPerSec: 1852,
      topGpuPids: [
        { pid: 72, commits: 60, passes: 60, draws: 660, waitMs: 185 },
        { pid: 2, commits: 43, passes: 1489, draws: 4290, waitMs: 12 },
      ],
      updatedAt: now,
    },
  };
}

export function createDemoProfile(): ProfilerResult {
  return {
    totalSamples: 2551,
    maxDepth: 5,
    pid: 20876,
    duration: 2,
    frequency: 500,
    recordedAt: "demo",
    categories: { harmonios: 43.2, ios: 14.5, gpu: 13.3, system: 29.0 },
    threads: [
      { tid: 24806, samples: 1380, pct: 54.1 },
      { tid: 24958, samples: 842, pct: 33.0 },
      { tid: 20876, samples: 209, pct: 8.2 },
      { tid: 24812, samples: 120, pct: 4.7 },
    ],
    bottomUp: [
      { symbol: "metal2vulkan_runtime::texture::Texture::read_region", image: "libharmonios.so", category: "harmonios", samples: 363, selfSamples: 363, totalSamples: 512, selfPct: 14.23, totalPct: 20.07 },
      { symbol: "hm_copy_bgra_frame", image: "libharmonios.so", category: "harmonios", samples: 248, selfSamples: 248, totalSamples: 268, selfPct: 9.72, totalPct: 10.51 },
      { symbol: "vkQueueSubmit / driver cmd submit", image: "libvulkan_maleoon.so", category: "gpu", samples: 215, selfSamples: 215, totalSamples: 339, selfPct: 8.43, totalPct: 13.29 },
      { symbol: "hm::probe::GuestSceneCalls::RefreshEstablishedWindow", image: "libharmonios.so", category: "harmonios", samples: 179, selfSamples: 77, totalSamples: 1094, selfPct: 3.02, totalPct: 42.89 },
      { symbol: "CA::OGL::MetalContext::draw_elements", image: "QuartzCore", category: "ios", samples: 152, selfSamples: 152, totalSamples: 290, selfPct: 5.96, totalPct: 11.37 },
    ],
    topDown: [
      { symbol: "hm::probe::GuestSceneCalls::RefreshEstablishedWindow", image: "libharmonios.so", category: "harmonios", samples: 1094, selfSamples: 77, totalSamples: 1094, selfPct: 3.02, totalPct: 42.89 },
      { symbol: "PresentWorkerMain", image: "libharmonios.so", category: "harmonios", samples: 842, selfSamples: 24, totalSamples: 842, selfPct: 0.94, totalPct: 33.01 },
      { symbol: "metal2vulkan_runtime::texture::Texture::read_region", image: "libharmonios.so", category: "harmonios", samples: 512, selfSamples: 363, totalSamples: 512, selfPct: 14.23, totalPct: 20.07 },
      { symbol: "vkQueueSubmit / driver cmd submit", image: "libvulkan_maleoon.so", category: "gpu", samples: 339, selfSamples: 215, totalSamples: 339, selfPct: 8.43, totalPct: 13.29 },
      { symbol: "CA::OGL::MetalContext::draw_elements", image: "QuartzCore", category: "ios", samples: 290, selfSamples: 152, totalSamples: 290, selfPct: 5.96, totalPct: 11.37 },
    ],
    flame: [
      { depth: 0, x0: 0.0, x1: 0.54, name: "RefreshEstablishedWindow", image: "libharmonios.so", category: "harmonios", samples: 1380, selfSamples: 77, pct: 54.1, selfPct: 3.0 },
      { depth: 1, x0: 0.0, x1: 0.16, name: "displayTree (walk)", image: "libharmonios.so", category: "harmonios", samples: 408, selfSamples: 140, pct: 16.0, selfPct: 5.5 },
      { depth: 1, x0: 0.16, x1: 0.28, name: "CATransaction::flush", image: "QuartzCore", category: "ios", samples: 306, selfSamples: 110, pct: 12.0, selfPct: 4.3 },
      { depth: 1, x0: 0.28, x1: 0.54, name: "hm_ca_renderer_render_layer", image: "libharmonios.so", category: "harmonios", samples: 666, selfSamples: 90, pct: 26.1, selfPct: 3.5 },
      { depth: 2, x0: 0.28, x1: 0.42, name: "CARenderer::render", image: "QuartzCore", category: "ios", samples: 357, selfSamples: 152, pct: 14.0, selfPct: 6.0 },
      { depth: 2, x0: 0.42, x1: 0.54, name: "vkQueueSubmit", image: "libvulkan_maleoon.so", category: "gpu", samples: 309, selfSamples: 215, pct: 12.1, selfPct: 8.4 },
      { depth: 0, x0: 0.54, x1: 0.88, name: "PresentWorkerMain", image: "libharmonios.so", category: "harmonios", samples: 842, selfSamples: 24, pct: 33.0, selfPct: 0.9 },
      { depth: 1, x0: 0.54, x1: 0.76, name: "Texture::read_region (getBytes)", image: "libharmonios.so", category: "harmonios", samples: 560, selfSamples: 363, pct: 22.0, selfPct: 14.2 },
      { depth: 1, x0: 0.76, x1: 0.88, name: "hm_copy_bgra_frame + FlushBuffer", image: "libharmonios.so", category: "harmonios", samples: 282, selfSamples: 248, pct: 11.0, selfPct: 9.7 },
      { depth: 0, x0: 0.88, x1: 1.0, name: "HarmonyOS / libmusl", image: "libc.so", category: "system", samples: 329, selfSamples: 180, pct: 12.9, selfPct: 7.1 },
    ],
  };
}

export function createDemoNetworkRequests(): NetworkRequest[] {
  const base = Date.now() / 1000 - 4.2;
  return [
    {
      id: "dns-1",
      seq: 1,
      source: "DNS",
      resourceType: "dns",
      method: "DNS",
      url: "dns://candycrush-live.ext.p.midasplayer.cloud:443",
      host: "candycrush-live.ext.p.midasplayer.cloud",
      path: "candycrush-live.ext.p.midasplayer.cloud:443",
      status: 200,
      statusText: "2 addr",
      state: "done",
      mimeType: "dns",
      reqSize: 0,
      respSize: 0,
      startedAt: base + 0.05,
      finishedAt: base + 0.068,
      durationMs: 18.0,
      startTs: "13:54:50.120",
      errorCode: 0,
      errorMsg: "",
      reqHeaders: {},
      respHeaders: {},
      reqBody: "",
      reqBodyBinary: false,
      respBody: "",
      respBodyBinary: false,
    },
    {
      id: "http-1",
      seq: 2,
      source: "NSURLSession",
      resourceType: "xhr",
      method: "GET",
      url: "https://ep2.facebook.com/v17.0/210831918949520/server_domain_infos?format=json&sdk=ios",
      host: "ep2.facebook.com",
      path: "/v17.0/210831918949520/server_domain_infos?format=json&sdk=ios",
      status: 0,
      statusText: "Offline / Net Err (-1009)",
      state: "error",
      mimeType: "error",
      reqSize: 0,
      respSize: 0,
      startedAt: base + 0.12,
      finishedAt: base + 0.44,
      durationMs: 320.4,
      startTs: "13:54:50.190",
      errorCode: -1009,
      errorMsg: "Connection refused / unreachable host",
      reqHeaders: {
        "User-Agent": "FBiOSSDK.17.0.0",
        Accept: "application/json",
      },
      respHeaders: {},
      reqBody: "",
      reqBodyBinary: false,
      respBody: "",
      respBodyBinary: false,
    },
    {
      id: "http-8",
      seq: 3,
      source: "NSURLSession",
      resourceType: "xhr",
      method: "POST",
      url: "https://candycrush-live.ext.p.midasplayer.cloud/rpc/ClientApi",
      host: "candycrush-live.ext.p.midasplayer.cloud",
      path: "/rpc/ClientApi",
      status: 200,
      statusText: "200 OK",
      state: "done",
      mimeType: "application/json",
      reqSize: 74,
      respSize: 49,
      startedAt: base + 0.35,
      finishedAt: base + 0.94,
      durationMs: 590.2,
      startTs: "13:54:50.420",
      errorCode: 0,
      errorMsg: "",
      reqHeaders: {
        "Content-Type": "application/json",
        Accept: "application/json",
      },
      respHeaders: {
        "content-type": "application/json; charset=utf-8",
        "cache-control": "no-cache",
        server: "king-edge",
      },
      reqBody: '[{"jsonrpc":"2.0","id":1,"method":"AppTimeApi.getServerTime","params":[]}]',
      reqBodyBinary: false,
      respBody: '[{"jsonrpc":"2.0","id":1,"result":1796795691}]',
      respBodyBinary: false,
    },
    {
      id: "http-10",
      seq: 4,
      source: "NSURLSession",
      resourceType: "xhr",
      method: "POST",
      url: "https://candycrush-live.ext.p.midasplayer.cloud/rpc/ClientApi",
      host: "candycrush-live.ext.p.midasplayer.cloud",
      path: "/rpc/ClientApi",
      status: 200,
      statusText: "200 OK",
      state: "done",
      mimeType: "application/json",
      reqSize: 160,
      respSize: 2407,
      startedAt: base + 1.15,
      finishedAt: base + 1.56,
      durationMs: 412.6,
      startTs: "13:54:51.220",
      errorCode: 0,
      errorMsg: "",
      reqHeaders: {
        "Content-Type": "application/json",
        "Content-Encoding": "gzip",
        "X-King-App": "candycrushsaga/1.322.0",
      },
      respHeaders: {
        "content-type": "application/json",
        "content-length": "2407",
        "x-request-id": "req-9f2a10c",
      },
      reqBody: "[binary 160 B] 1f 8b 08 00 00 00 00 00 00 13 6d 90 3d 4e c3 30 ...",
      reqBodyBinary: true,
      respBody: '{"levels":[{"id":1,"url":"https://candycrush-live.midasplayer.net/s/levelapi/main_progression/1_106496383.json?s=1"},{"id":9,"url":"https://candycrush-live.midasplayer.net/s/levelapi/main_progression/9_106258943.json?s=1"}]}',
      respBodyBinary: false,
    },
    {
      id: "wv-2-5",
      seq: 5,
      source: "WKWebView",
      resourceType: "doc",
      method: "LOAD",
      url: "file:///.../candycrushsaga.app/assets/webviews/gdpr/toupp.html",
      host: "local-file",
      path: "/toupp.html",
      status: 200,
      statusText: "200 ToU/PP",
      state: "done",
      mimeType: "text/html",
      reqSize: 0,
      respSize: 18420,
      startedAt: base + 1.65,
      finishedAt: base + 1.99,
      durationMs: 340.0,
      startTs: "13:54:51.720",
      errorCode: 0,
      errorMsg: "",
      reqHeaders: {},
      respHeaders: { "content-type": "text/html; charset=utf-8" },
      reqBody: "",
      reqBodyBinary: false,
      respBody: "",
      respBodyBinary: false,
    },
    {
      id: "http-11",
      seq: 6,
      source: "NSURLSession",
      resourceType: "xhr",
      method: "GET",
      url: "https://candycrush-live.midasplayer.net/s/levelapi/main_progression/1_106496383.json?s=1",
      host: "candycrush-live.midasplayer.net",
      path: "/s/levelapi/main_progression/1_106496383.json?s=1",
      status: 200,
      statusText: "200 OK",
      state: "done",
      mimeType: "application/json",
      reqSize: 0,
      respSize: 1161,
      startedAt: base + 2.1,
      finishedAt: base + 2.75,
      durationMs: 651.4,
      startTs: "13:54:52.170",
      errorCode: 0,
      errorMsg: "",
      reqHeaders: { Accept: "*/*" },
      respHeaders: {
        "content-type": "application/json",
        etag: '"106496383"',
        "cache-control": "public, max-age=86400",
      },
      reqBody: "",
      reqBodyBinary: false,
      respBody: '{"episodeId":1,"levelId":1,"gameModeName":"Classic moves","moveLimit":6,"numberOfColours":4,"scoreTargets":[200,400,600]}',
      respBodyBinary: false,
    },
  ];
}
