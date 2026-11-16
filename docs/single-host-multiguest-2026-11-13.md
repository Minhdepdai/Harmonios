# 单宿主、多 guest、共享系统资源：评估与下一步

2026-11-13 晚间用户调整目标：不再为每个 iOS App 创建独立 Harmony 应用，
优先在单个宿主内以多线程承载多个 guest，共享系统资源、控制内存开销。
**本文件的目标优先于此前独立宿主路线。独立宿主完整打包已停止。**

## 结论边界

单宿主可作为研发方向；“每个 App 一个 pthread”不是当前运行时的直接
替代。需要把宿主内的每个 guest 作为独立的逻辑进程，既共享可共享资源，
又保留各自运行状态。尚未证明此设备上多个完整 UIKit App 可以按此架构
同时正确运行，不承诺仅修改线程调度即可完成。

多进程也不必然把全部系统库物理内存复制 N 份：同一文件的只读代码页
具有共享机会，私有写入通常产生私有页。但不同 bundle 提取出的库可能
是不同文件，不能假设当前独立包实现已自动共享。必须以设备 PSS、共享
页和私有页测量，不能用 .so 文件体积或虚拟地址空间推算常驻内存。

参考：Linux 官方内存映射说明（一般机制，不等于本设备测量结果）：
https://www.kernel.org/pub/linux/docs/man-pages/book/man-pages-6.16.pdf

## 当前源码中已找到的障碍（stable 分支）

| 路径 | 当前行为 | 多 guest 必须解决的问题 |
| --- | --- | --- |
| native/platform/target_image.cpp:6 | 一个 boundTarget；另一 descriptor 返回 -2 | guest 注册表与明确的执行上下文；不能移除拒绝后任意覆盖 |
| native/platform/execution_probe.cpp:56 | cacheMutex 包围 dyld 启动，调用 hm_prepare_cache_image | 初始化责任与 cache 实例生命周期必须拆分 |
| native/platform/cache_image.cpp:69 | ranges/bootstrapRanges/targetRanges/dataPager 等进程全局 | VM、pager、权限和映射归属需按 guest 管理 |
| native/platform/cache_image.cpp:139 | reset ObjC AOT、pager、target ranges；随后重设 cache data | 第二个启动会影响第一个，不能并发调用当前路径 |
| native/platform/execution_probe/execute.cpp:13 | probeMutex 串行执行，安装/恢复进程信号处理器，重置诊断和 UI 状态 | 进程级 signal handler 一次安装；按线程/guest 分发并管理生命周期 |
| native/platform/execution_probe/state.cpp | g_activeGuest、g_activeProcess 等全局 fallback；部分字段已是 TLS | 不能只把入口改 TLS；所有 guest worker、回调、渲染和信号路径都要保留归属 |
| native/platform/execution_probe/workers.cpp:65 | 单个 g_activeWorkers | 每 guest worker group、取消、等待和唤醒，不能停止另一个 guest |
| runtime/src/darwin.rs:93 | Rust Process 已有实例结构 | 可作为逻辑进程边界基础，但不能代表外层 C++/Apple 已隔离 |

还必须处理 **Apple 二进制本身的可写全局状态**，不只是我们写的全局变量。
Apple 文档说明 UIApplication 是启动时创建的 singleton；多个 scene 是
同一 App 的 UI 实例，不能把不同原生 App 当作多个 scene 就宣布隔离完成。
https://developer.apple.com/documentation/uikit/uiapplication
https://developer.apple.com/documentation/uikit/scenes

## 资源归属的目标

| 资源 | 目标归属 |
| --- | --- |
| 已签名只读代码、未修改的 cache 页、字体/资源文件 | 宿主共享；以映射方式和实际共享页证明 |
| GPU device、shader/pipeline 缓存、宿主 I/O 基础设施 | 可共享，但线程安全和生命周期需要明确 |
| 每 App 堆、栈、TLS、UIKit/dyld/ObjC 可写状态 | 必须独立，不能为了节省内存共用单例状态 |
| guest FD/Mach 端口名称、路径/沙箱、计时器、线程和等待队列 | 每个逻辑进程独立；底层 host 文件/网络服务可集中管理 |
| surface、frame 序号、输入路由、取消 token、诊断 | 按 guest 标识路由与记录 |

## 优先研究的映射方式（未实现、未证明）

单个已签名 cache 文件的只读执行页若能在同一宿主的不同虚拟地址区间
映射复用，每个 guest 可拥有不同地址的私有数据和堆；这比“完全共用一套
可写 UIKit globals”更符合 App 隔离需要。必须先验证 Harmony 设备的
签名执行映射约束、固定地址重定位、PAC、ObjC 元数据和 host callback。
不能假定重复 dlopen 同一库就会产生独立实例，也不通过关闭签名校验解决。

另一条方向是 AOT 改写 Apple 全局数据访问，使它经 GuestContext 路由。
它涉及库内部的直接寻址与所有工作线程，不是只修改一个 C++ 指针或 TLS
即可；工作量和兼容风险需由实验评估。当前不选复杂度更高的全面改写。

如果把所有 guest 强制串行并在切换时替换全局数据，即使实现状态保存，
也只能证明暂停/恢复，不能算后台定时器与网络继续运行，更不能算真正
并发。不要把这种结果写成用户要求的多开。

## 有边界的下一次实验

1. 保留当前两次通过的出帧产物和 NetEcho 网络证据，不改保护性 target
   冲突拒绝。先建立只读共享和 guest 私有状态的最小原生探针。
2. 在同一个宿主 PID 内运行两个最小 guest context，验证各自全局计数、
   堆、TLS、FD/端口及 worker 回调归属，A 的取消不影响 B。
3. 验证一个签名执行代码 backing 的共享映射，确认两个 guest 私有写入
   不串扰；记录 PSS、Private Dirty、Shared Clean、SwapPss 和映射来源。
4. 再进入两个真实无 UI guest（计数/定时器与网络），最后两个 UIKit App。
   每一步都要证明背景 guest 仍在推进，而不是只保留旧截图。
5. 如果设备不允许所需映射，或 Apple 可写全局状态无法安全隔离，明确
   报告该阻碍。不要重新偷偷退回独立应用，也不要删除 guard 假装可运行。

用户已明确选择：两个App都保持运行，后台计时与网络继续。不能把
“切换保留状态、后台暂停”的较弱结果当作达标。11月13日末尾设备结果
与11月16日续接详见 `single-host-multiguest-2026-11-16.md`。

## 当晚只读内存采样（不可外推为双完整 guest 成本）

HDC `hidumper --mem PID`：

- 当前恢复宿主 PID 5622：PSS 368683 kB，Shared Clean 94596 kB，
  Private Dirty 148568 kB，SwapPss 99667 kB；其中 GL 133672 kB。
- 轻量独立探针 PID 39764：PSS 24647 kB，Shared Clean 59324 kB，
  Private Dirty 672 kB，SwapPss 2528 kB。

两者负载不同、已经后台/换出，不能相减当作每 App 开销，也不能用它们
证明多个完整 iOS guest 已共享资源。原始采样在 main
`artifacts/stable-multiapp-network/memory-single-guest.txt`、
`memory-empty-standalone-probe.txt`。轻量探针 A、B 已安装，只有 A 启动；
由于路线调整，没有继续双探针交互或完整独立 guest 部署。
