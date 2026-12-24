import { common } from '@kit.AbilityKit';
import { display } from '@kit.ArkUI';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { HudStats, LiteRuntimeBridge, LiteTouchAction } from 'base_runtime';
import { SharedCacheLocator } from 'base_ioscache';

const DOMAIN = 0xD004C22;
const TAG = 'StandalonePage';

const MIN_SURFACE_WIDTH = 320;
const MIN_SURFACE_HEIGHT = 480;
const DEFAULT_RENDER_SCALE = 0.62;
const SCALE_PRESETS: number[] = [0.50, 0.62, 0.75, 1.00];

const localStorage = LocalStorage.getShared();

@Entry(localStorage)
@Component
struct StandalonePage {
  @LocalStorageProp('bundleId') bundleId: string = 'com.harmonios.lite.default';
  @LocalStorageProp('appRoot') appRoot: string = '';
  @LocalStorageProp('executable') executable: string = '';
  @LocalStorageLink('renderScale') renderScale: number = DEFAULT_RENDER_SCALE;

  @State private fps: number = 0;
  @State private rssMb: number = 0;
  @State private memAvailMb: number = 0;
  @State private swapUsedMb: number = 0;
  @State private procs: number = 1;
  @State private showScaleBar: boolean = false;

  private xComponentController: XComponentController = new XComponentController();
  private sessionHandle: number = 0;
  private surfaceId: string = '';
  private guestLaunched: boolean = false;
  private viewportWidthPx: number = 720;
  private viewportHeightPx: number = 1280;
  private renderWidthPx: number = 446;
  private renderHeightPx: number = 794;
  private displayDpr: number = 3.0;
  private displayPpi: number = 440.0;
  private hudTimerId: number = -1;

  aboutToAppear(): void {
    this.readDisplayMetrics();
    this.startHudPolling();
  }

  aboutToDisappear(): void {
    if (this.hudTimerId !== -1) {
      clearInterval(this.hudTimerId);
      this.hudTimerId = -1;
    }
  }

  private readDisplayMetrics(): void {
    try {
      const defDisplay = display.getDefaultDisplaySync();
      this.displayDpr = defDisplay.densityPixels > 0 ? defDisplay.densityPixels : 3.0;
      this.displayPpi = defDisplay.densityDPI > 0 ? defDisplay.densityDPI : 440.0;
      if (defDisplay.width > 0 && defDisplay.height > 0) {
        this.viewportWidthPx = defDisplay.width;
        this.viewportHeightPx = defDisplay.height;
      }
    } catch (err) {
      hilog.warn(DOMAIN, TAG, 'getDefaultDisplaySync failed: %{public}s', String(err));
    }
  }

  private computeScaledDimensions(rawW: number, rawH: number, scale: number): [number, number] {
    const safeScale = Math.max(0.4, Math.min(1.0, scale));
    const scaledW = Math.max(MIN_SURFACE_WIDTH, Math.round(rawW * safeScale));
    const scaledH = Math.max(MIN_SURFACE_HEIGHT, Math.round(rawH * safeScale));
    return [scaledW, scaledH];
  }

  private startSessionAndAttach(surfaceId: string): void {
    this.surfaceId = surfaceId;
    const context = getContext(this) as common.UIAbilityContext;
    const cachePaths = SharedCacheLocator.resolve(context);
    const dims = this.computeScaledDimensions(this.viewportWidthPx, this.viewportHeightPx, this.renderScale);
    this.renderWidthPx = dims[0];
    this.renderHeightPx = dims[1];

    if (this.sessionHandle === 0) {
      const res = LiteRuntimeBridge.startStandaloneApp({
        bundleId: this.bundleId,
        appRoot: this.appRoot,
        sharedCachePath: cachePaths.sharedCachePath,
        iosRootPath: cachePaths.iosRootPath,
        renderScale: this.renderScale,
        width: this.renderWidthPx,
        height: this.renderHeightPx,
        dpr: this.displayDpr * this.renderScale,
        ppi: this.displayPpi
      });
      this.sessionHandle = res.handle;
      hilog.info(
        DOMAIN,
        TAG,
        'Started standalone session handle=%{public}d ok=%{public}s vkPrewarmed=%{public}s',
        res.handle,
        String(res.ok),
        String(res.vkPrewarmed)
      );
    }

    if (this.sessionHandle !== 0 && this.surfaceId.length > 0) {
      LiteRuntimeBridge.attachSurface(
        this.sessionHandle,
        this.surfaceId,
        this.renderWidthPx,
        this.renderHeightPx,
        this.displayDpr * this.renderScale,
        this.displayPpi
      );
      if (!this.guestLaunched && this.executable.length > 0 && this.appRoot.length > 0) {
        const binaryPath = `${this.appRoot}/${this.executable}`;
        this.guestLaunched = LiteRuntimeBridge.launchGuest(this.sessionHandle, binaryPath);
        hilog.info(DOMAIN, TAG, 'launchGuest path=%{public}s ok=%{public}s',
          binaryPath, String(this.guestLaunched));
      }
    }
  }

  private applyRenderScale(nextScale: number): void {
    this.renderScale = nextScale;
    if (this.sessionHandle !== 0 && this.surfaceId.length > 0) {
      const dims = this.computeScaledDimensions(this.viewportWidthPx, this.viewportHeightPx, this.renderScale);
      this.renderWidthPx = dims[0];
      this.renderHeightPx = dims[1];
      LiteRuntimeBridge.attachSurface(
        this.sessionHandle,
        this.surfaceId,
        this.renderWidthPx,
        this.renderHeightPx,
        this.displayDpr * this.renderScale,
        this.displayPpi
      );
    }
  }

  private mapTouchAction(type: TouchType): LiteTouchAction {
    switch (type) {
      case TouchType.Down:
        return LiteTouchAction.DOWN;
      case TouchType.Up:
        return LiteTouchAction.UP;
      case TouchType.Move:
        return LiteTouchAction.MOVE;
      default:
        return LiteTouchAction.CANCEL;
    }
  }

  private handleTouchEvent(event: TouchEvent): void {
    if (this.sessionHandle === 0) {
      return;
    }
    const action = this.mapTouchAction(event.type);
    const touches = event.changedTouches;
    const areaW = Number(event.target.area.width);
    const areaH = Number(event.target.area.height);
    const scaleX = areaW > 0 ? this.renderWidthPx / areaW : this.displayDpr * this.renderScale;
    const scaleY = areaH > 0 ? this.renderHeightPx / areaH : this.displayDpr * this.renderScale;

    for (let i = 0; i < touches.length; i++) {
      const pt = touches[i];
      LiteRuntimeBridge.sendTouch(
        this.sessionHandle,
        action,
        pt.id,
        pt.x * scaleX,
        pt.y * scaleY,
        event.timestamp
      );
    }
  }

  private startHudPolling(): void {
    this.refreshHud();
    this.hudTimerId = setInterval(() => {
      this.refreshHud();
    }, 500);
  }

  private refreshHud(): void {
    try {
      const stats: HudStats = LiteRuntimeBridge.getHudStats();
      this.fps = Math.round(stats.fps);
      this.rssMb = stats.rssMb;
      this.memAvailMb = stats.memAvailMb;
      this.swapUsedMb = stats.swapUsedMb;
      this.procs = stats.procs > 0 ? stats.procs : 1;
    } catch (err) {
      hilog.warn(DOMAIN, TAG, 'getHudStats failed: %{public}s', String(err));
    }
  }

  build() {
    Stack({ alignContent: Alignment.Top }) {
      // Gesture-safe outer frame with rounded clipping to prevent edge mistouch
      Column() {
        XComponent({
          id: `lite_surface_${this.bundleId}`,
          type: XComponentType.SURFACE,
          controller: this.xComponentController
        })
          .width('100%')
          .height('100%')
          .onLoad(() => {
            const sid = this.xComponentController.getXComponentSurfaceId();
            this.startSessionAndAttach(sid);
          })
          .onAreaChange((_oldVal: Area, newVal: Area) => {
            const wVp = Number(newVal.width);
            const hVp = Number(newVal.height);
            if (wVp > 0 && hVp > 0) {
              this.viewportWidthPx = Math.round(wVp * this.displayDpr);
              this.viewportHeightPx = Math.round(hVp * this.displayDpr);
              if (this.sessionHandle !== 0 && this.surfaceId.length > 0) {
                this.applyRenderScale(this.renderScale);
              }
            }
          })
          .onTouch((event: TouchEvent) => {
            this.handleTouchEvent(event);
          })
      }
      .width('100%')
      .height('100%')
      .borderRadius(26)
      .clip(true)
      .backgroundColor('#0B0D12')

      // Live compact performance HUD: FPS · RSS · Avail · Swap · 1 proc
      Column({ space: 6 }) {
        Row({ space: 8 }) {
          Text(
            `${this.fps} FPS · ${this.rssMb}MB RSS · ${this.memAvailMb}MB Avail · ${this.swapUsedMb}MB Swap · ${this.procs} proc`
          )
            .fontSize(11)
            .fontColor('#E6EEF8')
            .fontFamily('monospace')
            .maxLines(1)

          Text(`${this.renderScale.toFixed(2)}x`)
            .fontSize(11)
            .fontColor('#7DD3FC')
            .fontWeight(FontWeight.Medium)
        }
        .padding({ left: 10, right: 10, top: 5, bottom: 5 })
        .borderRadius(14)
        .backgroundColor('#B30F172A')
        .onClick(() => {
          this.showScaleBar = !this.showScaleBar;
        })

        if (this.showScaleBar) {
          Row({ space: 6 }) {
            ForEach(SCALE_PRESETS, (preset: number) => {
              Button(`${preset.toFixed(2)}x`)
                .fontSize(11)
                .height(26)
                .backgroundColor(Math.abs(this.renderScale - preset) < 0.01 ? '#0284C7' : '#CC1E293B')
                .fontColor('#F8FAFC')
                .onClick(() => {
                  this.applyRenderScale(preset);
                  this.showScaleBar = false;
                })
            }, (preset: number) => preset.toFixed(2))
          }
          .padding(4)
          .borderRadius(12)
          .backgroundColor('#CC0F172A')
        }
      }
      .margin({ top: 6 })
    }
    .width('100%')
    .height('100%')
    .padding({ left: 28, right: 28, top: 32, bottom: 44 })
    .backgroundColor('#000000')
  }
}
