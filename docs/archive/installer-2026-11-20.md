# 2026-11-20 Rust安装器修复与真实CLI验收

用户要求先修`harmonios install <IPA|.app>`，然后使用工具链自身的
`run/debug`，不要靠Python安装脚本。此优先项保留原单宿主多guest目标。

## 起点与操作边界

先读取development-state及19日专题；全程CLI/main。工作区已有一份
native_install.rs占位符修正（GUEST_TEMPLATE_SUBSTITUTIONS及测试），
本轮开始时已经存在，保存原文到artifacts/installer-20261120/before/。
错误原因是GuestAbilityStage已改为空壳，不再含module token，旧安装器
还要求替换它。复核现有修正并编译到用户实际使用的artifacts/bin/harmonios。
安装、导入、生成、构建、部署与注册由Rust CLI执行；Python仅用于
本轮研发文件编辑/证据汇总，不是用户安装入口或其依赖。

旧失败尝试留下AppScope1000042，而实际手机dump仍1000041；保留
配置/registry/profile和原始dump后，仅撤回该自动版本增量至1000041。
没有重置其他工作区候选。磁盘约12GiB，继续8GiB硬底线、唯一Cargo缓存。

## 修正

- 校验模板中实际使用的替换清单，移除过期AbilityStage token要求；
  在删除已有生成模块之前预检源模板，发现漂移时保留原模块。
- 移除runtime变化触发的自动bundle版本升级；已有ioscache在普通
  runtime/guest更新时复用，不强迫重打数GB共享cache。19日同版本
  HSP实际设备回归已有新代码生效证据；运行中进程仍须在下次启动
  才使用新映射，不将模块安装成功等同于热更新当前guest。
- 再生成build-profile前合并原生成区域中的guest记录，避免只依据
  不完整apps/modules.json把旧Counter等从构建清单抹掉。对name/path
  作限定，不把外部路径写进工程。恢复旧尝试已丢的三个真实模块项。
- 包安装依然只替换当前guest与需要更新的launcher，保留其他guest。
  原有模块安装后保留证据，不把一个App安装成功当整个goal通过。

## 已完成验证

- native_install九项测试通过，包括模板契约与旧profile→registry迁移。
- fixtures三项通过：等价.app/IPA导入布局一致，缺Info.plist/符号链接拒绝。
- `sh tools/build_host_tools.sh`成功，原子更新artifacts/bin/harmonios，
  复用host-tools-target；仅现有push_guest dead_code警告，无编译失败。
- 原命令实际成功：
  `artifacts/bin/harmonios install /Users/oboard/Development/Harmonios/artifacts/component-matrix/device/swiftui.navigation/swiftui-navigation.app --output /Users/oboard/Development/Harmonios/artifacts/installer-20261120/navigation-install`
- 安装回执为install bundle successfully；cache已复用，没有build-ioscache
  或bump-version步骤。before/after设备dump均1000041，原10个模块全部
  保留，仅新增guest_swiftui_navigat_2db22c1e；module-preservation.json固定差异。
- `artifacts/bin/harmonios run org.harmonios.components.swiftui.navigation`
  返回launched independent guest HAP。run不为观察超时自动重启。
- 同一工具链debug collect已启动，65秒观察预算，不冷启动原guest；
  结果待采集，不能称Navigation渲染/输入已通过。后续在本文件补记。

原始证据统一在artifacts/installer-20261120/。重跑install应使用新输出
目录以保留原结果；真实debug运行失败须保留故障并与安装验收分开。


## 最终结果：IPA → run/debug均实际走通

第一次debug collect确实返回65秒超时：managed模式不会写旧
compat-report.json，而旧CLI只等待该文件。其截图已实际显示
Navigation的“Push detail”，不能把收集器超时写成guest未出帧。
原false目录navigation-debug/与debug-console.log保留。

修正位于Rust apps.rs：读取当前host PID的ManagedGuestState，严格
匹配guest bundle、module、源Mach-O UUID、native hostPid和handle；
匹配RecoveryFrames的guestSessionId，不凭所有ComponentMatrix共用
的UUID认定目标。模板日志补入bundle/module身份，原2秒状态轮询
不增加GPU采样或每帧文件写入。codec仅归档真实state/frame数据，
未知lifecycle/scene/entry字段保留null，不合成成功值。已出帧后若
终止signal非0，仍返回故障；测试覆盖其他guest/module/UUID/PID与
旧好帧之后的fatal state。缺本地缓存时保留legacy报告采集路径。

当前CLI全部65项单元测试通过（cli-tests-final.log）。通过ditto将
同一原始.app放入Payload打包成小IPA，只用于验证输入；安装流程
仍完全由Rust CLI执行：

```
/Users/oboard/Development/Harmonios/artifacts/bin/harmonios install /Users/oboard/Development/Harmonios/artifacts/installer-20261120/swiftui-navigation.ipa
/Users/oboard/Development/Harmonios/artifacts/bin/harmonios run org.harmonios.components.swiftui.navigation
/Users/oboard/Development/Harmonios/artifacts/bin/harmonios debug org.harmonios.components.swiftui.navigation
```

.app安装和run已通过；IPA重装也成功，module还是
 guest_swiftui_navigat_2db22c1e，raw executable SHA仍bdfa0ffae1…，
没有新增宿主包名。默认debug真实冷启动PID28135，报告匹配
UUIDf866fea868a53cf5a46d6a25e277abbe、handle1000，appExecuted=true、
firstFrame=true/recorded pixels、signal0、status running；截图与报告
在navigation-ipa-debug/。随后debug collect新目录在同一PID28135成功，
nativeValidFrameCount2，不重启，证据navigation-ipa-collect/。

最终bundle dump仍1000041、原10个模块全保留，只新增Navigation；
第二次IPA安装没有重复模块、没有cache重包。final-summary.json保存
正反证据对应关系，installed-inputs.json记录CLI/IPA/三份安装包的SHA、
size/version/module，CLI和小HAP/HSP已APFS clone到frozen/，未复制
多GB cache。完整dirty patch和关键源文件快照也保留；手机产物仍含
19日未提交的runtime/采样候选，不能称干净main完整能力验收。

当前保留手机Navigation会话供查看，不做结束force-stop。安装/启动/
诊断采集已验证；Push detail点击、页面布局/Glass/性能不在本轮通过
范围，完整单宿主goal仍active。空间约13GiB，未清理用户基线或源固件，
不把外部磁盘空间回升算成自有清理收益。后续无需Python安装脚本。


日志身份前缀同时兼容三个旧可选设备验收脚本的解析（从首个{开始读JSON），
py_compile通过；普通用户install/run/debug仍不调用这些Python脚本。
CLI转换器的65项测试和实际IPA/default-debug/same-PID-collect均在新
身份格式上验证，不把旧JSON-only日志错误接受为其他App的目标报告。

安装器/managed debug修正已提交main：fea8448。构建profile中的本机生成
模块清单仍保持本机状态，不把未跟踪的guest资源/签名/产物提交进Git。
