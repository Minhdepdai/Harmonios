import { Scroll, Text, View, signal } from "nsh";
import { Icon } from "../icons";
import type { EnvironmentReport, IpswSummary, JobStatus } from "../types";
import { GAppear, GBadge, GButton, GCard, GInput, GSwitch, colors } from "../ui";

export interface FirmwareTabProps {
  env: () => EnvironmentReport;
  job: () => JobStatus;
  preferSimulator: () => boolean;
  onTogglePreferSimulator: (v: boolean) => void;
  ipswInfo: () => IpswSummary | null;
  onInspectIpsw: (path: string) => void;
  onExtractFirmware: (dmgPath: string, extractCache: boolean, preferSimulator: boolean) => void;
  onDownloadMember: (url: string, member: string, outPath: string) => void;
}

export function FirmwareTab(props: FirmwareTabProps) {
  const dmgPath = signal("");
  const ipswUrl = signal("");
  const ipswMember = signal("");
  const ipswOut = signal("");
  const extractCache = signal(true);
  const dragging = signal(false);

  return (
    <Scroll class="flex-1 bg-background" contentClass="p-5 gap-4">
      <GAppear index={0}>
        <GCard
          title="IPSW / Decrypted DMG Extractor (Zero-hdiutil Pure-Rust APFS)"
          subtitle="Extracts dyld_shared_cache_arm64e, /usr/lib/dyld, SFSymbols, UIKitCore artwork, fonts & CoreEmoji without macOS hdiutil or Xcode"
          icon="cpu"
          class="p-4 gap-3"
        >
          <View
            onFileDragEnter={() => dragging.set(true)}
            onFileDragLeave={() => dragging.set(false)}
            onFileDrop={(e) => {
              dragging.set(false);
              const first = e.uris?.[0];
              if (first) {
                dmgPath.set(first);
                if (first.toLowerCase().endsWith(".ipsw")) {
                  props.onInspectIpsw(first);
                }
              }
            }}
            style={{
              borderRadius: 10,
              borderWidth: 1,
              borderColor: dragging() ? colors.accent : colors.border,
              backgroundColor: colors.inset,
            }}
            class="p-4 gap-2.5"
          >
            <View class="flex-row items-center gap-2">
              <View class="flex-1">
                <GInput
                  value={dmgPath()}
                  onChange={(v) => dmgPath.set(v)}
                  placeholder="Drop or enter local .ipsw or decrypted SystemOS/RootFS .dmg path"
                />
              </View>
              <GButton
                label="Inspect IPSW"
                icon="search"
                variant="secondary"
                onPress={() => props.onInspectIpsw(dmgPath())}
              />
              <GButton
                label={props.job().running ? "Working..." : "Extract (Pure Rust APFS)"}
                icon="play"
                variant="primary"
                disabled={props.job().running}
                onPress={() =>
                  props.onExtractFirmware(dmgPath(), extractCache(), props.preferSimulator())
                }
              />
            </View>

            <View class="flex-row items-center gap-4 flex-wrap">
              <GSwitch
                checked={extractCache()}
                onChange={(v) => extractCache.set(v)}
                label="Extract dyld_shared_cache_arm64e & usr/lib/dyld"
              />
              <GSwitch
                checked={props.preferSimulator()}
                onChange={props.onTogglePreferSimulator}
                label="Accelerate fonts / CoreEmoji / default.metallib from Xcode Simulator"
              />
            </View>
          </View>

          <If when={props.ipswInfo() !== null}>
            <View class="rounded-lg border border-line bg-inset p-3 gap-1">
              <Text class="text-xs font-semibold text-foreground">
                IPSW Build: iOS {props.ipswInfo()?.productVersion} ({props.ipswInfo()?.buildVersion})
              </Text>
              <Text class="text-[11px] text-muted-foreground font-mono">
                SystemOS: {props.ipswInfo()?.systemOsMember || "none"} · RootFS:{" "}
                {props.ipswInfo()?.rootfsMember || "none"} · RamDisk:{" "}
                {props.ipswInfo()?.ramdiskMember || "none"}
              </Text>
            </View>
          </If>
        </GCard>
      </GAppear>

      <GAppear index={1}>
        <GCard
          title="Partial IPSW Range Downloader"
          subtitle="Downloads only the required SystemOS AEA (~2.2 GB) or RestoreRamDisk (~187 MB) ZIP member with CRC32 resume"
          icon="wifi"
          class="p-4 gap-3"
        >
          <View class="gap-2">
            <GInput
              value={ipswUrl()}
              onChange={(v) => ipswUrl.set(v)}
              placeholder="Apple IPSW URL (https://updates.cdn-apple.com/.../*.ipsw)"
            />
            <View class="flex-row items-center gap-2">
              <View class="flex-1">
                <GInput
                  value={ipswMember()}
                  onChange={(v) => ipswMember.set(v)}
                  placeholder="ZIP member path (e.g. 043-69946-658.dmg.aea)"
                />
              </View>
              <View class="flex-1">
                <GInput
                  value={ipswOut()}
                  onChange={(v) => ipswOut.set(v)}
                  placeholder="Output path (optional, defaults to ~/.harmonios-installer/downloads/)"
                />
              </View>
              <GButton
                label="Range Download"
                icon="play"
                variant="secondary"
                disabled={props.job().running}
                onPress={() => props.onDownloadMember(ipswUrl(), ipswMember(), ipswOut())}
              />
            </View>
          </View>
        </GCard>
      </GAppear>

      <GAppear index={2}>
        <GCard
          title={`Auto-Detected Xcode Simulators (${props.env().simulators.length})`}
          subtitle="Optional macOS accelerator for fonts & QuartzCore default.metallib (never hardcoded; build-locked SFSymbols verified against cache)"
          icon="layers"
          class="p-4 gap-2.5"
        >
          <If
            when={props.env().simulators.length > 0}
            else={
              <View class="rounded-lg border border-line bg-inset py-5 items-center gap-1">
                <Icon name="spark" size={16} tint={colors.muted} />
                <Text class="text-xs text-muted-foreground">
                  No Xcode Simulators detected on this machine — IPSW standalone extraction is used automatically.
                </Text>
              </View>
            }
          >
            <Each of={props.env().simulators} key={(s) => s.path}>
              {(sim) => (
                <View class="flex-row items-center justify-between gap-3 rounded-lg border border-line bg-inset px-3.5 py-2.5">
                  <View class="flex-1 min-w-0 gap-0.5">
                    <View class="flex-row items-center gap-2">
                      <Text class="text-xs font-semibold text-foreground">
                        iOS {sim().version} ({sim().build})
                      </Text>
                      <GBadge label={sim().hasFonts ? "Fonts" : "No Fonts"} tone={sim().hasFonts ? "up" : "neutral"} />
                      <GBadge label={sim().hasMetallib ? "Metallib" : "No Metallib"} tone={sim().hasMetallib ? "up" : "neutral"} />
                      <GBadge label={sim().hasSfsymbols ? "SFSymbols" : "No SFSymbols"} tone="info" />
                    </View>
                    <Text class="text-[11px] text-muted-foreground font-mono line-clamp-1">
                      {sim().path}
                    </Text>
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
