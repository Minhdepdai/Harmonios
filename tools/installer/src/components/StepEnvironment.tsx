import { type JSX, Scroll, Text, View, effect, signal } from "nsh";
import { Button, Progress } from "nsh/base";
import { Icon } from "../icons";
import type {
  EnvironmentReport,
  HuaweiAuthStatus,
  JobStatus,
  ProfileInspection,
  SavedSigningConfig,
  SigningProfileItem,
} from "../types";
import { GAppear, GBadge, GButton, GInput, colors, tints } from "../ui";

const AGC_CERT_URL = "https://developer.huawei.com/consumer/cn/service/josp/agc/index.html";

export interface StepEnvironmentProps {
  env: () => EnvironmentReport;
  signing: () => SavedSigningConfig;
  signingProfiles: () => SigningProfileItem[];
  profile: () => ProfileInspection | null;
  huaweiAuth: () => HuaweiAuthStatus;
  job: () => JobStatus;
  generatedCsrPath: () => string;
  forceExpandSigning: () => boolean;
  onRefresh: () => void;
  onCopyUdid: (udid: string) => void;
  onCopyAuthUrl: (url: string) => void;
  onOpenExternal: (target: string) => void;
  onStartHuaweiAutoSign: (forceRelogin: boolean) => void;
  onCancelHuaweiAutoSign: () => void;
  onLogoutHuaweiAccount: () => void;
  onSelectSigningProfile: (profileId: string) => void;
  onGenerateKeyAndCsr: () => void;
  onPickSigningFiles: () => void;
  onImportSigningPaths: (paths: string[]) => void;
  onSaveSigningPassword: (password: string, keyAlias: string, keyPwd: string) => void;
  onInstallBaseRuntime: () => void;
  onUpgradeRuntime: () => void;
  onUpgradeIoscache: () => void;
  onReinstallCleanEnvironment: () => void;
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
  const signingMode = signal<"auto" | "manual">("auto");
  const showAdvanced = signal(false);
  const draggingSign = signal(false);
  const pwdInput = signal("");
  const aliasInput = signal("");
  const keyPwdInput = signal("");

  const isHuaweiSigning = () =>
    props.job().running && props.job().kind === "huawei-auto-sign";
  const activeAuthUrl = () => {
    const res = props.job().result as { authUrl?: string } | null;
    return res?.authUrl ?? "";
  };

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
    const activeProfile = props.signingProfiles().find((p) => p.active);
    return (
      Boolean(activeProfile?.needsPassword) ||
      (Boolean(s.keystoreFile) && (s.passwordIsDevecoEncrypted || !s.keystorePwd))
    );
  };

  const activeKeystoreName = () => {
    const s = props.signing();
    const activeProfile = props.signingProfiles().find((p) => p.active);
    const raw = s.keystoreFile || activeProfile?.keystoreFile || "";
    return raw ? raw.split(/[\\/]/).pop() || raw : ".p12 密钥库";
  };

  // Auto-switch to manual tab on transitions into password-required state or modal "选择已有证书"
  let prevNeedsPwd = false;
  let prevForceExpand = false;
  effect(() => {
    const need = needsPasswordOnly();
    const forced = props.forceExpandSigning();
    if ((need && !prevNeedsPwd) || (forced && !prevForceExpand)) {
      signingMode.set("manual");
    }
    prevNeedsPwd = need;
    prevForceExpand = forced;
  });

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
    return "登录华为账号即可自动签发个人免费调试证书，无需手动配置";
  };

  const baseRuntimeDetail = () => {
    if (baseRuntimeOk()) {
      const rv = props.env().runtimeVersion;
      const lv = props.env().launcherVersion;
      if (props.env().runtimeUpdateAvailable) {
        const diff = rv?.updateAvailable ? rv.reason : lv?.reason || "发现新版本运行时";
        return `发现新版本可升级 · ${diff}（原地升级不清除已装 iOS 应用）`;
      }
      return rv?.reason
        ? `已安装 Harmonios 容器与 Rust 运行时（${rv.reason}）`
        : `已安装 Harmonios 容器与 Rust 运行时（v${props.env().versionCode ?? ""}）`;
    }
    if (!templatesOk()) {
      return "未检测到内置 HAP/HSP 运行时模板";
    }
    if (!ioscacheAvailable()) {
      return "等待 ioscache：选择 iOS 镜像后会先生成并安装 ioscache，再自动安装本运行时";
    }
    return "ioscache 已就绪，可安装容器 HAP 与内核 HSP";
  };

  const ioscacheInstalled = () =>
    props.env().ioscacheVersion?.installed || hasDevCheck("dev-ioscache");
  /** ioscache can satisfy hmruntime/harmonios: already on phone (same signature) or generated locally */
  const ioscacheAvailable = () =>
    (ioscacheInstalled() && !props.env().signatureMismatch) || Boolean(props.env().localIoscacheReady);
  const ioscacheDetail = () => {
    const cv = props.env().ioscacheVersion;
    if (!ioscacheInstalled()) {
      return props.env().localIoscacheReady
        ? "已由 iOS 镜像生成，将先于运行时安装到手机"
        : "尚未生成：它由 iOS 镜像转换而来，是基础运行时的前置依赖，请在下一步选择 iOS 镜像";
    }
    if (props.env().ioscacheUpdateAvailable) {
      return `发现新版 iOS 系统缓存 · ${cv?.reason || "可升级"}`;
    }
    return cv?.reason ? `已安装 iOS 系统框架缓存（${cv.reason}）` : "已安装 iOS 系统框架缓存";
  };

  const showSigningGuide = () =>
    !signingOk() || props.env().signatureMismatch || props.forceExpandSigning() || showSigningEditor();
  const shortFp = (fp: string) =>
    fp.length > 16 ? `${fp.slice(0, 8)}...${fp.slice(-6)}` : fp;

  return (
    <Scroll class="flex-1 bg-background" contentClass="items-center px-6 py-8">
      <View class="w-full max-w-[600px] gap-6">
        <GAppear index={0}>
          <View class="flex-row items-end justify-between gap-3">
            <View class="gap-1">
              <Text class="text-2xl font-bold text-foreground">签名与环境检查</Text>
              <Text class="text-sm text-muted-foreground">
                先配置调试签名；下一步选择 iOS 镜像，安装器会生成 ioscache 并先于运行时安装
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
              ok={signingOk() && !props.env().signatureMismatch}
              warn={props.env().signatureMismatch || (!signingOk() && Boolean(props.signing().keystoreFile))}
              title="鸿蒙调试签名"
              detail={
                props.env().signatureMismatch
                  ? `签名与手机已有环境不一致（手机：${shortFp(props.env().deviceFingerprint)}，当前：${shortFp(props.env().localCertFingerprint)}）`
                  : signingSummary()
              }
              right={
                <GButton
                  testID="btn-toggle-signing-guide"
                  label={showSigningGuide() ? "收起" : "切换 / 配置"}
                  variant="ghost"
                  size="sm"
                  onPress={() => showSigningEditor.set(!showSigningEditor())}
                />
              }
            />

            <If when={showSigningGuide()}>
              <View class="py-4 px-4 my-2 rounded-xl bg-inset gap-4">
                {/* Single-choice Radio Form: Auto Signing vs Manual / Existing Certificate */}
                <View class="gap-2">
                  <Text class="text-xs font-semibold text-muted-foreground">选择签名方式</Text>
                  <View class="flex-row gap-2">
                    <Button
                      testID="radio-signing-auto"
                      onPress={() => signingMode.set("auto")}
                      style={{
                        flex: 1,
                        borderRadius: 10,
                        borderCurve: "continuous",
                        borderWidth: 1.5,
                        borderColor: signingMode() === "auto" ? colors.accent : colors.border,
                        backgroundColor:
                          signingMode() === "auto" ? tints.accent : colors.surface,
                        paddingVertical: 10,
                        paddingHorizontal: 12,
                      }}
                    >
                      <View class="flex-row items-start gap-2.5">
                        <View
                          style={{
                            width: 16,
                            height: 16,
                            borderRadius: 8,
                            borderWidth: 1.5,
                            borderColor:
                              signingMode() === "auto" ? colors.accent : colors.muted,
                            alignItems: "center",
                            justifyContent: "center",
                            marginTop: 1,
                          }}
                        >
                          <If when={signingMode() === "auto"}>
                            <View
                              style={{
                                width: 8,
                                height: 8,
                                borderRadius: 4,
                                backgroundColor: colors.accent,
                              }}
                            />
                          </If>
                        </View>
                        <View class="gap-0.5 flex-1">
                          <Text class="text-xs font-semibold text-foreground">
                            自动签名（华为账号）
                          </Text>
                          <Text class="text-[11px] text-muted-foreground">
                            推荐 · 浏览器扫码自动签发免费调试证书
                          </Text>
                        </View>
                      </View>
                    </Button>

                    <Button
                      testID="radio-signing-manual"
                      onPress={() => signingMode.set("manual")}
                      style={{
                        flex: 1,
                        borderRadius: 10,
                        borderCurve: "continuous",
                        borderWidth: 1.5,
                        borderColor: signingMode() === "manual" ? colors.accent : colors.border,
                        backgroundColor:
                          signingMode() === "manual" ? tints.accent : colors.surface,
                        paddingVertical: 10,
                        paddingHorizontal: 12,
                      }}
                    >
                      <View class="flex-row items-start gap-2.5">
                        <View
                          style={{
                            width: 16,
                            height: 16,
                            borderRadius: 8,
                            borderWidth: 1.5,
                            borderColor:
                              signingMode() === "manual" ? colors.accent : colors.muted,
                            alignItems: "center",
                            justifyContent: "center",
                            marginTop: 1,
                          }}
                        >
                          <If when={signingMode() === "manual"}>
                            <View
                              style={{
                                width: 8,
                                height: 8,
                                borderRadius: 4,
                                backgroundColor: colors.accent,
                              }}
                            />
                          </If>
                        </View>
                        <View class="gap-0.5 flex-1">
                          <Text class="text-xs font-semibold text-foreground">
                            手动签名 / 已有证书
                          </Text>
                          <Text class="text-[11px] text-muted-foreground">
                            选用历史或 DevEco 证书，或导入 .p12/.cer/.p7b
                          </Text>
                        </View>
                      </View>
                    </Button>
                  </View>
                </View>

                {/* Panel A: Auto Signing (ONLY visible when signingMode === "auto") */}
                <If when={signingMode() === "auto"}>
                  <View class="gap-3 pt-3 border-t border-line">
                    <View class="flex-row items-start justify-between gap-3">
                      <View class="gap-1 flex-1">
                        <Text class="text-sm font-semibold text-foreground">
                          一键登录华为账号自动签名
                        </Text>
                        <Text class="text-xs text-muted-foreground">
                          {props.huaweiAuth().authenticated
                            ? `已登录华为账号：${props.huaweiAuth().userName || props.huaweiAuth().userId}。点击下方按钮自动注册本机 UDID 并签发调试证书与 Profile。`
                            : "打开浏览器登录华为账号（支持手机扫码），自动生成密钥、注册本机 UDID 并获取免费调试证书，无需手动操作 AGC 网站。"}
                        </Text>
                      </View>
                      <If when={props.huaweiAuth().authenticated && !isHuaweiSigning()}>
                        <GBadge label="已登录华为账号" tone="up" />
                      </If>
                    </View>

                    <If
                      when={isHuaweiSigning()}
                      else={
                        <View class="flex-row items-center gap-2 flex-wrap">
                          <GButton
                            testID="btn-huawei-auto-sign"
                            label={
                              props.huaweiAuth().authenticated
                                ? "一键自动签发调试证书"
                                : "登录华为账号，一键自动签名"
                            }
                            icon="spark"
                            variant="primary"
                            size="sm"
                            disabled={props.job().running || !javaOk()}
                            onPress={() => props.onStartHuaweiAutoSign(false)}
                          />
                          <If when={props.huaweiAuth().authenticated}>
                            <GButton
                              testID="btn-huawei-relogin"
                              label="切换华为账号"
                              variant="ghost"
                              size="sm"
                              disabled={props.job().running}
                              onPress={() => props.onStartHuaweiAutoSign(true)}
                            />
                          </If>
                        </View>
                      }
                    >
                      <View class="gap-2 pt-1">
                        <View class="flex-row items-center justify-between gap-2">
                          <Text class="text-xs font-medium text-foreground flex-1">
                            {props.job().stage}
                          </Text>
                          <Text class="text-xs text-muted-foreground font-mono">
                            {props.job().progress}%
                          </Text>
                        </View>
                        <Progress value={props.job().progress / 100} />
                        <View class="flex-row items-center justify-end gap-2 pt-1 flex-wrap">
                          <If when={Boolean(activeAuthUrl())}>
                            <GButton
                              testID="btn-copy-huawei-login"
                              label="复制登录链接"
                              variant="ghost"
                              size="sm"
                              onPress={() => props.onCopyAuthUrl(activeAuthUrl())}
                            />
                            <GButton
                              testID="btn-reopen-huawei-login"
                              label="重新打开浏览器登录页"
                              variant="secondary"
                              size="sm"
                              onPress={() => props.onOpenExternal(activeAuthUrl())}
                            />
                          </If>
                          <GButton
                            testID="btn-cancel-huawei-sign"
                            label="取消"
                            variant="ghost"
                            size="sm"
                            onPress={props.onCancelHuaweiAutoSign}
                          />
                        </View>
                      </View>
                    </If>
                  </View>
                </If>

                {/* Panel B: Manual / Existing Certificates (ONLY visible when signingMode === "manual") */}
                <If when={signingMode() === "manual"}>
                  <View class="gap-3.5 pt-3 border-t border-line">
                    {/* Existing / Saved / DevEco Certificates Radio List */}
                    <If when={props.signingProfiles().length > 0}>
                      <View class="gap-2">
                        <View class="flex-row items-center justify-between">
                          <Text class="text-xs font-semibold text-foreground">
                            已有证书列表（{props.signingProfiles().length}）
                          </Text>
                          <Text class="text-[11px] text-muted-foreground">
                            选择与手机指纹一致的证书可避免重装环境
                          </Text>
                        </View>
                        <View class="gap-1.5">
                          <Each of={props.signingProfiles()}>
                            {(item) => {
                              const p = item();
                              return (
                                <View
                                  class="flex-row items-center justify-between gap-2 py-2 px-2.5 rounded-lg"
                                  style={{
                                    backgroundColor: p.active ? tints.accent : colors.surface,
                                    borderWidth: 1,
                                    borderColor: p.active ? colors.accent : colors.border,
                                  }}
                                >
                                  <View class="flex-row items-start gap-2 flex-1">
                                    <View
                                      style={{
                                        width: 14,
                                        height: 14,
                                        borderRadius: 7,
                                        borderWidth: 1.5,
                                        borderColor: p.active ? colors.accent : colors.muted,
                                        alignItems: "center",
                                        justifyContent: "center",
                                        marginTop: 2,
                                      }}
                                    >
                                      <If when={p.active}>
                                        <View
                                          style={{
                                            width: 6,
                                            height: 6,
                                            borderRadius: 3,
                                            backgroundColor: colors.accent,
                                          }}
                                        />
                                      </If>
                                    </View>
                                    <View class="gap-0.5 flex-1">
                                      <View class="flex-row items-center gap-1.5 flex-wrap">
                                        <Text class="text-xs font-medium text-foreground">
                                          {p.name}
                                        </Text>
                                        <GBadge label={p.source} tone="neutral" />
                                        <If when={p.matchesDevice}>
                                          <GBadge label="与手机匹配" tone="up" />
                                        </If>
                                        <If when={p.active}>
                                          <GBadge label="当前使用" tone="brand" />
                                        </If>
                                        <If when={p.needsPassword}>
                                          <GBadge label="需输密码" tone="warn" />
                                        </If>
                                      </View>
                                      <Text class="text-[11px] text-muted-foreground font-mono">
                                        {p.bundleName || "fun.oboard.hamintosh"}
                                        {p.fingerprint ? ` · 指纹 ${shortFp(p.fingerprint)}` : ""}
                                      </Text>
                                    </View>
                                  </View>
                                  <GButton
                                    testID={`btn-select-profile-${p.id}`}
                                    label={p.active ? "已选中" : "使用此证书"}
                                    variant={p.matchesDevice && !p.active ? "primary" : "secondary"}
                                    size="sm"
                                    disabled={p.active || props.job().running}
                                    onPress={() => props.onSelectSigningProfile(p.id)}
                                  />
                                </View>
                              );
                            }}
                          </Each>
                        </View>
                      </View>
                    </If>

                    {/* Prominent inline password box directly beneath the selected certificate whenever password is required */}
                    <If when={needsPasswordOnly() || showAdvanced()}>
                      <View
                        class="gap-2 p-3 rounded-lg"
                        style={{
                          backgroundColor: needsPasswordOnly() ? tints.warn : colors.surface,
                          borderWidth: 1,
                          borderColor: needsPasswordOnly() ? colors.warn : colors.border,
                        }}
                      >
                        <View class="gap-0.5">
                          <Text class="text-xs font-semibold text-foreground">
                            {needsPasswordOnly()
                              ? `请输入密钥库密码（${activeKeystoreName()}）`
                              : `修改密钥库密码或别名（${activeKeystoreName()}）`}
                          </Text>
                          <Text class="text-[11px] text-muted-foreground">
                            {props.signing().passwordIsDevecoEncrypted
                              ? "DevEco Studio 中保存的是本机加密密文，请输入创建该 .p12 证书时设置的明文密码（别名会自动识别）。"
                              : "输入该 .p12 密钥库的明文密码并点击保存即可用于签名（别名会自动识别）。"}
                          </Text>
                        </View>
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

                    {/* Manual local file import / CSR creation */}
                    <View class="gap-2.5 pt-2.5 border-t border-line">
                      <View class="flex-row items-center justify-between gap-2 flex-wrap">
                        <Text class="text-xs font-semibold text-foreground">
                          导入本地证书文件或生成 CSR
                        </Text>
                        <View class="flex-row items-center gap-1.5">
                          <GButton
                            testID="btn-generate-csr"
                            label="生成密钥与 CSR"
                            variant="secondary"
                            size="sm"
                            onPress={props.onGenerateKeyAndCsr}
                          />
                          <GButton
                            testID="btn-open-agc"
                            label="打开华为 AGC"
                            variant="ghost"
                            size="sm"
                            onPress={() => props.onOpenExternal(AGC_CERT_URL)}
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
                              ? "需输入明文密码"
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
                          testID="btn-toggle-advanced-signing"
                          label={showAdvanced() ? "隐藏高级密码选项" : "高级密码 / 别名选项"}
                          variant="ghost"
                          size="sm"
                          onPress={() => showAdvanced.set(!showAdvanced())}
                        />
                      </View>
                    </View>
                  </View>
                </If>
              </View>
            </If>

            {/* Dependency order: ioscache (from the iOS image) must be on the phone before hmruntime / harmonios */}
            <StatusRow
              ok={ioscacheInstalled() && !props.env().ioscacheUpdateAvailable && !props.env().signatureMismatch}
              warn={
                ioscacheInstalled()
                  ? props.env().ioscacheUpdateAvailable || props.env().signatureMismatch
                  : Boolean(props.env().localIoscacheReady)
              }
              title="① iOS 系统框架缓存 ioscache（由 iOS 镜像生成，需最先安装）"
              detail={ioscacheDetail()}
              right={
                <If when={ioscacheInstalled() && props.env().ioscacheUpdateAvailable && !props.env().signatureMismatch}>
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
            />

            <StatusRow
              ok={baseRuntimeOk() && !props.env().signatureMismatch && !props.env().runtimeUpdateAvailable}
              warn={baseRuntimeOk() && (props.env().signatureMismatch || props.env().runtimeUpdateAvailable)}
              title="② 手机基础运行时（容器 HAP + 内核 HSP，依赖 ioscache）"
              detail={
                baseRuntimeOk() && props.env().signatureMismatch
                  ? "手机上已安装旧签名版本；请上方切换回匹配证书，或点击右侧重新安装基础环境"
                  : baseRuntimeDetail()
              }
              right={
                <If
                  when={baseRuntimeOk() && props.env().signatureMismatch}
                  else={
                    <If when={baseRuntimeOk() && props.env().runtimeUpdateAvailable}>
                      <GButton
                        testID="btn-upgrade-runtime"
                        label="升级运行时"
                        icon="spark"
                        variant="primary"
                        size="sm"
                        disabled={props.job().running || !signingOk() || !ioscacheAvailable()}
                        onPress={props.onUpgradeRuntime}
                      />
                    </If>
                  }
                >
                  <GButton
                    testID="btn-reinstall-mismatch-env"
                    label="卸载并重装环境"
                    variant="secondary"
                    size="sm"
                    disabled={props.job().running || !signingOk()}
                    onPress={props.onReinstallCleanEnvironment}
                  />
                </If>
              }
            />

          </View>
        </GAppear>

        <If when={props.job().running && (props.job().kind === "setup" || props.job().kind === "setup-env")}>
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
              when={baseRuntimeOk() && ioscacheInstalled() && !props.env().signatureMismatch}
              else={
                <View class="flex-row items-center justify-between gap-3 w-full">
                  <Text class="text-xs text-muted-foreground flex-1">
                    {!javaOk()
                      ? "缺少 Java (JDK/JRE 17+)，请先安装 Java"
                      : !templatesOk()
                        ? "缺少内置 HAP/HSP 运行时模板"
                        : !signingOk()
                          ? `请先完成签名配置：${signingSummary()}`
                          : props.env().signatureMismatch
                            ? props.env().localIoscacheReady
                              ? "当前证书与手机已有环境签名不同：可切换回匹配证书，或用本地 ioscache 卸载重装"
                              : "当前证书与手机已有环境签名不同：可切换回匹配证书，或重新选择 iOS 镜像生成 ioscache 后重装"
                            : ioscacheAvailable()
                              ? "ioscache 已就绪，可安装基础运行时"
                              : "下一步：选择 iOS 镜像 → 生成 ioscache → 先装 ioscache，再装基础运行时"}
                  </Text>
                  <If
                    when={signingOk() && (props.env().signatureMismatch || ioscacheAvailable())}
                    else={
                      <GButton
                        testID="btn-next-firmware"
                        label="下一步：选择 iOS 镜像"
                        icon="chevron"
                        variant="primary"
                        disabled={props.job().running || !signingOk() || !javaOk()}
                        onPress={props.onGoFirmware}
                      />
                    }
                  >
                    <GButton
                      testID="btn-install-base-runtime"
                      label={
                        props.job().running
                          ? "正在安装..."
                          : props.env().signatureMismatch
                            ? "卸载并重装基础环境"
                            : "安装基础运行时"
                      }
                      icon="play"
                      variant="primary"
                      disabled={props.job().running || !signingOk() || !templatesOk() || !javaOk()}
                      onPress={
                        props.env().signatureMismatch
                          ? props.onReinstallCleanEnvironment
                          : props.onInstallBaseRuntime
                      }
                    />
                  </If>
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
