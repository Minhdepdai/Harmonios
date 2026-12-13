#pragma once

namespace hm::probe {

struct GuestSceneCalls;

// Installs HarmonyOS-backed Kit bridges (Haptics, AVAudioSession, UserNotifications,
// CoreLocation, CoreMotion, Network Reachability) and safe non-crashing placeholders
// for daemon-dependent Apple Kits (CloudKit, Photos, LocalAuthentication, StoreKit,
// CoreBluetooth, CoreData/NSPersistentCloudKitContainer). Safe to call repeatedly as
// frameworks load lazily.
void EnsureKitBridgesInstalled(GuestSceneCalls &calls);

// Installs headless-safe bridges (Foundation, Location/WeatherDaemon, DNS,
// NSURLSession, Security, Logging, CloudKit) inside VPM .appex extensions.
void EnsureHeadlessWidgetKitBridgesInstalled(GuestSceneCalls &calls);

// Releases per-session Kit bridge state (AudioUnit renderers, pending HTTP
// tasks, document/share pickers, etc.) when a guest session exits.
void CleanupSessionKitBridges();

} // namespace hm::probe
