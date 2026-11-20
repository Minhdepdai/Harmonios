# Device SpringBoard bring-up evidence

The iPhone14,8 iOS 27.0 build 24A437 system partition was obtained from the
Apple restore archive and mounted read-only. Its SpringBoard bundle is at
`System/Library/CoreServices/SpringBoard.app`; its bundle identifier is
`com.apple.springboard`.

The executable is arm64e, Mach-O platform 2 (iOS), UUID
`AD937FB7-2664-3B8F-B1C9-34C4AD4092D2`, SHA-256
`db2d73a61739417c14359db4415ac5eb0cc59f86611c158e7413d97b0458b55c`.
Its `LC_MAIN` entry is at file offset 1384 (`0x568`), where the instruction
branches to the `_SBSystemAppMain` stub. The device cache from the matching
SystemOS image exports `_SBSystemAppMain` at `0x224c93f08`; its primary UUID
`55c72a0a0bfa3cd1b18ca83ff3411ac3` matches the existing AOT package and data
pack. The existing AOT package does not cover this address.

The current target packer rejects this executable because it only accepts
arm64 target executables, not arm64e. Its entry-witness mechanism supports two
specific stack prologues; SpringBoard's entry is an unconditional branch, so
it would not install that witness. Neither relaxing the subtype check nor
copying the simulator binary establishes correct PAC, chained-fixup, process,
or system-service semantics. The full cache AOT, system services, guest process
launch, and rendering must be verified separately before a SpringBoard frame
can be claimed.

An offline `harmonios audit-arm64e-target` run independently parses one
format-12 chained authenticated bind at file/VM offset `0x4008`. It imports
`_SBSystemAppMain` from dependency ordinal 1 with IA key, address diversity,
and diversity zero. This agrees with `xcrun dyld_info -fixups`. The standalone
PAC pass identifies one `BRAA` at file offset `0x578` and proposes `BR x16`;
there are no other reported PAC instructions in this executable. This audit
does not write a transformed executable and does not verify dyld's binding or
authentication behaviour.

An explicitly experimental keys-off copy was then generated separately from
the original. Its header reports arm64, and its sole `BRAA` is rewritten to
`BR x16`. `dyld_info -fixups` still reports the same authenticated bind. The
copy no longer matches Apple's original code signature. Using the matching
read-only device cache, `pack-macho` generated an AOT target plan with entry
offset `0x568`, original entry word `0x14000001`, and no entry witness. The
plan's cache UUID matches the original cache. This is a packaging result only:
neither an ELF target nor a guest HAP was launched, and dyld validation and the
authenticated binding remain unproven.

The experimental target was subsequently assembled and linked offline against
the Harmony runtime into a 31 MiB AArch64 ELF. Its dynamic dependency on
`libharmonios.so` and exported `hm_target_register_v1` were checked with
`llvm-readelf`; all three file-backed target segments were compared byte for
byte with the experimental Mach-O. The generated descriptor contains 1,361,968
Swift authentication candidate sites gathered from the existing demand-image
set, producing an 84 MiB header. This is a build observation, not proof that
the candidate list is correct or sufficient for a full-cache runtime. No HAP
or device launch has yet been tested.

The converter and native replay now recognize the exact entry instruction
`B +4` (`0x14000001`) as replay kind 3. Repacking the experimental target
produces an installed entry witness at offset `0x568`; the trap handler's
normal four-byte PC advance reproduces this branch without changing stack or
registers. Host-side tests cover the encoding and replay, but the witness has
not yet been exercised on the HarmonyOS device.

The host build of `hm_prepare_code_signature` successfully extracted the
SpringBoard entitlement blobs from both the original and experimental target:
51,583 XML bytes and 36,405 DER bytes. This only checks the superblob format
and bounded extraction; it does not validate the CodeDirectory hashes or the
Apple signature. The modified experiment is not signature-valid, and this
result must not be represented as signature verification.

For isolation, a second full-cache ELF was linked with SONAME
`libhm_ioscache_full_experiment.so`. An independent CMake build produced
`libharmonios_full_experiment.so` with `DT_NEEDED` pointing to that cache, and
the witnessed SpringBoard target was linked with `DT_NEEDED` pointing to that
runtime. A loader was compiled with those three names and the experimental
runtime module path. These are offline ELF/link checks, not HSP packaging,
installation, dynamic loader, or SpringBoard execution tests. The full-cache
ELF is 4,459,701,696 bytes, so HSP/ZIP64 and device installation must be
verified before assuming this dependency graph is deployable.

An isolated full-cache experiment was built from the matching device cache
using lazy data paging and no legacy instruction-patch overrides. The packer
completed its ELF range/hash verification and produced a 4,458,496,000-byte
selection; the output ranges include `_SBSystemAppMain`. Its manifest reports
`scope=full-cache` but deliberately retains `runtimeComplete=false`, because
the PAC/code-versus-data audit and guest execution are not complete. It also
reports one retained LDRAB candidate in the previously identified libsystem_m
literal area. The experiment has not replaced the installed runtime.

An isolated Hvigor project with its own `ioscache_full_experiment` module was
prepared using an APFS clone of the full-cache ELF. A debug HSP build passed
native-library processing, native strip and ArkTS compilation, but was stopped
before HSP generation: Hvigor created a second 4.2 GiB stripped copy and began
another copy in its shared-HAR cache, leaving approximately 4.5 GiB free on
the host. The generated intermediate copies were removed. This is not a ZIP64,
signing, installation, or device-loading result. The original full-cache ELF
and the existing installed runtime remain intact. Further packaging requires
additional working space or a verified way to avoid these copies.

Disabling debug-symbol stripping avoided the first extra ELF copy. Hvigor then
successfully packaged the complete ELF into an uncompressed unsigned HSP;
Python's `zipfile` and `zipinfo` both read the archive, and the SHA-256 of the
archived ELF matched the original (`15e2a8b3c004d085f6a894d1b4d1fc20441b510216e0b241af8103e5de823810`).
The signer nevertheless failed with error 11017001, `find zip central
directory failed`. Setting `compressNativeLibs` and `extractNativeLibs` made
the unsigned HSP 1,878,204,762 bytes, but its 4,459,701,696-byte ELF still
requires ZIP64 entry metadata and ZIP64 end records. The signer again failed
with error 11017001, now explicitly reporting `cd end offset not equals to eocd
offset, maybe this is a zip64 file`. Thus compression alone does not produce a
signed deployable HSP with this SDK's signer.

For diagnosis only, a copy of that compressed archive had its ZIP64 end
records removed while retaining the member's ZIP64 size fields; Python still
read its member sizes, and `verify-app` proceeded to the expected missing
signature error. This deliberately nonconforming archive does not establish a
valid package format or device support and must not be deployed. A production
solution needs compliant ZIP64 signing/install support or a different layout
that preserves every AOT code range and the runtime's address mapping.

A separate signed feature HAP (`hm_mmap_probe`) was installed on the HarmonyOS
device to test the prerequisite for splitting executable code across files.
In the app sandbox it opens its own extracted native library, reserves an
anonymous address, and maps a file-backed page over that address with
`MAP_FIXED | MAP_PRIVATE`, `PROT_READ | PROT_EXEC`. The first version mapped
offset zero successfully. In a second build, mapping offset zero returned
`EACCES`, but mapping the ELF executable segment containing a tiny witness
function succeeded; executing the remapped witness returned 42. An attempted
open/map of the system libc path returned `EACCES`. These results support
investigating signed native-library shards, but do not prove that cache shards,
large mappings, HSP dependencies, or complete guest execution work. They also
show that permissions are page/segment dependent; success for one signed
executable page must not be generalized to arbitrary file offsets.

An offline `sign-app` probe on the deliberately nonconforming archive also
failed with `cd offset in front of entry end`, so simply removing ZIP64 end
records is not an acceptable way around the signer's size handling.

The converter's full `cargo test` run reported 59 passing and one failing
test. The failing timeout assertion is already present in HEAD: the default is
240 seconds while its test and help text say 180 seconds. It is unrelated to
the full-cache changes and has not been changed as part of this experiment.


The three code shards were subsequently packaged with a small cache shell. The
shell exports the original descriptor and PAC mode and reserves the complete
6,395,428,864-byte cache span without embedding the 4.2 GiB monolithic code
ELF. Its 50,448-byte ELF was checked for the descriptor bytes, dynamic symbols,
and reservation layout. A generated 78-range table drives the experimental
loader: after loading the shell, it opens each signed shard, maps its file-backed
ranges at the original cache offsets with read/execute permissions, and checks
the first 16 bytes of every mapped range before loading the target and runtime.
The default non-sharded loader path is unchanged; both variants passed strict
HarmonyOS C++ compilation checks.

The isolated project now contains three signed deliverables:
`ioscache_shards_experiment-default-signed.hsp` (1,878,229,896 bytes, SHA-256
`35a43998a100d7860d0c697d1a5ae405145e783785d47547400654cb68b48931`),
`hmruntime_full_experiment-default-signed.hsp` (SHA-256
`b16cfc98576f1ac0a493d39672c46c7c0d72ea17434f0d9111ba9975dcf0b747`), and
`guest_springboard_shards_experiment-default-signed.hap` (SHA-256
`eb0bd52fb7209c7cbfe496f299a64078220308b9491cecbbc73276cdd283392b`).
All three passed `verify-app`. The cache HSP uses an ordinary ZIP directory, not
ZIP64, and its four archived ELF files match the source shell and shards byte
for byte. The guest contains the witnessed SpringBoard target and the sharded
loader. Its CoreUI files were replaced with the matching iPhone `24A437`
resources and their packaged sizes and hashes were checked. The experiment uses
`sysroot-springboard-full-experiment`, not the other guests' shared sysroot.

At the end of this offline stage, `hdc list targets` returned no connected
device. No package transfer, installation, cache-data staging, dyld execution,
or SpringBoard rendering was performed in this stage. The matching cache-data
pack still needs to be staged in the experiment sysroot before launch. Thus the
signed packages and static mapping checks are complete, but device mapping and
SpringBoard execution remain unverified.


After reconnecting the device with `hdc tconn`, all three packages were
transferred, hash-checked and installed. On the first launch the loader logged
`Mapped 78 signed cache shard ranges` and registered the SpringBoard target. A
fresh host process was required after installing the new HSPs: the pre-install
process could `dlopen` the new runtime but its ArkTS module resolver could not
resolve the new module. With a fresh process, the runtime N-API exports, Vulkan
preflight and Metal render probe all succeeded. A guest packaging path error
(`target/bundle/SpringBoard.app` instead of `target/bundle`) was corrected and
the guest was reinstalled.

The next run entered Apple dyld, loaded 630 lazy data pages, and reported
`dyldEntered=true`; original SpringBoard code had not executed. It stopped at
`cache+0x2eb24c80` in libdispatch. The faulting instruction reads a per-CPU
cache using the low 12 bits of `TPIDR_EL0`; HarmonyOS supplied 2600, beyond the
12 MiB allocation. The repository already contained three exact audited
CPU-number replacements at `0x2eb24a18`, `0x2eb24c68` and `0x2eb24d9c`. Those
three instructions were changed to `mov xN, #0` in the shards. A broader
58-site TPIDR rewrite was rejected and its other 55 sites were restored,
because ordinary TLS reads must not be converted into CPU-number reads. The
replacement cache was rebuilt and signed for a new device run, with SHA-256
`ec0c8478d15de2a40ea28c098830cc19d0f206464076af8ce3a61de1cd7cdab2`.
Its four archived ELFs matched the source files byte for byte and `verify-app`
passed. Successful execution past this fault has not yet been claimed.


The three-CPU-patch device run passed the original libdispatch fault and reached
685 lazy data pages and 12,885 traps. It then terminated on an uncaught
`NSException` in a SpringBoardUI initializer; the original application entry had
not run. The console did not include the exception name or reason. For direct
observation, `_objc_exception_throw` was located at cache offset `0x410328`.
Its stripped `pacibsp` is a NOP in this AOT image, so only that NOP was replaced
with a diagnostic trap. The trap reads the exception object in x0 and resumes
at the following instruction without changing exception semantics. The revised
cache passed `verify-app`, has SHA-256
`0e5c86bc3edf7090b5b41ee775ced82ee8e401e021d298f4046efcbe6e5869e5`,
and its modified shard matches the source ELF byte for byte. Device execution
of this observation build is pending.


The observation trap then reported the real exception:
`NSInternalInconsistencyException: This process should not be linking or loading
SpringBoardUI.framework (<rdar://problem/26143166>)`. Static initialization uses
`SecTaskCreateFromSelf`, `SecTaskGetCodeSignStatus` and
`os_variant_has_internal_content`. The runtime now scopes `CS_PLATFORM_BINARY`
to targets carrying the `com.apple.assertiond.system-shell` entitlement, handles
both `csops` and `csops_audittoken`, and returns the packaged DER entitlements
for `CS_OPS_DER_ENTITLEMENTS_BLOB(16)`. Native signature tests and five Rust
csops tests pass.

That fix allowed the real SpringBoard entry to execute. The device reported
`AppCode first executed`, `entryWitnessTrapCount=1`, `entryWitnessExecuted=true`,
`appExecuted=true`, and `lifecycleStage=app-entered`; 852 lazy data pages had
been loaded. Scene creation had not started. The next stop is
`BSUIMappedImageCache initWithUniqueIdentifier:options:`, whose failure text is
`invalid cachesPath for BSUIMappedImageCache %@`. Adding cache directories,
implementing confined `mkdirat`, and setting `HOME=/var/mobile` did not change
that assertion. The current blocker is therefore the options/path validation in
this initializer, not dyld entry, package installation, or the platform-binary
check. No SpringBoard UI frame is claimed. Temporary path-inspection branches
were removed before the final runtime HSP was installed; the documented NSException
observer remains non-invasive and reads the two NSException ivars directly.

## 2026-11-20 缓存分片的本地恢复

磁盘空间不足时移除了 `artifacts/springboard-firmware/cache-shards/`
中三份可逐字节恢复的 `libhm_ioscache_shard_*.so` 生成文件。
保留现有签名 HSP、实验源码和映射清单。恢复工具先验证签名包的
SHA-256，用对应 ZIP 条目和固定差异重建输出，再按原 SHA-256
验收。差异为104、4和0字节。三份原文件移除前均完成流式重建校验。

从仓库根目录运行以下命令。增加 `--shard libhm_ioscache_shard_0.so`
可单独恢复一份。恢复写入尊重8GiB保留空间，并检查目标路径。

```sh
python3 artifacts/navigation-20261120/toggle-bootstrap-pipe-identity/springboard-shard-delta.py verify
python3 artifacts/navigation-20261120/toggle-bootstrap-pipe-identity/springboard-shard-delta.py restore
```
