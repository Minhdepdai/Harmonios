import { common } from '@kit.AbilityKit';
import { systemDateTime } from '@kit.BasicServicesKit';
import { fileIo as fs } from '@kit.CoreFileKit';
import { hilog } from '@kit.PerformanceAnalysisKit';

export class BenchmarkTrace {
  private readonly path: string;
  private count: number = 0;

  constructor(context: common.UIAbilityContext, run: string) {
    this.path = `${context.getApplicationContext().filesDir}/benchmark-${context.abilityInfo.moduleName}-${run}.ndjson`;
  }

  static begin(context: common.UIAbilityContext, run: string): BenchmarkTrace | undefined {
    if (!/^[a-zA-Z0-9_-]{1,40}$/.test(run)) return undefined;
    return new BenchmarkTrace(context, run);
  }

  mark(event: string, handle: number = 0, frameNs: number = 0, eventNs: number = 0): void {
    if (this.count >= 128) return;
    this.count++;
    try {
      const observedNs = systemDateTime.getUptime(systemDateTime.TimeType.ACTIVE, true);
      const line = JSON.stringify({ event, observedNs, handle, frameNs, eventNs }) + '\n';
      const file = fs.openSync(this.path, fs.OpenMode.CREATE | fs.OpenMode.WRITE_ONLY | fs.OpenMode.APPEND);
      try {
        fs.writeSync(file.fd, line);
      } finally {
        fs.closeSync(file);
      }
    } catch (error) {
      hilog.warn(0x484d, 'Harmonios', 'Benchmark write failed: %{public}s', String(error));
    }
  }
}
