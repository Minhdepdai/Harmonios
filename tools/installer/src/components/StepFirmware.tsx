import { Scroll, Text, View, signal } from "nsh";
import { Button, Progress } from "nsh/base";
import { Icon } from "../icons";
import type { FirmwareCatalogItem, IpswSummary, JobStatus } from "../types";
import { GAppear, GBadge, GButton, colors } from "../ui";

export interface StepFirmwareProps {
  catalog: () => FirmwareCatalogItem[];
  selectedLocalIpsw: () => IpswSummary | null;
  job: () => JobStatus;
  onSelectCatalogItem: (item: FirmwareCatalogItem) => void;
  onPickLocalFirmware: () => void;
  onDropLocalFirmware: (path: string) => void;
  onSkipToInstall: () => void;
  canSkip: () => boolean;
}

export function StepFirmware(props: StepFirmwareProps) {
  const dragging = signal(false);
  const showLogs = signal(false);

  const isWorking = () =>
    props.job().running &&
    (props.job().kind === "install-firmware" ||
      props.job().kind === "download-ipsw" ||
      props.job().kind === "extract-firmware");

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
              在本机处理镜像，不会改动手机。完成后进入「安装环境」，按顺序先装 ioscache、再装运行时。
            </Text>
            <View class="gap-0.5 pt-1">
              <Text class="text-xs text-muted-foreground">
                ① 下载 / 读取镜像，提取 dyld_shared_cache
              </Text>
              <Text class="text-xs text-muted-foreground">
                ② 在本机生成 ioscache（iOS 系统框架缓存，约 2.5 GB）
              </Text>
              <Text class="text-xs text-muted-foreground">
                ③ 生成系统数据包 cache-data.pack 并准备字体与界面资源
              </Text>
            </View>
          </View>
        </GAppear>

        <GAppear index={1}>
          <View class="border-t border-line">
            <Each of={props.catalog()}>
              {(entry) => {
                const fw = entry();
                const actionLabel = fw.ioscacheReady
                  ? "重新生成 ioscache"
                  : fw.localCacheReady || fw.downloadedPath
                    ? "生成 ioscache"
                    : "下载并生成 ioscache";
                return (
                  <View
                    testID={`firmware-item-${fw.id}`}
                    style={{
                      borderBottomWidth: 1,
                      borderBottomColor: colors.line,
                      paddingHorizontal: 4,
                      paddingVertical: 16,
                    }}
                    class="flex-row items-center justify-between gap-4"
                  >
                    <View class="gap-1 flex-1">
                      <View class="flex-row items-center gap-2">
                        <Text class="text-base font-semibold text-foreground">{fw.title}</Text>
                        <GBadge label={`Build ${fw.build}`} tone="neutral" />
                        <If when={fw.recommended}>
                          <GBadge label="推荐" tone="info" />
                        </If>
                        <If when={fw.ioscacheReady}>
                          <GBadge label="ioscache 已生成" tone="up" />
                        </If>
                      </View>
                      <Text class="text-xs text-muted-foreground">
                        {fw.device} · {fw.sizeLabel} · {fw.description}
                      </Text>
                    </View>

                    <GButton
                      testID={`btn-download-${fw.id}`}
                      label={isWorking() ? "处理中..." : actionLabel}
                      variant="primary"
                      size="sm"
                      disabled={isWorking()}
                      onPress={() => props.onSelectCatalogItem(fw)}
                    />
                  </View>
                );
              }}
            </Each>
          </View>
        </GAppear>

        {/* Others button -> opens native OS file browser */}
        <GAppear index={2}>
          <Button
            testID="btn-firmware-others"
            disabled={isWorking()}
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
                  Others（选择本地镜像文件…）
                </Text>
                <Text class="text-xs text-muted-foreground">
                  打开文件浏览器选择自己的 .ipsw 或 .dmg 镜像，或直接拖拽到窗口中
                </Text>
              </View>
              <Icon name="chevron" size={16} tint={colors.muted} />
            </View>
          </Button>
        </GAppear>

        <If when={props.selectedLocalIpsw() !== null}>
          <View class="px-3.5 py-2.5 rounded-lg bg-inset gap-0.5">
            <Text class="text-xs font-medium text-foreground">
              已选镜像：iOS {props.selectedLocalIpsw()?.productVersion} (
              {props.selectedLocalIpsw()?.buildVersion})
            </Text>
            <Text class="text-[11px] text-muted-foreground font-mono">
              {props.selectedLocalIpsw()?.path}
            </Text>
          </View>
        </If>

        {/* Progress feedback during download / convert / install / verify */}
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
              onPress={props.onSkipToInstall}
            />
          </View>
        </If>
      </View>
    </Scroll>
  );
}
