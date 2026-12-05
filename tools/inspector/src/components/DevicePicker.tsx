import { Scroll, Text, View, signal } from "nsh";
import { Input, Toolbar, ToolbarGroup, ToolbarSeparator } from "nsh/base";
import { GBadge, GButton, GCard, GLogo, GProgress } from "../ui";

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

  const submitAddr = () => {
    const v = addrInput().trim();
    if (!v) return;
    props.onConnectAddress(v);
    addrInput.set("");
  };

  return (
    <View class="flex-1 flex-col bg-background items-center justify-center p-6">
      <View class="w-full max-w-2xl gap-4">
        <GCard class="p-6 gap-5">
          {/* Header */}
          <View class="flex-row flex-wrap items-center justify-between gap-3">
            <View class="flex-row items-center gap-3">
              <GLogo size={36} />
              <View class="gap-0.5">
                <View class="flex-row items-center gap-2">
                  <Text class="text-lg font-bold text-foreground">Select a HarmonyOS Device</Text>
                  <GBadge label="Rust nshm" tone="brand" />
                </View>
                <Text class="text-xs text-muted-foreground line-clamp-1">
                  {`HDC: ${props.hdcPath() || "auto-detect"}`}
                </Text>
              </View>
            </View>

            <Toolbar class="flex-row items-center gap-2">
              <ToolbarGroup class="flex-row items-center gap-1.5">
                <GButton
                  label={props.scanning() ? "Scanning..." : "Refresh"}
                  variant="outline"
                  busy={props.scanning()}
                  onPress={props.onRefresh}
                />
                <ToolbarSeparator class="w-px h-4 bg-border mx-0.5" />
                <GButton label="Demo Mode" variant="secondary" onPress={props.onOpenDemo} />
              </ToolbarGroup>
            </Toolbar>
          </View>

          <If when={props.scanning()}>
            <GProgress value={0} indeterminate={true} label="Scanning HDC targets" />
          </If>

          {/* Discovered Devices List */}
          <View class="gap-2">
            <View class="flex-row items-center justify-between">
              <Text class="text-xs font-semibold text-foreground">
                {`Connected Targets (${props.devices().length})`}
              </Text>
              <If when={props.statusMessage()}>
                <Text class="text-[11px] text-muted-foreground line-clamp-1">{props.statusMessage()}</Text>
              </If>
            </View>
            <Scroll
              class="max-h-72 bg-muted/50 border border-border rounded-xl"
              contentClass="p-2.5 gap-2"
            >
              <If
                when={props.devices().length > 0}
                else={
                  <View class="items-center justify-center py-8 gap-1.5">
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
                    <View class="flex-row items-center justify-between bg-card border border-border rounded-xl p-3.5 gap-3">
                      <View class="flex-1 gap-1">
                        <View class="flex-row flex-wrap items-center gap-2">
                          <Text class="text-sm font-semibold text-foreground">
                            {dev().model || "HarmonyOS Device"}
                          </Text>
                          <GBadge
                            label={dev().hostPid ? `PID ${dev().hostPid}` : "Host idle"}
                            tone={dev().hostPid ? "up" : "neutral"}
                            dot={true}
                          />
                        </View>
                        <Text class="text-xs text-muted-foreground">{dev().target}</Text>
                      </View>

                      <GButton
                        label="Inspect"
                        variant="primary"
                        size="md"
                        onPress={() => props.onSelectDevice(dev().target)}
                      />
                    </View>
                  )}
                </Each>
              </If>
            </Scroll>
          </View>

          {/* Wireless Connect (hdc tconn) */}
          <View class="gap-1.5 pt-1 border-t border-border">
            <Text class="text-xs font-semibold text-foreground">Connect Wireless Target (hdc tconn)</Text>
            <View class="flex-row items-center gap-2">
              <Input
                value={addrInput()}
                placeholder="e.g. 10.0.0.140:37269"
                onChange={(e) => addrInput.set(e.value)}
                onSubmit={submitAddr}
                class="flex-1 min-w-0 h-8 px-3 rounded-lg bg-background border border-input text-xs text-foreground"
              />
              <GButton label="Connect" variant="outline" size="sm" onPress={submitAddr} />
            </View>
          </View>
        </GCard>
      </View>
    </View>
  );
}
