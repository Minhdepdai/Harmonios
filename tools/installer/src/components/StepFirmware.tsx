import { Scroll, Text, View, signal } from "nsh";
import { Progress } from "nsh/base";
import type { FirmwareCatalogItem, IpswSummary, JobStatus } from "../types";
import { GAppear, GBadge, GButton, colors } from "../ui";

export interface StepFirmwareProps {
  catalog: () => FirmwareCatalogItem[];
  selectedLocalIpsw: () => IpswSummary | null;
  job: () => JobStatus;
  onGenerateFromCatalog: (item: FirmwareCatalogItem) => void;
  onGenerateFromLocal: (path: string) => void;
  onBackToDownload: () => void;
  onSkipToRuntime: () => void;
  canSkip: () => boolean;
}

export function StepFirmware(props: StepFirmwareProps) {
  const showLogs = signal(false);

  const isWorking = () =>
    props.job().running &&
    (props.job().kind === "install-firmware" || props.job().kind === "extract-firmware");

  const hasReadyImage = (fw: FirmwareCatalogItem) =>
    Boolean(fw.downloadedPath || fw.localCacheReady);

  return (
    <Scroll class="flex-1 bg-background" contentClass="items-center px-6 py-8">
      <View class="w-full max-w-[600px] gap-6">
        <GAppear index={0}>
          <View class="flex-row items-start justify-between gap-3">
            <View class="gap-1 flex-1">
              <Text class="text-2xl font-bold text-foreground">生成 ioscache 系统缓存</Text>
              <Text class="text-sm text-muted-foreground">
                在本机解密并提取镜像中的 dyld_shared_cache，不会改动手机。完成后进入「安装环境」按顺序安装。
              </Text>
              <View class="gap-0.5 pt-1">
                <Text class="text-xs text-muted-foreground">
                  ① 解密并读取已下载 / 选定的 iOS 镜像，提取 dyld_shared_cache
                </Text>
                <Text class="text-xs text-muted-foreground">
                  ② 在本机生成 ioscache（iOS 系统框架缓存，约 2.5 GB）
                </Text>
                <Text class="text-xs text-muted-foreground">
                  ③ 生成系统数据包 cache-data.pack 并准备字体与界面资源
                </Text>
              </View>
            </View>
            <GButton
              testID="btn-back-to-download"
              label="← 返回下载"
              variant="ghost"
              size="sm"
              disabled={isWorking()}
              onPress={props.onBackToDownload}
            />
          </View>
        </GAppear>

        {/* Selected local image from Step 3 */}
        <If when={props.selectedLocalIpsw() !== null}>
          <GAppear index={1}>
            <View class="p-4 rounded-xl bg-inset border border-line gap-3">
              <View class="flex-row items-center justify-between gap-3">
                <View class="gap-1 flex-1">
                  <View class="flex-row items-center gap-2">
                    <Text class="text-sm font-semibold text-foreground">
                      本地镜像：iOS {props.selectedLocalIpsw()?.productVersion} (
                      {props.selectedLocalIpsw()?.buildVersion})
                    </Text>
                    <GBadge label="已就绪" tone="up" />
                  </View>
                  <Text class="text-[11px] text-muted-foreground font-mono">
                    {props.selectedLocalIpsw()?.path}
                  </Text>
                </View>
                <GButton
                  testID="btn-build-local-ioscache"
                  label={isWorking() ? "生成中..." : "生成 ioscache"}
                  variant="primary"
                  size="sm"
                  disabled={isWorking()}
                  onPress={() => {
                    const p = props.selectedLocalIpsw()?.path;
                    if (p) props.onGenerateFromLocal(p);
                  }}
                />
              </View>
            </View>
          </GAppear>
        </If>

        {/* Catalog firmware ready for cache generation */}
        <GAppear index={1}>
          <View class="border-t border-line">
            <Each of={props.catalog()}>
              {(entry) => {
                const fw = entry();
                const ready = hasReadyImage(fw);
                const actionLabel = fw.ioscacheReady
                  ? "重新生成 ioscache"
                  : ready
                    ? "生成 ioscache"
                    : "去第 3 步下载";
                return (
                  <View
                    testID={`firmware-item-${fw.id}`}
                    style={{
                      borderBottomWidth: 1,
                      borderBottomColor: colors.line,
                      paddingHorizontal: 4,
                      paddingVertical: 16,
                    }}
                    class="gap-2"
                  >
                    <View class="flex-row items-center justify-between gap-4">
                      <View class="gap-1 flex-1">
                        <View class="flex-row items-center gap-2">
                          <Text class="text-base font-semibold text-foreground">{fw.title}</Text>
                          <GBadge label={`Build ${fw.build}`} tone="neutral" />
                          <If when={fw.ioscacheReady}>
                            <GBadge label="ioscache 已生成" tone="up" />
                          </If>
                          <If when={!fw.ioscacheReady && ready}>
                            <GBadge label="镜像已就绪" tone="info" />
                          </If>
                          <If when={!fw.ioscacheReady && !ready}>
                            <GBadge label="未下载镜像" tone="warn" />
                          </If>
                        </View>
                        <Text class="text-xs text-muted-foreground">
                          {fw.downloadedPath
                            ? `镜像路径：${fw.downloadedPath}`
                            : fw.localCacheReady
                              ? "已检测到本机提取缓存，可直接生成 ioscache"
                              : "尚未下载此镜像，请先在第 3 步「下载镜像」完成下载或选择本地文件"}
                        </Text>
                      </View>

                      <GButton
                        testID={`btn-build-ioscache-${fw.id}`}
                        label={isWorking() ? "生成中..." : actionLabel}
                        variant={ready ? "primary" : "secondary"}
                        size="sm"
                        disabled={isWorking()}
                        onPress={() => {
                          if (ready) {
                            props.onGenerateFromCatalog(fw);
                          } else {
                            props.onBackToDownload();
                          }
                        }}
                      />
                    </View>
                  </View>
                );
              }}
            </Each>
          </View>
        </GAppear>

        {/* Progress feedback during decrypt / extract / ioscache generation */}
        <If when={isWorking() || (props.job().kind === "install-firmware" && props.job().error !== null)}>
          <View class="gap-2.5 pt-2 border-t border-line">
            <View class="flex-row items-center justify-between">
              <Text class="text-sm font-medium text-foreground">{props.job().stage}</Text>
              <Text class="text-xs text-muted-foreground font-mono">{props.job().progress}%</Text>
            </View>
            <Progress value={props.job().progress / 100} />
            <If when={props.job().error !== null}>
              <Text class="text-xs text-destructive">{props.job().error}</Text>
            </If>
            <View class="flex-row justify-end">
              <GButton
                label={showLogs() ? "隐藏详细日志" : "查看详细日志"}
                variant="ghost"
                size="sm"
                onPress={() => showLogs.set(!showLogs())}
              />
            </View>
            <If when={showLogs()}>
              <View class="rounded-lg bg-inset p-3 gap-1">
                <Each of={props.job().logs.slice(-8)}>
                  {(line) => (
                    <Text class="text-[11px] text-muted-foreground font-mono">
                      [{line().ts}] {line().message}
                    </Text>
                  )}
                </Each>
              </View>
            </If>
          </View>
        </If>

        <If when={props.canSkip() && !isWorking()}>
          <View class="items-end pt-2">
            <GButton
              testID="btn-firmware-next-runtime"
              label="ioscache 已生成，下一步：安装环境 →"
              variant="primary"
              size="sm"
              onPress={props.onSkipToRuntime}
            />
          </View>
        </If>
      </View>
    </Scroll>
  );
}
