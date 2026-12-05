import { Image, Scroll, Text, View, signal } from "nsh";
import { Icon } from "../icons";
import type { InspectedAppPackage, InstalledGuestApp, JobStatus } from "../types";
import { GAppear, GBadge, GButton, GCard, GInput, GSwitch, colors, finish } from "../ui";

export interface AppsInstallTabProps {
  queued: () => InspectedAppPackage[];
  installed: () => InstalledGuestApp[];
  job: () => JobStatus;
  onAddPaths: (paths: string[]) => void;
  onRemoveQueued: (sourcePath: string) => void;
  onInstallQueued: (pkg: InspectedAppPackage, launchAfter: boolean) => void;
  onRefreshInstalled: () => void;
  onLaunchInstalled: (app: InstalledGuestApp) => void;
  onUninstallInstalled: (app: InstalledGuestApp) => void;
  onStopHost: () => void;
}

export function AppsInstallTab(props: AppsInstallTabProps) {
  const dragging = signal(false);
  const manualPath = signal("");
  const launchAfter = signal(true);

  const submitManual = () => {
    const v = manualPath().trim();
    if (!v) return;
    props.onAddPaths([v]);
    manualPath.set("");
  };

  return (
    <Scroll class="flex-1 bg-background" contentClass="p-5 gap-4">
      <GAppear index={0}>
        <View
          testID="ipa-dropzone"
          onFileDragEnter={() => dragging.set(true)}
          onFileDragLeave={() => dragging.set(false)}
          onFileDrop={(e) => {
            dragging.set(false);
            if (e.uris && e.uris.length > 0) {
              props.onAddPaths(e.uris);
            }
          }}
          style={{
            borderRadius: 14,
            borderCurve: "continuous",
            borderWidth: 2,
            borderColor: dragging() ? colors.accent : colors.border,
            backgroundColor: dragging() ? colors.inset : colors.surface,
            ...finish.card,
          }}
          class="p-6 items-center justify-center gap-3"
        >
          <View
            style={{
              width: 48,
              height: 48,
              borderRadius: 14,
              borderCurve: "continuous",
              borderWidth: 1,
              borderColor: dragging() ? colors.accent : colors.border,
              backgroundColor: colors.raised,
              ...finish.raised,
              alignItems: "center",
              justifyContent: "center",
            }}
          >
            <Icon name="apps" size={22} tint={colors.accent} />
          </View>
          <Text class="text-base font-bold text-foreground">
            {dragging()
              ? "Release to inspect & queue iOS package"
              : "Drag & Drop .ipa or .app Here"}
          </Text>
          <Text class="text-xs text-muted-foreground text-center max-w-lg">
            Instant local Mach-O audit (ARM64, iOS Device platform, FairPlay encryption check, CgBI icon decode) + Zero-DevEco Pure-Rust ELF64 repack & sign.
          </Text>

          <View class="w-full max-w-xl flex-row items-center gap-2 pt-2">
            <View class="flex-1">
              <GInput
                value={manualPath()}
                onChange={(v) => manualPath.set(v)}
                onSubmit={submitManual}
                placeholder="Or paste /path/to/MyApp.ipa or /path/to/MyApp.app"
              />
            </View>
            <GButton
              label="Inspect & Add"
              icon="spark"
              variant="secondary"
              onPress={submitManual}
            />
          </View>

          <View class="pt-1">
            <GSwitch
              checked={launchAfter()}
              onChange={(v) => launchAfter.set(v)}
              label="Launch app on phone immediately after install"
            />
          </View>
        </View>
      </GAppear>

      <GAppear index={1}>
        <GCard
          title={`Queued IPA / .app Packages (${props.queued().length})`}
          subtitle="Pure-Rust ELF64 + template HAP repacker (reuses existing ioscache on phone)"
          icon="layers"
          class="p-4 gap-3"
        >
          <If
            when={props.queued().length > 0}
            else={
              <View class="rounded-lg border border-line bg-inset py-6 items-center">
                <Text class="text-xs text-muted-foreground">
                  Drop an .ipa file or .app bundle above to inspect icon, metadata, encryption status, and install.
                </Text>
              </View>
            }
          >
            <Each of={props.queued()} key={(p) => p.sourcePath}>
              {(pkg) => (
                <View class="rounded-xl border border-border bg-inset p-3.5 gap-2.5">
                  <View class="flex-row items-center justify-between gap-3">
                    <View class="flex-row items-center gap-3 flex-1 min-w-0">
                      <View
                        style={{
                          width: 44,
                          height: 44,
                          borderRadius: 11,
                          borderCurve: "continuous",
                          borderWidth: 1,
                          borderColor: colors.border,
                          backgroundColor: colors.surface,
                          overflow: "hidden",
                          alignItems: "center",
                          justifyContent: "center",
                        }}
                      >
                        <If
                          when={Boolean(pkg().iconDataUri)}
                          else={<Icon name="apps" size={20} tint={colors.accent} />}
                        >
                          <Image
                            src={pkg().iconDataUri || ""}
                            style={{ width: 44, height: 44 }}
                          />
                        </If>
                      </View>
                      <View class="flex-1 min-w-0 gap-1">
                        <View class="flex-row items-center gap-2 flex-wrap">
                          <Text class="text-sm font-bold text-foreground">{pkg().name}</Text>
                          <GBadge label={pkg().sourceKind.toUpperCase()} tone="neutral" />
                          <GBadge
                            label={pkg().architecture}
                            tone={pkg().architecture === "arm64" ? "up" : "down"}
                          />
                          <GBadge
                            label={pkg().platform}
                            tone={pkg().platformSupported ? "info" : "down"}
                          />
                          <GBadge
                            label={pkg().encrypted ? "FairPlay Encrypted" : "Unencrypted"}
                            tone={pkg().encrypted ? "down" : "up"}
                            dot={true}
                          />
                        </View>
                        <Text class="text-xs text-muted-foreground font-mono line-clamp-1">
                          {pkg().bundleId} · v{pkg().version} · {pkg().sizeLabel} · iOS {pkg().minimumOs}+
                        </Text>
                      </View>
                    </View>

                    <View class="flex-row items-center gap-2">
                      <GButton
                        label={props.job().running ? "Busy" : "Install"}
                        icon="play"
                        variant="primary"
                        disabled={!pkg().installable || props.job().running}
                        onPress={() => props.onInstallQueued(pkg(), launchAfter())}
                      />
                      <GButton
                        label="Remove"
                        icon="trash"
                        variant="ghost"
                        onPress={() => props.onRemoveQueued(pkg().sourcePath)}
                      />
                    </View>
                  </View>

                  <If when={pkg().blockers.length > 0}>
                    <View class="rounded-lg bg-card border border-line px-3 py-2 gap-1">
                      <Each of={pkg().blockers} key={(b) => b}>
                        {(blocker) => (
                          <Text class="text-xs text-destructive font-medium">
                            Blocker: {blocker()}
                          </Text>
                        )}
                      </Each>
                    </View>
                  </If>

                  <If when={pkg().warnings.length > 0}>
                    <View class="rounded-lg bg-card border border-line px-3 py-2 gap-1">
                      <Each of={pkg().warnings} key={(w) => w}>
                        {(warn) => (
                          <Text class="text-xs text-muted-foreground">Warning: {warn()}</Text>
                        )}
                      </Each>
                    </View>
                  </If>
                </View>
              )}
            </Each>
          </If>
        </GCard>
      </GAppear>

      <GAppear index={2}>
        <GCard
          title={`Installed iOS Apps in Harmonios (${props.installed().length})`}
          subtitle="Independent guest feature modules sharing one host runtime & ioscache"
          icon="mobile"
          right={
            <View class="flex-row items-center gap-2">
              <GButton
                label="Stop Host"
                icon="stop"
                variant="secondary"
                onPress={props.onStopHost}
              />
              <GButton
                label="Refresh"
                icon="refresh"
                variant="secondary"
                onPress={props.onRefreshInstalled}
              />
            </View>
          }
          class="p-4 gap-2.5"
        >
          <If
            when={props.installed().length > 0}
            else={
              <View class="rounded-lg border border-line bg-inset py-6 items-center">
                <Text class="text-xs text-muted-foreground">
                  No iOS guest modules installed on this device yet.
                </Text>
              </View>
            }
          >
            <Each of={props.installed()} key={(a) => a.moduleName}>
              {(app) => (
                <View class="flex-row items-center justify-between gap-3 rounded-lg border border-line bg-inset px-3.5 py-2.5">
                  <View class="flex-1 min-w-0 gap-0.5">
                    <View class="flex-row items-center gap-2">
                      <Text class="text-sm font-semibold text-foreground">{app().name}</Text>
                      <GBadge label={`v${app().version}`} tone="neutral" />
                    </View>
                    <Text class="text-[11px] text-muted-foreground font-mono line-clamp-1">
                      {app().bundleId} · {app().moduleName} ({app().abilityName})
                    </Text>
                  </View>
                  <View class="flex-row items-center gap-2">
                    <GButton
                      label="Launch"
                      icon="play"
                      variant="primary"
                      onPress={() => props.onLaunchInstalled(app())}
                    />
                    <GButton
                      label="Uninstall"
                      icon="trash"
                      variant="secondary"
                      onPress={() => props.onUninstallInstalled(app())}
                    />
                  </View>
                </View>
              )}
            </Each>
          </If>
        </GCard>
      </GAppear>
    </Scroll>
  );
}
