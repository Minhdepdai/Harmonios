import { Scroll, Text, View, signal } from "nsh";
import { Button } from "nsh/base";
import { Icon } from "../icons";
import type { FirmwareCatalogItem, IpswSummary, JobStatus } from "../types";
import { GAppear, GBadge, GButton, GProgress, colors } from "../ui";

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let val = bytes;
  let idx = 0;
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024;
    idx += 1;
  }
  return idx >= 2 ? `${val.toFixed(2)} ${units[idx]}` : `${val.toFixed(0)} ${units[idx]}`;
}

function formatSpeed(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return "计算中...";
  return `${formatBytes(bps)}/s`;
}

export interface StepDownloadProps {
  catalog: () => FirmwareCatalogItem[];
  selectedLocalIpsw: () => IpswSummary | null;
  job: () => JobStatus;
  onStartDownload: (item: FirmwareCatalogItem) => void;
  onRedownload: (item: FirmwareCatalogItem) => void;
  onDeleteLocalDownload: (item: FirmwareCatalogItem) => void;
  onCancelDownload: () => void;
  onCopyDownloadUrl: (item: FirmwareCatalogItem) => void;
  onOpenDownloadDir: (dir: string) => void;
  onChangeDataDir: () => void;
  onPickLocalFirmware: () => void;
  onDropLocalFirmware: (path: string) => void;
  onNextToBuildCache: () => void;
  onSkipToRuntime: () => void;
  canProceedToBuild: () => boolean;
  canSkipToRuntime: () => boolean;
}

export function StepDownload(props: StepDownloadProps) {
  const dragging = signal(false);

  const isDownloading = () =>
    props.job().running && props.job().kind === "download-ipsw";

  const showDownloadStatus = () =>
    props.job().kind === "download-ipsw" &&
    (props.job().running || props.job().error !== null || props.job().succeeded === true);

  return (
    <Scroll class="flex-1 bg-background" contentClass="items-center px-6 py-8">
      <View
        class="w-full max-w-[600px] gap-6"
        onFileDragEnter={() => dragging.set(true)}
        onFileDragLeave={() => dragging.set(false)}
        onFileDrop={(e) => {
          dragging.set(false);
          const first = e.uris?.[0];
          if (first) props.onDropLocalFirmware(first);
        }}
      >
        <GAppear index={0}>
          <View class="gap-1">
            <Text class="text-2xl font-bold text-foreground">下载或选择 iOS 镜像</Text>
            <Text class="text-sm text-muted-foreground">
              先将 iOS 27 官方镜像下载到本机（支持断点续传与随时取消），或直接选择本地已有的 .ipsw / .dmg 镜像。完成后进入下一步生成 ioscache。
            </Text>
          </View>
        </GAppear>

        <GAppear index={1}>
          <View class="border-t border-line">
            <Each of={props.catalog()}>
              {(entry) => {
                const fw = entry();
                const isDone = Boolean(fw.downloadedPath);
                const partial = fw.partialBytes ?? 0;
                const actionLabel = isDone
                  ? "已下载"
                  : partial > 0
                    ? "继续下载"
                    : "开始下载";
                return (
                  <View
                    testID={`download-item-${fw.id}`}
                    style={{
                      borderBottomWidth: 1,
                      borderBottomColor: colors.line,
                      paddingHorizontal: 4,
                      paddingVertical: 16,
                    }}
                    class="gap-3"
                  >
                    <View class="flex-row items-center justify-between gap-4">
                      <View class="gap-1 flex-1">
                        <View class="flex-row items-center gap-2">
                          <Text class="text-base font-semibold text-foreground">{fw.title}</Text>
                          <GBadge label={`Build ${fw.build}`} tone="neutral" />
                          <If when={fw.recommended}>
                            <GBadge label="推荐" tone="info" />
                          </If>
                          <If when={isDone}>
                            <GBadge label="已下载" tone="up" />
                          </If>
                          <If when={!isDone && partial > 0}>
                            <GBadge label={`断点 ${formatBytes(partial)}`} tone="warn" />
                          </If>
                        </View>
                        <Text class="text-xs text-muted-foreground">
                          {fw.device} · {fw.sizeLabel} · {fw.description}
                        </Text>
                      </View>

                      <View class="flex-row items-center gap-1.5">
                        <GButton
                          testID={`btn-copy-download-url-${fw.id}`}
                          label="复制链接"
                          variant="ghost"
                          size="sm"
                          onPress={() => props.onCopyDownloadUrl(fw)}
                        />
                        <If when={!isDownloading() && (isDone || partial > 0)}>
                          <GButton
                            testID={`btn-delete-download-${fw.id}`}
                            label={isDone ? "删除本地镜像" : "删除断点"}
                            variant="ghost"
                            size="sm"
                            onPress={() => props.onDeleteLocalDownload(fw)}
                          />
                        </If>
                        <If when={!isDownloading() && isDone}>
                          <GButton
                            testID={`btn-redownload-${fw.id}`}
                            label="重新下载"
                            variant="secondary"
                            size="sm"
                            onPress={() => props.onRedownload(fw)}
                          />
                        </If>
                        <If when={!isDownloading() && !isDone}>
                          <GButton
                            testID={`btn-start-download-${fw.id}`}
                            label={actionLabel}
                            variant="primary"
                            size="sm"
                            onPress={() => props.onStartDownload(fw)}
                          />
                        </If>
                        <If when={isDownloading()}>
                          <GButton
                            testID="btn-cancel-download"
                            label="取消下载"
                            variant="secondary"
                            size="sm"
                            onPress={props.onCancelDownload}
                          />
                        </If>
                      </View>
                    </View>

                    {/* Download save location */}
                    <If when={Boolean(fw.targetPath || fw.downloadDir)}>
                      <View class="flex-row items-center justify-between gap-2 px-3 py-2 rounded-lg bg-inset">
                        <View class="flex-1 gap-0.5">
                          <Text class="text-[11px] text-muted-foreground">下载位置</Text>
                          <Text
                            testID="download-target-path"
                            class="text-[11px] text-foreground font-mono"
                          >
                            {fw.downloadedPath ?? fw.targetPath ?? fw.downloadDir}
                          </Text>
                        </View>
                        <View class="flex-row items-center gap-1">
                          <GButton
                            testID="btn-change-data-dir-download"
                            label="修改目录"
                            variant="ghost"
                            size="sm"
                            disabled={isDownloading()}
                            onPress={props.onChangeDataDir}
                          />
                          <If when={Boolean(fw.downloadDir)}>
                            <GButton
                              label="打开目录"
                              variant="ghost"
                              size="sm"
                              onPress={() => {
                                if (fw.downloadDir) props.onOpenDownloadDir(fw.downloadDir);
                              }}
                            />
                          </If>
                        </View>
                      </View>
                    </If>
                  </View>
                );
              }}
            </Each>
          </View>
        </GAppear>

        {/* Live download progress: progress bar, size, speed, location, cancel */}
        <If when={showDownloadStatus()}>
          <View
            testID="download-progress-card"
            class="gap-2.5 p-4 rounded-xl bg-inset border border-line"
          >
            <View class="flex-row items-center justify-between gap-2">
              <Text class="text-sm font-medium text-foreground">{props.job().stage}</Text>
              <Text class="text-xs font-mono text-foreground">{props.job().progress}%</Text>
            </View>

            <GProgress
              value={props.job().progress / 100}
              indeterminate={isDownloading() && (props.job().totalBytes ?? 0) === 0}
              height={8}
            />

            <View class="flex-row items-center justify-between gap-3">
              <Text class="text-xs text-muted-foreground font-mono">
                体积：{formatBytes(props.job().downloadedBytes ?? 0)}
                {(props.job().totalBytes ?? 0) > 0
                  ? ` / ${formatBytes(props.job().totalBytes ?? 0)}`
                  : ""}
              </Text>
              <If when={isDownloading()}>
                <Text class="text-xs text-muted-foreground font-mono">
                  速度：{formatSpeed(props.job().speedBytesPerSec ?? 0)}
                </Text>
              </If>
            </View>

            <If when={Boolean(props.job().downloadPath)}>
              <Text class="text-[11px] text-muted-foreground font-mono">
                保存至：{props.job().downloadPath}
              </Text>
            </If>

            <If when={props.job().error !== null}>
              <Text class="text-xs text-destructive">{props.job().error}</Text>
            </If>

            <If when={isDownloading()}>
              <View class="flex-row justify-end pt-1">
                <GButton
                  testID="btn-cancel-download-panel"
                  label="取消下载（保留断点）"
                  variant="secondary"
                  size="sm"
                  onPress={props.onCancelDownload}
                />
              </View>
            </If>
          </View>
        </If>

        {/* Local file picker / drop */}
        <GAppear index={2}>
          <Button
            testID="btn-firmware-others"
            disabled={isDownloading()}
            onPress={props.onPickLocalFirmware}
            style={{
              paddingVertical: 14,
              paddingHorizontal: 6,
              backgroundColor: dragging() ? colors.inset : "transparent",
              borderBottomWidth: 1,
              borderBottomColor: dragging() ? colors.accent : colors.line,
            }}
            hoverStyle={{
              backgroundColor: colors.inset,
            }}
          >
            <View class="flex-row items-center justify-between w-full gap-3">
              <View class="gap-0.5">
                <Text class="text-sm font-medium text-foreground">
                  选择本地已有镜像文件…
                </Text>
                <Text class="text-xs text-muted-foreground">
                  已有 .ipsw / .dmg / .aea 文件可直接选择或拖拽到窗口，跳过下载
                </Text>
              </View>
              <Icon name="chevron" size={16} tint={colors.muted} />
            </View>
          </Button>
        </GAppear>

        <If when={props.selectedLocalIpsw() !== null}>
          <View class="px-3.5 py-2.5 rounded-lg bg-inset gap-0.5">
            <Text class="text-xs font-medium text-foreground">
              已选本地镜像：iOS {props.selectedLocalIpsw()?.productVersion} (
              {props.selectedLocalIpsw()?.buildVersion})
            </Text>
            <Text class="text-[11px] text-muted-foreground font-mono">
              {props.selectedLocalIpsw()?.path}
            </Text>
          </View>
        </If>

        <If when={(props.canProceedToBuild() || props.canSkipToRuntime()) && !isDownloading()}>
          <View class="flex-row items-center justify-end gap-2 pt-2">
            <If when={props.canSkipToRuntime()}>
              <GButton
                testID="btn-download-skip-runtime"
                label="已有 ioscache，跳过直接安装环境"
                variant="ghost"
                size="sm"
                onPress={props.onSkipToRuntime}
              />
            </If>
            <If when={props.canProceedToBuild()}>
              <GButton
                testID="btn-download-next-firmware"
                label="镜像已就绪，下一步：生成 ioscache →"
                variant="primary"
                size="sm"
                onPress={props.onNextToBuildCache}
              />
            </If>
          </View>
        </If>
      </View>
    </Scroll>
  );
}
