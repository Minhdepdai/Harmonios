import { Scroll, Text, View, signal } from "nsh";
import { Icon } from "../icons";
import type { CheckItem, EnvironmentReport, JobStatus } from "../types";
import { GAppear, GBadge, GButton, GCard, GHalftoneBanner, GProgress, GSwitch, colors } from "../ui";

export interface EnvironmentTabProps {
  env: () => EnvironmentReport;
  job: () => JobStatus;
  preferSimulator: () => boolean;
  onTogglePreferSimulator: (v: boolean) => void;
  onRefreshEnv: () => void;
  onRunSetup: (force: boolean) => void;
  onGoToApps: () => void;
  onGoToSigning: () => void;
}

function CheckRow(props: { item: CheckItem }) {
  const tone =
    props.item.status === "ok"
      ? "up"
      : props.item.status === "warn"
        ? "warn"
        : "down";
  const badgeText =
    props.item.status === "ok"
      ? "OK"
      : props.item.status === "warn"
        ? "Attention"
        : "Missing";

  return (
    <View class="flex-row items-center justify-between gap-3 rounded-lg border border-line bg-inset px-3 py-2.5">
      <View class="flex-1 min-w-0 gap-0.5">
        <Text class="text-xs font-semibold text-foreground">{props.item.label}</Text>
        <Text class="text-[11px] text-muted-foreground font-mono line-clamp-2">
          {props.item.detail}
        </Text>
      </View>
      <GBadge label={badgeText} tone={tone} dot={true} />
    </View>
  );
}

export function EnvironmentTab(props: EnvironmentTabProps) {
  const forceReinstall = signal(false);

  const hostOk = () => props.env().hostChecks.filter((c) => c.ok).length;
  const hostTotal = () => props.env().hostChecks.length;
  const devOk = () => props.env().deviceChecks.filter((c) => c.ok).length;
  const devTotal = () => props.env().deviceChecks.length;

  return (
    <Scroll class="flex-1 bg-background" contentClass="p-5 gap-4">
      <GAppear index={0}>
        <GHalftoneBanner
          title="Environment Health Check & One-Click Setup"
          subtitle={`${props.env().deviceModel || props.env().target} · ${props.env().deviceOs || "HarmonyOS NEXT"}`}
          description={`Bundle: ${props.env().bundleName}${props.env().deviceUdid ? ` · UDID: ${props.env().deviceUdid}` : ""}`}
          right={
            <View class="flex-row items-center gap-2">
              <GButton
                label="Re-check"
                icon="refresh"
                variant="secondary"
                disabled={props.job().running}
                onPress={props.onRefreshEnv}
              />
              <GButton
                label={props.job().running ? "Working..." : "One-Click Setup Environment"}
                icon="play"
                variant="primary"
                disabled={props.job().running}
                onPress={() => props.onRunSetup(forceReinstall())}
              />
            </View>
          }
        />
      </GAppear>

      <If when={props.job().running || props.job().succeeded !== null}>
        <GAppear index={1}>
          <GCard
            title={`Task: ${props.job().stage}`}
            subtitle={props.job().error || (props.job().succeeded ? "Completed cleanly" : "Running in background Rust worker")}
            icon="activity"
            right={
              <GBadge
                label={
                  props.job().running
                    ? `${props.job().progress}%`
                    : props.job().succeeded
                      ? "Done"
                      : "Failed"
                }
                tone={
                  props.job().running
                    ? "info"
                    : props.job().succeeded
                      ? "up"
                      : "down"
                }
                dot={true}
                pulse={props.job().running}
              />
            }
            class="p-4 gap-3"
          >
            <GProgress
              value={props.job().progress}
              indeterminate={props.job().running && props.job().progress < 5}
              label={props.job().stage}
            />
          </GCard>
        </GAppear>
      </If>

      <GAppear index={2}>
        <View class="flex-row gap-4 flex-wrap">
          <View class="flex-1 min-w-[340px]">
            <GCard
              title="Device Runtime Status"
              subtitle={`${devOk()}/${devTotal()} components ready on phone`}
              icon="mobile"
              right={
                <GBadge
                  label={devOk() === devTotal() ? "All Ready" : "Needs Setup"}
                  tone={devOk() === devTotal() ? "up" : "warn"}
                  dot={true}
                />
              }
              class="p-4 gap-2.5"
            >
              <Each of={props.env().deviceChecks} key={(c) => c.id}>
                {(item) => <CheckRow item={item()} />}
              </Each>
            </GCard>
          </View>

          <View class="flex-1 min-w-[340px]">
            <GCard
              title="Host Standalone Toolchain"
              subtitle={`${hostOk()}/${hostTotal()} checks passed (No DevEco / No Xcode required)`}
              icon="layers"
              right={
                <GButton
                  label="Signing"
                  icon="sliders"
                  variant="ghost"
                  onPress={props.onGoToSigning}
                />
              }
              class="p-4 gap-2.5"
            >
              <Each of={props.env().hostChecks} key={(c) => c.id}>
                {(item) => <CheckRow item={item()} />}
              </Each>
            </GCard>
          </View>
        </View>
      </GAppear>

      <GAppear index={3}>
        <GCard
          title="Setup Options & Next Step"
          subtitle="Dual-source sysroot staging (IPSW primary + optional Xcode Simulator font fast-path)"
          icon="sliders"
          right={
            <GButton
              label="Go to Drag & Drop IPA Installer"
              icon="apps"
              variant="primary"
              onPress={props.onGoToApps}
            />
          }
          class="p-4 gap-3"
        >
          <View class="flex-row items-center justify-between gap-4 flex-wrap">
            <View class="flex-row items-center gap-3">
              <GSwitch
                checked={props.preferSimulator()}
                onChange={props.onTogglePreferSimulator}
                label="Use local Xcode Simulator for fonts & default.metallib when detected"
              />
            </View>
            <View class="flex-row items-center gap-3">
              <GSwitch
                checked={forceReinstall()}
                onChange={(v) => forceReinstall.set(v)}
                label="Force reinstall base HAP/HSP modules"
              />
            </View>
          </View>
          <View class="flex-row items-center gap-2 pt-1">
            <Icon name="spark" size={13} tint={colors.muted} />
            <Text class="text-[11px] text-muted-foreground">
              SFSymbols and UIKitCore artwork are strictly build-locked to the guest iOS cache version and always extracted from matching IPSW firmware when Simulator builds differ.
            </Text>
          </View>
        </GCard>
      </GAppear>
    </Scroll>
  );
}
