import {
  Scroll,
  type ScrollRef,
  Text,
  View,
  type ViewRef,
  cleanup,
  effect,
  mount,
  signal,
} from "nsh";
import {
  Button,
  ResizablePanel,
  ResizablePanelGroup,
  TitleBar as WindowTitleBar,
} from "nsh/base";
import { Window, isAvailable as hasWindow, titleBar } from "nsh/desktop";
import { InstallerNative } from "harmonios-installer-native";
import { StepDevice } from "./src/components/StepDevice";
import { StepDownload } from "./src/components/StepDownload";
import { StepEnvironment } from "./src/components/StepEnvironment";
import { StepFirmware } from "./src/components/StepFirmware";
import { StepInstallMain } from "./src/components/StepInstallMain";
import { StepRuntime } from "./src/components/StepRuntime";
import { Icon } from "./src/icons";
import {
  createDemoEnvironment,
  createDemoFirmwareCatalog,
  createDemoQueue,
  createDemoSigning,
  type DataDirInfo,
  type DeviceInfo,
  type EnvironmentReport,
  type FirmwareCatalogItem,
  type HuaweiAuthStatus,
  type InspectedAppPackage,
  type InstalledGuestApp,
  type InstallerStep,
  type IpswSummary,
  type JobStatus,
  type ProfileInspection,
  type SavedSigningConfig,
  type SigningProfileItem,
} from "./src/types";
import {
  GButton,
  GIconButton,
  GProgress,
  GToaster,
  colors,
  isDark,
  pushToast,
  resizableHandleLook,
  tints,
  toggleAppearance,
} from "./src/ui";

const STEPS: { id: InstallerStep; num: string; label: string }[] = [
  { id: "device", num: "1", label: "连接设备" },
  { id: "environment", num: "2", label: "签名配置" },
  { id: "download", num: "3", label: "下载镜像" },
  { id: "firmware", num: "4", label: "生成缓存" },
  { id: "runtime", num: "5", label: "安装环境" },
  { id: "install", num: "6", label: "安装应用" },
];

function safeJson<T>(raw: string, fallback: T): T {
  try {
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

export function App() {
  const step = signal<InstallerStep>("device");
  const demoMode = signal(false);
  const showLogsDrawer = signal(false);
  const logsHeight = signal(200);
  let bodySplitRef: ViewRef | null = null;
  let logScrollRef: ScrollRef | null = null;

  const setLogsDrawerOpen = (open: boolean) => {
    if (showLogsDrawer() === open) return;
    bodySplitRef?.animateLayout({ type: "easeOut", duration: 220 });
    showLogsDrawer.set(open);
  };

  const scrollLogsToBottom = (animated = false) => {
    logScrollRef?.scrollToEnd({ animated });
    logScrollRef?.scrollTo({ y: 1_000_000, animated });
  };

  const devices = signal<DeviceInfo[]>([]);
  const scanning = signal(false);
  const selectedTarget = signal("");

  const env = signal<EnvironmentReport>(createDemoEnvironment());
  const signing = signal<SavedSigningConfig>(createDemoSigning());
  const signingProfiles = signal<SigningProfileItem[]>([]);
  const profile = signal<ProfileInspection | null>(null);
  const forceExpandSigning = signal(false);
  /** Clean reinstall requested but ioscache must first be regenerated from the iOS image */
  const pendingReinstallClean = signal(false);
  const signMismatchModal = signal<{
    open: boolean;
    deviceFp: string;
    localFp: string;
    reason: string;
  }>({
    open: false,
    deviceFp: "",
    localFp: "",
    reason: "",
  });
  const huaweiAuth = signal<HuaweiAuthStatus>({
    authenticated: false,
    userName: "",
    userId: "",
    realName: false,
    site: "",
    updatedAtEpoch: 0,
  });
  const generatedCsrPath = signal("");

  const firmwareCatalog = signal<FirmwareCatalogItem[]>(createDemoFirmwareCatalog());
  const selectedLocalIpsw = signal<IpswSummary | null>(null);

  const queued = signal<InspectedAppPackage[]>([]);

  const job = signal<JobStatus>({
    running: false,
    kind: "idle",
    stage: "就绪",
    progress: 0,
    succeeded: null,
    error: null,
    result: null,
    logs: [],
  });

  const scanDevices = () => {
    scanning.set(true);
    try {
      const resp = safeJson<{ hdcPath?: string; devices?: DeviceInfo[] }>(
        InstallerNative.listDevices(),
        { devices: [] },
      );
      devices.set(resp.devices ?? []);
    } catch (err) {
      pushToast({ title: "设备扫描失败", description: String(err), tone: "error" });
    } finally {
      scanning.set(false);
    }
  };

  const refreshFirmwareCatalog = () => {
    if (demoMode()) {
      firmwareCatalog.set(createDemoFirmwareCatalog());
      return;
    }
    const resp = safeJson<{ ok?: boolean; items?: FirmwareCatalogItem[] }>(
      InstallerNative.getFirmwareCatalog(),
      { items: createDemoFirmwareCatalog() },
    );
    if (resp.items && resp.items.length > 0) {
      firmwareCatalog.set(resp.items);
    }
  };

  const refreshEnvironment = (target?: string) => {
    const t = target ?? selectedTarget();
    if (demoMode() || !t) return;
    const rep = safeJson<EnvironmentReport>(
      InstallerNative.checkEnvironment(t),
      env(),
    );
    env.set(rep);
    const sigResp = safeJson<{
      config?: SavedSigningConfig;
      profile?: ProfileInspection | null;
    }>(InstallerNative.getSigningConfig(rep.deviceUdid || ""), {});
    if (sigResp.config) signing.set(sigResp.config);
    profile.set(sigResp.profile ?? rep.profile ?? null);
    const authResp = safeJson<HuaweiAuthStatus>(
      InstallerNative.getHuaweiAuthStatus(),
      huaweiAuth(),
    );
    huaweiAuth.set(authResp);
    const profilesResp = safeJson<{ ok?: boolean; profiles?: SigningProfileItem[] }>(
      InstallerNative.listSigningProfiles(t),
      { profiles: [] },
    );
    signingProfiles.set(profilesResp.profiles ?? []);
    refreshFirmwareCatalog();
  };

  const connectAddress = (addr: string) => {
    if (demoMode()) {
      pushToast({ title: `已连接 ${addr} (演示)`, tone: "success" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.connectAddress(addr),
      { ok: false, message: "无效响应" },
    );
    pushToast({
      title: res.ok ? `已连接 ${addr}` : "无线连接失败",
      description: res.message,
      tone: res.ok ? "success" : "error",
    });
    scanDevices();
  };

  const DEFAULT_DATA_DIR_INFO: DataDirInfo = {
    dataDir: "~/.harmonios-installer",
    defaultDataDir: "~/.harmonios-installer",
    isCustom: false,
    existingBytes: 0,
    existingItems: 0,
  };
  const dataDirInfo = signal<DataDirInfo>(DEFAULT_DATA_DIR_INFO);
  const showAboutModal = signal(false);
  const dataDirModal = signal<{
    open: boolean;
    oldDir: string;
    newDir: string;
    existingBytes: number;
    existingItems: number;
  }>({
    open: false,
    oldDir: "",
    newDir: "",
    existingBytes: 0,
    existingItems: 0,
  });

  const formatDataBytes = (bytes: number): string => {
    if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
    const units = ["B", "KB", "MB", "GB", "TB"];
    let val = bytes;
    let idx = 0;
    while (val >= 1024 && idx < units.length - 1) {
      val /= 1024;
      idx += 1;
    }
    return idx >= 2 ? `${val.toFixed(2)} ${units[idx]}` : `${val.toFixed(0)} ${units[idx]}`;
  };

  const refreshDataDirInfo = () => {
    if (demoMode()) return;
    const info = safeJson<DataDirInfo>(InstallerNative.getDataDir(), DEFAULT_DATA_DIR_INFO);
    dataDirInfo.set(info);
  };

  const chooseNewDataDir = () => {
    if (job().running) {
      pushToast({ title: "当前有后台任务正在运行，请等待完成后再修改目录", tone: "info" });
      return;
    }
    if (demoMode()) {
      const cur = dataDirInfo();
      dataDirModal.set({
        open: true,
        oldDir: cur.dataDir,
        newDir: "D:/HarmoniosData",
        existingBytes: cur.existingBytes || 12_884_901_888,
        existingItems: cur.existingItems || 18,
      });
      return;
    }
    refreshDataDirInfo();
    const res = safeJson<{ ok?: boolean; cancelled?: boolean; path?: string; error?: string }>(
      InstallerNative.pickDirectory(),
      { ok: false, cancelled: true },
    );
    if (res.cancelled) return;
    if (!res.ok || !res.path) {
      pushToast({ title: "选择目录失败", description: res.error, tone: "error" });
      return;
    }
    const cur = dataDirInfo();
    if (res.path.trim() === cur.dataDir.trim()) {
      pushToast({ title: "所选目录与当前数据目录相同", tone: "info" });
      return;
    }
    dataDirModal.set({
      open: true,
      oldDir: cur.dataDir,
      newDir: res.path.trim(),
      existingBytes: cur.existingBytes,
      existingItems: cur.existingItems,
    });
  };

  const confirmChangeDataDir = (migrateExisting: boolean) => {
    const modal = dataDirModal();
    if (!modal.open || !modal.newDir) return;
    if (demoMode()) {
      dataDirInfo.set({
        ...dataDirInfo(),
        dataDir: modal.newDir,
        isCustom: true,
        existingBytes: migrateExisting ? modal.existingBytes : 0,
        existingItems: migrateExisting ? modal.existingItems : 0,
      });
      firmwareCatalog.set(
        firmwareCatalog().map((fw) => ({
          ...fw,
          downloadDir: `${modal.newDir}/downloads`,
          targetPath: `${modal.newDir}/downloads/${fw.filename}`,
          downloadedPath:
            migrateExisting && fw.downloadedPath
              ? `${modal.newDir}/downloads/${fw.filename}`
              : migrateExisting
                ? fw.downloadedPath
                : null,
        })),
      );
      dataDirModal.set({ open: false, oldDir: "", newDir: "", existingBytes: 0, existingItems: 0 });
      pushToast({
        title: migrateExisting ? "已迁移数据并切换目录 (演示)" : "已切换数据目录 (演示)",
        description: modal.newDir,
        tone: "success",
      });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.setDataDir(
        JSON.stringify({
          dataDir: modal.newDir,
          migrateExisting,
        }),
      ),
      { ok: false, message: "修改数据目录失败" },
    );
    if (!res.ok) {
      pushToast({ title: "修改数据目录失败", description: res.message, tone: "error" });
      return;
    }
    if (!migrateExisting) {
      dataDirModal.set({ open: false, oldDir: "", newDir: "", existingBytes: 0, existingItems: 0 });
      refreshDataDirInfo();
      refreshFirmwareCatalog();
      refreshEnvironment();
      pushToast({ title: "已切换数据目录", description: modal.newDir, tone: "success" });
    } else {
      pushToast({ title: "正在迁移原有数据文件到新目录…", tone: "info" });
    }
  };

  const selectDevice = (dev: DeviceInfo) => {
    demoMode.set(false);
    selectedTarget.set(dev.target);
    step.set("environment");
    refreshEnvironment(dev.target);
  };

  const enterDemo = () => {
    demoMode.set(true);
    selectedTarget.set("demo");
    const demoEnv = createDemoEnvironment();
    env.set(demoEnv);
    signing.set(createDemoSigning());
    signingProfiles.set([
      {
        id: "demo_deveco_match",
        name: "DevEco 证书 (Harmonios)",
        source: "DevEco Studio",
        bundleName: "fun.oboard.harmonios",
        fingerprint: demoEnv.deviceFingerprint,
        keystoreFile: "~/.ohos/config/default_Harmonios.p12",
        keystorePwd: "",
        keyAlias: "debugKey",
        keyPwd: "",
        appCertFile: "~/.ohos/config/default_Harmonios.cer",
        profileFile: "~/.ohos/config/default_Harmonios.p7b",
        passwordIsDevecoEncrypted: false,
        needsPassword: false,
        active: true,
        matchesDevice: true,
        deviceAuthorized: true,
      },
      {
        id: "demo_deveco_locked",
        name: "DevEco 加密证书 (需输密码)",
        source: "DevEco Studio",
        bundleName: "fun.oboard.harmonios",
        fingerprint: demoEnv.deviceFingerprint,
        keystoreFile: "~/.ohos/config/deveco_encrypted.p12",
        keystorePwd: "",
        keyAlias: "debugKey",
        keyPwd: "",
        appCertFile: "~/.ohos/config/deveco_encrypted.cer",
        profileFile: "~/.ohos/config/deveco_encrypted.p7b",
        passwordIsDevecoEncrypted: true,
        needsPassword: true,
        active: false,
        matchesDevice: true,
        deviceAuthorized: true,
      },
      {
        id: "demo_huawei_new",
        name: "华为自动签名 (demo@huawei)",
        source: "华为自动签名",
        bundleName: "fun.oboard.harmonios",
        fingerprint: "2E6B1A8F0F37998668686B585F7D940B4A2DDF22388E83F2E9A055D44619BBAB",
        keystoreFile: "~/.harmonios-installer/signing/archive/2E6B1A8F0F37/cert.p12",
        keystorePwd: "auto",
        keyAlias: "harmonios_debug_key",
        keyPwd: "auto",
        appCertFile: "~/.harmonios-installer/signing/archive/2E6B1A8F0F37/cert.cer",
        profileFile: "~/.harmonios-installer/signing/archive/2E6B1A8F0F37/cert.p7b",
        passwordIsDevecoEncrypted: false,
        needsPassword: false,
        active: false,
        matchesDevice: false,
        deviceAuthorized: true,
      },
    ]);
    profile.set(demoEnv.profile);
    firmwareCatalog.set(createDemoFirmwareCatalog());
    queued.set(createDemoQueue());
    job.set({
      running: false,
      kind: "idle",
      stage: "就绪",
      progress: 100,
      succeeded: true,
      error: null,
      result: null,
      logs: [
        { seq: 1, ts: "12:00:01", level: "info", message: "已加载独立内置运行时 HAP/HSP 与零 DevEco 签名工具链" },
        { seq: 2, ts: "12:00:02", level: "info", message: "已连接 MRT-AL10 (演示模式)" },
      ],
    });
    step.set("environment");
  };

  const copyUdid = (udid: string) => {
    if (!udid) return;
    if (demoMode()) {
      pushToast({ title: "已复制设备 UDID (演示)", description: udid, tone: "success" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.copyToClipboard(udid),
      { ok: false },
    );
    pushToast({
      title: res.ok ? "已复制设备 UDID" : "复制失败",
      description: res.ok ? udid : res.message,
      tone: res.ok ? "success" : "error",
    });
  };

  const copyAuthUrl = (url: string) => {
    if (!url) return;
    if (demoMode()) {
      pushToast({ title: "已复制华为登录链接 (演示)", description: url, tone: "success" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.copyToClipboard(url),
      { ok: false },
    );
    pushToast({
      title: res.ok ? "已复制华为登录链接" : "复制失败",
      description: res.ok ? "请在浏览器地址栏粘贴打开并完成登录" : res.message,
      tone: res.ok ? "success" : "error",
    });
  };

  const openExternal = (target: string) => {
    if (demoMode()) {
      pushToast({ title: "打开外部位置 (演示)", description: target, tone: "info" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.openExternal(target),
      { ok: false },
    );
    if (!res.ok) {
      pushToast({ title: "无法打开", description: res.message, tone: "error" });
    }
  };

  const startHuaweiAutoSign = (forceRelogin: boolean) => {
    if (demoMode()) {
      huaweiAuth.set({
        authenticated: true,
        userName: "demo@huawei",
        userId: "DEMO-UID",
        realName: true,
        site: "CN",
        updatedAtEpoch: Math.floor(Date.now() / 1000),
      });
      pushToast({
        title: "华为账号自动签名已就绪 (演示)",
        description: forceRelogin ? "已重新登录华为账号并自动签发证书" : "已自动签发调试证书与 Profile",
        tone: "success",
      });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.startHuaweiAutoSign(selectedTarget(), forceRelogin),
      { ok: false, message: "无法启动华为账号自动签名" },
    );
    if (!res.ok) {
      pushToast({ title: "自动签名启动失败", description: res.message, tone: "error" });
    }
  };

  const cancelHuaweiAutoSign = () => {
    if (demoMode()) return;
    InstallerNative.cancelHuaweiAutoSign();
  };

  const logoutHuaweiAccount = () => {
    if (demoMode()) {
      huaweiAuth.set({
        authenticated: false,
        userName: "",
        userId: "",
        realName: false,
        site: "",
        updatedAtEpoch: 0,
      });
      return;
    }
    InstallerNative.logoutHuaweiAccount();
    huaweiAuth.set({
      authenticated: false,
      userName: "",
      userId: "",
      realName: false,
      site: "",
      updatedAtEpoch: 0,
    });
    pushToast({ title: "已退出华为账号缓存", tone: "info" });
  };

  const selectSigningProfile = (profileId: string) => {
    if (demoMode()) {
      const next = signingProfiles().map((p) => ({ ...p, active: p.id === profileId }));
      signingProfiles.set(next);
      const picked = next.find((p) => p.id === profileId);
      if (picked) {
        signing.set({
          ...signing(),
          bundleName: picked.bundleName || signing().bundleName,
          keystoreFile: picked.keystoreFile,
          keystorePwd: picked.needsPassword ? "" : picked.keystorePwd || "demo-pwd",
          keyAlias: picked.keyAlias || signing().keyAlias,
          keyPwd: picked.needsPassword ? "" : picked.keyPwd || "demo-pwd",
          appCertFile: picked.appCertFile,
          profileFile: picked.profileFile,
          passwordIsDevecoEncrypted: picked.passwordIsDevecoEncrypted,
        });
        const mismatch = Boolean(
          env().deviceFingerprint &&
            picked.fingerprint &&
            picked.fingerprint !== env().deviceFingerprint,
        );
        env.set({
          ...env(),
          localCertFingerprint: picked.fingerprint,
          signatureMismatch: mismatch,
        });
        if (mismatch) {
          signMismatchModal.set({
            open: true,
            deviceFp: env().deviceFingerprint,
            localFp: picked.fingerprint,
            reason: "所选证书与手机上已安装的 Harmonios 环境签名不同。",
          });
        }
        pushToast({
          title: picked.needsPassword
            ? `已切换到 ${picked.name}，请在下方输入密码`
            : `已切换到证书：${picked.name}`,
          tone: picked.needsPassword ? "info" : "success",
        });
      }
      return;
    }
    const res = safeJson<{
      ok?: boolean;
      needsPassword?: boolean;
      config?: SavedSigningConfig;
      profile?: ProfileInspection | null;
      message?: string;
    }>(InstallerNative.selectSigningProfile(profileId, env().deviceUdid || ""), {
      ok: false,
      message: "切换证书失败",
    });
    if (res.ok) {
      if (res.config) signing.set(res.config);
      if (res.profile !== undefined) profile.set(res.profile);
      pushToast({
        title: res.message || "已切换证书",
        tone: res.needsPassword ? "info" : "success",
      });
      refreshEnvironment();
    } else {
      pushToast({ title: "切换证书失败", description: res.message, tone: "error" });
    }
  };

  const generateKeyAndCsr = () => {
    if (demoMode()) {
      generatedCsrPath.set("~/.harmonios-installer/signing/harmonios-debug.csr");
      pushToast({
        title: "已生成密钥库与 CSR (演示)",
        description: "密码与别名已自动保存",
        tone: "success",
      });
      return;
    }
    const res = safeJson<{
      ok?: boolean;
      csrPath?: string;
      config?: SavedSigningConfig;
      message?: string;
    }>(InstallerNative.generateSigningKeyAndCsr("Harmonios Debug"), {
      ok: false,
      message: "生成失败",
    });
    if (res.ok) {
      if (res.csrPath) generatedCsrPath.set(res.csrPath);
      if (res.config) signing.set(res.config);
      profile.set(null);
      pushToast({
        title: "已生成新密钥库与 CSR",
        description: "请上传此 .csr 到华为 AGC 下载配套的新 .cer 和 .p7b",
        tone: "success",
      });
      refreshEnvironment();
    } else {
      pushToast({ title: "生成失败", description: res.message, tone: "error" });
    }
  };

  const importSigningPaths = (paths: string[]) => {
    if (paths.length === 0) return;
    if (demoMode()) {
      pushToast({ title: "已导入签名证书 (演示)", tone: "success" });
      return;
    }
    const res = safeJson<{
      ok?: boolean;
      config?: SavedSigningConfig;
      profile?: ProfileInspection | null;
      message?: string;
    }>(
      InstallerNative.importSigningFiles(JSON.stringify(paths), env().deviceUdid || ""),
      { ok: false, message: "导入失败" },
    );
    if (res.ok) {
      if (res.config) signing.set(res.config);
      if (res.profile !== undefined) profile.set(res.profile);
      pushToast({ title: res.message || "已导入签名文件", tone: "success" });
      refreshEnvironment();
    } else {
      pushToast({ title: "导入失败", description: res.message, tone: "error" });
    }
  };

  const pickSigningFiles = () => {
    if (demoMode()) {
      pushToast({ title: "已打开签名文件选择器 (演示)", tone: "info" });
      return;
    }
    const res = safeJson<{ ok?: boolean; cancelled?: boolean; paths?: string[]; error?: string }>(
      InstallerNative.pickFiles("signing"),
      { ok: false, cancelled: true },
    );
    if (res.ok && res.paths && res.paths.length > 0) {
      importSigningPaths(res.paths);
    } else if (!res.cancelled && res.error) {
      pushToast({ title: "无法打开文件浏览器", description: res.error, tone: "error" });
    }
  };

  const saveSigningPassword = (password: string, keyAlias: string, keyPwd: string) => {
    if (!password) {
      pushToast({ title: "请输入 .p12 密钥库密码", tone: "error" });
      return;
    }
    const next: SavedSigningConfig = {
      ...signing(),
      keystorePwd: password,
      keyPwd: keyPwd || password,
      keyAlias: keyAlias || signing().keyAlias,
      passwordIsDevecoEncrypted: false,
    };
    signing.set(next);
    if (demoMode()) {
      signingProfiles.set(
        signingProfiles().map((p) =>
          p.active
            ? {
                ...p,
                keystorePwd: password,
                keyPwd: keyPwd || password,
                passwordIsDevecoEncrypted: false,
                needsPassword: false,
              }
            : p,
        ),
      );
      pushToast({ title: "已保存密钥密码 (演示)", tone: "success" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.saveSigningConfig(JSON.stringify(next)),
      { ok: false, message: "保存失败" },
    );
    pushToast({
      title: res.ok ? "签名密码已保存" : "保存失败",
      description: res.message,
      tone: res.ok ? "success" : "error",
    });
    refreshEnvironment();
  };

  const installBaseRuntime = () => {
    if (demoMode()) {
      env.set({
        ...env(),
        deviceChecks: env().deviceChecks.map((c) => ({ ...c, ok: true, status: "ok" })),
      });
      pushToast({ title: "已按顺序安装 ioscache → 运行时 → 系统资源 (演示)", tone: "success" });
      return;
    }
    const ioscacheOnPhone = env().ioscacheVersion?.installed && !env().signatureMismatch;
    if (!ioscacheOnPhone && !env().localIoscacheReady) {
      refreshFirmwareCatalog();
      const hasImage =
        selectedLocalIpsw() !== null ||
        firmwareCatalog().some((fw) => Boolean(fw.downloadedPath || fw.localCacheReady));
      step.set(hasImage ? "firmware" : "download");
      pushToast({
        title: "需要先生成 ioscache",
        description: hasImage
          ? "镜像已就绪，请先在第 4 步生成 ioscache，完成后回到「安装环境」按顺序安装。"
          : "请先在第 3 步下载或选择 iOS 镜像，再在第 4 步生成 ioscache。",
        tone: "info",
      });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.setupEnvironment(
        selectedTarget(),
        JSON.stringify({ force: false, preferSimulator: true }),
      ),
      { ok: false, message: "启动安装失败" },
    );
    if (!res.ok) {
      pushToast({ title: "安装失败", description: res.message, tone: "error" });
    }
  };

  const upgradeRuntime = () => {
    if (demoMode()) {
      env.set({
        ...env(),
        runtimeUpdateAvailable: false,
        runtimeVersion: {
          ...env().runtimeVersion,
          deviceBuildHash: env().runtimeVersion.bundledBuildHash,
          updateAvailable: false,
          reason: "已是最新（v1000041 · 99aabbcc）",
        },
      });
      pushToast({ title: "基础运行时已升级到最新版本 (演示)", tone: "success" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.setupEnvironment(
        selectedTarget(),
        JSON.stringify({ force: true, reinstallClean: false, preferSimulator: true }),
      ),
      { ok: false, message: "启动升级失败" },
    );
    if (!res.ok) {
      pushToast({ title: "升级失败", description: res.message, tone: "error" });
    }
  };

  const upgradeIoscache = () => {
    if (demoMode()) {
      env.set({
        ...env(),
        ioscacheUpdateAvailable: false,
        ioscacheVersion: {
          ...env().ioscacheVersion,
          deviceBuildHash: env().ioscacheVersion.bundledBuildHash,
          updateAvailable: false,
          reason: "已是最新",
        },
      });
      pushToast({ title: "ioscache 已升级到最新版本 (演示)", tone: "success" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.setupEnvironment(
        selectedTarget(),
        JSON.stringify({
          force: false,
          reinstallClean: false,
          upgradeIoscacheOnly: true,
          preferSimulator: true,
        }),
      ),
      { ok: false, message: "启动 ioscache 升级失败" },
    );
    if (!res.ok) {
      pushToast({ title: "升级 ioscache 失败", description: res.message, tone: "error" });
    }
  };

  const reinstallCleanEnvironment = () => {
    signMismatchModal.set({ open: false, deviceFp: "", localFp: "", reason: "" });
    if (demoMode()) {
      env.set({
        ...env(),
        deviceFingerprint: env().localCertFingerprint,
        signatureMismatch: false,
      });
      pushToast({ title: "已使用新签名重装基础环境 (演示)", tone: "success" });
      return;
    }
    if (!env().localIoscacheReady) {
      // Uninstalling removes ioscache too; it has to be regenerated from the iOS image
      // and installed before hmruntime / harmonios.
      pendingReinstallClean.set(true);
      refreshFirmwareCatalog();
      const hasImage =
        selectedLocalIpsw() !== null ||
        firmwareCatalog().some((fw) => Boolean(fw.downloadedPath || fw.localCacheReady));
      step.set(hasImage ? "firmware" : "download");
      pushToast({
        title: hasImage ? "请先在第 4 步生成 ioscache" : "请先下载镜像并生成 ioscache",
        description: "重装会卸载手机上的 ioscache。请先在本机生成 ioscache，完成后会回到「安装环境」继续卸载重装。",
        tone: "info",
      });
      return;
    }
    step.set("runtime");
    pendingReinstallClean.set(false);
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.setupEnvironment(
        selectedTarget(),
        JSON.stringify({ force: true, reinstallClean: true, preferSimulator: true }),
      ),
      { ok: false, message: "启动重装失败" },
    );
    if (!res.ok) {
      pushToast({ title: "重装失败", description: res.message, tone: "error" });
    }
  };

  const startDownloadFirmware = (fw: FirmwareCatalogItem, forceRedownload = false) => {
    if (demoMode()) {
      const partial = forceRedownload ? 0 : (fw.partialBytes ?? 0);
      if (forceRedownload) {
        firmwareCatalog.set(
          firmwareCatalog().map((item) =>
            item.id === fw.id
              ? { ...item, downloadedPath: null, downloadedBytes: 0, partialBytes: 0 }
              : item,
          ),
        );
      }
      if (partial > 0) {
        // Resuming from cancelled partial download completes in demo mode
        firmwareCatalog.set(
          firmwareCatalog().map((item) =>
            item.id === fw.id
              ? {
                  ...item,
                  downloadedPath: item.targetPath ?? "~/.harmonios-installer/downloads/iPhone14,8_27.0_24A437_Restore.ipsw",
                  downloadedBytes: 11_274_289_152,
                  partialBytes: 0,
                }
              : item,
          ),
        );
        job.set({
          ...job(),
          running: false,
          kind: "download-ipsw",
          stage: "iOS 镜像下载并校验完成",
          progress: 100,
          succeeded: true,
          error: null,
          downloadedBytes: 11_274_289_152,
          totalBytes: 11_274_289_152,
          speedBytesPerSec: 0,
          downloadPath: fw.targetPath ?? "~/.harmonios-installer/downloads/iPhone14,8_27.0_24A437_Restore.ipsw",
        });
        pushToast({ title: "镜像下载并校验完成 (演示)", tone: "success" });
        return;
      }
      // First press starts simulated active download so progress, speed, volume & cancel can be inspected
      job.set({
        ...job(),
        running: true,
        kind: "download-ipsw",
        stage: `正在下载 ${fw.filename}...`,
        progress: 28,
        succeeded: null,
        error: null,
        downloadedBytes: 3_156_800_000,
        totalBytes: 11_274_289_152,
        speedBytesPerSec: 48_500_000,
        downloadPath: fw.targetPath ?? "~/.harmonios-installer/downloads/iPhone14,8_27.0_24A437_Restore.ipsw",
      });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.downloadFirmware(
        JSON.stringify({
          ipswUrl: fw.ipswUrl,
          filename: fw.filename,
          downloadDir: fw.downloadDir ?? "",
          forceRedownload,
        }),
      ),
      { ok: false, message: "启动镜像下载失败" },
    );
    if (!res.ok) {
      pushToast({ title: "无法开始下载镜像", description: res.message, tone: "error" });
    } else if (forceRedownload) {
      refreshFirmwareCatalog();
    }
  };

  const deleteDownloadedFirmware = (fw: FirmwareCatalogItem) => {
    if (demoMode()) {
      firmwareCatalog.set(
        firmwareCatalog().map((item) =>
          item.id === fw.id
            ? { ...item, downloadedPath: null, downloadedBytes: 0, partialBytes: 0 }
            : item,
        ),
      );
      if (selectedLocalIpsw()?.path === fw.downloadedPath) {
        selectedLocalIpsw.set(null);
      }
      pushToast({ title: "已删除本地镜像 (演示)", tone: "info" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.deleteDownloadedFirmware(
        JSON.stringify({
          path: fw.downloadedPath ?? "",
          filename: fw.filename,
          downloadDir: fw.downloadDir ?? "",
        }),
      ),
      { ok: false, message: "删除本地镜像失败" },
    );
    if (res.ok) {
      if (selectedLocalIpsw()?.path && selectedLocalIpsw()?.path === fw.downloadedPath) {
        selectedLocalIpsw.set(null);
      }
      refreshFirmwareCatalog();
      pushToast({ title: res.message ?? "已删除本地镜像", tone: "info" });
    } else {
      pushToast({ title: "删除失败", description: res.message, tone: "error" });
    }
  };

  const copyDownloadUrl = (fw: FirmwareCatalogItem) => {
    if (!fw.ipswUrl) return;
    if (demoMode()) {
      pushToast({
        title: "已复制镜像下载链接 (演示)",
        description: "可用浏览器或下载工具下载完成后，在下方选择本地镜像导入",
        tone: "success",
      });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.copyToClipboard(fw.ipswUrl),
      { ok: false },
    );
    pushToast({
      title: res.ok ? "已复制镜像下载链接" : "复制失败",
      description: res.ok
        ? "可用浏览器或下载工具自行下载，完成后在下方选择本地 .ipsw 导入"
        : res.message,
      tone: res.ok ? "success" : "error",
    });
  };

  const cancelDownloadFirmware = () => {
    if (demoMode()) {
      const partial = job().downloadedBytes ?? 3_156_800_000;
      firmwareCatalog.set(
        firmwareCatalog().map((item) => ({
          ...item,
          partialBytes: partial,
        })),
      );
      job.set({
        ...job(),
        running: false,
        kind: "download-ipsw",
        stage: "已取消下载",
        succeeded: false,
        error: "已取消下载（已保留断点文件，可随时继续下载）",
        speedBytesPerSec: 0,
      });
      pushToast({ title: "已取消下载，断点已保留 (演示)", tone: "info" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.cancelDownload(),
      { ok: false, message: "取消下载失败" },
    );
    if (res.ok) {
      pushToast({ title: "正在取消下载…", tone: "info" });
    }
  };

  const installCatalogFirmware = (fw: FirmwareCatalogItem) => {
    if (demoMode()) {
      pushToast({
        title: `${fw.title} (${fw.build}) 已生成 ioscache (演示)`,
        tone: "success",
      });
      firmwareCatalog.set(
        firmwareCatalog().map((item) =>
          item.id === fw.id ? { ...item, ioscacheReady: true } : item,
        ),
      );
      env.set({ ...env(), localIoscacheReady: true });
      step.set("runtime");
      return;
    }
    const payload = fw.localCacheReady
      ? { useLocalCache: true, preferSimulator: true }
      : fw.downloadedPath
        ? { localPath: fw.downloadedPath, preferSimulator: true }
        : {
            ipswUrl: fw.ipswUrl,
            filename: fw.filename,
            preferSimulator: true,
          };
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.installFirmware(selectedTarget(), JSON.stringify(payload)),
      { ok: false, message: "启动生成 ioscache 失败" },
    );
    if (!res.ok) {
      pushToast({ title: "无法开始生成 ioscache", description: res.message, tone: "error" });
    }
  };

  const selectLocalFirmwareForDownloadStep = (rawPath: string) => {
    if (!rawPath) return;
    if (demoMode()) {
      selectedLocalIpsw.set({
        path: rawPath,
        productVersion: "27.0",
        buildVersion: "24A437",
        systemOsMember: "090-12345.dmg",
        rootfsMember: null,
        ramdiskMember: null,
        fileSize: 10_500_000_000,
      });
      pushToast({ title: "已选择本地镜像，可进入下一步生成 ioscache (演示)", tone: "success" });
      return;
    }
    if (rawPath.toLowerCase().endsWith(".ipsw")) {
      const inspected = safeJson<{ ok?: boolean; ipsw?: IpswSummary; error?: string }>(
        InstallerNative.inspectPackage(rawPath),
        { ok: false },
      );
      if (inspected.ok && inspected.ipsw) {
        selectedLocalIpsw.set(inspected.ipsw);
      } else {
        selectedLocalIpsw.set({
          path: rawPath,
          productVersion: "未知版本",
          buildVersion: "本地镜像",
          systemOsMember: null,
          rootfsMember: null,
          ramdiskMember: null,
          fileSize: 0,
        });
      }
    } else {
      selectedLocalIpsw.set({
        path: rawPath,
        productVersion: "本地镜像",
        buildVersion: rawPath.split(/[\\/]/).pop() || "image",
        systemOsMember: null,
        rootfsMember: null,
        ramdiskMember: null,
        fileSize: 0,
      });
    }
    pushToast({ title: "已选择本地镜像", description: "点击下一步即可生成 ioscache", tone: "success" });
  };

  const handleLocalFirmwarePath = (rawPath: string) => {
    if (!rawPath) return;
    if (demoMode()) {
      selectedLocalIpsw.set({
        path: rawPath,
        productVersion: "27.0",
        buildVersion: "24A437",
        systemOsMember: "090-12345.dmg",
        rootfsMember: null,
        ramdiskMember: null,
        fileSize: 10_500_000_000,
      });
      pushToast({ title: "本地镜像已生成 ioscache (演示)", tone: "success" });
      env.set({ ...env(), localIoscacheReady: true });
      step.set("runtime");
      return;
    }
    if (rawPath.toLowerCase().endsWith(".ipsw")) {
      const inspected = safeJson<{ ok?: boolean; ipsw?: IpswSummary; error?: string }>(
        InstallerNative.inspectPackage(rawPath),
        { ok: false },
      );
      if (inspected.ok && inspected.ipsw) {
        selectedLocalIpsw.set(inspected.ipsw);
      }
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.installFirmware(
        selectedTarget(),
        JSON.stringify({ localPath: rawPath, preferSimulator: true }),
      ),
      { ok: false, message: "启动本地镜像转换失败" },
    );
    if (!res.ok) {
      pushToast({ title: "镜像处理失败", description: res.message, tone: "error" });
    }
  };

  const pickLocalFirmware = () => {
    if (demoMode()) {
      selectLocalFirmwareForDownloadStep("/Users/demo/Downloads/iPhone14,8_27.0_24A437_Restore.ipsw");
      return;
    }
    const res = safeJson<{ ok?: boolean; cancelled?: boolean; paths?: string[]; error?: string }>(
      InstallerNative.pickFiles("firmware"),
      { ok: false, cancelled: true },
    );
    if (res.ok && res.paths && res.paths.length > 0) {
      selectLocalFirmwareForDownloadStep(res.paths[0]);
    } else if (!res.cancelled && res.error) {
      pushToast({ title: "无法打开文件浏览器", description: res.error, tone: "error" });
    }
  };

  const addPackagePaths = (paths: string[]) => {
    for (const raw of paths) {
      if (demoMode()) {
        const name = raw.split(/[\\/]/).pop() || "DroppedApp.ipa";
        const lower = name.toLowerCase();
        const newPkg: InspectedAppPackage = {
          sourcePath: raw,
          sourceKind: lower.endsWith(".app") ? "app" : lower.endsWith(".tipa") ? "tipa" : "ipa",
          name: name.replace(/\.(t?ipa|app)$/i, ""),
          bundleId: `demo.app.${name.toLowerCase().replace(/[^a-z0-9]/g, "")}`,
          version: "1.0",
          minimumOs: "27.0",
          executable: "AppBinary",
          sha256: "abcdef0123456789",
          architecture: "arm64",
          platform: "iOS",
          platformSupported: true,
          encrypted: false,
          sizeBytes: 2_400_000,
          sizeLabel: "2.3 MB",
          iconDataUri: null,
          warnings: [],
          blockers: [],
          installable: true,
        };
        queued.set([newPkg, ...queued().filter((p) => p.sourcePath !== newPkg.sourcePath)]);
        pushToast({ title: `已就绪：${newPkg.name}`, tone: "success" });
        continue;
      }

      const res = safeJson<{
        ok?: boolean;
        kind?: string;
        package?: InspectedAppPackage;
        ipsw?: IpswSummary;
        error?: string;
      }>(InstallerNative.inspectPackage(raw), { ok: false, error: "解析失败" });

      if (!res.ok) {
        pushToast({ title: "无法解析安装包", description: res.error, tone: "error" });
        continue;
      }
      if (res.kind === "ipsw" && res.ipsw) {
        selectedLocalIpsw.set(res.ipsw);
        refreshFirmwareCatalog();
        step.set("firmware");
        pushToast({
          title: "已识别 iOS 镜像",
          description: "已切换到第 4 步「生成缓存」，点击「生成 ioscache」开始处理",
          tone: "info",
        });
      } else if (res.package) {
        const pkg = res.package;
        queued.set([pkg, ...queued().filter((p) => p.sourcePath !== pkg.sourcePath)]);
        if (!pkg.installable) {
          pushToast({
            title: `无法安装：${pkg.name}`,
            description: pkg.blockers[0],
            tone: "error",
          });
        }
      }
    }
  };

  const pickAppFiles = () => {
    if (demoMode()) {
      addPackagePaths(["/Users/demo/Downloads/DemoSwiftUI.ipa"]);
      return;
    }
    const res = safeJson<{ ok?: boolean; cancelled?: boolean; paths?: string[]; error?: string }>(
      InstallerNative.pickFiles("app"),
      { ok: false, cancelled: true },
    );
    if (res.ok && res.paths && res.paths.length > 0) {
      addPackagePaths(res.paths);
    } else if (!res.cancelled && res.error) {
      pushToast({ title: "无法打开文件浏览器", description: res.error, tone: "error" });
    }
  };

  const installQueued = (pkg: InspectedAppPackage) => {
    if (demoMode()) {
      const nextApp: InstalledGuestApp = {
        name: pkg.name,
        bundleId: pkg.bundleId,
        moduleName: `guest_${pkg.name.toLowerCase().replace(/[^a-z0-9]/g, "_")}_demo`,
        abilityName: "Guest_demoAbility",
        version: pkg.version,
      };
      env.set({
        ...env(),
        installedApps: [
          nextApp,
          ...env().installedApps.filter((a) => a.bundleId !== nextApp.bundleId),
        ],
      });
      queued.set(queued().filter((p) => p.sourcePath !== pkg.sourcePath));
      pushToast({ title: `已安装并打开 ${pkg.name} (演示)`, tone: "success" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.installPackage(
        selectedTarget(),
        pkg.sourcePath,
        JSON.stringify({ launchAfter: true }),
      ),
      { ok: false, message: "启动安装失败" },
    );
    if (!res.ok) {
      pushToast({ title: "安装失败", description: res.message, tone: "error" });
    }
  };

  const launchInstalled = (app: InstalledGuestApp) => {
    if (demoMode()) {
      pushToast({ title: `正在手机上打开 ${app.name} (演示)`, tone: "success" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.launchApp(selectedTarget(), app.moduleName, app.abilityName),
      { ok: false },
    );
    pushToast({
      title: res.ok ? `已启动 ${app.name}` : "启动失败",
      description: res.ok ? undefined : res.message,
      tone: res.ok ? "success" : "error",
    });
  };

  const uninstallInstalled = (app: InstalledGuestApp) => {
    if (demoMode()) {
      env.set({
        ...env(),
        installedApps: env().installedApps.filter((a) => a.moduleName !== app.moduleName),
      });
      pushToast({ title: `已卸载 ${app.name}`, tone: "info" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.uninstallApp(selectedTarget(), app.moduleName),
      { ok: false },
    );
    pushToast({
      title: res.ok ? `已卸载 ${app.name}` : "卸载失败",
      description: res.ok ? undefined : res.message,
      tone: res.ok ? "success" : "error",
    });
    refreshEnvironment();
  };

  // Initial device scan & data directory info
  effect(() => {
    scanDevices();
    refreshDataDirInfo();
  });

  // Auto-scroll logs drawer to bottom whenever opened or new log lines arrive
  effect(() => {
    const open = showLogsDrawer();
    const count = job().logs.length;
    if (open && count > 0) {
      const t = setTimeout(() => scrollLogsToBottom(false), 30);
      cleanup(() => clearTimeout(t));
    }
  });

  // Poll background job progress & auto-advance after Step 3 verification succeeds
  let wasRunning = false;
  let lastJobKind = "";
  effect(() => {
    const id = setInterval(() => {
      if (demoMode()) return;
      const st = safeJson<JobStatus>(InstallerNative.getJobStatus(), job());
      job.set(st);
      if (st.running) {
        wasRunning = true;
        lastJobKind = st.kind;
      } else if (wasRunning) {
        wasRunning = false;
        refreshEnvironment();
        if (st.succeeded) {
          pushToast({ title: st.stage || "操作完成", tone: "success" });
          if (lastJobKind === "download-ipsw") {
            refreshFirmwareCatalog();
          } else if (lastJobKind === "migrate-data-dir") {
            dataDirModal.set({
              open: false,
              oldDir: "",
              newDir: "",
              existingBytes: 0,
              existingItems: 0,
            });
            refreshDataDirInfo();
            refreshFirmwareCatalog();
            const savedSig = safeJson<SavedSigningConfig>(
              InstallerNative.getSigningConfig(env().deviceUdid || ""),
              signing(),
            );
            signing.set(savedSig);
          } else if (lastJobKind === "install-firmware") {
            // Step 4 only prepared ioscache locally -> continue with step 5
            step.set("runtime");
          } else if (lastJobKind === "setup") {
            step.set("install");
          } else if (lastJobKind === "install-app") {
            queued.set([]);
          } else if (lastJobKind === "huawei-auto-sign" && env().signatureMismatch) {
            signMismatchModal.set({
              open: true,
              deviceFp: env().deviceFingerprint,
              localFp: env().localCertFingerprint,
              reason: "刚刚签发的新证书与手机上已安装的 Harmonios 环境签名不同。",
            });
          }
        } else if (st.error) {
          if (lastJobKind === "download-ipsw") {
            refreshFirmwareCatalog();
            const isCancelled = st.error.includes("已取消");
            pushToast({
              title: isCancelled ? "已取消下载" : st.stage || "下载失败",
              description: st.error,
              tone: isCancelled ? "info" : "error",
            });
          } else {
            const resObj = (st.result ?? null) as {
              signMismatch?: boolean;
              deviceFingerprint?: string;
              localCertFingerprint?: string;
            } | null;
            const isMismatch =
              Boolean(resObj?.signMismatch) ||
              st.error.includes("9568332") ||
              st.error.toLowerCase().includes("sign info inconsistent");
            if (isMismatch) {
              signMismatchModal.set({
                open: true,
                deviceFp: resObj?.deviceFingerprint || env().deviceFingerprint,
                localFp: resObj?.localCertFingerprint || env().localCertFingerprint,
                reason:
                  "设备拒绝安装（code:9568332），因为当前证书与手机已有 Harmonios 环境签名不一致。",
              });
            } else {
              pushToast({ title: st.stage || "执行失败", description: st.error, tone: "error" });
            }
          }
        }
      }
    }, 600);
    cleanup(() => clearInterval(id));
  });

  const stepIndex = (id: InstallerStep) => STEPS.findIndex((s) => s.id === id);

  const canJumpTo = (targetStep: InstallerStep) => {
    if (targetStep === "device") return true;
    return Boolean(selectedTarget());
  };

  const titleBarContent = () => (
    <View
      style={{ height: (hasWindow ? titleBar().height : 0) || 44 }}
      class="flex-1 flex-row items-center justify-between px-3 gap-3"
    >
      <View class="flex-row items-center gap-4">
        <Text class="text-sm font-semibold text-foreground">Harmonios Installer</Text>

        {/* Minimal 4-step indicator */}
        <View class="flex-row items-center gap-1">
          <Each of={STEPS}>
            {(item) => {
              const s = item();
              return (
                <Button
                  testID={`step-nav-${s.id}`}
                  disabled={!canJumpTo(s.id)}
                  onPress={() => {
                    if (canJumpTo(s.id)) {
                      if (s.id === "download" || s.id === "firmware") {
                        refreshFirmwareCatalog();
                      }
                      step.set(s.id);
                    }
                  }}
                  style={{
                    paddingHorizontal: 6,
                    paddingVertical: 4,
                    borderRadius: 6,
                    backgroundColor: step() === s.id ? colors.inset : "transparent",
                  }}
                >
                  <View class="flex-row items-center gap-1.5">
                    <Text
                      style={{
                        fontSize: 11,
                        fontWeight:
                          step() === s.id || stepIndex(s.id) < stepIndex(step())
                            ? "600"
                            : "400",
                        color:
                          step() === s.id
                            ? colors.accent
                            : stepIndex(s.id) < stepIndex(step())
                              ? colors.up
                              : colors.muted,
                      }}
                    >
                      {s.num}. {s.label}
                    </Text>
                  </View>
                </Button>
              );
            }}
          </Each>
        </View>
      </View>

      <View class="flex-row items-center gap-1.5">
        <If when={Boolean(selectedTarget())}>
          <GButton
            testID="btn-switch-device"
            label={env().deviceModel || selectedTarget()}
            icon="mobile"
            variant="ghost"
            size="sm"
            onPress={() => {
              step.set("device");
              scanDevices();
            }}
          />
        </If>
        <GIconButton
          testID="btn-change-data-dir-header"
          icon="folder"
          label="修改数据目录"
          on={dataDirInfo().isCustom}
          onPress={chooseNewDataDir}
        />
        <GIconButton
          testID="btn-toggle-logs"
          icon="terminal"
          label="运行日志"
          on={showLogsDrawer()}
          onPress={() => setLogsDrawerOpen(!showLogsDrawer())}
        />
        <GIconButton
          testID="btn-toggle-theme"
          icon={isDark() ? "sun" : "moon"}
          label={isDark() ? "浅色模式" : "深色模式"}
          onPress={toggleAppearance}
        />
        <GIconButton
          testID="btn-about"
          icon="info"
          label="关于"
          on={showAboutModal()}
          onPress={() => showAboutModal.set(true)}
        />
      </View>
    </View>
  );

  const renderBody = () => (
    <View class="flex-1 bg-background">
      <If
        when={hasWindow}
        else={
          <View class="border-b border-line bg-background flex-row items-center">
            {titleBarContent()}
          </View>
        }
      >
        <WindowTitleBar class="border-b border-line bg-background">
          {titleBarContent()}
        </WindowTitleBar>
      </If>

      <View
        ref={(el) => {
          bodySplitRef = el;
        }}
        class="flex-1"
      >
        <ResizablePanelGroup axis="vertical" class="flex-1" {...resizableHandleLook("vertical")}>
          <ResizablePanel minSize={200} class="flex-1">
            <View class="flex-1">
              <If when={step() === "device"}>
          <StepDevice
            devices={devices}
            scanning={scanning}
            onRefresh={scanDevices}
            onSelectDevice={selectDevice}
            onConnectAddress={connectAddress}
            onEnterDemo={enterDemo}
          />
        </If>

        <If when={step() === "environment"}>
          <StepEnvironment
            env={env}
            signing={signing}
            signingProfiles={signingProfiles}
            profile={profile}
            huaweiAuth={huaweiAuth}
            job={job}
            generatedCsrPath={generatedCsrPath}
            forceExpandSigning={forceExpandSigning}
            onRefresh={() => refreshEnvironment()}
            onCopyUdid={copyUdid}
            onCopyAuthUrl={copyAuthUrl}
            onOpenExternal={openExternal}
            onStartHuaweiAutoSign={startHuaweiAutoSign}
            onCancelHuaweiAutoSign={cancelHuaweiAutoSign}
            onLogoutHuaweiAccount={logoutHuaweiAccount}
            onSelectSigningProfile={selectSigningProfile}
            onGenerateKeyAndCsr={generateKeyAndCsr}
            onPickSigningFiles={pickSigningFiles}
            onImportSigningPaths={importSigningPaths}
            onSaveSigningPassword={saveSigningPassword}
            onGoFirmware={() => {
              refreshFirmwareCatalog();
              step.set("download");
            }}
            onGoInstall={() => step.set("install")}
          />
        </If>

        <If when={step() === "download"}>
          <StepDownload
            catalog={firmwareCatalog}
            selectedLocalIpsw={selectedLocalIpsw}
            job={job}
            onStartDownload={(fw) => startDownloadFirmware(fw, false)}
            onRedownload={(fw) => startDownloadFirmware(fw, true)}
            onDeleteLocalDownload={deleteDownloadedFirmware}
            onCancelDownload={cancelDownloadFirmware}
            onCopyDownloadUrl={copyDownloadUrl}
            onOpenDownloadDir={openExternal}
            onChangeDataDir={chooseNewDataDir}
            onPickLocalFirmware={pickLocalFirmware}
            onDropLocalFirmware={selectLocalFirmwareForDownloadStep}
            onNextToBuildCache={() => {
              refreshFirmwareCatalog();
              step.set("firmware");
            }}
            onSkipToRuntime={() => step.set("runtime")}
            canProceedToBuild={() =>
              selectedLocalIpsw() !== null ||
              firmwareCatalog().some((fw) => Boolean(fw.downloadedPath || fw.localCacheReady))
            }
            canSkipToRuntime={() => Boolean(env().localIoscacheReady)}
          />
        </If>

        <If when={step() === "firmware"}>
          <StepFirmware
            catalog={firmwareCatalog}
            selectedLocalIpsw={selectedLocalIpsw}
            job={job}
            onGenerateFromCatalog={installCatalogFirmware}
            onGenerateFromLocal={handleLocalFirmwarePath}
            onBackToDownload={() => {
              refreshFirmwareCatalog();
              step.set("download");
            }}
            onSkipToRuntime={() => step.set("runtime")}
            canSkip={() => Boolean(env().localIoscacheReady)}
          />
        </If>

        <If when={step() === "runtime"}>
          <StepRuntime
            env={env}
            job={job}
            pendingReinstallClean={pendingReinstallClean}
            onRefresh={() => refreshEnvironment()}
            onInstallEnvironment={installBaseRuntime}
            onUpgradeRuntime={upgradeRuntime}
            onUpgradeIoscache={upgradeIoscache}
            onReinstallCleanEnvironment={reinstallCleanEnvironment}
            onGoSigning={() => {
              forceExpandSigning.set(true);
              step.set("environment");
            }}
            onGoFirmware={() => {
              refreshFirmwareCatalog();
              const hasImage =
                selectedLocalIpsw() !== null ||
                firmwareCatalog().some((fw) => Boolean(fw.downloadedPath || fw.localCacheReady));
              step.set(hasImage ? "firmware" : "download");
            }}
            onGoInstall={() => step.set("install")}
            onOpenLogs={() => setLogsDrawerOpen(true)}
          />
        </If>

        <If when={step() === "install"}>
          <StepInstallMain
            queued={queued}
            installed={() => env().installedApps}
            job={job}
            envReady={() => {
              const e = env();
              const hasDev = (id: string) => e.deviceChecks.find((c) => c.id === id)?.ok ?? false;
              const signingOk = e.hostChecks.find((c) => c.id === "signing-material")?.ok ?? false;
              return (
                signingOk &&
                !e.signatureMismatch &&
                (e.ioscacheVersion?.installed || hasDev("dev-ioscache")) &&
                hasDev("dev-launcher") &&
                hasDev("dev-runtime")
              );
            }}
            onGoRuntime={() => step.set("runtime")}
            onOpenLogs={() => setLogsDrawerOpen(true)}
            onPickAppFiles={pickAppFiles}
            onAddPaths={addPackagePaths}
            onRemoveQueued={(src) => queued.set(queued().filter((p) => p.sourcePath !== src))}
            onInstallQueued={installQueued}
            onLaunchInstalled={launchInstalled}
            onUninstallInstalled={uninstallInstalled}
          />
        </If>
            </View>
          </ResizablePanel>

          {/* Resizable animated logs drawer with timestamps, level badges, highlighting & auto-scroll */}
          <ResizablePanel
            visible={showLogsDrawer()}
            fixed
            size={logsHeight()}
            minSize={110}
            maxSize={420}
            onResize={(e) => logsHeight.set(e.size)}
            class="bg-inset"
          >
            <View class="flex-1 px-4 pt-2.5 pb-2 gap-2">
              <View class="flex-row items-center justify-between">
                <View class="flex-row items-center gap-2">
                  <Icon name="terminal" size={13} tint={colors.accent} />
                  <Text class="text-xs font-semibold text-foreground">
                    运行日志（{job().logs.length}）
                  </Text>
                  <Text class="text-[10px] text-muted-foreground">拖拽顶部边框可调节高度</Text>
                </View>
                <View class="flex-row items-center gap-1">
                  <GButton
                    testID="btn-logs-bottom"
                    label="回到底部"
                    variant="ghost"
                    size="xs"
                    onPress={() => scrollLogsToBottom(true)}
                  />
                  <GButton
                    label="清空"
                    variant="ghost"
                    size="xs"
                    onPress={() => {
                      if (!demoMode()) InstallerNative.clearLogs();
                      job.set({ ...job(), logs: [] });
                    }}
                  />
                  <GIconButton
                    icon="close"
                    label="关闭日志"
                    onPress={() => setLogsDrawerOpen(false)}
                  />
                </View>
              </View>
              <Scroll
                ref={(el) => {
                  logScrollRef = el;
                }}
                class="flex-1"
                contentClass="gap-1 pb-8"
              >
                <If
                  when={job().logs.length > 0}
                  else={
                    <Text class="text-[11px] text-muted-foreground font-mono">
                      暂无日志输出
                    </Text>
                  }
                >
                  <Each of={job().logs}>
                    {(line) => {
                      const l = line();
                      const isErr =
                        l.level === "error" ||
                        l.message.includes("失败") ||
                        l.message.includes("error:") ||
                        l.message.includes("Error:");
                      const isWarn = !isErr && l.level === "warn";
                      const isSuccess =
                        !isErr &&
                        !isWarn &&
                        (l.message.includes("完成") ||
                          l.message.includes("成功") ||
                          l.message.includes("已就绪") ||
                          l.message.includes("verified"));
                      const badgeBg = isErr
                        ? tints.danger
                        : isWarn
                          ? tints.warn
                          : isSuccess
                            ? tints.up
                            : colors.raised;
                      const badgeFg = isErr
                        ? colors.danger
                        : isWarn
                          ? colors.warn
                          : isSuccess
                            ? colors.up
                            : colors.muted;
                      const badgeText = isErr ? "ERR" : isWarn ? "WARN" : isSuccess ? "OK" : "INFO";
                      const msgColor = isErr
                        ? colors.danger
                        : isWarn
                          ? colors.warn
                          : isSuccess
                            ? colors.up
                            : colors.text;
                      return (
                        <View
                          class="flex-row items-start gap-2 px-2 py-1 rounded"
                          style={{
                            backgroundColor: isErr
                              ? tints.danger
                              : isWarn
                                ? tints.warn
                                : "transparent",
                          }}
                        >
                          <Text
                            class="text-[11px] font-mono"
                            style={{ color: colors.faint, fontVariant: ["tabular-nums"] }}
                          >
                            {l.ts}
                          </Text>
                          <View
                            style={{
                              paddingHorizontal: 5,
                              paddingVertical: 1,
                              borderRadius: 4,
                              backgroundColor: badgeBg,
                            }}
                          >
                            <Text
                              style={{
                                fontSize: 9,
                                fontWeight: "700",
                                color: badgeFg,
                                fontVariant: ["tabular-nums"],
                              }}
                            >
                              {badgeText}
                            </Text>
                          </View>
                          <Text
                            class="text-[11px] font-mono flex-1"
                            style={{ color: msgColor }}
                          >
                            {l.message}
                          </Text>
                        </View>
                      );
                    }}
                  </Each>
                </If>
              </Scroll>
            </View>
          </ResizablePanel>
        </ResizablePanelGroup>
      </View>

      {/* Signature mismatch recovery modal dialog */}
      <If when={signMismatchModal().open}>
        <View
          style={{
            position: "absolute",
            top: 0,
            left: 0,
            right: 0,
            bottom: 0,
            backgroundColor: "rgba(0,0,0,0.48)",
            alignItems: "center",
            justifyContent: "center",
            padding: 24,
          }}
        >
          <View
            class="w-full max-w-[460px] rounded-2xl border border-line p-5 gap-4"
            style={{ borderCurve: "continuous", backgroundColor: colors.surface }}
          >
            <View class="gap-1.5">
              <Text class="text-base font-bold text-foreground">
                签名发生变化，需要重新安装环境或切换已有证书
              </Text>
              <Text class="text-xs text-muted-foreground">
                {signMismatchModal().reason ||
                  "当前使用的签名证书与手机上已安装的 Harmonios 环境签名不一致。"}
              </Text>
            </View>

            <If when={Boolean(signMismatchModal().deviceFp || signMismatchModal().localFp)}>
              <View class="rounded-lg bg-inset px-3 py-2.5 gap-1">
                <Text class="text-[11px] font-mono text-muted-foreground">
                  手机已有签名：
                  {signMismatchModal().deviceFp
                    ? `${signMismatchModal().deviceFp.slice(0, 12)}...${signMismatchModal().deviceFp.slice(-8)}`
                    : "未知"}
                </Text>
                <Text class="text-[11px] font-mono text-muted-foreground">
                  当前本地证书：
                  {signMismatchModal().localFp
                    ? `${signMismatchModal().localFp.slice(0, 12)}...${signMismatchModal().localFp.slice(-8)}`
                    : "未知"}
                </Text>
              </View>
            </If>

            <Text class="text-xs text-muted-foreground">
              推荐先「选择已有证书」切回与手机匹配的旧证书以保留已安装的 iOS 应用；如果原证书已丢失，可点击「卸载并重装环境」使用新证书重建基础运行时（会清除手机上旧签名安装的 iOS 应用）。
            </Text>

            <View class="flex-row items-center justify-end gap-2 pt-1 flex-wrap">
              <GButton
                testID="btn-modal-dismiss"
                label="取消"
                variant="ghost"
                size="sm"
                onPress={() =>
                  signMismatchModal.set({ open: false, deviceFp: "", localFp: "", reason: "" })
                }
              />
              <GButton
                testID="btn-modal-choose-existing"
                label="选择已有证书"
                variant="secondary"
                size="sm"
                onPress={() => {
                  signMismatchModal.set({ open: false, deviceFp: "", localFp: "", reason: "" });
                  forceExpandSigning.set(true);
                  step.set("environment");
                }}
              />
              <GButton
                testID="btn-modal-reinstall-env"
                label="卸载并重装环境"
                variant="primary"
                size="sm"
                onPress={reinstallCleanEnvironment}
              />
            </View>
          </View>
        </View>
      </If>

      {/* Data Directory Migration Confirmation Modal */}
      <If when={dataDirModal().open || (job().running && job().kind === "migrate-data-dir")}>
        <View
          testID="modal-data-dir-migrate"
          style={{
            position: "absolute",
            top: 0,
            left: 0,
            right: 0,
            bottom: 0,
            backgroundColor: "rgba(0,0,0,0.48)",
            alignItems: "center",
            justifyContent: "center",
            padding: 24,
          }}
        >
          <View
            style={{
              width: "100%",
              maxWidth: 480,
              backgroundColor: colors.background,
              borderRadius: 14,
              borderWidth: 1,
              borderColor: colors.line,
              padding: 20,
              gap: 14,
            }}
          >
            <View class="gap-1">
              <Text class="text-base font-bold text-foreground">
                {job().running && job().kind === "migrate-data-dir"
                  ? "正在迁移数据文件..."
                  : "修改数据存储目录"}
              </Text>
              <Text class="text-xs text-muted-foreground">
                镜像、ioscache 系统缓存、数据包与签名文件都将保存在新目录中（推荐选择非系统盘如 D 盘）。
              </Text>
            </View>

            <View class="p-3 rounded-lg bg-inset gap-1.5">
              <Text class="text-[11px] text-muted-foreground font-mono">
                原目录：{dataDirModal().oldDir || dataDirInfo().dataDir}
                {dataDirModal().existingBytes > 0
                  ? `（已有 ${formatDataBytes(dataDirModal().existingBytes)}）`
                  : "（当前为空）"}
              </Text>
              <Text class="text-[11px] text-foreground font-mono">
                新目录：{dataDirModal().newDir}
              </Text>
            </View>

            <If when={job().running && job().kind === "migrate-data-dir"}>
              <View class="gap-1.5">
                <View class="flex-row items-center justify-between">
                  <Text class="text-xs text-foreground">{job().stage}</Text>
                  <Text class="text-xs font-mono text-muted-foreground">{job().progress}%</Text>
                </View>
                <GProgress value={job().progress / 100} height={8} />
              </View>
            </If>

            <If when={!(job().running && job().kind === "migrate-data-dir")}>
              <View class="gap-3">
                <Text class="text-xs text-foreground">
                  是否将原目录中已有的数据文件（已下载的 iOS 镜像、缓存与签名配置）移动到新目录？
                </Text>
                <View class="flex-row items-center justify-end gap-2 pt-1 flex-wrap">
                  <GButton
                    testID="btn-migrate-data-dir-cancel"
                    label="取消"
                    variant="ghost"
                    size="sm"
                    onPress={() =>
                      dataDirModal.set({
                        open: false,
                        oldDir: "",
                        newDir: "",
                        existingBytes: 0,
                        existingItems: 0,
                      })
                    }
                  />
                  <GButton
                    testID="btn-migrate-data-dir-switch"
                    label="仅切换，不移动"
                    variant="secondary"
                    size="sm"
                    onPress={() => confirmChangeDataDir(false)}
                  />
                  <GButton
                    testID="btn-migrate-data-dir-move"
                    label="移动原数据并切换"
                    variant="primary"
                    size="sm"
                    onPress={() => confirmChangeDataDir(true)}
                  />
                </View>
              </View>
            </If>
          </View>
        </View>
      </If>

      {/* About Modal */}
      <If when={showAboutModal()}>
        <View
          testID="modal-about"
          style={{
            position: "absolute",
            top: 0,
            left: 0,
            right: 0,
            bottom: 0,
            backgroundColor: "rgba(0,0,0,0.48)",
            alignItems: "center",
            justifyContent: "center",
            padding: 24,
          }}
        >
          <View
            style={{
              width: "100%",
              maxWidth: 400,
              backgroundColor: colors.background,
              borderRadius: 14,
              borderWidth: 1,
              borderColor: colors.line,
              padding: 20,
              gap: 14,
            }}
          >
            <View class="gap-1">
              <Text class="text-base font-bold text-foreground">关于 Harmonios Installer</Text>
              <Text class="text-xs text-muted-foreground">果易通桌面安装器</Text>
            </View>

            <View class="p-3 rounded-lg bg-inset gap-2">
              <View class="flex-row items-center justify-between">
                <Text class="text-xs text-muted-foreground">GitHub</Text>
                <Text class="text-xs font-semibold text-foreground">@oboard</Text>
              </View>
              <View class="flex-row items-center justify-between">
                <Text class="text-xs text-muted-foreground">主页</Text>
                <Text class="text-xs font-mono text-muted-foreground">https://github.com/oboard</Text>
              </View>
            </View>

            <View class="flex-row items-center justify-end gap-2 pt-1">
              <GButton
                testID="btn-about-close"
                label="关闭"
                variant="ghost"
                size="sm"
                onPress={() => showAboutModal.set(false)}
              />
              <GButton
                testID="btn-about-github"
                label="打开 GitHub"
                icon="external-link"
                variant="primary"
                size="sm"
                onPress={() => openExternal("https://github.com/oboard")}
              />
            </View>
          </View>
        </View>
      </If>

      <GToaster />
    </View>
  );

  if (hasWindow) {
    return (
      <Window
        id="main"
        title="Harmonios Installer"
        defaultSize={{ width: 840, height: 640 }}
        minSize={{ width: 660, height: 500 }}
        titleBar={{ style: "hidden", height: 44 }}
      >
        {renderBody()}
      </Window>
    );
  }
  return renderBody();
}

mount(App);
