# SwiftUI 单文件 IPA 构建

使用 macOS 和已安装 iOS SDK 的 Xcode，运行：

```sh
./probes/SwiftUIMinimal/build.swift
```

也可以在本目录运行 `./build.swift`。脚本通过 `xcrun` 调用 Swift 编译器，生成最小 `Info.plist` 和 iOS arm64 IPA。当前验证环境使用 iOS 27、单场景 SwiftUI `UIApplicationSceneManifest`。可显式选择互不影响的变体：

```sh
./build.swift red           # 持续显示 Color.red；默认，首帧验收
./build.swift update        # 首帧红色，onAppear 后由主队列定时改为蓝色
./build.swift appear-blue   # onAppear 立即变蓝，验证视图激活而非 timer
./build.swift text          # 单独验证 SwiftUI Text("鸿蒙")
./build.swift runloop-stop  # 仅调度诊断：2 秒后主动停止主 RunLoop
./build.swift red --simulator # 生成可安装到 iOS Simulator 的同源 .app
```

分别输出 `artifact/SwiftUIHelloWorld.ipa`、`SwiftUIHelloWorldUpdate.ipa`、`SwiftUIAppearBlue.ipa`、`SwiftUIText.ipa` 和 `SwiftUIRunLoopStop.ipa`，重复运行只覆盖对应变体。`red` 和 `update` 的 `onAppear` 会写 stderr 诊断标记；`runloop-stop` 不能用于首帧、连续运行或第二帧验收。

脚本使用本机的 Apple Development 证书和 provisioning profile 签名，并检查签名及描述文件有效期。默认使用已验证的证书和 profile；可通过环境变量 `CODE_SIGN_IDENTITY`（证书 SHA-1 指纹）和 `PROVISIONING_PROFILE`（文件绝对路径）覆盖。描述文件必须允许 Bundle ID `com.example.SwiftUIHelloWorld` 和开发调试，目标设备也必须包含在描述文件中。
