# 2026-11-16 单宿主多 guest 研发记录

## 目标与起点

用户明确首个验收必须是两个 App 都保持运行，后台计时与网络继续。
已建立 active goal；不接受后台暂停/旧截图作为通过。
继续使用 stable 工作区 codex/recover-multiapp-network（基于 ff1394a）。
main 已有用户提交 d7bc408，保持不回退、不覆盖；stable 原有混合暂存/
未暂存修改仍保留。HDC 设备仍是 10.0.0.140:37269。
开始时磁盘约 14 GiB 可用；所有命令在原工作区复用缓存，不新建 worktree。

## 补记 11 月 13 日最后一段已完成的实验

前次结束/续接时未把最后实验补入专题，现依据原始证据补记，而非重新
声称今天复现：

- tests/native_multiguest_kernel.cpp、tests/multiguest_kernel/{napi.cpp,
  CMakeLists.txt,alias_fixture.cpp,signed_alias.cpp} 已保留。
- tools/verify_multiguest_kernel.py 在 Mac 上通过真实 Rust Darwin ABI +
  Native socket 后端并发检查。guest FD 都是 3；各自 kqueue/timer/TLS
  状态独立，停止 A 后 B 继续。没有运行 Mach-O 或 Apple 库。
- 使用已有已签名 probea 作为单个诊断宿主（不为 guest 各建应用），
  版本1000002，设备PID52063，内核双 context 检查通过，服务端18192字节。
- 同一签名 ELF 文件映射到两个私有数据视图，计数18/109互不影响。
  page=4096、span=16384；不是完整动态链接器，也未运行 Apple cache。
- 原始JSON的physicalSharingMeasured=false表示探针本身没读smaps。
  后处理hidumper smaps记录该fixture的12条段映射，其中4条Shared Clean
  非零、4条Private Dirty非零。不能把4条段映射说成4个独立库实例，
  也不能把该结果外推为完整cache节省比例。
- 证据：main artifacts/stable-multiapp-network/device-signed-alias/，
  observation.json、fixture-sharing.json、smaps.log、package.json等。
  主机最终检查：multiguest-kernel-host-final/verdict.json。

## 正确复现入口

在 /Users/oboard/Development/Harmonios-stable 下运行：

```sh
python3 tools/verify_multiguest_kernel.py --output <新证据目录>
python3 tools/prepare_multiguest_kernel_probe.py \
  artifacts/standalone-hosts/fun.oboard.harmonios.probea
python3 tools/build_standalone_host.py \
  artifacts/standalone-hosts/fun.oboard.harmonios.probea
python3 tools/verify_multiguest_device.py \
  artifacts/standalone-hosts/fun.oboard.harmonios.probea \
  --device 10.0.0.140:37269 --output <新设备证据目录>
```

prepare会递增诊断包版本；签名配置保留。不要覆盖旧证据目录。测试HAP
不包含Apple cache。Rust宿主缓存约1.2 GiB，CLI缓存约0.55 GiB，复用它们。

## 已遇到的测试搭建问题（不是运行时缺陷结论）

- hm_darwin_dispatch 返回0才是已处理，1是未处理。初版测试断言写反，
  已改正，不能把最初unhandled syscall20当成kernel不支持getpid。
- close路径还需要完整files回调注册；测试原先open为null造成close未
  进入已有处理路径。现用拒绝open的测试stub注册；不把Memory上下文
  传给依赖HmCacheImage的open实现。
- OHOS需要显式include sys/time.h才有timeval；已修复测试编译。
- 2026-11-01的文档已有/data/local/tmp直接执行ELF被拒绝的记录。
  使用签名测试HAP复用有效路径，不再重试被拒绝的壳执行。

## 本轮下一步

将最小iOS Mach-O代码AOT装入同一诊断宿主，guest代码实际发起Darwin
系统调用，分别运行计数/定时器与TCP。只替换诊断探针，不修改/取消
基线单guest运行时的target冲突保护，不把初步探针写成完整UIKit多开。
具体操作与结果在执行后继续追加。


## 最小 Mach-O 实验实现与首次设备结果

新增 tests/multiguest_macho/guest.c：arm64 iOS27 Mach-O 探针，guest 代码
自身发起 getpid/socket/connect/kqueue/kevent/read/write/close/clock，计数
保存于各自映射的可写数据中。它不运行 dyld 或 Apple frameworks。
Xcode ld 不允许动态可执行文件完全省略 libSystem，所以保留
/usr/lib/libSystem.B.dylib load command，明确验证 undefined symbol数为0；
没有实现或假装完成这条依赖的动态绑定。

新增 tools/prepare_multiguest_macho.py：保留原始 Mach-O，按实际代码
section只改写svc #0x80为既有Darwin BRK编码，再调用已有 pack-macho
--role bootstrap。bridged文件不再具有有效Apple签名，其执行授权来自
后续Harmony签名ELF/HAP；不要把它称为可安装到iPhone的已签名App。

将既有签名映射探针提取为 tests/multiguest_kernel/signed_probe_mapping.*。
它仅支持已知、无动态重定位需求的诊断fixture，不是通用ELF/dyld loader。
仍保留同文件映射与私有写入检查，按PT_LOAD权限检查guest读写边界。
新增 runner.cpp：SIGTRAP只处理当前线程所属映射内的既定Darwin BRK，
通过线程本地Context选择Rust Process；未知trap转交原handler。仅在诊断
探针生命周期安装，线程结束后恢复；未改生产signal/cache/target注册。

首次设备安装版本1000003：内核与旧签名映射检查仍通过；Mach-O部分
返回dlopen-signed-fixture errno2，原因是HAP缺少新.so，并非guest运行失败。
纯ASM SHARED目标使用了ASM链接规则，没有产生实际.so；已设置
LINKER_LANGUAGE CXX并添加依赖，确保主测试库构建依赖Mach-O fixture。
verify_multiguest_device.py已增加安装前库清单检查，缺库不再上设备。
证据 main artifacts/multiguest-20261116/macho-first/。

检查guest syscall wrapper时纠正Mach trap与BSD syscall carry约定：
负号Mach trap（如mach_absolute_time）不按BSD carry解释errno。
原始probe代码与打包脚本仍保留，无Apple cache/HSP全量构建。


## 当前关卡：手机锁屏，而非执行失败

版本1000005已成功安装，aa start被系统拒绝：10106102，屏幕锁定且开发
模式下不能自动解锁。power-shell wakeup只亮屏，不等于通过用户认证。
已请求用户在手机解锁并暂时保持屏幕亮着。没有关闭开发模式、关闭锁屏
安全或尝试绕过认证。探针代码尚未执行，不记录为guest异常或PASS。
此前版本1000003的探针运行PID37904，旧内核/映射项通过但缺Mach-O库；
和1000005锁屏失败是两种不同结果，不混用证据。

## HAP静态核对与复现命令

新增 tools/audit_multiguest_macho.py，读取实际signed HAP中的探针ELF：
查找导出入口hm_guest_macho_entry（ELF地址0x10000），确认11处svc改写
均为既定BRK 0xd42909a0，并位于可执行且不可写PT_LOAD。该检查通过，
但executionVerified=false；代码存在不等于设备执行通过。

prepare_multiguest_kernel_probe.py每次递增版本，build脚本保留8 GiB
余量；没有重新编译/打包多GiB的Apple cache。最新版准备为1000006，
最终静态核对和冻结清单写入artifacts/multiguest-20261116/ready-*。

解锁后，不必重建，直接执行：

```sh
cd /Users/oboard/Development/Harmonios-stable
python3 tools/verify_multiguest_device.py \
  artifacts/standalone-hosts/fun.oboard.harmonios.probea \
  --device 10.0.0.140:37269 --require-macho \
  --output /Users/oboard/Development/Harmonios/artifacts/multiguest-20261116/macho-unlocked
```

此脚本先核对signed HAP确实包含Mach-O库，然后只重装诊断宿主、亮屏、
启动、以真实PID过滤本次HiLog并保存单独判定。--require-macho要求新的
machoGuests项通过，不能因旧kernel项passed就判定整轮成功。
源码manifest、打包桥接清单与静态审查分别在artifacts/multiguest-macho/
及main的artifacts/multiguest-20261116/；脚本也写入包/库SHA-256。

## 与最终目标之间仍缺少的能力

这个探针将运行实际iOS Mach-O机器码与Darwin ABI，但没有dyld、Foundation、
UIKit，没有两个真实UI App，也没有实际UI切换。phase只是宿主调度标签。
它能证明guest代码层的TLS路由、私有数据、timer/network并行，不能证明
完整App状态隔离。下一层仍需Apple cache私有数据/重定位、PAC、ObjC和
UIKit单例、回调归属、surface/输入、持续生命周期隔离。生产target冲突
拒绝、scene、signal和已验证出帧路径本轮未改。


## 解锁后的真实 guest 执行结果（已验证）

用户已解锁；阻碍解除。1000006首次实际运行PID47572：两个guest确实
执行了getpid/socket/connect等指令，各收到独立逻辑PID100/101和FD3，
随后在阻塞kevent上返回ENOTSUP=45。并非映射失败或signal处理串扰。
原因：ordinary_kqueue.rs要求阻塞等待注册wait_leave/wait_enter，而测试
宿主漏注册；旧kernel检查只做零超时poll，没覆盖该条件。

已在诊断Context注册等待作用域钩子并记录进出计数（此探针不持有全局
执行mutex，所以钩子只记账；真实等待由既有Rust实现执行，未伪造时钟）。
EntryAbility增加应用窗口keepScreenOn，避免运行时自动黑屏；未修改系统
锁屏设置。新版本1000007、PID48949通过：

- A/B实际Darwin trap分别1079/1479次，身份100/101，FD均3，error=0。
- A三个phase的timer ticks 68/100/100，TCP轮次68/100/100。
- B四个phase的timer ticks与TCP轮次68/100/100/100；A停止后B仍前进。
- wait leave/enter：A 1401/1401，B 1908/1908，全部平衡。
- 独立回环服务端实际/预期字节均15264。
- phase是调度标签；没有实际UI切换。两个实例来自同一个最小Mach-O，
  不等于两个不同的完整iOS App，更不等于UIKit多开通过。

证据：artifacts/multiguest-20261116/macho-wait-hooks/。

## 真实 Apple cache 同文件映射与叶函数（已验证）

为不复制/重打包cache，新增tools/prepare_single_host_cache_probe.py，
在原fun.oboard.hamintosh下生成multiguestdiag **feature HAP**，不是每
App一个新bundle。使用原签名配置和原versionCode1000041，复用设备上
已经安装的ioscache HSP。诊断代码只在自己的新native库内，不替换原
libharmonios.so；安装前检查原宿主版本，更新仅卸载匹配的诊断模块。

构建脚本支持diagnosticModule；设备脚本增加--require-cache。构建与
部署均命令行完成，HAP仅约26 MiB，未携带多GiB cache ELF，未调用cache
模块打包。AppScope/signing配置仅写入忽略的本机generated project。

从既有cache export trie解析libsystem_platform的__platform_strlen，
偏移204966112。最初查询___platform_strlen多了一个下划线，无此导出；
解析后核对实际UUID55c72a0a0bfa3cd1b18ca83ff3411ac3及函数头16字节。
注意subcache header也有dyld magic，必须匹配primary UUID才能定位base，
只匹配magic会误选最后一个subcache。ELF base实际0x18000，函数ELF地址
0xc3908e0，291个program headers，完整映射span6395527168字节。

signed_probe_mapping新增显式span/header上限参数和symbol addend；默认
小探针仍限制64 MiB/64 headers，只有已核对的cache叶函数允许8 GiB/
1024 headers。仍不处理动态重定位、Apple cache数据初始化或ObjC。

主宿主PID52919设备结果：

- 原kernel检查通过；实际Mach-O双实例仍通过，服务端14904字节。
- Apple strlen原始视图+两个alias，30组不同偏移/长度均正确。
- 保持appleWritableStateInitialized=false、dyldExecuted=false、
  fullIOSAppAcceptance=false，避免把leaf结果写成App兼容通过。
- cache smaps中1127条段映射，文件映射合计RSS24 kB、PSS约15 kB、
  Shared Clean12 kB；这里只执行极少代码且未初始化可写状态，不能用
  此数字预测完整App内存。RSS会重复计算共享页，PSS有整数取整误差。

证据：artifacts/multiguest-20261116/apple-cache-leaf/（包括package、
observation、smaps、cache-sharing等），apple-cache-leaf.json保存导出信息。
冻结HAP与源码hash：stage-execution-manifest.json。

复现（宿主必须仍为1000041，且有ioscache）：

```sh
python3 tools/build_standalone_host.py artifacts/single-host-cache-probe
python3 tools/verify_multiguest_device.py artifacts/single-host-cache-probe \
  --device 10.0.0.140:37269 --require-macho --require-cache \
  --output <新的设备证据目录>
```

## 安装诊断模块后的出帧回归（已验证）

使用设备原有ContentMatrixB安装产物冷启动，PID53260，仍取得相同
hash 0x194bab7ffe1a76a5、1272×2860、1693440红色像素。
观察记录总用时36.29秒（包含截图/采集，不当作精确首帧延迟）。
证据：artifacts/stable-multiapp-network/baseline-after-cache-leaf/。
没有重建/替换已验证生产hmruntime HSP、cache HSP或guest HAP。

## 下一处必须真正实现的隔离

cache_image.cpp中的ranges、bootstrapRanges、targetRanges、dataPager和
anonymousRegions仍为全局；每次prepare会reset，仍不能双完整App并发。
下一步将这些变为HmCacheImage持有的独立内存上下文，并以两个cache
alias+实际data pack验证pager加载、私有写入、heap/权限/释放互不串扰。
同时保留旧默认路径的生命周期，不能让probe通过却破坏旧渲染对象。
ObjC AOT仍是全局，新私有上下文在未实现ObjC隔离前必须拒绝该全局
fallback，不可授权访问另一个guest的AOT/heap范围。

后续仍需独立bootstrap dyld、target descriptor、ObjC、scene/worker、
回调、surface和输入路由；未完成最终目标。当前goal保持active。


## cache 内存上下文隔离（新源码已在诊断模块设备通过）

将 native/platform/cache_image.cpp 的 ranges/bootstrapRanges/targetRanges、
dataPager 和 anonymousRegions 收入 HmCacheImage 持有的 HmCacheMemory。
copy-in/out、fault、protect、map/file-map、deallocate 都按显式 context 查找。
legacy 默认映射保留至下一次串行启动，避免探针返回后 renderer 对象的堆被
提前回收。PAC 模式 latch 改 atomic，固定 commpage 初始化串行化。默认
ObjC AOT 仍是全局；私有视图禁止该 fallback，不能授权另一 guest 的内存。
私有 target 尚未实现，带 HM_HAS_AOT_TARGET 的 private API 明确拒绝。

修改前的 cache_image.cpp/h 及旧 signed hmruntime HSP 已 COW 保存于
artifacts/multiguest-20261116/pre-memory-context/。原 HSP 尚未被设备替换。
生产全部宏（cache/bootstrap/target/ObjC）cache_image.cpp 和 execution_probe.cpp
使用真实 compile_commands 完成 syntax-only 检查，只有 SDK 原有 toolchain
unused warning。另构建小型诊断 HAP（version1000041、同一宿主 feature）。
其新 VM 符号用 linker version script/local 与 exclude-libs 隔离，避免和原
hmruntime 同名符号互相绑定。没有把巨大 cache 链接输入复制进 HAP。

第一轮 PID61873：真实 cache pack 各加载1页、私有写入、跨 cache/heap
拒绝、权限/部分释放、A heap销毁后B继续访问均通过。descriptor rebase=0，
不能声称此轮覆盖指针重定位。因此补读同一已校验 pack 的 chained pointer，
分别按 A/B base 和 PAC modifier 验证实际值，并增加两线程各1000次堆读写。
第二轮 PID63161 通过：A/B各2页，deferredRebaseCases=1；私有堆并发检查
与A释放后B存活均通过。旧 kernel、Mach-O timer/TCP（15024字节）、Apple
strlen30组同时通过。这里是生产VM代码的诊断整合，不是完整App多开。
数据包路径在这个设备专用探针中固定为 /data/storage/el2/base/files/sysroot。
映射保留由 SignedProbeView 所有者负责，context销毁验证的是匿名heap回收，
不是完整cache reservation释放。尚未初始化dyld/ObjC/UIKit。

证据：cache-memory-first/、cache-memory-rebase-concurrent/，均位于 main
artifacts/multiguest-20261116/。第二轮复现：

```sh
python3 tools/build_standalone_host.py artifacts/single-host-cache-probe
python3 tools/verify_multiguest_device.py artifacts/single-host-cache-probe \
  --device 10.0.0.140:37269 --require-macho --require-cache --require-memory \
  --output <新的证据目录>
```

本轮没有失败的设备执行；两次额外构建是补充重定位/并发覆盖及最终源码
重编，记录在 cache-memory-build*.log 与 generated project 的
build-multiguestdiag.log。当前约14GiB可用，保留8GiB guard。不全量构建
cache。下一步只构建hmruntime模块并验证新上下文默认路径出帧，先保存
旧HSP，后决定安全部署方式；未验证前不写成生产渲染通过。


## 新运行时默认出帧路径（已验证）

只执行 hmruntime:assembleHsp，6秒左右完成，未触发ioscache包装。新旧
signed HSP都是约31MiB（此前聊天估计51MiB不准确，以文件stat为准）。
新增默认入口日志 memoryContext=per-image-v1，用于确认设备真正执行新代码。
HDC独立安装新hmruntime HSP成功，宿主versionCode仍1000041；没有卸载
原宿主/cache/guest。原包冻结在pre-memory-context，新包冻结为
memory-context-runtime-1000041.hsp，package JSON含HSP和native库SHA。
安装回执不是安装后字节readback；新日志标记提供实际代码执行证据。

首次frame observer误在安装子进程尚未结束时启动，未观察到进程；主动
Ctrl-C结束，目录baseline-memory-context-v1保留，不计冷启动成败。
正确顺序必须等待安装完成后才启动。第二次按顺序运行，PID65077：
日志确认per-image-v1，37.26秒观察记录总时间（含截图），红色首帧hash
仍0x194bab7ffe1a76a5、1272×2860、1693440red。证据为main
artifacts/stable-multiapp-network/baseline-memory-context-v1-ordered/。
这是一轮新运行时出帧回归通过，不是10/10稳定性验收，也不是完整多开。

诊断库dynsym审查确认只有RegisterMultiGuestKernel为定义的GLOBAL导出，
生产cache VM/同名Rust符号均本地化；cache-memory-export-audit.txt已保存。
当前手机使用新hmruntime，原ContentMatrixB保持前台。若需恢复旧运行时：
先force-stop fun.oboard.hamintosh，hdc install保存的
pre-memory-context/hmruntime-default-signed.hsp，等待成功后重新冷启动。
无需卸载整个宿主或重打包巨大cache。约14GiB可用，未删源固件或历史证据。


## bootstrap dyld 私有映射（初始化/权限通过，尚未执行dyld）

继续扩展同一诊断模块：复用已审核生成的apple-dyld/packed_dyld.S/h/ld，
生成小型signed libhm_guest_dyld_fixture.so，不重新提取固件，也不重建cache。
诊断CMake复制ASM到build目录，仅去除hm_dyld_image/original的hidden以供
该测试库链接和映射；生产生成文件不修改。fixture导出字节与原生成输入一致。
诊断VM开启HM_HAS_BOOT_DYLD，hm_prepare_cache_view显式接收独立bootstrap
base；缺少该base明确返回private-bootstrap-mapping-required。原默认入口
仍保持串行、不把此API当作完整并发入口。

PID2816，bootstrap-memory-first/：两份dyld映射7个segment逐一通过：
只读/可执行段不能通过copy-out写入；可写段A改动不影响B；跨context访问
拒绝；两个entry分别落在各自base+23184。hm_reset_bootstrap_data和
hm_validate_aot_image均实际完成。cache页重定位/1000次并发堆检查、旧
kernel/实际Mach-O timer和TCP继续通过，serverBytes15024。
这里**没有调用Apple dyld入口**，没有执行UIKit/完整App，不可写成双App
启动成功。新的--require-bootstrap同时验证打包含fixture和结果bootstrapViews=2。
构建日志bootstrap-memory-build.log，产物冻结bootstrap-memory-feature-1000041.hap。

```sh
python3 tools/build_standalone_host.py artifacts/single-host-cache-probe
python3 tools/verify_multiguest_device.py artifacts/single-host-cache-probe \
  --device 10.0.0.140:37269 --require-macho --require-cache --require-memory \
  --require-bootstrap --output <新的证据目录>
```

Python编译检查和git diff --check通过。手机最后在multiguestdiag结果页；
生产hmruntime仍是此前已出帧的per-image-v1，version1000041。目标保持active。
下一步：target descriptor/image按guest隔离，并将执行路径中的g_activeGuest、
g_activeProcess、scene、worker和surface收拢到guest会话；严格boundTarget
冲突保护不能先删。现阶段factory在带HM_HAS_AOT_TARGET的生产构建里仍
拒绝private target，因为它没有独立target输入。这是明确待实现边界。


## target 描述/私有映射与线程作用域（设备隔离通过）

上一goal轮属于进展：已有源码改动与真实设备结果。本轮沿用原目标，不把
诊断PASS当成完整多开。修改前cache_image/target_image四份源文件保存在
pre-target-context/；此前已出帧的per-image-v1 HSP仍在main冻结目录。

增加HmTargetScope：线程局部选择descriptor，析构恢复前一层；未设置时
回落到原严格绑定的legacy target。boundTarget改lock-free atomic CAS，
同时绑定两个不同target仍返回-2，没有删除冲突保护。descriptor入口和
segment边界、权限、排序、16KiB对齐统一校验，错误描述不进入prepare。
HmCacheImage持有descriptor快照，target ranges取自显式输入；目标AOT
构建的私有factory现在要求cache/独立bootstrap/独立target三者齐全。
metadata数组仍借用已加载target库，库必须保持加载；快照不复制所有数组。

诊断从实际Mach-O header独立解析target segments，给两个签名alias各建
描述（同一最小guest的两份实例，不是两个不同UIKit App）。设备PID6816：
target私有写入/代码不可写/跨guest拒绝通过；每线程1000次scope选择与
嵌套恢复通过；legacy相同描述重复bind成功、不同描述返回-2、无效描述
返回-1；缺少target或无效entry明确拒绝。cache/heap/bootstrap、实际
Mach-O timer/TCP旧项也通过，服务端14712字节。证据target-context-first/。

首次构建缺少packed_bootstrap.h include目录，未部署；已保存详细
build-missing-header日志并补上唯一生成目录后构建通过。没有重生成固件。
verify_multiguest_device.py增加--require-target，必须检查targetViews=2，
避免旧产物误通过。命令沿用上节，加--require-target。

启动hm_start_cached_dyld、Execute、GuestWorkers::Run/RunDynamic与动态
线程校验已接入持有HmCacheImage.target的scope。真实production宏variant
5个改动C++文件syntax-only通过，完整hmruntime构建/出帧待本轮继续验证。
g_activeGuest/g_activeProcess/scene/ObjC仍未完成会话化，probeMutex仍保留，
所以还不能并发启动两个完整App。不能因为新增scope就删全局锁或guard。


## scoped target 接入生产出帧（已验证）

仅hmruntime模块构建通过（约6秒）；安装完毕后才运行frame observer，
未重复上一轮安装/启动重叠。新包冻结target-context-runtime-1000041.hsp，
package JSON保留HSP/native SHA；未重建cache或guest。原per-image-v1包
仍在memory-context-runtime-1000041.hsp，可force-stop后仅安装该HSP恢复。

PID8471日志确认 targetContext=scoped-v1，32.965秒总观察时间（含截图），
ContentMatrixB出帧hash0x194bab7ffe1a76a5、1272×2860、1693440red。
这是scope真实接入启动/工作线程后的出帧证据，不是只做语法或空作用域测试。
main artifacts/stable-multiapp-network/baseline-target-context-v1/保存结果、
截图和日志；target-context-first/是单独的target/cache隔离诊断结果。
Python编译和git diff --check通过；磁盘约14GiB，8GiB guard未绕过。
手机最后在原ContentMatrixB前台，新hmruntime已安装，goal仍active。

### 下一处会话化的源码边界（本轮只定位，尚未修改）

- execution_probe/state.cpp：g_activeGuest/g_activeProcess/g_guestBegin/End、
  appCodeExecuted/applicationEstablished、window/touch标记、console计数、
  guestGate仍是共享的。已有TLS保存单个host线程的trap证据，应保留线程性。
- workers.cpp：g_activeWorkers仍单值，workers根/动态线程已有targetScope，
  还需继承相同guest session。timer有180秒诊断超时，最终持续运行不能仍
  由该诊断上限终止。不可先把timer删掉来掩盖生命周期问题。
- input.cpp：匿名namespace中的guestTouchMutex/guestTouchQueue为全局，
  UI入口和guest消费必须按同一会话路由，cancel也不能杀另一个App。
- render_server.cpp：g_rs*地址和EnsureRenderServerPort内static attempted/
  ensureCalls绑定具体cache映射，需按guest隔离。只有改state.cpp还不充分。
- previousActions和sigaction是宿主进程资源，需要共用且安全注册的信号分发；
  不能给每guest直接覆盖同一signal处理器或仅删除probeMutex。
- ObjC AOT、scene静态状态、surface/frame-ring和前台选中guest仍需梳理。
  GPU设备/不可变代码可共享，guest对象地址/线程/窗口/输入不能共享。

下一次先读本节和当前源码，不重建固件、不创建新worktree、不移除boundTarget
保护。只有会话实际拥有私有target/cache/bootstrap并将工作线程/回调全部
路由后，才能开放第二个完整App启动与后台timer/network验收。


## GuestSessionState：执行共享状态、输入与等待门（诊断设备通过）

上一goal轮为进展：scoped target生产出帧已验证；本轮继续原完整目标。
新增execution_probe/session_state.h/cpp，把原guest共享事实移入会话对象：
process/cache/worker指针、cache范围、entry/window/touch/console标志、safe
area/scale、XPC audit、等待mutex、触摸队列，以及render-server地址和隐藏
static状态。字体swizzle原IMP和persistentTouch也移入会话（它们包含guest
地址，不能跨cache alias共享）。线程自己的trap/故障/UiSnapshot TLS保持
不变，process-wide信号action/probeMutex仍保留。

CurrentSession使用已初始化TLS指针选择，未显式选择时回落LegacySession，
保持旧NAPI和单App启动行为。Execute可接收显式session，worker构造捕获
该session并在root/dynamic/timer线程进入scope。SetSessionProcess与触摸队列
同一mutex同步，避免UI cancel与process销毁交错；回调归属不能由最后一次
全局赋值决定。增加DispatchSessionTouch/CancelGuestSession显式路由入口，
尚未开放ArkTS多guest会话注册API，也没有移除全局执行guard。

GuestWaitLeave/Enter迁到session_state.cpp，等待门按session独立。heldGate
记录实际持有的mutex，leave释放原门。切换session scope的前提是没有持门，
或仍选择同一session；会话owner必须在销毁前join worker并摘除UI回调。

15个受影响production C++文件syntax-only通过。首次检查发现机械替换把
result的三个输出字段误写成result.CurrentSession()，已修正；未部署该中间
版本。新增session probe链接真实session/input代码和Rust process；CMake
小型诊断构建通过，未重打包cache。设备PID13533：

- A持有等待门时B仍进入自己的门；同一个A的mutex确实被持有。
- 两线程各1000次窗口/render地址/触摸入队消费检查通过，嵌套scope恢复。
- 取消A清空A的window/队列，B仍保留自己的window/队列和输入坐标。
- 原真实Mach-O probe改用生产session gate和cancel路径，两个guest仍执行
  timer/TCP，A退出并取消后B继续phase3的100 ticks/100轮TCP。
  实际/预期服务端均14976字节，A/B wait leave/enter分别1390/1390、
  1886/1886。仍然是同一最小guest的两份实例，没有dyld/UIKit UI切换。
- cache/bootstrap/target旧检查同时通过。证据session-context-first/，
  --require-session必须同时检查guestSessions.passed和macho sessionGatesUsed。

production hmruntime完整构建与默认出帧回归继续进行，尚未据此宣布新生产
运行时验证完成。pre-session-context/保存改前源码，target-context-runtime-
1000041.hsp是上一已出帧的签名恢复包。当前约14GiB空闲，8GiB保留。


## session 接入生产出帧（已验证）

hmruntime模块完整构建通过（7秒），只更新约31MiB HSP，version仍1000041。
等待安装完成后启动原ContentMatrixB，PID15177。日志确认
executionSession=per-guest-v1，35.17秒总观察时间（含截图），首帧hash仍
0x194bab7ffe1a76a5、1272×2860、1693440red。原guest/cache未替换。
证据：main artifacts/stable-multiapp-network/baseline-session-context-v1/。
新包冻结session-context-runtime-1000041.hsp，package JSON含完整SHA与
native库SHA；安装后未readback字节，新日志标记是实际代码执行证据。
若恢复上一版，force-stop后单独安装target-context-runtime-1000041.hsp，
等待成功再冷启动，无需卸载宿主/重打包cache。

构建另报告scene_guard.cpp:143的size_t/%u、scene.cpp:38的unsigned long/
%llu旧格式警告；本轮没有为消除此警告而额外改动路径。Python编译与
完整git diff --check通过。约14GiB可用，8GiB guard保留。设备最后在
ContentMatrixB前台；hmruntime已是session版本。完整目标仍active。

### 继续通向真实双App的具体缺口

1. 原hm_start_cached_dyld仍自行prepare默认全局cache并走LegacySession。
   Execute现已可接收显式session，但没有App会话owner/registry/启动入口。
   下一步应让owner保有cache/bootstrap/target三份签名映射和metadata、
   session、process与worker根线程，UI按会话handle发输入/选择前台。
2. 私有映射helper目前在tests/multiguest_kernel，仅允许已知签名ELF的
   packed Apple代码；迁入生产需明确所有权和来源，不能把任意ELF alias
   当成完整可重定位native库。hmruntime中的hm_dyld_image是hidden，生产
   可用已知anchor+dladdr求映射偏移，不能依赖dlsym可见性。
3. ObjC AOT还未按cache实例隔离。objc_aot.cpp仍有pendingImage/reservation/
   permissions和HM_OBJC_POOLS全局，私有cache当前拒绝legacy AOT fallback。
   全App需要独立pre-signed objc image/pools，不能通过打开fallback冒充支持。
   packed dyld与这些pool都在同一runtime ELF，可在一份runtime alias内
   按相对偏移寻址，避免为每种辅助区重复建立独立副本。
4. ProbeSignal基于TLS可选择guest，但previousActions/sigaction仍进程共享，
   Execute还持probeMutex。必须先做安全共享注册/撤销，再开放并发根启动。
   不可仅删锁。signal.cpp的sigLogCount仍static非atomic（诊断计数）。
5. scene.cpp的appleHidSetupFaulted/bksDeliveryProbeFaulted等static及若干
   一次性诊断标记仍未收拢；surface/frame ring/前台路由也未完成。字体IMP/
   persistentTouch已迁入session，不代表全部UIKit/Metal回调归属已完成。
6. worker180秒timer仍作为旧诊断保护；最终长驻App owner应有显式停止流程，
   不以该诊断上限代表后台持续运行。本轮未修改或绕过它。

上述是剩余实现边界，不是新的完成定义。最终仍要求同宿主两个真实App、
前后台切换后timer/network持续、状态/输入/生命周期独立，并保住可复建
出帧基线。当前诊断不执行dyld/UIKit，不能用它替代最终验收。


## ObjC AOT 私有状态和签名映射所有权（诊断已通过）

上一轮为进展（session版本已出帧）；本轮继续原双完整App目标。改动前
objc_aot/cache_image头与实现及native policy测试保存于pre-objc-context/。

ObjC pendingImage/imageReserved、permissions和pool预留位从全局移入
HmCacheImage.objc共享持有的HmObjcAotState。cache VM、fcntl、map_file、
remap均从明确context取状态；私有factory要求显式HmObjcAotMapping，
不能回退legacy。代码image/pool只借用调用方的已签名ELF视图，不生成RX
页面、不运行时复制指令。初始化先核对不可变image/pool代码和地址边界，
验证全部通过后才清理本guest的数据页；拒绝重叠池和任何legacy地址范围。
旧默认路径创建独立状态但使用原签名地址，并由legacyMemory保留生命周期。

首次诊断PID19535被invalid-objc-image-view拒绝。原因是此前测试mapper只
按4KiB宿主页预留，ELF/Apple范围需要16KiB对齐，不是签名或网络回归。
修正预留为至少16KiB并遵从PT_LOAD.p_align（上限2MiB），仅释放对齐用的
prefix/suffix，保持file-backed RX/COW；没有删除对齐/权限检查。
PID21097重跑通过：两个view各8个pool，A耗尽不影响B，pending状态独立，
RX写拒绝、跨guest读/保护/remap/释放拒绝、A释放/recycle后B数据仍在；
真实/usr/lib/libobjc-trampolines.dylib完整字节/CodeDirectory匹配通过，
一字节不同的临时文件被拒绝（测试文件已unlink），不修改原sysroot输入。
证据objc-context-first/（失败）与objc-context-aligned/（通过）。

随后将同一映射实现移入production native/platform/signed_guest_view.h/cpp：
HmSignedGuestView以RAII持有单份PT_LOAD映射，Clear/失败回滚负责释放；
Alias从原库anchor翻译到本guest地址并检查范围/权限。库必须由session owner
保持加载，metadata仍借用原库。只供已签名、离线packed的Apple代码使用，
不重做native ELF动态重定位/构造函数/TLS，不作为任意ELF加载器。
原测试helper现在只是dlopen/dlsym后两次调用该生产实现的薄包装，避免两份
mapper实现漂移。完整runtime所有权/owner入口还没接通，不能因新增RAII就
宣布真实App已运行在private映射中。

生产mapper版本PID（见objc-core-mapping-final/observation.json）再次通过
全部cache/bootstrap/target/ObjC/session检查，原Mach-O timer/TCP继续通过。
--require-objc要求cacheMemory.objcAot.passed。诊断库复用生成的dyld与
objc_trampolines ASM（仅在测试副本导出hidden锚点），仍无巨大cache复制。
Apple trampoline指令本轮没有实际调用，dyld/UIKit完整private启动尚未验证。

native_objc_aot.cpp原policy测试已按显式context更新，保留文件篡改/RX权限/
池边界检查，并新增两个private context、拒绝legacy池置换/重叠及reset互不
影响；host clang++测试通过。synthetic头补齐hm_objc_source零字节alias，
仍不含Apple代码。生产宏cache_image/objc_aot语法检查通过。

本轮继续构建并验证默认生产出帧，未替换cache/guest，旧session HSP保留。


## ObjC context 与生产mapper版本出帧（已验证）

生产mapper最终诊断PID23678再次通过（objc-core-mapping-final/），A/B各8个
签名ObjC池；Mach-O计时/TCP、session隔离等旧项一起通过。之后仅构建
hmruntime HSP，增加objcContext=per-image-v1的独特日志标记；首个构建后
补标记再构建，未重复cache打包。最终HSP冻结objc-context-runtime-1000041.hsp，
package JSON含HSP/native SHA，versionCode仍1000041。新日志是实际执行
证据，未声称做了安装后原始字节readback。

等待安装成功后冷启动ContentMatrixB，PID26324，34.891秒观察记录总时间
（包含截图），帧hash仍0x194bab7ffe1a76a5、1272×2860、1693440red。
证据main artifacts/stable-multiapp-network/baseline-objc-context-v1/。
这证明新的context化ObjC默认路径保住出帧，不是private UIKit启动验证，
也不是同一新安装产物10/10验收。手机最后使用新runtime，原guest在前台。
恢复上一轮：force-stop宿主，安装session-context-runtime-1000041.hsp，
等成功再冷启动；cache/guest仍无需重装。

本轮本机测试命令（synthetic policy，不含Apple代码）：

```sh
clang++ -std=c++17 -DHM_HAS_OBJC_AOT=1 -Inative/platform -Itests/objc_aot \
  tests/native_objc_aot.cpp native/platform/objc_aot.cpp -o artifacts/native-objc-aot-test
artifacts/native-objc-aot-test
```

设备复现使用上一节verify命令全部require选项，再加--require-objc。
Python语法、git diff --check通过，保留8GiB门槛，当前约14GiB可用。
所有签名/固件/cache输入保留，诊断HAP仅更新同一multiguestdiag模块。

### 下一轮必须接到完整App的入口

优先让一个实际UIKit App通过新的private ownership路径出帧，不能继续
只加独立policy探针：session owner持有HmSignedGuestView的cache/runtime/
target三份映射，runtime一份同时包含dyld和ObjC image/pools；用Alias翻译
这些hidden anchor，给target descriptor快照改image，传给私有cache factory。
原始target/library要保持加载；销毁顺序必须先停/join线程、清理cache/context，
最后unmap映射。HmSignedGuestView只负责映射，不负责App生命周期。

需要从hm_start_cached_dyld提取接受prepared cache+显式GuestSessionState的
入口，沿用真实Apple dyld/scene执行路径。先保持probeMutex，验证一份完整
private App出帧；通过后再做进程级signal注册/两根并发、前台surface路由。
旧target库已有hm_target_descriptor_v1，可取描述；旧register/global bind
冲突保护仍保留，不应以删除它作为多开实现。

另一个明确的剩余跨guest状态：native/graphics/ca_renderer_probe.cpp中的
RuntimeApi g_rt、g_runtimeReady、g_facadeClasses、EntryPoints g_entries以及
EnsureFacades/EnsureEntryPoints/EnsureScene1/3EntryPoints的ready缓存包含guest
函数/类/对象地址，仍需按会话隔离。底层Rust Metal设备和可共享资源可以
共用，但不能共用这些指向不同Apple cache视图的地址。第一次private App
在新PID运行可能通过，不能据此推断第二个会话的图形回调也正确。


## 接入真实UIKit private启动（本轮进行中）

上一轮为进展：ObjC context与production mapper设备/默认出帧都已通过。
本轮新增HmGuestSessionOwner，按声明逆序释放session/cache/三份映射/原库
pin；runtime同一份alias同时承载dyld和ObjC池。Prepare核对target与bootstrap
权限范围、重置private App可写段、逐字节验证AOT预期，再初始化私有cache。
原始库保持加载，路径字符串由owner持有。pre-private-ui/保存旧入口源码与
旧ContentMatrixB signed HAP，旧ObjC HSP已在冻结目录。

从hm_start_cached_dyld提取hm_start_prepared_dyld(cache,header,paths,session)，
沿用原Apple dyld/scene/worker执行，不重写图形链路；原默认函数仍prepare
legacy cache并保持串行。新增runPrivateDiagnostics NAPI入口，旧入口不变。
AppRunner只在Want参数privateGuest=true时选该路径，CLI可用aa --pb。
模板、实际ContentB AppRunner和d.ts一起更新，尚未把它作为默认产品路径。

这是一份完整private UIKit启动实验；进程只允许创建一份private实验owner，
运行结束后仍保留到进程退出，避免尚未会话化的renderer缓存指向已unmap
地址。该单槽保护是阶段性边界，不是最终多开方案；后续registry取代它，
不能写成支持两个完整App。当前private实验UI输入还走旧legacy默认入口，
本轮先验证首帧，不宣称private输入/前台路由已完成。

三个新增/改动入口C++文件在真实production宏下syntax-only通过，hmruntime
完整构建通过（约6秒）。只继续构建ContentB的小feature HAP；不打包cache。
下一步安装两份小产物，先用privateGuest=true设备验收实际出帧，再对照
默认入口；未验证前不写为private UIKit成功。


### 首次完整private App：已进入UIKit/Metal，但未出帧

private-ui-first/ PID33693：Guest memory mode=private；cache/bootstrap/target
分别不同于original地址，AOT逐字节验证、Apple dyld和真实App入口均通过。
进入UIKit scene与CARenderer后停在encoder setViewport日志，90秒无帧。
进程仍活着，CPU显示大量minor page fault；尚不能判断是锁还是信号循环。
不能把这一轮写成private出帧成功。processdump命令被系统拒绝；没有改系统
权限，改用hidumper与进程可读信息，证据均保留。一次processdump重定向
误用了stable下不存在的证据目录，未执行；改绝对main证据路径后才得权限拒绝。

同一已安装HSP/HAP、--no-install --legacy冷启动对照PID33847通过：31.53秒
原hash出帧，private-ui-legacy-control/。对照也打印4452x10010 viewport，
所以viewport数值并不是本轮已确定的回归根因，不能据此改缩放来碰运气。

新增tools/verify_private_guest_frame.py：只允许固定host版本1000041的小型
hmruntime与ContentB feature包，拒绝夹带cache库；保存HAP/HSP/native哈希，
有意force-stop宿主，安装HSP后仅卸载/重装ContentB模块（-k保留数据），
检查其余modules仍在；再--pb privateGuest true启动，按本次PID收集日志、
实际App入口/三份映射地址/guest-layer-snapshot与原hash，而非泛红色判断。
--no-install --legacy是上述同产物控制。失败也保存result.json和截图。

为了区分阻塞与信号循环，增加每session lock-free signalCount与最后的
PC/LR/address采样，在ProbeSignal入口只做TLS/原子操作；UI每2秒通过只读
getPrivateDiagnosticState记录，不在signal里做backtrace或分配。采样入口只
读保留owner的原子状态；owner仍存活到进程退出。采样版本构建/重跑继续。


### 首个真实private UIKit出帧（已验证，原因审计仍在）

采样版本private-ui-signal-snapshot/ PID39251：31.81秒取得真实
ContentMatrixB guest-layer-snapshot，1272×2860、hash0x194bab7ffe1a76a5、
1693440red。cache=0x60585a8000（original=0x5ed8018000），bootstrap=
0x61d74f8000（original=0x6056f68000），target=0x5b71ca8000（original=
0x5b7ff88000）。原App PC0x5b71cc2618落在私有target内；沿原Apple dyld/
UIKit/Metal链路，不是最小Mach-O或纯policy测试。新owner持有三份映射与
ObjC池，并通过prepared-cache入口执行。第一张完整private App画面已取得。

首轮PID33693无帧仍是真实失败，不能因为采样版本通过就说观测代码修复了
根因。采样看到大量SIGTRAP仍能正常推进并出帧；数量高本身不等于异常
循环。取样PC cache+0x409920对应0xd42942e0桥接指令，也不能误写成新的
原生syscall断点。后续以相同安装产物--no-install冷启动复验；未达10/10。

冻结private-ui-runtime-1000041.hsp、private-ui-contentb-1000041.hap和
private-ui-source-checkpoint.json。device packages.json含实际上传产物/native
SHA，仍不声称完成安装后字节readback。当前继续复验同一产物，不改源码。


### 固定产物复验发现不稳定（不按成功收口）

private-ui-repeat-2/ PID40349与snapshot成功轮相同HSP/HAP、--no-install，
仍90秒无帧。采样最后number=11，PC cache+0x483d50、LR cache+0x4e267c、
address cache+0x75d2bbc8，之后signalCount固定704990。不能认定为信号风暴：
计数停止本身不支持该结论。进程/线程仍活，后续先force-stop避免持续耗CPU。

反汇编（LLVM objdump -D，ELF地址=cache offset+0x18000）显示PC在strcmp的
ldrb w5,[x1],#1，LR来自一次字符串查找比较。只读pack中mapping606覆盖
0x71cec000..+0xb868000，initial protection=1，fault处源字符串为resolveTexture。
本机该16KiB页CRC 0xaa5f6485匹配索引。pack实际路径是main
artifacts/ios27-data/cache-data.pack，staged-sysroot里没有它；初次查错路径
未作任何写入。一次follow全artifacts搜索遇到历史cache-view悬空链接，
后改精确文件glob/no-messages找到，不修复/删除这些旧历史输入。

采样进一步加入SIGSEGV当前handler是否仍为ProbeSignal、其模块、legacy
signalCount，以及最后一次fault是否已由pager成功加载/错误文本。它只读
已保留对象和原子值，不在signal里查询sigaction或分配。用于区分pager错误、
上下文归属改变与其他库改写signal处理；目前这些只是待验证假设。

截至此处固定snapshot产物private为1/2，不是2/2或已稳定；前一非采样产物
另有0/1失败。唯一private成功截图已实际查看，屏幕显示红色ContentB画面，
不是仅后台buffer读回。下一轮仍在缩小完整private渲染的第一分叉点。


### handler/pager假设被新证据收窄；继续采样实际执行PC

private-ui-handler-check/ PID25890仍无帧，但停滞时segvHandlerOurs=true、
handler来自libharmonios.so，legacySignals=4没有增长，lastFaultLoaded=1、
pagerError为空。不能继续把失败解释为已证实的handler被其他库替换或CRC
失败，也不能单凭最后一次SIGSEGV把它认定为未处理异常。已force-stop。

新增仅private诊断启用的宿主线程采样：选择一个当前SIG_DFL的高位实时
signal，保留SIGSEGV/BUS/TRAP处理，UI只向本进程记录的root TID发信号；
handler只复制ucontext PC/LR/SP/FP/mask到原子字段，不做backtrace/分配。
UI用process_vm_readv读取本进程FP链，最多8帧，再dladdr解释native模块。
原有signal计数和handler/pager查询仍保留。SDK已有signal-safe BacktraceFromFp
API，但本轮没有依赖新版本符号或改系统权限。owner未运行时不再发采样信号。
构建通过，接下来用捕获到的真实PC而不是最后一条日志判断停在哪里。


### 实际root PC指向PAC签名地址，发现ELF调用ABI不一致

private-ui-root-sample/ PID30059采样多次稳定于PC=0xa700006059d33680，
LR=0x6055a83d30，cache=0x6059928000；PC去除签名高位后是cache+0x40b680。
该位置是object_getClass入口指令，不是最后日志的viewport设置。样本mask=
0x400001000，SIGTRAP/SIGSEGV未被该mask阻塞。UI FP链成功读到Native模块：
CallObject→MakeFacade→RegisterDefaultDevice→hm_ca_renderer_render_layer→
InspectWindow→GuestSceneCalls::Probe→HmProbeUiScene→hm_scene_probe_from_guest。
因此不能再凭日志把问题定位为viewport或GPU编译锁；真实执行点已不同。

反汇编native module offset0x743d2c是blr x8（无认证操作）。而
ca_renderer_probe.cpp的CodePointer先XPACI再硬件PACIA签名，随后这个签名
指针经普通ELF C++调用。HostImplementation也无条件硬件签名，即便安装的
Apple cache是PAC-stripped。源码/汇编与采样的高位PC共同支持这个ABI缺口。
这不解释所有旧偶发现象，但它是需要修正的具体实现错误。

修正：ELF/OHOS C++调用的CodePointer返回canonical raw地址；Apple宿主
原分支保留。写入guest的HostImplementation按hm_guest_sign_pointer匹配
该guest的strip/hardware模式，避免对已剥PAC的guest重复硬件签名。旧源码
保存pre-elf-call-abi/ca_renderer_probe.cpp。private日志加graphicsAbi=elf-raw-v1，
真实production构建通过，继续设备验证后才宣称修复有效。

一次Python检查误在main cwd运行，工具只在stable，因此报文件不存在；
未修改文件，随后在stable重跑语法和diff检查。没有创建新worktree或cache。


## 渲染器和scene按会话归属（继续推进，未开放双完整App）

已读续接文档并确认goal仍active。磁盘约14GiB，仍用stable唯一构建区，
只构建hmruntime小HSP和既有multiguestdiag feature，不创建新bundle/cache。
10/10的elf-abi冻结包保留，作为本轮改动前的明确恢复点。

新增native/graphics/ca_renderer_state.h；GuestSessionState在guest执行前
创建并独占RendererSessionState。RuntimeApi、facade类、framework入口、
NSString key、guest对象→Rust handle表、device facade、初始化标志与selector
记录不再为进程全局。worker沿既有GuestSessionScope选择同一份state；
互斥锁随state归属。纯名字/固定像素/离线解码字节仍可共享，facade错误
字符串仍是host线程TLS；没有把它当作guest对象共享。

初次构建失败：批量替换后遗留两处extern g_defaultDevice的声明，变成非法
extern Renderer().defaultDevice；删除这两处过时前置声明后6.5秒完整构建通过。
未安装失败构建产物。构建成功日志renderer-session-build.log。

renderer改动后真实private ContentB设备PID46531，31.61秒同hash出帧：
renderer-session-private-first/，三映射都不同于original，真实App入口已执行。
这仅为当前renderer改动的1次完整App验收，不继承此前包10/10的统计。

后续审计发现scene_runtime中的previousExceptionPreprocessor、observer标志、
Apple HID manager和scene各fault/方法检查标志仍全局；已移入GuestSessionState。
scene的report全局UI查询和surface还未改，要在registry/前台handle路由时处理。
HID本地身份仍用host getpid，未来两guest逻辑PID要另行接入；未声称已隔离身份。
renderer-scene-session-build.log记录本次HSP再次构建通过。

后端资源共享的源码依据：external_refs/metal2vulkan的Device是Arc<DeviceShared>；
device/create.rs的MADE缓存按DeviceOptions复用现存Instance/Device，
system_default_with在已有活handle且配置相同的情况下返回共享device。
因此继续使用现有hm_metal_objc_device_create，不另建进程级GPU池、不修改
Rust/backend revision。该结论是源码审计；双完整App的内存/物理GPU共享
仍需设备实测，不能把源码缓存等同于已完成资源验收。

新增tests/native_renderer_session.cpp：两个线程各2000次交替wait gate，
检查runtime/facade/entries/guest对象表保持归属，嵌套scope还原、销毁A后B
状态仍有效、legacy为空。测试不调用Apple/GPU，结果见renderer-session-native.json。
命令：clang++ -std=c++17 -pthread tests/native_renderer_session.cpp
native/platform/execution_probe/session_state.cpp -o artifacts/native-renderer-session-test，
然后执行该二进制。设备既有session.cpp也加入相同renderer归属检查，
不是用假对象地址宣称执行两个UIKit App；设备运行和完整scene改动验收待下文。


### 本轮设备状态隔离复验

renderer-session-device/ PID47910所有独立层通过：native内核计时/TCP、两份
实际最小Mach-O执行、Apple strlen 30例、cache/heap/dyld/target/ObjC池检查。
guestSessions新增rendererAddressStateIsolated=true：两个线程各1000次检查
runtime/facade/entry/key/handle表不串扰。该renderer子测试不执行Apple/GPU，
结果明确rendererAppleExecution=false；不能据此宣称两个完整App已运行。
probe里的Mach-O仍是freestanding fixture，完整NetEcho也没有在此重跑。

HID/exception状态迁移后的实际private UIKit：renderer-scene-session-private/
PID49275，31.35秒同hash出帧，截图已实际查看为红色ContentB画面。
再次审计还发现scene_render棋盘格fixture用static vector+非原子init标志，
若未来两root同时走此路径会竞争；改为C++线程安全static const lambda构造，
字节内容不变，保留可共享不可变像素。final-build日志记录约6秒构建通过，
最终含这项修正的设备验收单列下文，不能把前一次结果错配到新二进制。

执行器README同步更新了每session gate/renderer所有权边界。下一步仍是
共享signal注册生命周期和session registry，probeMutex/单owner/180秒保护
本轮没有移除；foreground surface/touch/report还需显式handle路由。


### 本轮最终安装产物验收与恢复点

最后含immutable checker初始化的HSP：renderer-scene-session-final-private/
PID51152，33.93秒出帧；同一安装产物--no-install --legacy控制
renderer-scene-session-final-legacy/ PID52077，34.77秒出帧。均为真实App入口、
guest-layer-snapshot、1272×2860/hash0x194bab7ffe1a76a5/1693440red。
最终包是private 1/1和legacy 1/1，不是新包10/10；旧elf-abi包的10/10保持独立。
最后默认入口成功，手机留在ContentB红色画面，宿主1000041/PID52077。

main artifacts/multiguest-20261116/新增APFS克隆冻结包：
renderer-session-runtime-1000041.hsp、renderer-session-contentb-1000041.hap，
完整包/native/source哈希和验收路径在renderer-session-stage-manifest.json。
只约31MiB+4.8MiB逻辑体积，未复制/重打包巨型cache。最终磁盘约13.8GiB。
复现/恢复继续使用tools/verify_private_guest_frame.py，显式--runtime-hsp与
--guest-hap指向这两个冻结包；该工具只替换hmruntime和ContentB模块，保留
原ioscache/其他modules/sysroot。默认测private；--no-install --legacy测控制。
更早10/10恢复点仍是private-ui-elf-abi-*，不要把不同产物统计合并。

本轮所有功能性改动已完整构建、final private与legacy设备出帧验证；
git diff --check通过。没有提交或清理用户原修改，没有改backend/Rust归档。
goal仍active：两个完整UIKit App、前后台切换/输入和后台计时网络尚未完成。
下一步优先共享signal注册生命周期（保留原handler转发、不能直接删锁），
随后registry/loader两个owner与逻辑PID，再接前台surface/input/report路由。


## 共享signal注册与真实App registry（本轮继续）

前轮属于有效进展：renderer/scene状态迁移、设备隔离和实际出帧均有证据。
本轮读了续接文档，空间约13.7GiB，goal仍active，没有重新定义完成范围。

新增execution_probe/signal_router.{h,cpp}：4个信号统一安装一次，先完整
保存并发布不可变原handler快照，再逐项安装；失败回滚且不重试，避免
signal reader读到正在被sigaction写入/重置的结构。OHOS通过dladdr和
RTLD_NOLOAD保留实现模块loader引用到进程退出，防止handler指向已卸载代码。
后续调用若handler不同/被其他组件改写，返回EINVAL/EBUSY而不抢占重写。
结束一个guest不再还原其他guest仍需的进程handler。ProbeSignal仍按host
线程TLS dispatch/longjmp，未把fault storage做成guest共用；sigLogCount也
改为thread_local sig_atomic_t，消除双根日志计数的数据竞争。

Execute改为每session executionMutex拒绝同owner重复根执行；legacy原地址
空间仍用probeMutex串行，private owner不再被进程锁串行。原target bind冲突
保护不变。首轮批量更新CMake假定launcher也列execution source，assert失败；
launcher事实上只构建loader，所以跳过它，补齐hmruntime和两个diagnostic
CMake（原测试源+已生成工程）。没有reset/clean或打包cache。

本机tests/native_signal_router.cpp通过：两线程各2000次raise+TLS jump、
root退出后host trap转发、不同handler/外部改写拒绝。signal-router-native.json。
设备signal-router-device/ PID56289：两个真实最小Mach-O使用生产router注册
（processSignalRouterUsed=true）后，timer/TCP/等待门仍并发，A停止后B继续。
fixture只复用生产注册，不是生产ProbeSignal或完整dyld/UIKit双App。
其他cache/ObjC/target/renderer状态检查同次通过。

真实UIKit：signal-router-private/ PID57531，31.73秒同hash；同包legacy控制
signal-router-legacy/ PID57888，33.63秒同hash。新注册器未破坏完整App出帧。
APFS冻结signal-router-runtime-1000041.hsp、signal-router-contentb-1000041.hap，
signal-router-source-checkpoint.json记录当时源码；private/legacy各1次，非10/10。

### 接入真实App的会话注册入口（构建通过，设备验收待下文）

新增guest_registry.{h,cpp}，按已签名target descriptor+原始exe/sysroot确定
App，复用活会话句柄，每个owner独立root线程、私有映射/ObjC/renderer，
逻辑PID从1000起；无需新Harmony bundle。owner.Prepare继续逐字节AOT验证，
registry读原始文件并只应用既有受审Swift/entry变换，不改原target的数据。
NAPI异步prepare/start/stop不占用持续运行的libuv worker；运行本身由owner
专属线程承载。stop置标志、唤醒当前Process并join根；root关闭worker后返回。
为防验证尚不完整的callback/resource teardown引入悬垂地址，初版仅两槽、
closed owner保留，关闭后不复用、不无限增长。资源释放/重新打开仍待完善，
不能把这个临时边界当作目标完成。

registry guest显式diagnosticTimeoutSeconds=0，持续到显式stop；旧入口180秒
诊断上限保留。HID client身份改匹配本session逻辑PID，而非一律host getpid。
loader新增loadRuntimeSession读取hm_target_descriptor_v1并返回opaque external，
绕开legacy register；原loadRuntime和legacy不同target返回-2保护仍在。
新runtimeAPI：startGuestSession/stopGuestSession/getGuestSessionState/
dispatchGuestSessionTouch；每个App拿自己native descriptor，不改全局target。

ContentB/harmonios/template AppRunner仅在Want managedGuest=true启用新入口；
后台不cancel，触摸走handle。新watcher打印ManagedGuestState；UI销毁只停止
观察timer，native session保留。目前surface/FrameDiagnostics依旧进程共享，
AppStorage的want/visibility也需进一步归属，不应据此开放双UI验收。
运行时和ContentB小包已构建通过。验证脚本加--managed，要求管理会话运行、
逻辑PID与host不同、真实App入口/三映射独立和基线hash，不混用旧private门槛。


### 首个真实managed会话出帧，并越过旧180秒上限

managed-registry-first/ PID61678、logicalPid/handle1000、rootTid62250，
36.51秒真实ContentB入口与guest-layer-snapshot同hash通过，三映射独立。
07:38:03启动，07:41:59仍为同PID/TID、running=true/finished=false、窗口
保持；signals从出帧时692755增至5371795，超过3分钟仍有执行推进。
证据liveness-over-180s.log；不把该计数当作App计时器或网络成功证据。
此轮是旧registry首次包，后面的帧身份包必须分别验收。
运行约4分钟采样PSS543834KiB，包含宿主/GPU/全部共享资源；没有同产物
早期PSS样本，不能与前轮441MiB直接相减判成泄漏。双App资源开销仍待实测。
冻结managed-registry-initial-{runtime,contentb}-1000041.{hsp,hap}。

随后FrameDiagnosticRecord加入guestSessionId；registry按handle查询frames，
root最终result也只汇总本session的帧。managed UI未拿到handle前不读全局ring，
拿到后只用getGuestSessionFrames，不再以另一App的颜色/hash判断出帧。
本机测试包含两个session输出完全相同像素仍分别得到sequence1/2和count1，
缺失ID无帧；严格-Wall/-Wextra/-Werror编译通过。原legacy全局查询保持。
工具Rust renderer测试入口同步链接session_state；手工使用同样C++组合验证。
注意native surface仍是全局window，background frame保存/前台选择尚未实现；
validFrameHistory仍保留长期metadata，持续运行资源边界还需进一步收拢。

帧身份新包首次部署managed-identity-first/在HSP上传阶段超时，没有launch。
HDC仍Connected，post-timeout ps/bm查询正常，host已按有意cold stop退出。
设备临时751769965.hsp只有30977214字节，SHA a4ed8270...；本地32784381
字节/SHA5dadddb5...，bundle metadata未变，确认上传未完成，不是原生出帧失败。
完整SHA/排查在failure.txt。初次比较bm JSON漏处理前缀，报JSONDecodeError，
修正为从首个{解析后比较，无bundle变化。没有据观察超时直接覆盖/重复安装。
确认本地安装subprocess终止、临时文件不完整后，同产物重试另存
managed-identity-transfer-retry/，只把install等待放宽到240秒；90秒出帧
门槛未变。工具现在保存TimeoutExpired的partial stdout/stderr，避免丢证据。


### 帧身份版本真实设备通过

同一HSP/HAP重试上传成功，managed-identity-transfer-retry/ PID2567，
handle/logicalPid1000、rootTid2820，37.44秒真实出帧；frame包含
 guestSessionId=1000，getGuestSessionState报告validFrameCount=1。
三份映射独立，原App入口已进入；1272×2860/hash0x194bab7ffe1a76a5。
工具本轮已加严格ID/count关联，初版managed-registry-first/是在旧条件下
通过，不将后补的门槛倒算到旧证据。上传失败目录保留，不改判为运行失败。
HDC重试没有重启服务/手机或改代码，没有绕过签名/版本/8GiB空间保护。
frame后PSS558891KiB，见memory-after-frame.log；只有本产物单点，不宣称趋势。

冻结managed-identity-runtime-1000041.hsp及managed-identity-contentb-1000041.hap；
managed-identity-stage-manifest.json含包/native/source SHA、事实与能力边界。
仍是同一个fun.oboard.hamintosh，AppScope仍1000041，未生成新bundle/profile。
本轮默认入口对照单列managed-identity-legacy/；下一节记录完成结果。

后续最直接步骤：为native surface增加session owner与旧surface detach身份
检查，后台保存最后帧而不抢前台window；AppRunner的currentWant/guestActive
改为每UIAbility的LocalStorage，避免全局AppStorage把A/B一起重定向。
准备ContentMatrixA小feature时先安装两个App全部产物再启动，避免安装期
替换代码把正在运行的guest终止。当前native_install.install可能更新宿主
版本/构建其他组件，先读代码，不能直接为A触发巨型cache/共享包重建。
同一PID启动两真实UIKit App并分别取得带ID的帧以后，继续counter/network
持续推进、输入切换、显式stop/join和资源采样；完整目标仍未完成。


最后默认入口控制managed-identity-legacy/ PID2685，31.69秒同hash出帧，
guestSessionId=0符合legacy。最终managed包1/1、legacy1/1，非10/10；
更早elf-abi固定包10/10仍保留。managed-frame-identity-native.log保留本机测试
输出，命令clang++ -std=c++17 -pthread -Wall -Wextra -Werror -Inative/graphics
 tests/native_frame_diagnostics.cpp native/graphics/frame_diagnostics.cpp
 native/platform/execution_probe/session_state.cpp -o artifacts/native-frame-diagnostics-test。
最后git diff --check通过，目标仍active。手机最后默认入口红色ContentB，
同版本1000041/PID2685。空间约13.6GiB，未重建Rust/backend或大cache。
恢复/复现用verify_private_guest_frame.py显式传managed-identity两份冻结包，
--managed启用新会话，--no-install --legacy做同产物默认控制；cold start会
有意停止整个host，不能用这条命令去证明后台另一App保持运行。


## Surface/Ability归属与第二个真实App（本轮）

前轮为有效进展：共享signal/registry接入真实App并带会话ID出帧，已有设备
证据；本轮继续完整目标，空间从13.5GiB起，仍保留8GiB、仅stable构建。

新增graphics/harmony_surface_state.h，每个GuestSessionState独占SurfaceState。
NativeWindow用shared_ptr+OHOS deleter持有，不再让A的detach清掉B的window；
可共享GPU backend不变，每个App拥有自己的显示buffer和最后一帧。后台仅
visible=false，仍按自己的geometry渲染，最多保留一帧canonical BGRA（64MiB
上限，实际1272×2860=14551680字节），不向隐藏window提交。返回前台重放
最后一帧；metadata明确presented/replayed，后台render不计入visible frame
progress。原legacy窗口保留在LegacySession，旧private入口复用其hostwindow
reference以保住原恢复路径；新managed通过显式surface options各自建立window。

registry start可接surface/ratio/safearea/visibility，在root线程开始前完成
自身NativeWindow与geometry绑定。新增按handle attach/detach/visible/safearea
API；session状态可读surfaceVisible/Attached/geometry/retainedFrameBytes。
NativeWindow resize/foreground会触发本guest的geometry更新，并尝试重放缓存。
没有后台cancel，也没有每guest新Harmony bundle。关闭后的owner回收仍未完成。

Ability传入自己的LocalStorage，Want/visibility/safearea均不再AppStorage全局。
首次脚本因rootSpecifiedAbility没有模板中的旧注释而ValueError中止，未改
Ability/Page；确认写入范围后改为只在存在时替换注释，Native构建本身成功。
首次完整设备owned-surface-managed-first/ PID9095未通过：日志明确进入legacy，
safearea默认0，图形hash变成0xff6c7c06c9f6c0a5（不是目标0x194b...）；没有
把“有红色”改判通过。原因是仅loadContent传LocalStorage还不够，页面@Entry
没有选择它。查本机SDK common.d.ts EntryOptions/useSharedStorage(API12+)
后，加@Entry({useSharedStorage:true})，同步模板、A/B和root页面。

修正后owned-surface-localstorage-managed/ PID12973，37.58秒同hash出帧，
handle1000/ownSurface/retainedFrameBytes14551680，safearea48/28正确。
本机frame diagnostics严格-Werror检查通过：两个session同色仍按ID分开，
background presented=false不增加visibleCount，replay明确标记且可验证颜色更新。
日志owned-surface-native.log；这只是metadata单元测试，不是设备双App证明。

### 第二个小feature的准备与安装边界

新增tools/prepare_shared_guest.py：只针对小guest恢复实验，从IPA检查单顶层
App、路径/重复/symlink和128MiB展开上限，以APFS clone复用ContentB审计过的
2.4MiB sysroot/probes，不修改launcher target、宿主version或签名配置。
NativeInstall默认会刷新runtime、launcher并按stamp bump版本，所以本轮不用
默认install路径，避免误触巨大cache/HSP全量部署。准备仅生成一个feature和
build-profile模块项，安装/运行分开，安装前后都核对宿主1000041/模块集合。
模板及A/B去掉isolationProcess/onNewProcessRequest，明确同宿主线程路线。

ContentA输入：main artifacts/swiftui-content-matrix/native/device-ipa/ContentMatrixA.ipa，
IPA SHA d1321ec87c325af646c403e41531b67d2c1c2fb40824725e18b79387fbace536；
exe SHA5cf2574c8246231c7bdb103b420a2a0e3e8a81c726cc41c377025c468b2b2741。
module guest_contentmatrixa_44eb1db5，ability Guest_b8adf0c7Ability。
准备清单contenta-shared-preparation.json。A原guest是普通UIKit红UIView，B是
SwiftUI Color.red hosting容器；不是文字/计数器App，后续验收不能替代这些能力。

只构建A小feature约18MiB build/1MiB.cxx；HAP本身不夹runtime/cache。
构建日志owned-surface-localstorage-{a,b}-build.log，runtime-final-build.log。
几次证据读取误用了stable相对artifacts路径而主证据在main；改用绝对main路径，
未因缺文件重建/删除历史证据。没有重建Rust或外部backend。

新增tools/verify_two_managed_apps.py：先有意停host，安装A（B/runtime已是刚
验证产物），核对旧modules保留；再启动B出帧、同PID启动A、切回B/A、检查
两root/私有地址/visibility和执行推进，保存每阶段截图/内存/smaps。
这是两个真实UIKit App的graphics/session门槛，明确fullGoalAcceptance=false；
后台guest timer/socket、交互内容更新、生命周期回调和停止/回收另验。
当前two-managed-first/ PID15296两个App入口都执行，1000/B后台执行计数增长，
1001/A前台仍等待首帧；设备最终结果在下文补充，不提前写PASS。


### 两个真实UIKit App已在同一PID出帧与切换

two-managed-first/ PID15296通过：B handle1000/rootTid15506，A handle1001/
rootTid15989。B帧hash0x194bab7ffe1a76a5/1693440red；A真实UIKit UIView帧
hash0x178c3c3816d240a5/1881600red，均1272×2860且各自guestSessionId正确。
两者cache/bootstrap/target/window不同；B出帧后启动A时B转background且继续
执行，切回B再切回A期间PID/rootTid/私有地址均保持。两张首次/返回截图
已经实际查看，A是原UIKit纯红UIView，B是SwiftUI红色加白色顶部，非host假帧。
脚本保留fullGoalAcceptance=false；没有借此宣称App timer/socket/点击已验证。

同产物资源对照two-managed-resource-control/ PID19010也通过。特意在A启动前
读取B-only PSS381105KiB（372.17MiB），然后双App PSS573387KiB（559.95MiB），
本次增量192282KiB/187.78MiB。包含host/GPU/cache warming，仅每阶段单点，
不是上限/长期趋势，也不是与两个独立宿主实测的直接对比。memory-comparison.json。
第一次two-managed-first PSS571880KiB。smaps文件合计libhm_ioscache.so的
SharedClean92104KiB、RSS104568KiB/PSS58516KiB，确有file-backed共享页；
不能将各mapping共享页之和当作唯一物理页数或Vulkan对象identity。
file-sharing-summary.json最初解析误把第10列category也当数字，得到空groups，
改为9列数字后生成正确摘要，原smaps始终保留。backend设备复用仍是已读
Device Arc/MADE源码依据，并未伪装成设备对象地址测量。

### 普通启动默认走managed，旧诊断显式选择

模板、A/B/root AppRunner现在没有参数时默认managed，不要求用户每次传
managedGuest=true。显式managedGuest=false仍可进入legacy，privateGuest=true
保留旧private诊断入口。verify_private_guest_frame.py --legacy因此要附
--pb managedGuest false，避免把新默认managed误当作legacy控制。
B单包更新由managed-default-b-install-control/安装，A随后单独更新；runtime
native binary未变。初次B observer报告false，但有正确帧：新帧先于周期状态
到达，state.validFrameCount还为0，脚本见frame便提前break。
保持同PID23342，未换包/重启，随后state count1与同帧匹配，见
post-frame-state.log和timing-reconciliation.json；原result.json=false保留。
修正为同时等frame和matching managed state，新增tests/verify_managed_observation.py
覆盖先frame后state、错PID/错guestID/后台帧/stop拒绝；测试输出另存。

第一次无参数双Apptwo-managed-normal-launch/ PID26954取得两帧并完成B/A/B/A
切换，最后固定5秒要求UI周期日志中两个signalCount均增加时失败。该次
return-a-complete-hilog为空、continued仅B行，不能据日志缺失判root停止。
没有重启该host；读取原rootTID27524和28140的/proc stat，startTicks相同，
5秒内两者user/system ticks都增加，分别45335→45822和41802→42296。
cpu-reconciliation.json及原failure.txt保留，补充仅证明root执行继续，
不代替实际guest计时器和网络。观测脚本改用原root TID+startTicks+CPU增长，
仍检查原host PID不变、帧/visibility与原root身份，不依赖UI日志调度。

当前正在用修正后的脚本做无参数普通启动最终门槛two-managed-normal-confirmed/。
没有放宽画面ID、真实App入口或私有状态隔离条件。普通CLI run可使用这条
新默认路径；旧debug report/collect依赖180秒compat-report.json，而managed
没有这个结束报告，后续需接持续session/frame报告，不应把旧report等待
超时误判App启动失败。App lifecycle原生回调、持续frame metadata上限、
closed owner回收/重开仍是待处理项。后续重点转为真实UIKit计时+网络+按钮
验收App，并维持此双App图形基线；普通RootCPU增长并非这些能力的替代。


### 最终普通启动门槛已通过，冻结与续接

修正observer后的two-managed-normal-confirmed/完整通过，普通aa start未附
managedGuest/privateGuest参数：host PID34264，B1000/root34715，A1001/root35275。
B/A首帧仍分别0x194bab7ffe1a76a5和0x178c3c3816d240a5。往返时前后台各自
visibility改变，原cache/bootstrap/target/window/root TID不变，两线程原startTicks
不变，5秒CPU tick分别9160→9633（B）、5076→5554（A）。这次是修正后的
完整自动门槛PASS，不把前一失败目录改写。普通启动与旧显式managed参数
是不同HAP产物，统计不混合；并未宣称两App冷启动10/10。
最终同运行PSS单B384181KiB/375.18MiB，双App568673KiB/555.34MiB，
增量184492KiB/180.17MiB；完整两阶段原始memory和对照JSON保留。

main artifacts/multiguest-20261116/冻结三份APFS clone：
- two-managed-runtime-1000041.hsp
- two-managed-contenta-1000041.hap
- two-managed-contentb-1000041.hap
清单two-managed-stage-manifest.json含包/native/source哈希、normal门槛、
资源采样与未完成范围。原cache UUID/Metal backend/Rust归档保持，旧10/10
elf-abi基线仍可按原文档恢复。只改feature/小HSP，没有生成新bundle/profile。

CLI apps.json已按已接受的A安装回执新增org.harmonios.contentmatrix.a记录；
缓存原bundle到artifacts/cli/apps/.../ContentMatrixA.app（APFS clone，小于1MiB）。
可用现有artifacts/bin/harmonios run org.harmonios.contentmatrix.a --fast
或B同命令唤起，默认走managed，不做shared package重建；也可直接点系统图标。
不要用原install全量路径误触版本bump/cache构建。HSP/native readback限制保持：
记录本地包哈希与安装成功及执行功能证据，不声称已读回安装后全部字节。

复现实验先按verify_private_guest_frame.py用显式runtime/contentb冻结包安装，
--managed验证B；A frozen HAP再在停止host时安装。verify_two_managed_apps.py
会校验当前本地产物身份、保留其他modules、安装A并运行B/A/B/A图形门槛，
当前脚本取build输出路径；恢复冻结版本时先核对输出SHA与manifest一致，
不要把另一套包装作这套产物。后续可为双App脚本补显式冻结包参数。

结束前额外尝试读取CLK_TCK，但设备toybox没有getconf；没有据此假定tick
频率或计算CPU百分比。root持续执行不等于高效idle，等待/唤醒与CPU负载
仍需优化。证据齐全后有意aa force-stop释放设备测试负载，receipt和ps保存；
这是本轮实验cleanup，不是崩溃、不是暂停goal，也不是native stop/join验收。
手机最后不再假定34264存活，下轮以真实ps/安装状态为准。磁盘约13.4GiB，
保留8GiB保护线，git diff --check和工具语法检查通过，没有commit/reset/clean。

下一轮必须推进实际UIKit guest计时、网络与输入，不能用root CPU/JS observer
定时日志替代。可用本机iPhoneOS27 SDK创建固定两个UIKit验收App：UILabel显示
各自timer/network/click计数，guest原代码通过BSD socket访问本机HTTP测试服务，
UIButton由真实触摸触发。分别验证后台timer/网络继续、前台输入只更新自身，
保留原ContentA/B图形基线。App lifecycle事件投递、closed owner回收/重开、
持续frame history上限、managed debug report适配仍未完成。NativeSceneDelegate
来自原configuration.delegateClass，不依赖硬编码ContentMatrix类，可扩展验收。


## 真实UIKit计时/HTTP/按钮验收应用（本轮）

前轮是有效进展：最终两真实App普通启动、私有window/切换及资源采样已证实；
本轮仍推进完整goal，先读续接文档，空间约13.3GiB，未新建worktree/cache。
新增probes/DualGuestAcceptance/Guest.m与build.py：两份固定Objective-C UIKit
App，用UILabel显示各自NSTimer tick/HTTP成功数/点击数，UIButton原生target-action；
原guest pthread自己用Darwin BSD socket向Mac HTTP服务循环收发，非宿主代理。
AppScene配置从原AppDelegate返回CounterSceneDelegate；相同类名由独立guest
ObjC空间隔离。固定host10.0.0.2、port51098，iPhoneOS27 SDK，ad-hoc签名并
codesign严格verify。IPA各约12KiB，输入SHA在dualcounter-inputs.json。
没有借用Apple开发者profile/私钥，外层HAP仍用原fun.oboard.hamintosh签名。

prepare_shared_guest已准备两个小feature（尚未设备验收）：
A guest_dualcountera_1c93fad6/Guest_90b50c6cAbility，
B guest_dualcounterb_42a2bb6f/Guest_33410d70Ability。
源码、原IPA不因随后runtime修正而更改。A首次构建约10秒通过，小HAP生成；
native header显示原main=0xd10103ff、entryReplayKind=0、witnessInstalled=0。
DarwinDispatch的scene触发依赖appCodeExecuted；这个常见Clang SUB SP序言
当前不受支持，不能把它改成定制STP测试main来绕过兼容缺口。

因此补精确entry replay：kind4仅接受SUB SP,SP,#imm12（可LSL12），修改SP而
不写栈/GPR/NZCV；原始instruction传入handler，验证opcode/Rn/Rd/S位后回放。
同时发现Rust packer已有kind3=B+4但C++ decoder/replay缺失，按无副作用PC+4
补齐，不放开其他branch。Native unit遍历8192种SUB立即数/shift，检查SP、
全部GPR和stack sentinel，拒绝其他源/目的寄存器、SUBS、ADD以及B+8。
subsp-native-test.log/stdout仍保留旧摘要文字，具体新增断言见测试源码与exit0。
Rust filtered entry_replay_kind测试1个通过（其他filter跳过，不当作全测试通过）。
日志subsp-converter-test.log，host工具复用artifacts/host-tools-target重建，
旧CLI以APFS clone保留pre-subsp-harmonios；Rust runtime/backend未改。
下一步构建小runtime HSP和两份Counter feature，验证原main入口见证与设备行为。

server.py独立运行HTTP收据流，监听10.0.0.2:51098，stdout在
main artifacts/multiguest-20261116/dualcounter-http-receipts.jsonl。
本机urllib seq0自测返回OK A 0，peer10.0.0.2，仅证明服务可响应；设备验收
必须过滤phone peer10.0.0.140并关联guest序号/计数，不把这条自测当guest成功。
当前server工具session81598存活；续接须确认进程/监听再复用，不能盲重启。


### Counter首次设备结果与输入签名修正

subsp-contentb-control/ PID46427，38.76秒原hash出帧；新replay支持没有替代
原ContentB验证。Counter A/B重包均kind4/witnessInstalled=1，原IPA/exe未为
entry临时改写。dualcounter-first/ PID49366的90秒观察没有guest执行/画面，
registry已finished/status=code-signature-entitlements-missing、signals=0。
这是准备阶段明确终态，非观察超时假定停止；没把它误写为timer/socket失败。
现有hm_prepare_code_signature明确要求XML或DER entitlements blob，最初
ad-hoc签名只有CodeDirectory，没有该blob。保留严格检查，不改宽validator。

build.py增加--output，另建artifact-entitled版本，用测试专用HMTEST0001
identifier/get-task-allow entitlements并生成DER，仍ad-hoc，不读取真实团队
profile/私钥。旧artifact/原IPA和原始Guest.m保留，源码逆向还原后SHA断言
匹配d3a554...，不覆盖失败输入。新SHA见dualcounter-entitled-inputs.json。
同时按已有诊断规范将Report写入[HarmoniosProbe]通道，timer每3tick和network
前3次/错误变化/每20次报告，避免HiLog startup 256写入上限遮蔽guest证据；
实际NSTimer仍1秒、socket循环仍750ms，未以宿主定时/网络代替。

prepare_shared_guest.py增加--reuse-module：仅允许已生成目录、同bundle ID/
name，替换其target输入而保留build缓存、固定module/ability，不再因输入
签名修正制造新feature或重复图标；原IPA和签名前HAP已独立冻结。新输入复用
同A/B模块，entitled-preparation.json中reusedModule=true，bundleVersion1000041
和共享runtime/cache不变。该选项只覆盖本次小guest恢复工作流，不等价默认
native_install已经具备无中断热升级。build.py/prepare/observer语法检查通过。


## 提交前最新设备状态与回main

dualcounter-entitled-first/ PID54478已经执行A原guest入口，建立window，
得到1272x2860真实guest-layer-snapshot，hash0xb1684ffa3efd1ce5。90秒观察
registry保持running/appExecuted，只有guest launch计数0事件；尚未取得
真实NSTimer tick或HTTP收发成功，不能因root signal增长就称功能验收通过。
原签名缺失失败与修正输入分别保留，未覆盖。用户随后明确要求提交代码并
回main研发；先提交stable已验证实现，再整合回main，保留main服务源码和
研究文档。后续build使用main，迁移构建缓存时采用原路径或受控引用，
不重建多份巨大cache，不删除旧证据或盲清理worktree。


### main整合的实际边界与检查

stable实现提交c79d997；main先提交最新实验记录de796ca，再合并恢复分支。
冲突集中在旧main的scene/signal/loader/安装工具与恢复实现。当前活跃构建
输入采用c79d997原样版本（296条路径），保留main独有文件，包括用户的
logd/mobilegestalt/springboard_listener源码、研究文档与网站。研究历史在
main merge父提交仍完整可查；不是把未验证SpringBoard修改悄悄拼回运行路径。
精确路径清单stable-build-source-paths.json在main-integration证据目录。

main重跑native entry replay、renderer两线程隔离、signal router两线程
信号转发与替换拒绝、managed observation测试全部通过，Python语法检查通过。
生成小guest用APFS clone迁入main，原main B目录备份保留，绝对路径旧构建
状态移入main-integration；原稳定worktree不删除，避免断开其冻结证据依赖。
CLI二进制克隆到main，host-tools-target只引用原缓存。首次main构建小HSP
即使复制已审计Rust archive，Ninja缺命令记录仍启动Rust编译，已记录此坑；
不以touch archive声称构建缓存可完全迁移。空间保持8GiB保护，不重打cache。

### main构建与设备控制完成

main合并提交edab852（父提交de796ca和c79d997），工作树当时干净。
main小hmruntime构建成功，2分31.465秒；Rust cache约621MiB，当前空闲约
12GiB，未构建巨大cache HSP。main-integration/runtime-build.log记录全程。
使用这份main HSP和冻结two-managed-contentb-1000041.hap重新安装，
main-integration/contentb-control/ PID61089，managed guest1000/root61343，
36.84秒1272x2860真实guest-layer-snapshot出帧，hash0x194bab7ffe1a76a5。
该结果验证工作区整合后的单App基线，不复用旧结论宣称main双App全验收。
HSP冻结为main-integration/main-runtime-1000041.hsp（APFS clone）；
main-stage-manifest.json含包哈希、backend/cache身份、设备结果及范围。
恢复命令：
python3 tools/verify_private_guest_frame.py --device 10.0.0.140:37269 \
  --managed --output artifacts/multiguest-20261116/main-recheck \
  --runtime-hsp artifacts/multiguest-20261116/main-integration/main-runtime-1000041.hsp \
  --guest-hap artifacts/multiguest-20261116/two-managed-contentb-1000041.hap
注意此命令有意force-stop整个宿主，仅用于冷启动基线控制。

下一问题有明确线索：旧Counter PID54478的stage28 willConnect回调中，
scene fault PC=cache+0x4082f0，LR=cache+0x8000ce4；viewDidLoad只完成背景色，
后续rootView subviews=0，没有view-ready/scene-ready事件。应定位原始故障
与字体/UILabel初始化，不应先把未创建的NSTimer或socket判为调度失败。
原信号非法ObjC指针旁路和scene fault恢复仍属于稳定性限制，不能继续吞错
后把纯色画面当作计时器应用成功。未做此处推测性修复，证据目录不改写。
研发当前只在main；stable工作树作为恢复产物来源保留，不再修改源码。


## Counter真实原始故障定位（main续研）

本轮从main 33837b8继续，工作树初始干净，约12GiB空闲。上轮属于实质
进展（提交、合并、main构建与设备控制通过），不是无进展等待。
从重链接ELF分析原始PC时要加Apple preferred base 0x180000000；直接输入
cache offset到cache-address只会得到null，不能当符号不存在。
cache-address 0x1804082f0对应libobjc.A.dylib函数起点0x1804082ac+0x44；
LR 0x188000ce4对应libobjcMsgSend消息分派慢路径，尚不足以锁定UILabel/字体。
反汇编输出counter-fault-disassembly/，未下载或重建cache。

现有scene fault会恢复后继续，snapshot还可能被后续fault覆盖，managed
不会像旧180秒diagnostic那样自动落结束报告。signal.cpp补有界诊断：x0..x3、
x9、fault address、通过hm_guest_copy_in读selector，以及最多12条原FP链。
每次捕获先清faultFrameCount，防止将不同fault栈混在一起。未扩展非法指针
旁路，没有跳过guest代码。小runtime构建5.639秒通过，原Counter已签名HAP
复用不改guest输入，counter-dispatch-fault/正在设备运行。


### 对齐到原guest调用点，未误判网络调度

第一诊断counter-dispatch-fault/ PID45089，第二诊断counter-fault-objects/
PID47936均复现相同故障；完整运行65/60秒，各只有launch事件和纯背景帧。
第二诊断包已冻结diagnostic-runtime.hsp，inputs.json记录SHA；第一轮只保存
构建/安装日志与设备trace，未冻结该轮HSP，不声称具备其精确安装包读回。
对象与调用栈诊断扩到现有16帧（不是12），读取均经hm_guest_copy_in有界。

第二轮stage28 selector=hash，fault x9=0，x0/预期class参数落在guest栈上。
回溯经CoreFoundation hash查找与CoreText，末尾原target+0x419c。
对固定DualCounterA Mach-O反汇编确认：0x100004198处调用
objc_msgSend$boldSystemFontOfSize:，0x10000419c是返回地址。
因此此次失败发生于viewDidLoad中title的bold UIFont创建，早于addSubview、
NSTimer和pthread_create。不能把它归因于多guest等待门/socket。
CoreText不同函数符号解析部分因ELF没有对应LINKEDIT demand data失败；
只用可核对的image范围和指令，不凭缺失symbol猜函数名。相关反汇编在
counter-{coretext-key,coretext-hash,hash-msgstub,msgsend-entry}-disassembly/。

在致命hash前1ms，旧规则已在objc cache+0x40527c回收一次非法指针。
它可能使后续状态失真，但尚未证明因果。给原恢复日志补x0/x16/x17和
fault address，继续观察最早坏操作数，不扩大/关闭旁路、不把后续崩溃
吞掉视作成功。counter-recovery-origin/是第三个有界诊断，非完整能力门槛。


### 找到并修正语言数组桥接的可变参数ABI错误

counter-recovery-origin/ PID51819保留最早坏操作数：objc retain收到
x0=cache+0x6bded0，首字0xa9bb67fad503201f是代码；另一元素首字
0x7469577961727261是ASCII片段。LR=cache+0x5fca88属于CoreFoundation
数组构造的逐项retain循环（反汇编已核对），不是有效NSArray元素。
source审计仅一处native variadic ObjC调用：Hooked_preferredLanguages
以普通callObjects桥接arrayWithObjects:(zh,en,nil)。该桥接是固定C函数
签名，Linux/ELF将en,nil放x3/x4；Apple ARM64方法期待变参放栈。

用同一SDK clang、无需头文件的小C样例分别-target arm64-apple-ios27.0
和aarch64-linux-ohos编译验证：Darwin调用前stp x3,xzr,[sp]；ELF只设置
x4=0后直接branch，证据language-array-fixed/{variadic-abi.c,*-variadic-abi.s}。
不是凭记忆断言ABI。修正用NSArray arrayWithObjects:count:，栈上固定两元素
数组+count=2，传参都属于固定签名；任一字符串创建失败则走原方法fallback，
不向NSArray传nil元素。没有修改原Counter的bold字体/文字/计时/网络/按钮。

小HSP已构建，冻结language-array-fixed/runtime-1000041.hsp及SHA清单；
正在同设备相同entitled IPA上观察。此时尚不能写成故障解决/完整goal通过。


11月17日封存补记：旧dualcounter-http-receipts.jsonl完整字节已压缩为
同目录.jsonl.gz，压缩/解压SHA相等，重复原文件移除。旧server已停止，
不要复用上文历史PID；哈希和解析说明见11月17日专题与http-archive-and-summary.json。
