import { Scroll, Text, View, signal } from "nsh";
import { Collapsible, Toolbar, ToolbarGroup, ToolbarSeparator } from "nsh/base";
import { Icon } from "../icons";
import type { DeviceInfo } from "../types";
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
} from "../ui";

export interface DeviceWizardProps {
  devices: () => DeviceInfo[];
  scanning: () => boolean;
  hdcPath: () => string;
  statusMessage: () => string;
  onRefresh: () => void;
  onConnectAddress: (addr: string) => void;
  onSelectDevice: (device: DeviceInfo) => void;
  onOpenDemo: () => void;
}

export function DeviceWizard(props: DeviceWizardProps) {
  const addrInput = signal("");
  const guideOpen = signal(false);

  const submitAddr = () => {
    const v = addrInput().trim();
    if (!v) return;
    props.onConnectAddress(v);
    addrInput.set("");
  };

  return (
    <Scroll class="flex-1 bg-background" contentClass="grow items-center justify-center p-6">
      <View class="w-full max-w-2xl gap-4">
        <GAppear index={0}>
          <GHalftoneBanner
            title="Harmonios Installer"
            subtitle="Zero-DevEco · Pure-Rust ELF64 · Zero-hdiutil IPSW"
            description={`HDC: ${props.hdcPath() || "auto-detect"} · Plug in your HarmonyOS phone via USB or Wi-Fi to set up the iOS runtime and drag-and-drop IPA / .app packages.`}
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

        <GAppear index={1}>
          <GCard
            title={`Connected HarmonyOS Devices (${props.devices().length})`}
            subtitle={props.statusMessage() || "Auto-discovered via USB & Wireless HDC"}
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
                      <Icon name="mobile" size={18} tint={colors.muted} />
                    </View>
                    <Text class="text-sm font-semibold text-foreground">
                      No HarmonyOS phone detected
                    </Text>
                    <Text class="text-xs text-muted-foreground text-center max-w-md">
                      Connect via USB with Developer Mode + USB Debugging enabled, or pair over Wi-Fi below.
                    </Text>
                  </View>
                }
              >
                <Each of={props.devices()} key={(d) => d.target}>
                  {(dev) => (
                    <View class="flex-row items-center justify-between gap-3 rounded-lg border border-border bg-card hover:bg-hover px-3.5 py-3">
                      <View class="flex-row items-center gap-3 flex-1 min-w-0">
                        <View
                          style={{
                            width: 36,
                            height: 36,
                            borderRadius: 10,
                            borderCurve: "continuous",
                            backgroundColor: colors.raised,
                            borderWidth: 1,
                            borderColor: colors.border,
                            ...finish.raised,
                            alignItems: "center",
                            justifyContent: "center",
                          }}
                        >
                          <Icon name="mobile" size={16} tint={colors.accent} />
                        </View>
                        <View class="flex-1 min-w-0 gap-0.5">
                          <View class="flex-row items-center gap-2 flex-wrap">
                            <Text class="text-sm font-semibold text-foreground">
                              {dev().model}
                            </Text>
                            <GBadge
                              label={dev().connection === "wifi" ? "Wi-Fi" : "USB"}
                              tone={dev().connection === "wifi" ? "info" : "up"}
                            />
                            <GBadge
                              label={dev().hostInstalled ? "Harmonios Ready" : "Needs Setup"}
                              tone={dev().hostInstalled ? "up" : "warn"}
                              dot={true}
                            />
                          </View>
                          <Text class="text-xs text-muted-foreground font-mono line-clamp-1">
                            {dev().target} · {dev().osVersion}
                            {dev().udid ? ` · UDID ${dev().udid.slice(0, 10)}…` : ""}
                          </Text>
                        </View>
                      </View>
                      <GButton
                        label="Manage"
                        icon="play"
                        variant="primary"
                        onPress={() => props.onSelectDevice(dev())}
                      />
                    </View>
                  )}
                </Each>
              </If>
            </Scroll>

            <View class="flex-row items-center gap-2">
              <View class="flex-1">
                <GInput
                  value={addrInput()}
                  onChange={(v) => addrInput.set(v)}
                  onSubmit={submitAddr}
                  placeholder="Wireless HDC address, e.g. 10.0.0.140:37269"
                />
              </View>
              <GButton
                label="Connect Wi-Fi"
                icon="wifi"
                variant="secondary"
                onPress={submitAddr}
              />
            </View>
          </GCard>
        </GAppear>

        <GAppear index={2}>
          <Collapsible
            open={guideOpen()}
            class="rounded-xl border border-border bg-card overflow-hidden"
          >
            <View
              class="flex-row items-center justify-between px-4 py-3"
              onPress={() => guideOpen.set(!guideOpen())}
            >
              <View class="flex-row items-center gap-2">
                <Icon name="spark" size={14} tint={colors.accent} />
                <Text class="text-xs font-semibold text-foreground">
                  Phone Connection Guide (3 Steps)
                </Text>
              </View>
              <DisclosureChevron open={guideOpen()} />
            </View>
            <If when={guideOpen()}>
              <View class="px-4 pb-4 gap-1.5 border-t border-line pt-3">
                <Text class="text-xs text-muted-foreground">
                  1. Settings → About Phone → tap Software Version 7 times to enable Developer Mode.
                </Text>
                <Text class="text-xs text-muted-foreground">
                  2. Settings → System → Developer Options → enable USB Debugging (or Wireless Debugging).
                </Text>
                <Text class="text-xs text-muted-foreground">
                  3. Plug in via USB (or enter the Wireless IP:Port above) and tap Allow on your phone.
                </Text>
              </View>
            </If>
          </Collapsible>
        </GAppear>
      </View>
    </Scroll>
  );
}
