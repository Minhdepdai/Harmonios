# SwiftUI 单文件 IPA 构建

使用 macOS 和已安装 iOS SDK 的 Xcode，运行：

```sh
./probes/SwiftUIMinimal/build.swift
```

也可以在本目录运行 `./build.swift`。脚本通过 `xcrun` 调用 Swift 编译器，将 `SwiftUIHelloWorld.swift` 编译为 iOS arm64 可执行文件，生成最小 `Info.plist`，并打包到 `artifact/SwiftUIHelloWorld-unsigned.ipa`。最低支持 iOS 16；重复运行会覆盖该 IPA。

生成的 IPA **没有签名**，不能直接安装到普通 iOS 设备。安装前需要使用与目标设备、Bundle ID 和开发者账号匹配的证书及 provisioning profile 签名。默认 Bundle ID 是 `com.example.SwiftUIHelloWorld`，可按需要在脚本中修改。
