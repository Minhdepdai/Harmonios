# Vendored: Attect/muka_rust_hdc

- Upstream: https://github.com/Attect/muka_rust_hdc
- Commit: `2ef1158442619917d267ea3dd9c437a52d8bd311`
- License: MIT

## Local adaptations
- Exposed `muka_hdc` library target (`src/lib.rs` + `src/embedded.rs`) for in-process HDC server/client execution without spawning an external `hdc` binary.
- Added optional `usb` and `cli` features so HarmonyOS (`aarch64-unknown-linux-ohos`) builds can compile pure-Rust TCP HDC with zero `libusb` / `portable-pty` C dependencies.
- Added `auth::set_key_dir_override` so sandboxed HarmonyOS apps can store RSA-3072 keys inside `filesDir`.
- Added `-b <bundleName>` sandbox support for `shell -b` (`CMD_UNITY_EXECUTE_EX` TLV encoding: `TAG_SHELL_CMD = 0`, `TAG_SHELL_BUNDLE = 1`) and `file send -b` (`TransferConfig.reserve1 = bundleName`).
