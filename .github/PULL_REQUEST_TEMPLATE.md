## Summary / 改动说明

- **What changed / 改了什么**:
- **Why / 动机与根因**:
- **Related Issue**: #

## Type / 改动类型

- [ ] App compatibility / 应用兼容性修复
- [ ] Performance (Graphics / CPU / Memory) / 性能与内存优化
- [ ] Device / GPU adaptation (HarmonyOS or Android) / 新机型或 GPU 适配
- [ ] Tools (`tools/converter`, `tools/inspector`) / 调试与转换工具
- [ ] Docs / Website / Tests / 文档、官网或单元测试

## Verification / 验证情况

> Docs, unit tests, and CLI-only PRs do not require a real device.
> 文档、单元测试与 CLI 类 PR 无需真机验证。

- [ ] Ran relevant unit tests (e.g. `cargo test`) or `pnpm docs:build`
- [ ] Tested on real device (fill in details below if applicable):
  - Platform & Device / 机型:
  - OS Version / 系统版本:
  - SoC / GPU & Driver:
  - Before → After (FPS / PSS / Crash fixed):

## Checklist / 提交前检查

- [ ] New GPU / Vulkan features are capability-gated so older devices stay compatible（新 Vulkan 特性已做能力探测门控，不影响老机型）
- [ ] No signing certificates (`.p12` / `.cer` / `.p7b`), private keys, Apple firmware, or copyrighted IPAs are included（未包含私钥、证书、固件或闭源 IPA）
- [ ] Updated `docs/development-state.md` if this PR includes new device verification results（如有真机验证结论，已同步记录）
- [ ] I agree to [CLA.md](../CLA.md) — you keep ownership of your code; no extra form required（同意 `CLA.md`，无需额外签表，你保留自己代码版权）
