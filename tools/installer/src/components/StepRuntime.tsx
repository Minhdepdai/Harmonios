import { type JSX, Scroll, Text, View } from "nsh";
import { Icon } from "../icons";
import type { EnvironmentReport, JobStatus } from "../types";
import { GAppear, GButton, GProgress, colors, tints } from "../ui";

/**
 * Step 5「安装环境」: installs the phone-side environment in dependency order
 *   ① ioscache (generated from the iOS image in step 4)
 *   ② hmruntime (kernel HSP) + harmonios (container HAP) — both depend on ioscache
 *   ③ cache-data.pack + fonts / SFSymbols / UI resources
 */
export interface StepRuntimeProps {
  env: () => EnvironmentReport;
  job: () => JobStatus;
  pendingReinstallClean: () => boolean;
  onRefresh: () => void;
  onInstallEnvironment: () => void;
  onUpgradeRuntime: () => void;
  onUpgradeIoscache: () => void;
  onReinstallCleanEnvironment: () => void;
  onGoSigning: () => void;
  onGoFirmware: () => void;
  onGoInstall: () => void;
  onOpenLogs: () => void;
}

type RowState = "ok" | "warn" | "todo" | "blocked";

function OrderedRow(props: {
  index: string;
  state: RowState;
  title: string;
  detail: string;
  right?: JSX.Element;
}) {
  const dot = () =>
    props.state === "ok"
      ? colors.up
      : props.state === "warn"
        ? colors.warn
        : props.state === "blocked"
          ? colors.danger
          : colors.muted;
  return (
    <View class="flex-row items-center justify-between gap-3 py-3.5 border-b border-line">
      <View class="flex-row items-start gap-3 flex-1">
        <View
          style={{
            width: 22,
            height: 22,
            borderRadius: 11,
            backgroundColor: dot(),
            alignItems: "center",
            justifyContent: "center",
            marginTop: 1,
          }}
        >
          <If
            when={props.state === "ok"}
            else={<Text style={{ fontSize: 11, fontWeight: "700", color: "#FFFFFF" }}>{props.index}</Text>}
          >
            <Icon name="check" size={12} tint="#FFFFFF" />
          </If>
        </View>
        <View class="gap-0.5 flex-1">
          <Text class="text-sm font-semibold text-foreground">{props.title}</Text>
          <Text class="text-xs text-muted-foreground">{props.detail}</Text>
        </View>
      </View>
      <If when={props.right !== undefined}>
        <View>{props.right}</View>
      </If>
    </View>
  );
}

export function StepRuntime(props: StepRuntimeProps) {
  const has = (id: string) => props.env().deviceChecks.find((c) => c.id === id)?.ok ?? false;
  const hostOk = (id: string) => props.env().hostChecks.find((c) => c.id === id)?.ok ?? false;

  const signingOk = () => hostOk("signing-material");
  const mismatch = () => props.env().signatureMismatch;
  const ioscacheOnPhone = () => props.env().ioscacheVersion?.installed || has("dev-ioscache");
  const runtimeOnPhone = () => has("dev-launcher") && has("dev-runtime");
  const resourcesOnPhone = () => has("dev-datapack") && has("dev-resources");
  const localIoscache = () => Boolean(props.env().localIoscacheReady);
  /** ioscache can satisfy the runtime dependency: on phone with same signature, or installable now */
  const ioscacheAvailable = () => (ioscacheOnPhone() && !mismatch()) || localIoscache();

  const allReady = () =>
    ioscacheOnPhone() &&
    runtimeOnPhone() &&
    resourcesOnPhone() &&
    !mismatch() &&
    !props.env().runtimeUpdateAvailable &&
    !props.env().ioscacheUpdateAvailable;

  const isWorking = () =>
    props.job().running && (props.job().kind === "setup" || props.job().kind === "setup-env");

  const setupError = () =>
    !props.job().running &&
    (props.job().kind === "setup" || props.job().kind === "setup-env") &&
    props.job().error
      ? props.job().error
      : null;

  const lowDeviceSpace = () => {
    const free = props.env().deviceFreeBytes;
    if (free == null || free <= 0) return null;
    const minRequired = ioscacheOnPhone() ? 500_000_000 : 3_500_000_000;
    if (free < minRequired) {
      return {
        freeGb: (free / 1_073_741_824).toFixed(2),
        needGb: (minRequired / 1_073_741_824).toFixed(1),
      };
    }
    return null;
  };

  const ioscacheState = (): RowState => {
    if (ioscacheOnPhone() && !mismatch()) return props.env().ioscacheUpdateAvailable ? "warn" : "ok";
    return localIoscache() ? "todo" : "blocked";
  };
  const ioscacheDetail = () => {
    const v = props.env().ioscacheVersion;
    if (ioscacheOnPhone() && mismatch()) {
      return localIoscache()
        ? "手机上的 ioscache 是旧证书签名的，将用本机生成的 ioscache 卸载重装"
        : "手机上的 ioscache 是旧证书签名的，且本机尚未生成 ioscache，请先在第 4 步生成缓存";
    }
    if (ioscacheOnPhone()) {
      return props.env().ioscacheUpdateAvailable
        ? `已安装，可升级 · ${v?.reason || "发现新版本"}`
        : `已安装${v?.reason ? `（${v.reason}）` : ""}`;
    }
    return localIoscache()
      ? "已在第 4 步由 iOS 镜像生成，点击下方按钮将最先安装"
      : "尚未生成：请先下载 iOS 镜像并在第 4 步生成 ioscache";
  };

  const runtimeState = (): RowState => {
    if (runtimeOnPhone() && !mismatch()) return props.env().runtimeUpdateAvailable ? "warn" : "ok";
    if (runtimeOnPhone() && mismatch()) return "warn";
    return ioscacheAvailable() ? "todo" : "blocked";
  };
  const runtimeDetail = () => {
    const v = props.env().runtimeVersion;
    if (runtimeOnPhone() && mismatch()) return "手机上为旧证书签名版本，需随 ioscache 一起卸载重装";
    if (runtimeOnPhone()) {
      return props.env().runtimeUpdateAvailable
        ? `已安装，可升级 · ${v?.reason || "发现新版本"}（原地升级不清除已装 iOS 应用）`
        : `已安装${v?.reason ? `（${v.reason}）` : ""}`;
    }
    return ioscacheAvailable()
      ? "将在 ioscache 之后安装（与 ioscache 同一批次提交到手机）"
      : "依赖 ioscache，需等 ① 就绪后才能安装";
  };

  const resourcesState = (): RowState => (resourcesOnPhone() ? "ok" : "todo");
  const resourcesDetail = () =>
    resourcesOnPhone()
      ? "已推送 cache-data.pack、字体、SFSymbols 与界面资源"
      : "运行时安装完成后自动推送 cache-data.pack、字体、SFSymbols 与界面资源";

  const primaryLabel = () => {
    if (isWorking()) return "正在安装...";
    if (mismatch() || props.pendingReinstallClean()) return "卸载并按顺序重装环境";
    if (ioscacheOnPhone() && runtimeOnPhone()) return "补全 / 升级运行环境";
    return "开始安装：ioscache → 运行时 → 系统资源";
  };

  return (
    <Scroll class="flex-1 bg-background" contentClass="items-center px-6 py-8">
      <View class="w-full max-w-[600px] gap-6">
        <GAppear index={0}>
          <View class="flex-row items-end justify-between gap-3">
            <View class="gap-1 flex-1">
              <Text class="text-2xl font-bold text-foreground">安装运行环境</Text>
              <Text class="text-sm text-muted-foreground">
                按依赖顺序安装到手机：先 ioscache，再内核 HSP 与容器 HAP，最后推送系统资源
              </Text>
            </View>
            <GButton
              testID="btn-recheck-runtime"
              label="重新检查"
              icon="refresh"
              variant="ghost"
              size="sm"
              onPress={props.onRefresh}
            />
          </View>
        </GAppear>

        <If when={mismatch()}>
          <View
            class="gap-2 p-3 rounded-lg"
            style={{ backgroundColor: tints.warn, borderWidth: 1, borderColor: colors.warn }}
          >
            <Text class="text-xs font-semibold text-foreground">签名与手机上已有环境不一致</Text>
            <Text class="text-[11px] text-muted-foreground">
              可回到「签名配置」切换为与手机匹配的旧证书（保留已装 iOS 应用）；或卸载后用当前证书按顺序重装（会清除已装 iOS 应用）。
            </Text>
            <View class="flex-row justify-end gap-2">
              <GButton
                testID="btn-runtime-go-signing"
                label="切换已有证书"
                variant="secondary"
                size="sm"
                onPress={props.onGoSigning}
              />
            </View>
          </View>
        </If>

        <GAppear index={1}>
          <View class="border-t border-line">
            <OrderedRow
              index="1"
              state={ioscacheState()}
              title="① ioscache · iOS 系统框架缓存（由第 4 步的 iOS 镜像生成）"
              detail={ioscacheDetail()}
              right={
                <If
                  when={!ioscacheOnPhone() && !localIoscache()}
                  else={
                    <If when={ioscacheOnPhone() && !mismatch() && props.env().ioscacheUpdateAvailable}>
                      <GButton
                        testID="btn-upgrade-ioscache"
                        label="升级 ioscache"
                        variant="secondary"
                        size="sm"
                        disabled={props.job().running || !signingOk()}
                        onPress={props.onUpgradeIoscache}
                      />
                    </If>
                  }
                >
                  <GButton
                    testID="btn-runtime-go-firmware"
                    label="去准备 ioscache"
                    variant="secondary"
                    size="sm"
                    onPress={props.onGoFirmware}
                  />
                </If>
              }
            />
            <OrderedRow
              index="2"
              state={runtimeState()}
              title="② 基础运行时 · 内核 HSP + 容器 HAP（依赖 ioscache）"
              detail={runtimeDetail()}
              right={
                <If when={runtimeOnPhone() && !mismatch() && props.env().runtimeUpdateAvailable}>
                  <GButton
                    testID="btn-upgrade-runtime"
                    label="升级运行时"
                    icon="spark"
                    variant="secondary"
                    size="sm"
                    disabled={props.job().running || !signingOk() || !ioscacheAvailable()}
                    onPress={props.onUpgradeRuntime}
                  />
                </If>
              }
            />
            <OrderedRow
              index="3"
              state={resourcesState()}
              title="③ 系统资源 · 数据包、字体与界面资源"
              detail={resourcesDetail()}
            />
          </View>
        </GAppear>

        <If when={lowDeviceSpace() !== null}>
          <View
            testID="runtime-low-space-warning"
            class="gap-1.5 p-3 rounded-lg"
            style={{ backgroundColor: tints.warn, borderWidth: 1, borderColor: colors.warn }}
          >
            <Text class="text-xs font-semibold text-foreground">
              设备存储空间不足（当前剩余 {lowDeviceSpace()?.freeGb} GB，至少需要{" "}
              {lowDeviceSpace()?.needGb} GB）
            </Text>
            <Text class="text-[11px] text-muted-foreground">
              请先清理手机存储空间；如使用模拟器，请在 DevEco Device Manager 中调大磁盘容量后再点击安装。
            </Text>
          </View>
        </If>

        <If when={setupError() !== null}>
          <View
            testID="runtime-setup-error"
            class="gap-2 p-3.5 rounded-lg"
            style={{ backgroundColor: tints.danger, borderWidth: 1, borderColor: colors.danger }}
          >
            <View class="flex-row items-start justify-between gap-3">
              <View class="gap-1 flex-1">
                <Text class="text-xs font-semibold text-destructive">安装环境失败</Text>
                <Text class="text-xs text-foreground">{setupError()}</Text>
              </View>
              <GButton
                testID="btn-runtime-open-logs"
                label="查看日志"
                variant="ghost"
                size="sm"
                onPress={props.onOpenLogs}
              />
            </View>
          </View>
        </If>

        <If when={isWorking()}>
          <View class="gap-2 py-2">
            <View class="flex-row items-center justify-between">
              <Text class="text-xs font-medium text-foreground">{props.job().stage}</Text>
              <Text class="text-xs text-muted-foreground font-mono">{props.job().progress}%</Text>
            </View>
            <GProgress value={props.job().progress / 100} height={8} />
          </View>
        </If>

        <GAppear index={2}>
          <If
            when={allReady()}
            else={
              <View class="flex-row items-center justify-between gap-3 pt-2">
                <Text class="text-xs text-muted-foreground flex-1">
                  {!signingOk()
                    ? "请先回到「签名配置」完成调试签名"
                    : !ioscacheAvailable() && !mismatch()
                      ? "缺少 ioscache：请先在第 4 步生成 ioscache"
                      : mismatch() && !localIoscache()
                        ? "重装需要本机 ioscache：请先在第 4 步生成缓存，或切换回匹配的旧证书"
                        : "签名与 ioscache 已就绪，可按顺序安装"}
                </Text>
                <If
                  when={signingOk() && (mismatch() || props.pendingReinstallClean() ? localIoscache() : ioscacheAvailable())}
                  else={
                    <If
                      when={signingOk()}
                      else={
                        <GButton
                          testID="btn-runtime-back-signing"
                          label="返回签名配置"
                          variant="primary"
                          onPress={props.onGoSigning}
                        />
                      }
                    >
                      <GButton
                        testID="btn-runtime-back-firmware"
                        label="返回第 4 步：生成 ioscache"
                        variant="primary"
                        onPress={props.onGoFirmware}
                      />
                    </If>
                  }
                >
                    <View class="flex-row items-center gap-2">
                      <If
                        when={
                          ioscacheOnPhone() &&
                          runtimeOnPhone() &&
                          resourcesOnPhone() &&
                          !mismatch() &&
                          !props.pendingReinstallClean()
                        }
                      >
                        <GButton
                          testID="btn-runtime-skip-upgrade"
                          label="暂不升级，去安装应用"
                          variant="ghost"
                          size="sm"
                          disabled={props.job().running}
                          onPress={props.onGoInstall}
                        />
                      </If>
                      <GButton
                        testID="btn-install-runtime-env"
                        label={primaryLabel()}
                        icon="play"
                        variant="primary"
                        disabled={props.job().running}
                        onPress={
                          mismatch() || props.pendingReinstallClean()
                            ? props.onReinstallCleanEnvironment
                            : props.onInstallEnvironment
                        }
                      />
                    </View>
                </If>
              </View>
            }
          >
            <View class="flex-row items-center justify-between gap-3 pt-2">
              <Text class="text-xs text-muted-foreground flex-1">
                ioscache、运行时与系统资源均已就绪
              </Text>
              <GButton
                testID="btn-runtime-go-install"
                label="下一步：安装应用"
                icon="chevron"
                variant="primary"
                onPress={props.onGoInstall}
              />
            </View>
          </If>
        </GAppear>
      </View>
    </Scroll>
  );
}
