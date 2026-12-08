import { Image, Scroll, Text, View, signal } from "nsh";
import { Button } from "nsh/base";
import { Icon } from "../icons";
import type { InspectedAppPackage, InstalledGuestApp, JobStatus } from "../types";
import { GAppear, GBadge, GButton, GIconButton, GProgress, colors, tints } from "../ui";

export interface StepInstallMainProps {
  queued: () => InspectedAppPackage[];
  installed: () => InstalledGuestApp[];
  job: () => JobStatus;
  envReady: () => boolean;
  onGoRuntime: () => void;
  onOpenLogs: () => void;
  onPickAppFiles: () => void;
  onAddPaths: (paths: string[]) => void;
  onRemoveQueued: (sourcePath: string) => void;
  onInstallQueued: (pkg: InspectedAppPackage) => void;
  onLaunchInstalled: (app: InstalledGuestApp) => void;
  onUninstallInstalled: (app: InstalledGuestApp) => void;
}

export function StepInstallMain(props: StepInstallMainProps) {
  const dragging = signal(false);

  return (
    <Scroll class="flex-1 bg-background" contentClass="items-center px-6 py-8">
      <View class="w-full max-w-[600px] gap-7">
        <If when={!props.envReady()}>
          <View
            testID="install-env-warning"
            class="flex-row items-center justify-between gap-3 px-4 py-3 rounded-xl"
            style={{ backgroundColor: tints.warn, borderWidth: 1, borderColor: colors.warn }}
          >
            <View class="gap-0.5 flex-1">
              <Text class="text-xs font-semibold text-foreground">
                手机尚未完成 Harmonios 运行环境安装
              </Text>
              <Text class="text-[11px] text-muted-foreground">
                安装 iOS 应用前，请先完成签名配置并在「安装环境」中安装 ioscache 与基础运行时。
              </Text>
            </View>
            <GButton
              testID="btn-install-go-runtime"
              label="前往安装环境"
              variant="secondary"
              size="sm"
              onPress={props.onGoRuntime}
            />
          </View>
        </If>

        {/* Main centerpiece: Clean large dashed drop & click zone */}
        <GAppear index={0}>
          <Button
            testID="ipa-dropzone"
            onPress={props.onPickAppFiles}
            onFileDragEnter={() => dragging.set(true)}
            onFileDragLeave={() => dragging.set(false)}
            onFileDrop={(e) => {
              dragging.set(false);
              if (e.uris && e.uris.length > 0) {
                props.onAddPaths(e.uris);
              }
            }}
            style={{
              width: "100%",
              minHeight: 260,
              borderRadius: 20,
              borderCurve: "continuous",
              borderWidth: 2,
              borderStyle: "dashed",
              borderColor: dragging() ? colors.accent : colors.border,
              backgroundColor: dragging() ? colors.inset : colors.surface,
              alignItems: "center",
              justifyContent: "center",
              paddingHorizontal: 28,
              paddingVertical: 36,
            }}
            hoverStyle={{
              borderColor: colors.accent,
              backgroundColor: colors.inset,
            }}
          >
            <View class="items-center gap-3.5">
              <View
                style={{
                  width: 58,
                  height: 58,
                  borderRadius: 16,
                  borderCurve: "continuous",
                  backgroundColor: colors.raised,
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Icon name="upload" size={26} tint={colors.accent} />
              </View>
              <Text class="text-lg font-semibold text-foreground text-center">
                {dragging()
                  ? "松开即可解析并准备安装"
                  : "点击选择文件，或拖拽 IPA / TIPA / APP 到此处安装"}
              </Text>
              <Text class="text-xs text-muted-foreground text-center">
                支持未加密 ARM64 的 .ipa、.tipa 或 .app 应用包 · 自动转换、签名并安装至手机
              </Text>
            </View>
          </Button>
        </GAppear>

        {/* Active install progress */}
        <If when={props.job().running && props.job().kind === "install-app"}>
          <View class="gap-2">
            <View class="flex-row items-center justify-between">
              <Text class="text-xs font-medium text-foreground">{props.job().stage}</Text>
              <Text class="text-xs text-muted-foreground font-mono">{props.job().progress}%</Text>
            </View>
            <GProgress value={props.job().progress / 100} height={8} />
          </View>
        </If>

        <If when={!props.job().running && props.job().kind === "install-app" && props.job().error !== null}>
          <View
            testID="install-app-error"
            class="flex-row items-start justify-between gap-3 p-3.5 rounded-lg"
            style={{ backgroundColor: tints.danger, borderWidth: 1, borderColor: colors.danger }}
          >
            <View class="gap-1 flex-1">
              <Text class="text-xs font-semibold text-destructive">安装应用失败</Text>
              <Text class="text-xs text-foreground">{props.job().error}</Text>
            </View>
            <GButton
              label="查看日志"
              variant="ghost"
              size="sm"
              onPress={props.onOpenLogs}
            />
          </View>
        </If>

        {/* Pending / inspected packages queue */}
        <If when={props.queued().length > 0}>
          <GAppear index={1}>
            <View class="gap-2">
              <Text class="text-xs font-semibold text-muted-foreground">待安装应用</Text>
              <Each of={props.queued()}>
                {(item) => {
                  const pkg = item();
                  return (
                    <View
                      style={{
                        borderBottomWidth: 1,
                        borderBottomColor: colors.line,
                        paddingHorizontal: 4,
                        paddingVertical: 12,
                      }}
                      class="gap-2"
                    >
                      <View class="flex-row items-center justify-between gap-3">
                        <View class="flex-row items-center gap-3 flex-1">
                          <If
                            when={Boolean(pkg.iconDataUri)}
                            else={
                              <View
                                style={{
                                  width: 40,
                                  height: 40,
                                  borderRadius: 10,
                                  backgroundColor: colors.inset,
                                  alignItems: "center",
                                  justifyContent: "center",
                                }}
                              >
                                <Icon name="apps" size={18} tint={colors.accent} />
                              </View>
                            }
                          >
                            <Image
                              src={pkg.iconDataUri || ""}
                              style={{ width: 40, height: 40, borderRadius: 10 }}
                            />
                          </If>
                          <View class="gap-0.5 flex-1">
                            <View class="flex-row items-center gap-2">
                              <Text class="text-sm font-semibold text-foreground">{pkg.name}</Text>
                              <GBadge
                                label={pkg.encrypted ? "已加密" : pkg.installable ? "可安装" : "不可安装"}
                                tone={pkg.installable ? "up" : "down"}
                              />
                            </View>
                            <Text class="text-xs text-muted-foreground font-mono">
                              {pkg.bundleId} · v{pkg.version} · {pkg.sizeLabel}
                            </Text>
                          </View>
                        </View>

                        <View class="flex-row items-center gap-1.5">
                          <GButton
                            label={props.job().running ? "安装中..." : "安装"}
                            variant="primary"
                            size="sm"
                            disabled={!pkg.installable || props.job().running}
                            onPress={() => props.onInstallQueued(pkg)}
                          />
                          <GIconButton
                            icon="close"
                            label="移除"
                            onPress={() => props.onRemoveQueued(pkg.sourcePath)}
                          />
                        </View>
                      </View>

                      <If when={pkg.blockers.length > 0}>
                        <Text class="text-xs text-destructive">{pkg.blockers[0]}</Text>
                      </If>
                    </View>
                  );
                }}
              </Each>
            </View>
          </GAppear>
        </If>

        {/* Quiet installed apps list */}
        <If when={props.installed().length > 0}>
          <GAppear index={2}>
            <View class="gap-1 pt-2 border-t border-line">
              <Text class="text-xs font-semibold text-muted-foreground pb-1">
                手机上已安装的 iOS 应用（{props.installed().length}）
              </Text>
              <Each of={props.installed()}>
                {(item) => {
                  const app = item();
                  return (
                    <View class="flex-row items-center justify-between gap-3 py-2.5 border-b border-line">
                      <View class="gap-0.5 flex-1">
                        <Text class="text-sm font-medium text-foreground">{app.name}</Text>
                        <Text class="text-[11px] text-muted-foreground font-mono">
                          {app.bundleId}
                        </Text>
                      </View>
                      <View class="flex-row items-center gap-1.5">
                        <GButton
                          label="打开"
                          icon="play"
                          variant="secondary"
                          size="sm"
                          onPress={() => props.onLaunchInstalled(app)}
                        />
                        <GIconButton
                          icon="trash"
                          label="卸载"
                          onPress={() => props.onUninstallInstalled(app)}
                        />
                      </View>
                    </View>
                  );
                }}
              </Each>
            </View>
          </GAppear>
        </If>
      </View>
    </Scroll>
  );
}
