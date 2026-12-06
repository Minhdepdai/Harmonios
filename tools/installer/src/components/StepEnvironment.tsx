import { type JSX, Scroll, Text, View, signal } from "nsh";
import { Button, Progress } from "nsh/base";
import { Icon } from "../icons";
import type {
  EnvironmentReport,
  JobStatus,
  ProfileInspection,
  SavedSigningConfig,
} from "../types";
import { GAppear, GBadge, GButton, GInput, colors } from "../ui";

const AGC_CERT_URL = "https://developer.huawei.com/consumer/cn/service/josp/agc/index.html";

export interface StepEnvironmentProps {
  env: () => EnvironmentReport;
  signing: () => SavedSigningConfig;
  profile: () => ProfileInspection | null;
  job: () => JobStatus;
  generatedCsrPath: () => string;
  onRefresh: () => void;
  onCopyUdid: (udid: string) => void;
  onOpenExternal: (target: string) => void;
  onGenerateKeyAndCsr: () => void;
  onPickSigningFiles: () => void;
  onImportSigningPaths: (paths: string[]) => void;
  onSaveSigningPassword: (password: string, keyAlias: string, keyPwd: string) => void;
  onInstallBaseRuntime: () => void;
  onGoFirmware: () => void;
  onGoInstall: () => void;
}

function StatusRow(props: {
  ok: boolean;
  warn?: boolean;
  title: string;
  detail: string;
  right?: JSX.Element;
}) {
  const dotColor = () => (props.ok ? colors.up : props.warn ? colors.warn : colors.danger);
  return (
    <View class="flex-row items-center justify-between gap-3 py-3.5 border-b border-line">
      <View class="flex-row items-start gap-3 flex-1">
        <View
          style={{
            width: 22,
            height: 22,
            borderRadius: 11,
            backgroundColor: dotColor(),
            alignItems: "center",
            justifyContent: "center",
            marginTop: 1,
          }}
        >
          <Icon name={props.ok ? "check" : "minus"} size={12} tint="#FFFFFF" />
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

export function StepEnvironment(props: StepEnvironmentProps) {
  const showSigningEditor = signal(false);
  const showAdvanced = signal(false);
  const draggingSign = signal(false);
  const pwdInput = signal("");
  const aliasInput = signal("");
  const keyPwdInput = signal("");

  const hasHostCheck = (id: string) =>
    props.env().hostChecks.find((c) => c.id === id)?.ok ?? false;
  const hasDevCheck = (id: string) =>
    props.env().deviceChecks.find((c) => c.id === id)?.ok ?? false;

  const signingOk = () => hasHostCheck("signing-material");
  const javaOk = () => hasHostCheck("signer");
  const templatesOk = () => hasHostCheck("templates");
  const baseRuntimeOk = () => hasDevCheck("dev-launcher") && hasDevCheck("dev-runtime");
  const firmwareReadyOnPhone = () =>
    hasDevCheck("dev-ioscache") && hasDevCheck("dev-datapack") && hasDevCheck("dev-resources");

  const needsPasswordOnly = () => {
    const s = props.signing();
    return (
      Boolean(s.keystoreFile) &&
      (s.passwordIsDevecoEncrypted || !s.keystorePwd)
    );
  };

  const signingSummary = () => {
    const s = props.signing();
    const p = props.profile();
    const hostCheck = props.env().hostChecks.find((c) => c.id === "signing-material");
    if (signingOk()) {
      return `已就绪 · ${s.bundleName || p?.bundleName || "已配置"}（当前设备已授权）`;
    }
    if (hostCheck?.detail) {
      return hostCheck.detail;
    }
    if (p && p.deviceAuthorized === false) {
      return "当前手机 UDID 尚未加入调试 Profile (.p7b)，请先在下方更新";
    }
    if (needsPasswordOnly()) {
      return "已导入 .p12 密钥库，请输入密码即可完成签名配置";
    }
    if (s.keystoreFile && (!s.appCertFile || !s.profileFile)) {
      return "密钥库已就绪，请拖入或选择从华为 AGC 下载的 .cer 和 .p7b";
    }
    return "鸿蒙真机安装需要个人免费调试签名（3 步引导，自动生成密钥）";
  };

  const baseRuntimeDetail = () => {
    if (baseRuntimeOk()) {
      return `已安装 Harmonios 容器与 Rust 运行时（v${props.env().versionCode ?? ""}）`;
    }
    if (!templatesOk()) {
      return "未检测到内置 HAP/HSP 运行时模板";
    }
    return "尚未安装到手机，点击下方按钮将自动签名并安装内置 HAP/HSP 运行时";
  };

  const showSigningGuide = () => !signingOk() || showSigningEditor();

  return (
    <Scroll class="flex-1 bg-background" contentClass="items-center px-6 py-8">
      <View class="w-full max-w-[600px] gap-6">
        <GAppear index={0}>
          <View class="flex-row items-end justify-between gap-3">
            <View class="gap-1">
              <Text class="text-2xl font-bold text-foreground">检查运行环境</Text>
              <Text class="text-sm text-muted-foreground">
                确认签名证书与基础运行时就绪后，即可配置 iOS 系统镜像
              </Text>
            </View>
            <GButton
              testID="btn-recheck-env"
              label="重新检查"
              icon="refresh"
              variant="ghost"
              size="sm"
              onPress={props.onRefresh}
            />
          </View>
        </GAppear>

        <GAppear index={1}>
          <View class="border-t border-line">
            <StatusRow
              ok={Boolean(props.env().target)}
              title={`已连接：${props.env().deviceModel || props.env().target}`}
              detail={
                props.env().deviceUdid
                  ? `${props.env().deviceOs} · UDID: ${props.env().deviceUdid.slice(0, 14)}...`
                  : props.env().deviceOs || props.env().target
              }
              right={
                <If when={Boolean(props.env().deviceUdid)}>
                  <GButton
                    testID="btn-copy-udid"
                    label="复制 UDID"
                    variant="ghost"
                    size="sm"
                    onPress={() => props.onCopyUdid(props.env().deviceUdid)}
                  />
                </If>
              }
            />

            <StatusRow
              ok={javaOk() && templatesOk()}
              title="本地工具与内置运行时包"
              detail={
                javaOk() && templatesOk()
                  ? "内置 hdc、hap-sign-tool 与 HAP/HSP 运行时模板均已就绪"
                  : !javaOk()
                    ? "需要本机安装 Java (JDK/JRE 17+) 以运行签名工具"
                    : "缺少内置 HAP/HSP 运行时模板"
              }
            />

            <StatusRow
              ok={signingOk()}
              warn={!signingOk() && Boolean(props.signing().keystoreFile)}
              title="鸿蒙调试签名"
              detail={signingSummary()}
              right={
                <GButton
                  testID="btn-toggle-signing-guide"
                  label={showSigningGuide() ? "收起" : "配置"}
                  variant="ghost"
                  size="sm"
                  onPress={() => showSigningEditor.set(!showSigningEditor())}
                />
              }
            />

            <If when={showSigningGuide()}>
              <View class="py-4 px-4 my-2 rounded-xl bg-inset gap-4">
                <View class="gap-1">
                  <Text class="text-sm font-semibold text-foreground">
                    3 步完成鸿蒙免费调试签名（无需 DevEco Studio）
                  </Text>
                  <Text class="text-xs text-muted-foreground">
                    参考社区一键签名流程：先自动生成密钥与 CSR，去华为 AGC 换取 .cer/.p7b，再拖入即可自动识别包名与设备授权。
                  </Text>
                </View>

                {/* Step A: Auto generate keypair + CSR */}
                <View class="gap-2">
                  <View class="flex-row items-center justify-between gap-2">
                    <View class="gap-0.5 flex-1">
                      <Text class="text-xs font-semibold text-foreground">
                        ① 生成密钥库 (.p12) 与证书请求 (.csr)
                      </Text>
                      <Text class="text-xs text-muted-foreground">
                        {props.signing().keystoreFile && !props.signing().passwordIsDevecoEncrypted && props.signing().keystorePwd
                          ? `已就绪：${props.signing().keystoreFile.split(/[\\/]/).pop()}（密码与别名已自动保存）`
                          : "自动生成 ECC P-256 密钥并保存密码，免手动填密码和别名"}
                      </Text>
                    </View>
                    <View class="flex-row items-center gap-1.5">
                      <GButton
                        testID="btn-generate-csr"
                        label="一键生成密钥与 CSR"
                        icon="spark"
                        variant="secondary"
                        size="sm"
                        onPress={props.onGenerateKeyAndCsr}
                      />
                      <If when={Boolean(props.generatedCsrPath())}>
                        <GButton
                          label="显示 CSR"
                          variant="ghost"
                          size="sm"
                          onPress={() => props.onOpenExternal(props.generatedCsrPath())}
                        />
                      </If>
                    </View>
                  </View>
                </View>

                {/* Step B: Huawei AGC + Copy UDID */}
                <View class="flex-row items-center justify-between gap-2 pt-2 border-t border-line">
                  <View class="gap-0.5 flex-1">
                    <Text class="text-xs font-semibold text-foreground">
                      ② 前往华为 AppGallery Connect 申请调试证书与 Profile
                    </Text>
                    <Text class="text-xs text-muted-foreground">
                      上传 .csr 下载调试证书 (.cer)；添加本机 UDID 并下载调试 Profile (.p7b)
                    </Text>
                  </View>
                  <View class="flex-row items-center gap-1.5">
                    <If when={Boolean(props.env().deviceUdid)}>
                      <GButton
                        label="复制 UDID"
                        variant="ghost"
                        size="sm"
                        onPress={() => props.onCopyUdid(props.env().deviceUdid)}
                      />
                    </If>
                    <GButton
                      testID="btn-open-agc"
                      label="打开华为 AGC"
                      variant="secondary"
                      size="sm"
                      onPress={() => props.onOpenExternal(AGC_CERT_URL)}
                    />
                  </View>
                </View>

                {/* Step C: Drop or pick .cer / .p7b / .p12 */}
                <View class="gap-2 pt-2 border-t border-line">
                  <Text class="text-xs font-semibold text-foreground">
                    ③ 选择或拖入证书文件（支持一次多选 .cer / .p7b，也可导入已有 .p12）
                  </Text>
                  <Button
                    testID="btn-pick-signing-files"
                    onPress={props.onPickSigningFiles}
                    onFileDragEnter={() => draggingSign.set(true)}
                    onFileDragLeave={() => draggingSign.set(false)}
                    onFileDrop={(e) => {
                      draggingSign.set(false);
                      if (e.uris && e.uris.length > 0) {
                        props.onImportSigningPaths(e.uris);
                      }
                    }}
                    style={{
                      borderRadius: 10,
                      borderCurve: "continuous",
                      borderWidth: 1.5,
                      borderStyle: "dashed",
                      borderColor: draggingSign() ? colors.accent : colors.border,
                      backgroundColor: colors.surface,
                      paddingVertical: 14,
                      paddingHorizontal: 14,
                    }}
                  >
                    <View class="items-center gap-1 w-full">
                      <Text class="text-xs font-medium text-foreground">
                        点击选择 .cer / .p7b / .p12 文件，或直接拖拽到此处
                      </Text>
                      <Text class="text-[11px] text-muted-foreground font-mono">
                        .p12:{" "}
                        {props.signing().keystoreFile
                          ? props.signing().keystoreFile.split(/[\\/]/).pop()
                          : "未选"}{" "}
                        · 密码:{" "}
                        {props.signing().passwordIsDevecoEncrypted
                          ? "DevEco密文(不可用)"
                          : props.signing().keystorePwd
                            ? "已就绪"
                            : "未填"}
                      </Text>
                      <Text class="text-[11px] text-muted-foreground font-mono">
                        .cer:{" "}
                        {props.signing().appCertFile
                          ? props.signing().appCertFile.split(/[\\/]/).pop()
                          : "未选"}{" "}
                        · .p7b:{" "}
                        {props.signing().profileFile
                          ? props.signing().profileFile.split(/[\\/]/).pop()
                          : "未选"}
                      </Text>
                    </View>
                  </Button>
                </View>

                {/* Only ask password if user imported an external .p12 without saved plaintext password */}
                <If when={needsPasswordOnly() || showAdvanced()}>
                  <View class="gap-2 pt-2 border-t border-line">
                    <Text class="text-xs font-semibold text-foreground">
                      导入了外部 .p12 密钥库？输入密码即可（别名会自动识别）
                    </Text>
                    <View class="flex-row items-center gap-2">
                      <View class="flex-1">
                        <GInput
                          testID="input-p12-password"
                          value={pwdInput()}
                          onChange={(v) => pwdInput.set(v)}
                          placeholder="输入 .p12 密钥库密码"
                        />
                      </View>
                      <GButton
                        testID="btn-save-p12-password"
                        label="保存密码"
                        variant="primary"
                        size="sm"
                        onPress={() => {
                          props.onSaveSigningPassword(
                            pwdInput(),
                            aliasInput().trim(),
                            keyPwdInput(),
                          );
                          pwdInput.set("");
                        }}
                      />
                    </View>
                    <If when={showAdvanced()}>
                      <View class="flex-row items-center gap-2 pt-1">
                        <View class="flex-1">
                          <GInput
                            value={aliasInput()}
                            onChange={(v) => aliasInput.set(v)}
                            placeholder={`Key Alias（留空自动探测，当前：${props.signing().keyAlias || "自动"}）`}
                          />
                        </View>
                        <View class="flex-1">
                          <GInput
                            value={keyPwdInput()}
                            onChange={(v) => keyPwdInput.set(v)}
                            placeholder="单独的 Key 密码（默认同上）"
                          />
                        </View>
                      </View>
                    </If>
                  </View>
                </If>

                <View class="flex-row items-center justify-between">
                  <If when={props.profile() !== null}>
                    <View class="flex-row items-center gap-2">
                      <GBadge
                        label={
                          props.profile()?.deviceAuthorized
                            ? "设备 UDID 已授权"
                            : "设备 UDID 未授权"
                        }
                        tone={props.profile()?.deviceAuthorized ? "up" : "down"}
                      />
                      <Text class="text-[11px] text-muted-foreground font-mono">
                        {props.profile()?.bundleName}
                      </Text>
                    </View>
                  </If>
                  <GButton
                    label={showAdvanced() ? "隐藏高级密码选项" : "外部证书高级选项"}
                    variant="ghost"
                    size="sm"
                    onPress={() => showAdvanced.set(!showAdvanced())}
                  />
                </View>
              </View>
            </If>

            <StatusRow
              ok={baseRuntimeOk()}
              title="手机基础运行时（容器 HAP + 内核 HSP）"
              detail={baseRuntimeDetail()}
            />
          </View>
        </GAppear>

        <If when={props.job().running && props.job().kind === "setup-env"}>
          <View class="gap-2 py-2">
            <View class="flex-row items-center justify-between">
              <Text class="text-xs font-medium text-foreground">{props.job().stage}</Text>
              <Text class="text-xs text-muted-foreground font-mono">{props.job().progress}%</Text>
            </View>
            <Progress value={props.job().progress / 100} />
          </View>
        </If>

        <GAppear index={2}>
          <View class="flex-row items-center justify-between gap-3 pt-2">
            <If
              when={baseRuntimeOk()}
              else={
                <View class="flex-row items-center justify-between gap-3 w-full">
                  <Text class="text-xs text-muted-foreground flex-1">
                    {!javaOk()
                      ? "缺少 Java (JDK/JRE 17+)，请先安装 Java"
                      : !templatesOk()
                        ? "缺少内置 HAP/HSP 运行时模板"
                        : !signingOk()
                          ? `无法安装：${signingSummary()}`
                          : "签名与模板已就绪，点击右侧按钮安装基础运行时"}
                  </Text>
                  <GButton
                    testID="btn-install-base-runtime"
                    label={props.job().running ? "正在安装..." : "安装基础运行时"}
                    icon="play"
                    variant="primary"
                    disabled={props.job().running || !signingOk() || !templatesOk() || !javaOk()}
                    onPress={props.onInstallBaseRuntime}
                  />
                </View>
              }
            >
              <If
                when={firmwareReadyOnPhone()}
                else={
                  <View class="flex-row items-center justify-end w-full">
                    <GButton
                      testID="btn-next-firmware"
                      label="下一步：下载 iOS 镜像"
                      icon="chevron"
                      variant="primary"
                      onPress={props.onGoFirmware}
                    />
                  </View>
                }
              >
                <View class="flex-row items-center justify-between w-full">
                  <GButton
                    testID="btn-next-firmware"
                    label="重新配置 iOS 镜像"
                    variant="ghost"
                    size="sm"
                    onPress={props.onGoFirmware}
                  />
                  <GButton
                    testID="btn-skip-to-install"
                    label="环境已就绪，开始安装应用"
                    icon="chevron"
                    variant="primary"
                    onPress={props.onGoInstall}
                  />
                </View>
              </If>
            </If>
          </View>
        </GAppear>
      </View>
    </Scroll>
  );
}
