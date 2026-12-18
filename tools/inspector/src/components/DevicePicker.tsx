import { Scroll, Text, View, signal } from "nsh";
import { Collapsible, Toolbar, ToolbarGroup, ToolbarSeparator } from "nsh/base";
import { Icon } from "../icons";
import {
  DisclosureChevron,
  GAppear,
  GBadge,
  GButton,
  GCard,
  GHalftoneBanner,
  GInput,
  GProgress,
  colors,
  finish,
  radius,
} from "../ui";

export interface DeviceCandidate {
  target: string;
  model: string;
  hostPid: number | null;
  online: boolean;
}

export interface DevicePickerProps {
  devices: () => DeviceCandidate[];
  scanning: () => boolean;
  hdcPath: () => string;
  statusMessage: () => string;
  onRefresh: () => void;
  onConnectAddress: (addr: string) => void;
  onSelectDevice: (target: string) => void;
  onOpenDemo: () => void;
}

export function DevicePicker(props: DevicePickerProps) {
  const addrInput = signal("");
  const tipsOpen = signal(false);

  const submitAddr = () => {
    const v = addrInput().trim();
    if (!v) return;
    props.onConnectAddress(v);
    addrInput.set("");
  };

  return (
    <Scroll class="flex-1 bg-background" contentClass="grow items-center justify-center p-6">
      <View class="w-full max-w-2xl gap-4">
        {/* Gallery Halftone Hero Banner */}
        <GAppear index={0}>
          <GHalftoneBanner
            title="Select a HarmonyOS Device"
            subtitle="Embedded Rust nshm · Zero Python Daemon"
            description={`HDC binary: ${props.hdcPath() || "auto-detect"} · Pick a connected target below or enter Demo Mode to explore charts, profiler, and mirror.`}
            right={
              <Toolbar class="flex-row items-center gap-2">
                <ToolbarGroup class="flex-row items-center gap-1.5">
                  <GButton
                    label={props.scanning() ? "Scanning..." : "Refresh"}
                    icon="refresh"
                    variant="secondary"
                    disabled={props.scanning()}
                    onPress={props.onRefresh}
                  />
                  <ToolbarSeparator class="w-px h-4 bg-border mx-0.5" />
                  <GButton
                    label="Demo Mode"
                    icon="spark"
                    variant="primary"
                    onPress={props.onOpenDemo}
                  />
                </ToolbarGroup>
              </Toolbar>
            }
          />
        </GAppear>

        {/* Discovered Devices & Wireless Connect Card */}
        <GAppear index={1}>
          <GCard
            title={`Connected Targets (${props.devices().length})`}
            subtitle={props.statusMessage() || "Auto-discovered via hdc list targets"}
            icon="mobile"
            right={
              <GBadge
                label={props.scanning() ? "Scanning" : `${props.devices().length} online`}
                tone={props.devices().length > 0 ? "up" : "neutral"}
                dot={true}
                pulse={props.scanning()}
              />
            }
            class="p-5 gap-4"
          >
            <If when={props.scanning()}>
              <GProgress value={0} indeterminate={true} label="Scanning HDC targets" />
            </If>

            <Scroll
              class="max-h-72 rounded-xl border border-border bg-inset"
              contentClass="p-2.5 gap-2"
            >
              <If
                when={props.devices().length > 0}
                else={
                  <View class="items-center justify-center py-8 gap-2">
                    <View
                      style={{
                        width: 40,
                        height: 40,
                        borderRadius: 12,
                        borderCurve: "continuous",
                        borderWidth: 1,
                        borderColor: colors.border,
                        backgroundColor: colors.raised,
                        ...finish.raised,
                        alignItems: "center",
                        justifyContent: "center",
                      }}
                    >
                      <Icon name="mobile" size={20} tint={colors.muted} />
                    </View>
                    <Text class="text-sm font-medium text-foreground">
                      {props.scanning() ? "Scanning HDC targets..." : "No HarmonyOS devices found"}
                    </Text>
                    <Text class="text-xs text-muted-foreground text-center">
                      Connect a device via USB or enter a wireless HDC address (host:port) below.
                    </Text>
                  </View>
                }
              >
                <Each of={props.devices()} key={(d) => d.target}>
                  {(dev) => (
                    <View
                      class="flex-row items-center justify-between p-3.5 gap-3 transition-colors duration-150 hover:bg-hover"
                      style={{
                        backgroundColor: colors.surface,
                        borderWidth: 1,
                        borderColor: colors.border,
                        borderRadius: radius.inset,
                        borderCurve: "continuous",
                        ...finish.card,
                      }}
                    >
                      <View class="flex-1 gap-1">
                        <View class="flex-row flex-wrap items-center gap-2">
                          <Text class="text-sm font-semibold text-foreground">
                            {dev().model || "HarmonyOS Device"}
                          </Text>
                          <GBadge
                            label={dev().hostPid ? `PID ${dev().hostPid}` : "Host idle"}
                            tone={dev().hostPid ? "up" : "neutral"}
                            dot={true}
                            pulse={Boolean(dev().hostPid)}
                          />
                        </View>
                        <Text class="text-xs text-muted-foreground font-mono">{dev().target}</Text>
                      </View>

                      <GButton
                        label="Inspect"
                        icon="play"
                        variant="primary"
                        size="md"
                        onPress={() => props.onSelectDevice(dev().target)}
                      />
                    </View>
                  )}
                </Each>
              </If>
            </Scroll>

            {/* Wireless Connect (hdc tconn) */}
            <View class="gap-2 pt-2 border-t border-line">
              <View class="flex-row items-center gap-1.5">
                <Icon name="wifi" size={14} tint={colors.muted} />
                <Text class="text-xs font-semibold text-foreground">
                  Connect Wireless Target (hdc tconn)
                </Text>
              </View>
              <View class="flex-row items-center gap-2">
                <GInput
                  value={addrInput()}
                  placeholder="e.g. 10.0.0.140:37269"
                  onChange={(v) => addrInput.set(v)}
                  onSubmit={submitAddr}
                  class="flex-1 min-w-0"
                />
                <GButton label="Connect" icon="wifi" variant="secondary" size="sm" onPress={submitAddr} />
              </View>
            </View>

            {/* Collapsible Connection Guide (nsh/base Collapsible with spring reveal) */}
            <Collapsible
              open={tipsOpen()}
              reveal={true}
              class="border-t border-line pt-2"
              content={
                <View class="pt-2 pb-1 gap-1.5">
                  <Text class="text-[11px] text-muted-foreground">
                    1. On HarmonyOS device: Settings → System → Developer options → Wireless debugging.
                  </Text>
                  <Text class="text-[11px] text-muted-foreground">
                    2. Enter the IP:port shown on device above, then click Connect to run embedded hdc tconn.
                  </Text>
                  <Text class="text-[11px] text-muted-foreground">
                    3. Press ⌘K inside Inspector at any time to open the quick Command Palette.
                  </Text>
                </View>
              }
            >
              <View
                role="button"
                onPress={() => tipsOpen.update((v) => !v)}
                class="flex-row items-center justify-between py-1 px-1.5 -mx-1.5 rounded-md transition-colors duration-150 hover:bg-hover active:opacity-70"
              >
                <Text class="text-[11px] font-medium text-muted-foreground">
                  Wireless Debugging & Quick Shortcuts
                </Text>
                <DisclosureChevron open={tipsOpen()} />
              </View>
            </Collapsible>
          </GCard>
        </GAppear>
      </View>
    </Scroll>
  );
}
