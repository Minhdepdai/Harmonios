# 2026-11-19 OSS 全文阅读与采用顺序

## 本轮完成范围

按用户“整个 oss-survey-2026-11-19 里的文章都看看”的要求，已逐篇
读完以下五份正文、表格、限制、验证方法和引用清单，不只读摘要。
这是对已有调研材料的综合复核；不代表已重新核验每个远端源文件、
构建上游项目或在本机手机复现其结果。上游活跃度和性能数字仍属于
原报告在其记录时间取得的证据，不作为本轮设备验证结果。

| 材料 | 主要可用部分 | 对当前研发的影响 |
| --- | --- | --- |
| darwin-userspace.md | Apple MIG、XNU 接口定义、Darling 同步与宿主钩子、IOKit 服务结构 | 先复用生成器与原始定义，减少手写 wire 编解码；服务语义仍需适配现有 process/port 所有权 |
| graphics-metal.md | darling-metal 的 ObjC ABI 与 guest 测试、Chlorophyll CA 对照探针、indium/mslc | 直接围绕现有 Metal→Vulkan 链路复用探针和测试，后端更换须另有能力与收益证据 |
| ios-foreign-hw.md | Chlorophyll 渲染修复记录、AIR 前端、PAC/fixup 对照、各整机路线边界 | 复用小组件；不把完整 XNU/虚拟机或 Adreno 驱动栈搬到手机宿主 |
| ohos-cn-ecosystem.md | 签名执行、NativeWindow 生命周期、同进程与线程适配的约束 | 保持单宿主多 guest 和签名 AOT；PC/平板能力不能自动外推到手机 |
| uikit-layers.md | touchHLE TestApp、QuartzCore 差分测试、Cocotron/WinObjC 分层 | 保留真实 UIKit/SwiftUI/QuartzCore；优先移植验收场景，不替换成另一套 UIKit 类树 |

## 采用顺序：先利用已有实现，再填实际缺口

1. **当前画面问题优先用 Chlorophyll 对照探针。**
   首选核对并移植 `test/bgmtl_carenderer_probe.m`、
   `test/bgmtl_ca_probe.m`、`test/bgmtl_layer_probe.m` 与
   `tools/ca-compare.py`。沿用其纯色、图片、文字、圆角裁剪、mask、
   blur 场景，以相同 guest 输入经过现有 CARenderer/metal2vulkan。
   `docs/FIXES.md` 与 CA fragment 清单用于缩短问题定位。源文件的
   license/NOTICE、具体 commit、原文件 SHA 与适配 patch 要随引入保存。
   这些探针尚未在 Harmonios 构建或设备验收，不能称 clip/Glass 修复。
2. **用 darling-metal 的 guest 测试校验 Metal 桥。**
   先选 command buffer submission、events/fences、hazard tracking、
   function constants、texture 等实际相关项；复用其测试与 ABI/SPI
   声明时保留文件级来源和声明。不把整套 indium 直接替换当前后端；
   先读取物理设备 apiVersion/所需扩展，并取得同场景收益与回归结果。
3. **用 Apple MIG 接管重复协议工作。**
   调研已留下 `/tmp/amig` 与 `/tmp/migtest`，可从已有小 checkout
   固定 revision，保存可重复构建和生成命令，不另开 Cargo target。
   生成器只负责 wire 校验、布局和分发；port 权限、guest 所有权、
   等待/唤醒与错误语义须接现有 runtime。先对拍实际已捕获请求，
   再替换手写 handler。调研中生成 130 routines 不等于服务已实现。
4. **遇到同步、IOKit、bootstrap 缺口再按模块复用。**
   从 Darling/XNU 的实际实现和依赖边界选可适配的部分，不继续每遇到
   一个 RPC 就随手增加自定义协议分支。launchd、libdispatch、
   libplatform 等也需要核对具体文件依赖，不能仅凭许可证名称就称
   可直接编译。保持单宿主目标，避免引入 fork/独立守护进程前提。

## 材料中不能直接沿用的结论

- 若干报告从个别项目的 TODO 推成“所有开源都没有裁剪实现”或
  “性能只能自研”。这超出了证据：只说明被检查的实现/场景尚未覆盖，
  仍应先寻找可复用的渲染、同步、节流和测试代码。
- “fence 立即完成”不能作为可用实现：必须以真实 GPU 完成/同步语义
  为依据，否则会掩盖竞态，不能用于 Glass 验收。
- “CARenderer 进程内可用”不等于现代 AnimationKit/scene 的所有服务
  依赖消失。普通应用先守住已有进程内链路，不因此假定完整系统兼容。
- GPL/LGPL/APSL 等不能简单归纳成“代码不能用、看完重写就没问题”。
  是否采用须核对具体文件来源、适用条款及分发方式并履行义务；这里
  不沿用报告的绝对法律判断。也不凭仓库根许可证替混合来源文件定性。
- 同一个 XPC magic/version 不足以证明所有 payload/descriptor 都兼容；
  ravynOS MessagePack、PureDarwin nvlist 也不能直接替代 Apple wire。
  报告把 bplist 解析器存在直接外推成整个 XPC 正文格式，应回到实际
  serialization 与目标 cache 请求逐项验证，不能据此写新 codec。
- 报告中的“scene 0–3”、PAC 建议及工期是调研时的假设/状态。当前
  仓库已有更多真实应用证据，应以当前源码与保存的设备记录为准。
- 其他 SoC/系统版本的 FPS、截图和资源支持不能作为本机性能/Glass
  证据。NativeBuffer/Vulkan 导入 API 必须核对当前 NDK 与驱动。
- 中文生态中“未找到”不是证明不存在；商业容器原理的二手推断也不
  升级成官方能力承诺。继续使用本机实测和官方接口的设备支持范围。

## 本轮操作与续接

- 全部通过命令行分页读取；没有使用 computer use。
- 只读现有材料并写研发文档；没有新 clone、构建、安装或重启手机，
  没有清理研究 checkout/基线。磁盘 `df -h .` 可用约 19 GiB，继续
  保留 8 GiB 底线、唯一构建缓存和 host-tools-target 符号链接。
- main 仍为 f0b9982；工作区已有未提交的 display/semaphore/policy/
  采样诊断候选，本轮未撤销或把它们误写成通过，也未一并提交。
- 上一轮 cli-root-sampling 请求已发出，解析器因把非 JSON 日志当 JSON
  失败。若恢复设备诊断，先读取已保存 sample-poll-0.log 并只解析
  `{` 开头的 ManagedGuestState payload，再核实实际 PID；不要为修
  解析器重新安装或重启。PID38570只是上次记录，不当作当前存活事实。
- 下一次开始时先读本文件，再从第 1 项的**实际源文件**取最小可复用
  测试，不再从头扩展自定义内核实现。当前完整 Toggle 刷新、动态
  clip、Liquid Glass、流畅度均未验收通过；单宿主多 guest goal 继续。

## 已读材料版本

下表固定本次阅读内容，便于下次判断报告是否变化。

| 文件 | 行数 | SHA-256 |
| --- | ---: | --- |
| darwin-userspace.md | 423 | `f5cca1ace13e6dbfab251bde9ef82629f7fb55e718ff4289f525d2dd3851dcb6` |
| graphics-metal.md | 407 | `87157b14b9fd4c0ae4b5b82743130cd2b61b2fb314dddb107d597e7171b07922` |
| ios-foreign-hw.md | 239 | `255ff1cff845e97f6b4a03b0761f25f038c099cac3ef90eebddfaa62d361a5a5` |
| ohos-cn-ecosystem.md | 339 | `38ed1533618ccb749067b1eef53ca7c4d98c050c296cc0ddd4ec4105fe5412ac` |
| uikit-layers.md | 492 | `6b938cb649942f665a163ad3171688c64f0242dc8ef25ff6152c08f11e22a6b7` |

## 19:28 采用进度更新

第1项已开始落地：固定Chlorophyll revision，实际引入原场景、license/
NOTICE与来源manifest，见tests/vendor/chlorophyll/；新命令
`python3 tools/run_chlorophyll_ca_compare.py --output <新目录>`。
两轮七场景后，以`--scene 3`独立确认macOS facade圆角反例1532像素；
尚未修复或在手机验证。全部操作/初次adapter过度release导致崩溃、
缺session_state链接错误、正确恢复和磁盘情况记录于当日专题19:28。
先用具体upstream实现检查附件/fetch/scissor，不继续从摘要推断根因。

## 19:51 从探针进入已有后端能力复用

实际descriptor对照排除了本例的MRT/coverage/context简单解释，详见
当日专题19:51。0.2固定revision构建试验未解决像素错误，已恢复原
219f013、原Cargo.lock和基线库，不将“更新上游”当作自动修复。
本轮接通现有metal2vulkan的3D TextureDescriptor：保留真实type/depth，
用既有分配、上传、回读实现，不另写一套GPU资源代码。真实GPU跨
两个深度平面/不同步长测试已通过，图片采样/圆角/Glass仍失败；此
边界必须保留。默认工具回收成功运行的host二进制，失败保留，固定
源码与全部PPM/log继续保留。仍沿已复用场景追查桥和shader输入。


## 20:27 阅读复核与采用边界

再次核对五篇全文SHA均与上表一致，共1900行。采用已进入实际对照，
不是仅列项目：Chlorophyll七场景已接入；3D纹理复用既有后端并通过
独立GPU上传回读；Apple function specialization对照仍未修复圆角。
双App设备回归失败，trap-11窄错误回复后暴露MIG3215；下一步按第3项
使用Apple MIG生成精确wire对照，尚未实现，不猜端口disposition。
完整操作、失败、正确恢复和产物位置见当日专题20:27节。当前clip、
流畅度、完整Liquid Glass与这份候选的双App持续推进均未通过。


## Apple MIG已实际复用，并恢复双Counter子门槛

214ee88提供固定来源的MIG生成/运行工具及原生Mach行为reference；
实际解析设备3215请求为MAKE_SEND_ONCE，44809a3接入现有Space与本地
FIFO，而非自建另一套IPC。codec对照验证40字节成功reply与36字节
错误reply；权利语义另外用原生Mach测试。生成器不代替服务语义。
手机dirty候选同PID通过150秒后台timer/HTTP、六张动态图和十次交叉
点击；完整证据/精确HSP/清理回执/干净提交与dirty产物区别见当日专题
末尾。旧失败保留，完整goal、资源回收与Glass/性能仍未完成。
