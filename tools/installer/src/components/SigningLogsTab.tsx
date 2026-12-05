import { Scroll, Text, View, effect, signal } from "nsh";
import type { EnvironmentReport, JobStatus, ProfileInspection, SavedSigningConfig } from "../types";
import { GAppear, GBadge, GButton, GCard, GInput } from "../ui";

export interface SigningLogsTabProps {
  env: () => EnvironmentReport;
  signing: () => SavedSigningConfig;
  profile: () => ProfileInspection | null;
  job: () => JobStatus;
  onSaveSigning: (cfg: SavedSigningConfig) => void;
  onClearLogs: () => void;
}

export function SigningLogsTab(props: SigningLogsTabProps) {
  const bundleName = signal(props.signing().bundleName);
  const keystoreFile = signal(props.signing().keystoreFile);
  const keystorePwd = signal(props.signing().keystorePwd);
  const keyAlias = signal(props.signing().keyAlias);
  const keyPwd = signal(props.signing().keyPwd);
  const appCertFile = signal(props.signing().appCertFile);
  const profileFile = signal(props.signing().profileFile);
  const signAlg = signal(props.signing().signAlg);

  effect(() => {
    const s = props.signing();
    bundleName.set(s.bundleName);
    keystoreFile.set(s.keystoreFile);
    keystorePwd.set(s.keystorePwd);
    keyAlias.set(s.keyAlias);
    keyPwd.set(s.keyPwd);
    appCertFile.set(s.appCertFile);
    profileFile.set(s.profileFile);
    signAlg.set(s.signAlg);
  });

  const handleSave = () => {
    props.onSaveSigning({
      bundleName: bundleName().trim() || "fun.oboard.hamintosh",
      keystoreFile: keystoreFile().trim(),
      keystorePwd: keystorePwd(),
      keyAlias: keyAlias().trim() || "debugKey",
      keyPwd: keyPwd(),
      appCertFile: appCertFile().trim(),
      profileFile: profileFile().trim(),
      signAlg: signAlg().trim() || "SHA256withECDSA",
      compatibleVersion: props.signing().compatibleVersion || 26,
      passwordIsDevecoEncrypted:
        keystorePwd().startsWith("0000001B") || keyPwd().startsWith("0000001B"),
    });
  };

  return (
    <Scroll class="flex-1 bg-background" contentClass="p-5 gap-4">
      <GAppear index={0}>
        <GCard
          title="HarmonyOS Signing Material (hap-sign-tool)"
          subtitle="Standalone local signing without DevEco Studio · Verified against your connected phone's UDID"
          icon="sliders"
          right={
            <GButton
              label="Save Signing Config"
              icon="spark"
              variant="primary"
              onPress={handleSave}
            />
          }
          class="p-4 gap-3"
        >
          <If when={props.profile() !== null}>
            <View class="flex-row items-center justify-between gap-3 rounded-lg border border-line bg-inset px-3.5 py-2.5">
              <View class="gap-0.5 flex-1">
                <Text class="text-xs font-semibold text-foreground">
                  Profile: {props.profile()?.bundleName} ({props.profile()?.profileType})
                </Text>
                <Text class="text-[11px] text-muted-foreground font-mono">
                  Authorized devices: {props.profile()?.udids.length ?? 0} · Current phone UDID:{" "}
                  {props.env().deviceUdid || "not connected"}
                </Text>
              </View>
              <GBadge
                label={
                  props.profile()?.deviceAuthorized === true
                    ? "UDID Authorized"
                    : props.profile()?.deviceAuthorized === false
                      ? "UDID Mismatch"
                      : "Profile Loaded"
                }
                tone={
                  props.profile()?.deviceAuthorized === true
                    ? "up"
                    : props.profile()?.deviceAuthorized === false
                      ? "down"
                      : "info"
                }
                dot={true}
              />
            </View>
          </If>

          <View class="gap-2.5">
            <View class="flex-row gap-2">
              <View class="flex-1 gap-1">
                <Text class="text-[11px] text-muted-foreground">Host Bundle Name</Text>
                <GInput value={bundleName()} onChange={(v) => bundleName.set(v)} />
              </View>
              <View class="flex-1 gap-1">
                <Text class="text-[11px] text-muted-foreground">Key Alias</Text>
                <GInput value={keyAlias()} onChange={(v) => keyAlias.set(v)} />
              </View>
              <View class="flex-1 gap-1">
                <Text class="text-[11px] text-muted-foreground">Sign Algorithm</Text>
                <GInput value={signAlg()} onChange={(v) => signAlg.set(v)} />
              </View>
            </View>

            <View class="gap-1">
              <Text class="text-[11px] text-muted-foreground">Keystore (.p12)</Text>
              <GInput value={keystoreFile()} onChange={(v) => keystoreFile.set(v)} placeholder="/path/to/debug.p12" />
            </View>
            <View class="gap-1">
              <Text class="text-[11px] text-muted-foreground">App Certificate (.cer)</Text>
              <GInput value={appCertFile()} onChange={(v) => appCertFile.set(v)} placeholder="/path/to/debug.cer" />
            </View>
            <View class="gap-1">
              <Text class="text-[11px] text-muted-foreground">Provision Profile (.p7b)</Text>
              <GInput value={profileFile()} onChange={(v) => profileFile.set(v)} placeholder="/path/to/debug.p7b" />
            </View>
            <View class="flex-row gap-2">
              <View class="flex-1 gap-1">
                <Text class="text-[11px] text-muted-foreground">Keystore Password (Plaintext)</Text>
                <GInput value={keystorePwd()} onChange={(v) => keystorePwd.set(v)} placeholder="Enter .p12 store password" />
              </View>
              <View class="flex-1 gap-1">
                <Text class="text-[11px] text-muted-foreground">Key Password (Plaintext)</Text>
                <GInput value={keyPwd()} onChange={(v) => keyPwd.set(v)} placeholder="Enter key alias password" />
              </View>
            </View>
          </View>
        </GCard>
      </GAppear>

      <GAppear index={1}>
        <GCard
          title="Resolved Standalone Toolchains & Templates"
          subtitle="Checks bundled tools/installer/resources/ first, then env vars & system PATH"
          icon="layers"
          class="p-4 gap-1.5"
        >
          <Text class="text-[11px] text-muted-foreground font-mono">
            hdc: {props.env().toolchain.hdc || "missing"}
          </Text>
          <Text class="text-[11px] text-muted-foreground font-mono">
            hap-sign-tool.jar: {props.env().toolchain.hapSignToolJar || "missing"}
          </Text>
          <Text class="text-[11px] text-muted-foreground font-mono">
            java: {props.env().toolchain.java || "missing"}
          </Text>
          <Text class="text-[11px] text-muted-foreground font-mono">
            launcher template: {props.env().toolchain.launcherTemplateHap || "missing"}
          </Text>
          <Text class="text-[11px] text-muted-foreground font-mono">
            hmruntime template: {props.env().toolchain.runtimeTemplateHsp || "missing"}
          </Text>
          <Text class="text-[11px] text-muted-foreground font-mono">
            guest template: {props.env().toolchain.guestTemplateHap || "missing"}
          </Text>
        </GCard>
      </GAppear>

      <GAppear index={2}>
        <GCard
          title={`Live Installer Console (${props.job().logs.length} lines)`}
          subtitle="Real-time Rust ELF64, APFS, hap-sign-tool, and HDC output"
          icon="terminal"
          right={
            <GButton
              label="Clear"
              icon="trash"
              variant="secondary"
              onPress={props.onClearLogs}
            />
          }
          class="p-4 gap-2"
        >
          <Scroll
            class="max-h-72 rounded-lg border border-line bg-inset"
            contentClass="p-3 gap-1"
          >
            <If
              when={props.job().logs.length > 0}
              else={
                <Text class="text-xs text-muted-foreground font-mono">
                  No activity logs yet. Run Setup Environment or drop an IPA to see live progress.
                </Text>
              }
            >
              <Each of={props.job().logs} key={(l) => String(l.seq)}>
                {(line) => (
                  <Text
                    class={`text-[11px] font-mono ${
                      line().level === "error"
                        ? "text-destructive"
                        : line().level === "warn"
                          ? "text-muted-foreground"
                          : "text-foreground"
                    }`}
                  >
                    [{line().ts}] [{line().level.toUpperCase()}] {line().message}
                  </Text>
                )}
              </Each>
            </If>
          </Scroll>
        </GCard>
      </GAppear>
    </Scroll>
  );
}
