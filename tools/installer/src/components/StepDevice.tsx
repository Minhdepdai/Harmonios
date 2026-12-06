import { Scroll, Text, View, signal } from "nsh";
import { Button } from "nsh/base";
import { Icon } from "../icons";
import type { DeviceInfo } from "../types";
import { GAppear, GBadge, GButton, GInput, colors } from "../ui";

export interface StepDeviceProps {
  devices: () => DeviceInfo[];
  scanning: () => boolean;
  onRefresh: () => void;
  onSelectDevice: (dev: DeviceInfo) => void;
  onConnectAddress: (addr: string) => void;
  onEnterDemo: () => void;
}

export function StepDevice(props: StepDeviceProps) {
  const showWifi = signal(false);
  const ip = signal("");
  const port = signal("");

  const submitWifi = () => {
    const host = ip().trim();
    const p = port().trim();
    if (!host) return;
    const addr = host.includes(":") || !p ? host : `${host}:${p}`;
    props.onConnectAddress(addr);
  };

  return (
    <Scroll class="flex-1 bg-background" contentClass="items-center px-6 py-10">
      <View class="w-full max-w-[520px] gap-8">
        <GAppear index={0}>
          <View class="items-center gap-2 pt-8">
            <Text class="text-2xl font-bold text-foreground text-center">
              {props.devices().length > 0 ? "选择鸿蒙设备" : "连接你的鸿蒙手机"}
            </Text>
            <Text class="text-sm text-muted-foreground text-center">
              {props.devices().length > 0
                ? "点击下方设备开始检查环境"
                : "用数据线连接电脑，并在手机「开发者选项」中开启 USB 调试"}
            </Text>
          </View>
        </GAppear>

        <GAppear index={1}>
          <If
            when={props.devices().length > 0}
            else={
              <View class="items-center gap-4 py-8">
                <View class="flex-row items-center gap-3">
                  <GButton
                    testID="btn-refresh-devices"
                    label={props.scanning() ? "正在扫描..." : "重新检测"}
                    icon="refresh"
                    variant="primary"
                    disabled={props.scanning()}
                    onPress={props.onRefresh}
                  />
                  <GButton
                    testID="btn-toggle-wifi"
                    label={showWifi() ? "收起无线连接" : "无线连接"}
                    icon="wifi"
                    variant="secondary"
                    onPress={() => showWifi.set(!showWifi())}
                  />
                </View>
              </View>
            }
          >
            <View class="border-t border-line">
              <Each of={props.devices()}>
                {(item) => {
                  const d = item();
                  return (
                    <Button
                      testID={`device-row-${d.target}`}
                      onPress={() => props.onSelectDevice(d)}
                      style={{
                        paddingHorizontal: 10,
                        paddingVertical: 14,
                        backgroundColor: "transparent",
                        borderBottomWidth: 1,
                        borderBottomColor: colors.line,
                      }}
                      hoverStyle={{
                        backgroundColor: colors.inset,
                      }}
                    >
                      <View class="flex-row items-center justify-between gap-3 w-full">
                        <View class="flex-row items-center gap-3 flex-1">
                          <Icon
                            name={d.connection === "wifi" ? "wifi" : "mobile"}
                            size={18}
                            tint={colors.accent}
                          />
                          <View class="gap-0.5 flex-1">
                            <View class="flex-row items-center gap-2">
                              <Text class="text-sm font-semibold text-foreground">
                                {d.model || "HarmonyOS 设备"}
                              </Text>
                              <GBadge
                                label={d.connection === "wifi" ? "无线" : "USB"}
                                tone={d.connection === "wifi" ? "info" : "neutral"}
                              />
                            </View>
                            <Text class="text-xs text-muted-foreground font-mono">
                              {d.target} · {d.osVersion || "HarmonyOS"}
                            </Text>
                          </View>
                        </View>
                        <Icon name="chevron" size={16} tint={colors.muted} />
                      </View>
                    </Button>
                  );
                }}
              </Each>

              <View class="flex-row items-center justify-center gap-3 pt-4">
                <GButton
                  testID="btn-toggle-wifi"
                  label={showWifi() ? "收起无线连接" : "无线连接"}
                  icon="wifi"
                  variant="ghost"
                  size="sm"
                  onPress={() => showWifi.set(!showWifi())}
                />
                <GButton
                  testID="btn-refresh-devices"
                  label={props.scanning() ? "扫描中..." : "刷新"}
                  icon="refresh"
                  variant="ghost"
                  size="sm"
                  disabled={props.scanning()}
                  onPress={props.onRefresh}
                />
              </View>
            </View>
          </If>
        </GAppear>

        <If when={showWifi()}>
          <GAppear index={2}>
            <View class="gap-3 pt-3 border-t border-line">
              <Text class="text-xs text-muted-foreground">
                在手机「设置 → 系统 → 开发者选项 → 无线调试」中查看 IP 地址和端口
              </Text>
              <View class="flex-row items-center gap-2">
                <View class="flex-1">
                  <GInput
                    testID="input-wifi-ip"
                    value={ip()}
                    onChange={(v) => ip.set(v)}
                    onSubmit={submitWifi}
                    placeholder="IP 地址（如 192.168.1.25）"
                  />
                </View>
                <View style={{ width: 110 }}>
                  <GInput
                    testID="input-wifi-port"
                    value={port()}
                    onChange={(v) => port.set(v)}
                    onSubmit={submitWifi}
                    placeholder="端口"
                  />
                </View>
                <GButton
                  testID="btn-wifi-connect"
                  label="连接"
                  variant="primary"
                  onPress={submitWifi}
                />
              </View>
            </View>
          </GAppear>
        </If>

        <View class="items-center pt-6">
          <GButton
            testID="btn-demo-mode"
            label="暂无手机？先体验演示模式"
            variant="ghost"
            size="sm"
            onPress={props.onEnterDemo}
          />
        </View>
      </View>
    </Scroll>
  );
}
