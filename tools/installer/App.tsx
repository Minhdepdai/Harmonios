import { Text, View, cleanup, effect, mount, signal } from "nsh";
import {
  ResizablePanel,
  ResizablePanelGroup,
  TitleBar as WindowTitleBar,
  Toolbar,
  ToolbarGroup,
  ToolbarSeparator,
} from "nsh/base";
import { Window, isAvailable as hasWindow, titleBar } from "nsh/desktop";
import { InstallerNative } from "harmonios-installer-native";
import { AppsInstallTab } from "./src/components/AppsInstallTab";
import { DeviceWizard } from "./src/components/DeviceWizard";
import { EnvironmentTab } from "./src/components/EnvironmentTab";
import { FirmwareTab } from "./src/components/FirmwareTab";
import { SigningLogsTab } from "./src/components/SigningLogsTab";
import { Icon, type IconName } from "./src/icons";
import {
  createDemoEnvironment,
  createDemoQueue,
  createDemoSigning,
  type DeviceInfo,
  type EnvironmentReport,
  type InspectedAppPackage,
  type InstalledGuestApp,
  type InstallerTabId,
  type IpswSummary,
  type JobStatus,
  type ProfileInspection,
  type SavedSigningConfig,
} from "./src/types";
import {
  GBadge,
  GButton,
  GLogo,
  GTabs,
  GToaster,
  colors,
  isDark,
  pushToast,
  resizableHandleLook,
  toggleAppearance,
} from "./src/ui";

const TABS: { id: InstallerTabId; label: string; icon: IconName }[] = [
  { id: "setup", label: "Setup & Check", icon: "activity" },
  { id: "apps", label: "Install IPA / .app", icon: "apps" },
  { id: "firmware", label: "iOS Firmware", icon: "cpu" },
  { id: "signing", label: "Signing & Logs", icon: "sliders" },
];

function safeJson<T>(raw: string, fallback: T): T {
  try {
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

export function App() {
  const screen = signal<"wizard" | "main">("wizard");
  const demoMode = signal(false);
  const activeTab = signal<InstallerTabId>("setup");
  const sidebarOpen = signal(true);

  const devices = signal<DeviceInfo[]>([]);
  const hdcPath = signal("auto-detect");
  const scanning = signal(false);
  const wizardStatus = signal("");

  const selectedTarget = signal("");
  const env = signal<EnvironmentReport>(createDemoEnvironment());
  const queued = signal<InspectedAppPackage[]>([]);
  const ipswInfo = signal<IpswSummary | null>(null);
  const preferSimulator = signal(true);

  const signing = signal<SavedSigningConfig>(createDemoSigning());
  const profile = signal<ProfileInspection | null>(null);

  const job = signal<JobStatus>({
    running: false,
    kind: "idle",
    stage: "Ready",
    progress: 0,
    succeeded: null,
    error: null,
    result: null,
    logs: [],
  });

  const scanDevices = () => {
    scanning.set(true);
    wizardStatus.set("Scanning USB and wireless HarmonyOS devices...");
    try {
      const resp = safeJson<{ hdcPath?: string; devices?: DeviceInfo[] }>(
        InstallerNative.listDevices(),
        { hdcPath: "hdc", devices: [] },
      );
      hdcPath.set(resp.hdcPath || "hdc");
      const list = resp.devices ?? [];
      devices.set(list);
      wizardStatus.set(
        list.length > 0
          ? `Detected ${list.length} HarmonyOS device${list.length > 1 ? "s" : ""}. Click Manage to begin.`
          : "No HarmonyOS devices found via HDC. Plug in via USB or connect wirelessly below.",
      );
    } catch (err) {
      wizardStatus.set(`HDC error: ${String(err)}`);
    } finally {
      scanning.set(false);
    }
  };

  const connectAddress = (addr: string) => {
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.connectAddress(addr),
      { ok: false, message: "invalid response" },
    );
    pushToast({
      title: res.ok ? `Connected ${addr}` : `Connection failed`,
      description: res.message,
      tone: res.ok ? "success" : "error",
    });
    scanDevices();
  };

  const refreshEnvironment = (target?: string) => {
    const t = target ?? selectedTarget();
    if (demoMode() || !t) return;
    const rep = safeJson<EnvironmentReport>(
      InstallerNative.checkEnvironment(t),
      env(),
    );
    env.set(rep);
    const sigResp = safeJson<{ config?: SavedSigningConfig; profile?: ProfileInspection | null }>(
      InstallerNative.getSigningConfig(rep.deviceUdid || ""),
      {},
    );
    if (sigResp.config) signing.set(sigResp.config);
    profile.set(sigResp.profile ?? rep.profile ?? null);
  };

  const enterDevice = (dev: DeviceInfo) => {
    demoMode.set(false);
    selectedTarget.set(dev.target);
    screen.set("main");
    activeTab.set("setup");
    refreshEnvironment(dev.target);
    pushToast({
      title: `Selected ${dev.model}`,
      description: `${dev.target} · ${dev.osVersion}`,
      tone: "info",
    });
  };

  const enterDemo = () => {
    demoMode.set(true);
    selectedTarget.set("demo");
    const demoEnv = createDemoEnvironment();
    env.set(demoEnv);
    queued.set(createDemoQueue());
    signing.set(createDemoSigning());
    profile.set(demoEnv.profile);
    job.set({
      running: false,
      kind: "idle",
      stage: "Demo Mode Ready",
      progress: 100,
      succeeded: true,
      error: null,
      result: null,
      logs: [
        { seq: 1, ts: "23:45:01", level: "info", message: "Loaded zero-DevEco standalone toolchain (Pure-Rust ELF64 + hap-sign-tool)" },
        { seq: 2, ts: "23:45:02", level: "info", message: "Connected MRT-AL10 (Demo) · UDID authorized in debug.p7b" },
      ],
    });
    screen.set("main");
    activeTab.set("setup");
  };

  const addPackagePaths = (paths: string[]) => {
    for (const raw of paths) {
      if (demoMode()) {
        const name = raw.split("/").pop() || "DroppedApp.ipa";
        const newPkg: InspectedAppPackage = {
          sourcePath: raw,
          sourceKind: name.endsWith(".app") ? "app" : "ipa",
          name: name.replace(/\.(ipa|app)$/i, ""),
          bundleId: `demo.dropped.${name.toLowerCase().replace(/[^a-z0-9]/g, "")}`,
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
        pushToast({ title: `Inspected ${newPkg.name}`, description: "Ready to install (Demo)", tone: "success" });
        continue;
      }

      const res = safeJson<{
        ok?: boolean;
        kind?: string;
        package?: InspectedAppPackage;
        ipsw?: IpswSummary;
        error?: string;
      }>(InstallerNative.inspectPackage(raw), { ok: false, error: "Invalid native response" });

      if (!res.ok) {
        pushToast({ title: "Inspection failed", description: res.error, tone: "error" });
        continue;
      }
      if (res.kind === "ipsw" && res.ipsw) {
        ipswInfo.set(res.ipsw);
        activeTab.set("firmware");
        pushToast({
          title: `IPSW iOS ${res.ipsw.productVersion} (${res.ipsw.buildVersion})`,
          description: "Opened in iOS Firmware tab",
          tone: "info",
        });
      } else if (res.package) {
        const pkg = res.package;
        queued.set([pkg, ...queued().filter((p) => p.sourcePath !== pkg.sourcePath)]);
        pushToast({
          title: pkg.installable ? `Ready: ${pkg.name}` : `Blocked: ${pkg.name}`,
          description: pkg.installable ? `${pkg.bundleId} · ${pkg.sizeLabel}` : pkg.blockers[0],
          tone: pkg.installable ? "success" : "error",
        });
      }
    }
  };

  const runSetup = (force: boolean) => {
    if (demoMode()) {
      pushToast({ title: "Base environment verified (Demo)", tone: "success" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.setupEnvironment(
        selectedTarget(),
        JSON.stringify({ force, preferSimulator: preferSimulator() }),
      ),
      { ok: false, message: "unknown error" },
    );
    pushToast({
      title: res.ok ? "Environment setup started" : "Setup could not start",
      description: res.message,
      tone: res.ok ? "info" : "error",
    });
  };

  const installQueued = (pkg: InspectedAppPackage, launchAfter: boolean) => {
    if (demoMode()) {
      const next: InstalledGuestApp = {
        name: pkg.name,
        bundleId: pkg.bundleId,
        moduleName: `guest_demo_${pkg.sha256.slice(0, 8)}`,
        abilityName: `Guest_${pkg.sha256.slice(0, 8)}Ability`,
        version: pkg.version,
      };
      const cur = env();
      env.set({
        ...cur,
        installedApps: [next, ...cur.installedApps.filter((a) => a.bundleId !== pkg.bundleId)],
      });
      pushToast({
        title: `Installed ${pkg.name} (Demo)`,
        description: "Pure-Rust ELF64 + template HAP repacked",
        tone: "success",
      });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.installPackage(
        selectedTarget(),
        pkg.sourcePath,
        JSON.stringify({ launch: launchAfter }),
      ),
      { ok: false, message: "unknown error" },
    );
    pushToast({
      title: res.ok ? `Installing ${pkg.name}...` : "Install failed to start",
      description: res.message,
      tone: res.ok ? "info" : "error",
    });
  };

  const launchInstalled = (app: InstalledGuestApp) => {
    if (demoMode()) {
      pushToast({ title: `Launched ${app.name} (Demo)`, tone: "success" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.launchApp(selectedTarget(), app.moduleName, app.abilityName),
      { ok: false },
    );
    pushToast({
      title: res.ok ? `Launched ${app.name}` : `Launch failed`,
      description: res.message,
      tone: res.ok ? "success" : "error",
    });
  };

  const uninstallInstalled = (app: InstalledGuestApp) => {
    if (demoMode()) {
      const cur = env();
      env.set({
        ...cur,
        installedApps: cur.installedApps.filter((a) => a.moduleName !== app.moduleName),
      });
      pushToast({ title: `Uninstalled ${app.name} (Demo)`, tone: "info" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.uninstallApp(selectedTarget(), app.moduleName),
      { ok: false },
    );
    pushToast({
      title: res.ok ? `Uninstalled ${app.name}` : `Uninstall failed`,
      description: res.message,
      tone: res.ok ? "success" : "error",
    });
    refreshEnvironment();
  };

  const stopHost = () => {
    if (demoMode()) {
      pushToast({ title: "Stopped host process (Demo)", tone: "info" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.stopHost(selectedTarget()),
      { ok: false },
    );
    pushToast({
      title: res.ok ? "Host stopped" : "Stop failed",
      description: res.message,
      tone: res.ok ? "info" : "error",
    });
  };

  const saveSigning = (cfg: SavedSigningConfig) => {
    signing.set(cfg);
    if (demoMode()) {
      pushToast({ title: "Signing configuration saved (Demo)", tone: "success" });
      return;
    }
    const res = safeJson<{ ok?: boolean; message?: string }>(
      InstallerNative.saveSigningConfig(JSON.stringify(cfg)),
      { ok: false },
    );
    pushToast({
      title: res.ok ? "Signing saved" : "Save failed",
      description: res.message,
      tone: res.ok ? "success" : "error",
    });
    refreshEnvironment();
  };

  effect(() => {
    if (screen() !== "main" || demoMode()) return;
    let wasRunning = false;
    const timer = setInterval(() => {
      const st = safeJson<JobStatus>(InstallerNative.getJobStatus(), job());
      job.set(st);
      if (wasRunning && !st.running) {
        refreshEnvironment();
        pushToast({
          title: st.succeeded ? st.stage : `Failed: ${st.stage}`,
          description: st.error || undefined,
          tone: st.succeeded ? "success" : "error",
        });
      }
      wasRunning = st.running;
    }, 650);
    cleanup(() => clearInterval(timer));
  });

  effect(() => {
    if (screen() === "wizard") {
      scanDevices();
    }
  });

  const barMetrics = () => (hasWindow ? titleBar() : { height: 44, left: 0, right: 0 });

  const renderBody = () => (
    <View class="flex-1 bg-background">
      <WindowTitleBar
        class="flex-row items-center justify-between border-b border-border bg-sidebar px-3"
        style={{ height: Math.max(44, barMetrics().height) }}
      >
        <View
          class="flex-row items-center gap-2.5"
          style={{ paddingLeft: barMetrics().left > 0 ? barMetrics().left + 6 : 4 }}
        >
          <GLogo size={20} />
          <Text class="text-xs font-bold text-foreground">Harmonios Installer</Text>
          <If when={screen() === "main"}>
            <GBadge
              label={demoMode() ? "Demo Mode" : env().deviceModel || selectedTarget()}
              tone={demoMode() ? "info" : "up"}
              dot={true}
            />
          </If>
        </View>

        <Toolbar class="flex-row items-center gap-1.5">
          <If when={screen() === "main"}>
            <ToolbarGroup class="flex-row items-center gap-1.5">
              <GButton
                label={sidebarOpen() ? "Hide Nav" : "Show Nav"}
                icon="sidebar"
                variant="ghost"
                onPress={() => sidebarOpen.set(!sidebarOpen())}
              />
              <GButton
                label="Switch Device"
                icon="switch-device"
                variant="secondary"
                onPress={() => screen.set("wizard")}
              />
              <ToolbarSeparator class="w-px h-4 bg-border mx-0.5" />
            </ToolbarGroup>
          </If>
          <GButton
            label={isDark() ? "Light" : "Dark"}
            icon={isDark() ? "sun" : "moon"}
            variant="ghost"
            onPress={toggleAppearance}
          />
        </Toolbar>
      </WindowTitleBar>

      <If
        when={screen() === "wizard"}
        else={
          <View class="flex-1">
            <ResizablePanelGroup
              axis="horizontal"
              class="flex-1"
              {...resizableHandleLook("horizontal")}
            >
              <ResizablePanel
                size={220}
                minSize={180}
                maxSize={280}
                fixed={true}
                visible={sidebarOpen()}
              >
                <View
                  testID="installer-sidebar"
                  class="flex-1 bg-sidebar border-r border-border p-3 gap-1.5"
                >
                  <Text class="text-[10px] font-bold uppercase tracking-wider text-muted-foreground px-2 pb-1">
                    Workflow
                  </Text>
                  <Each of={TABS} key={(t) => t.id}>
                    {(tab) => {
                      const active = () => activeTab() === tab().id;
                      return (
                        <View
                          class={`flex-row items-center gap-2.5 rounded-lg px-2.5 py-2 hover:bg-hover ${
                            active() ? "bg-sidebar-accent border border-border" : ""
                          }`}
                          onPress={() => activeTab.set(tab().id)}
                        >
                          <Icon
                            name={tab().icon}
                            size={14}
                            tint={active() ? colors.accent : colors.muted}
                          />
                          <Text
                            class={`text-xs ${
                              active()
                                ? "font-semibold text-foreground"
                                : "text-muted-foreground"
                            }`}
                          >
                            {tab().label}
                          </Text>
                        </View>
                      );
                    }}
                  </Each>
                </View>
              </ResizablePanel>

              <ResizablePanel minSize={480}>
                <View class="flex-1 bg-background">
                  <View
                    testID="installer-tabs"
                    class="flex-row items-center justify-between border-b border-border bg-card px-4 py-2"
                  >
                    <GTabs
                      active={activeTab}
                      onSelect={(id) => activeTab.set(id)}
                      items={TABS}
                    />
                    <If when={job().running}>
                      <GBadge
                        label={`${job().stage} (${job().progress}%)`}
                        tone="info"
                        dot={true}
                        pulse={true}
                      />
                    </If>
                  </View>

                  <If when={activeTab() === "setup"}>
                    <EnvironmentTab
                      env={env}
                      job={job}
                      preferSimulator={preferSimulator}
                      onTogglePreferSimulator={(v) => preferSimulator.set(v)}
                      onRefreshEnv={() => refreshEnvironment()}
                      onRunSetup={runSetup}
                      onGoToApps={() => activeTab.set("apps")}
                      onGoToSigning={() => activeTab.set("signing")}
                    />
                  </If>

                  <If when={activeTab() === "apps"}>
                    <AppsInstallTab
                      queued={queued}
                      installed={() => env().installedApps}
                      job={job}
                      onAddPaths={addPackagePaths}
                      onRemoveQueued={(src) =>
                        queued.set(queued().filter((p) => p.sourcePath !== src))
                      }
                      onInstallQueued={installQueued}
                      onRefreshInstalled={() => refreshEnvironment()}
                      onLaunchInstalled={launchInstalled}
                      onUninstallInstalled={uninstallInstalled}
                      onStopHost={stopHost}
                    />
                  </If>

                  <If when={activeTab() === "firmware"}>
                    <FirmwareTab
                      env={env}
                      job={job}
                      preferSimulator={preferSimulator}
                      onTogglePreferSimulator={(v) => preferSimulator.set(v)}
                      ipswInfo={ipswInfo}
                      onInspectIpsw={(p) => addPackagePaths([p])}
                      onExtractFirmware={(dmgPath, extractCache, prefSim) => {
                        if (demoMode()) {
                          pushToast({
                            title: "Extracted IPSW via Pure-Rust APFS (Demo)",
                            tone: "success",
                          });
                          return;
                        }
                        const res = safeJson<{ ok?: boolean; message?: string }>(
                          InstallerNative.extractFirmware(
                            JSON.stringify({
                              dmgPath,
                              extractCache,
                              preferSimulator: prefSim,
                            }),
                          ),
                          { ok: false },
                        );
                        pushToast({
                          title: res.ok ? "Extraction started" : "Extraction error",
                          description: res.message,
                          tone: res.ok ? "info" : "error",
                        });
                      }}
                      onDownloadMember={(url, member, outPath) => {
                        if (demoMode()) {
                          pushToast({ title: "Range download started (Demo)", tone: "info" });
                          return;
                        }
                        const res = safeJson<{ ok?: boolean; message?: string }>(
                          InstallerNative.downloadIpswMember(url, member, outPath),
                          { ok: false },
                        );
                        pushToast({
                          title: res.ok ? "Download started" : "Download error",
                          description: res.message,
                          tone: res.ok ? "info" : "error",
                        });
                      }}
                    />
                  </If>

                  <If when={activeTab() === "signing"}>
                    <SigningLogsTab
                      env={env}
                      signing={signing}
                      profile={profile}
                      job={job}
                      onSaveSigning={saveSigning}
                      onClearLogs={() => {
                        if (!demoMode()) InstallerNative.clearLogs();
                        job.set({ ...job(), logs: [] });
                      }}
                    />
                  </If>
                </View>
              </ResizablePanel>
            </ResizablePanelGroup>
          </View>
        }
      >
        <DeviceWizard
          devices={devices}
          scanning={scanning}
          hdcPath={hdcPath}
          statusMessage={wizardStatus}
          onRefresh={scanDevices}
          onConnectAddress={connectAddress}
          onSelectDevice={enterDevice}
          onOpenDemo={enterDemo}
        />
      </If>

      <GToaster />
    </View>
  );

  if (hasWindow) {
    return (
      <Window
        id="main"
        title="Harmonios Installer"
        defaultSize={{ width: 1240, height: 820 }}
        minSize={{ width: 920, height: 640 }}
        titleBar={{ style: "hidden", height: 44 }}
      >
        {renderBody()}
      </Window>
    );
  }
  return renderBody();
}

mount(App);
