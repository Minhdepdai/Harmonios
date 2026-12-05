import { Scroll, Text, View, signal } from "nsh";
import { Input } from "nsh/base";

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
    <View class="flex-1 flex-col bg-[#090d14] items-center justify-center p-6">
      <View class="w-full max-w-2xl bg-[#111827] border border-slate-800 rounded-xl p-6 gap-5">
        {/* Header */}
        <View class="flex-row items-center justify-between gap-3">
          <View class="gap-1">
            <View class="flex-row items-center gap-2">
              <View class="px-2 py-0.5 rounded bg-blue-600/20 border border-blue-500/50">
                <Text class="text-xs font-bold text-blue-300">Harmonios Inspector</Text>
              </View>
              <Text class="text-xs text-slate-500">Embedded Rust Telemetry</Text>
            </View>
            <Text class="text-xl font-bold text-slate-100">Select a HarmonyOS Device</Text>
            <Text class="text-xs text-slate-400">
              {`HDC: ${props.hdcPath() || "auto-detect"}`}
            </Text>
          </View>

          <View class="flex-row items-center gap-2">
            <View
              role="button"
              onPress={props.onRefresh}
              class="px-3 py-1.5 rounded bg-slate-800 border border-slate-700 active:bg-slate-700"
            >
              <Text class="text-xs font-medium text-slate-200">
                {props.scanning() ? "Scanning..." : "Refresh"}
              </Text>
            </View>
            <View
              role="button"
              onPress={props.onOpenDemo}
              class="px-3 py-1.5 rounded bg-slate-900 border border-slate-700 active:bg-slate-800"
            >
              <Text class="text-xs text-slate-300">Demo Mode</Text>
            </View>
          </View>
        </View>

        {/* Discovered Devices List */}
        <View class="gap-2">
          <Text class="text-xs font-semibold text-slate-300">
            {`Connected Targets (${props.devices().length})`}
          </Text>
          <Scroll class="max-h-72 bg-[#0b0f17] border border-slate-800 rounded-lg" contentClass="p-2.5 gap-2">
            <If
              when={props.devices().length > 0}
              else={
                <View class="items-center justify-center py-8 gap-1.5">
                  <Text class="text-sm font-medium text-slate-300">
                    {props.scanning() ? "Scanning HDC targets..." : "No HarmonyOS devices found"}
                  </Text>
                  <Text class="text-xs text-slate-500 text-center">
                    Connect a device via USB or enter a wireless HDC address (host:port) below.
                  </Text>
                </View>
              }
            >
              <Each of={props.devices()} key={(d) => d.target}>
                {(dev) => (
                  <View class="flex-row items-center justify-between bg-[#111827] border border-slate-800 rounded-lg p-3 gap-3">
                    <View class="flex-1 gap-1">
                      <View class="flex-row items-center gap-2">
                        <View class={`w-2 h-2 rounded-full ${dev().online ? "bg-emerald-400" : "bg-amber-400"}`} />
                        <Text class="text-sm font-semibold text-slate-100">
                          {dev().model || "HarmonyOS Device"}
                        </Text>
                        <View class={`px-2 py-0.5 rounded-full border ${dev().hostPid ? "bg-emerald-500/15 border-emerald-500/50" : "bg-slate-800 border-slate-700"}`}>
                          <Text class={`text-[10px] font-medium ${dev().hostPid ? "text-emerald-300" : "text-slate-400"}`}>
                            {dev().hostPid ? `PID ${dev().hostPid}` : "Host idle"}
                          </Text>
                        </View>
                      </View>
                      <Text class="text-xs text-slate-400">{dev().target}</Text>
                    </View>

                    <View
                      role="button"
                      onPress={() => props.onSelectDevice(dev().target)}
                      class="px-4 py-2 rounded-lg bg-blue-600 active:bg-blue-500"
                    >
                      <Text class="text-xs font-semibold text-white">Inspect</Text>
                    </View>
                  </View>
                )}
              </Each>
            </If>
          </Scroll>
        </View>

        {/* Wireless Connect (hdc tconn) */}
        <View class="gap-1.5">
          <Text class="text-xs font-semibold text-slate-300">Connect Wireless Target (hdc tconn)</Text>
          <View class="flex-row items-center gap-2">
            <Input
              value={addrInput()}
              placeholder="e.g. 10.0.0.140:37269"
              onChange={(e) => addrInput.set(e.value)}
              onSubmit={submitAddr}
              class="flex-1 min-w-0 h-8 px-3 rounded bg-[#0b0f17] border border-slate-700 text-xs text-slate-100"
            />
            <View
              role="button"
              onPress={submitAddr}
              class="px-3 h-8 items-center justify-center rounded bg-cyan-600 active:bg-cyan-500"
            >
              <Text class="text-xs font-semibold text-white">Connect</Text>
            </View>
          </View>
        </View>

        {/* Status Footer */}
        <If when={props.statusMessage()}>
          <Text class="text-[11px] text-slate-400">{props.statusMessage()}</Text>
        </If>
      </View>
    </View>
  );
}
