#!/usr/bin/env swift

import Foundation

@discardableResult
func run(_ executable: String, _ arguments: [String], capture: Bool = false) throws -> String {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: executable)
    process.arguments = arguments
    let output = Pipe()
    if capture { process.standardOutput = output }
    try process.run()
    let data = capture ? output.fileHandleForReading.readDataToEndOfFile() : Data()
    process.waitUntilExit()
    guard process.terminationStatus == 0 else {
        throw NSError(domain: "Build", code: Int(process.terminationStatus), userInfo: [
            NSLocalizedDescriptionKey: "\(executable) failed (exit \(process.terminationStatus))."
        ])
    }
    return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
}

let fileManager = FileManager.default
let directory = URL(fileURLWithPath: #filePath).standardizedFileURL.deletingLastPathComponent()
let artifacts = directory.appendingPathComponent("artifact", isDirectory: true)
let arguments = Array(CommandLine.arguments.dropFirst())
let simulator = arguments.contains("--simulator")
let variant = arguments.first(where: { !$0.hasPrefix("--") }) ?? "red"
let variants = [
    "red": ("SwiftUIHelloWorld.swift", "SwiftUIColorRed.ipa", "com.example.HarmoniosColorRed", "SwiftUIColorRed"),
    "blue": ("SwiftUIBlue.swift", "SwiftUIColorBlue.ipa", "com.example.HarmoniosColorBlue", "SwiftUIColorBlue"),
    "yellow": ("SwiftUIYellow.swift", "SwiftUIColorYellow.ipa", "com.example.HarmoniosColorYellow", "SwiftUIColorYellow"),
    "update": ("SwiftUIHelloWorldUpdate.swift", "SwiftUIHelloWorldUpdate.ipa", "com.example.SwiftUIHelloWorld", "SwiftUIHelloWorld"),
    "appear-blue": ("SwiftUIAppearBlue.swift", "SwiftUIAppearBlue.ipa", "com.example.SwiftUIHelloWorld", "SwiftUIHelloWorld"),
    "text": ("SwiftUIText.swift", "SwiftUIText.ipa", "com.example.SwiftUIHelloWorld", "SwiftUIHelloWorld"),
    "runloop-stop": ("SwiftUIRunLoopStop.swift", "SwiftUIRunLoopStop.ipa", "com.example.SwiftUIHelloWorld", "SwiftUIHelloWorld")
]
guard let selected = variants[variant], arguments.allSatisfy({ $0 == variant || $0 == "--simulator" }) else {
    fputs("Usage: ./build.swift [red|blue|yellow|update|appear-blue|text|runloop-stop] [--simulator]\n", stderr)
    exit(2)
}
let temporary = fileManager.temporaryDirectory.appendingPathComponent("SwiftUIHelloWorld-\(UUID().uuidString)", isDirectory: true)
let app = temporary.appendingPathComponent("Payload/\(selected.3).app", isDirectory: true)
let ipa = artifacts.appendingPathComponent(selected.1)
let simulatorApp = artifacts.appendingPathComponent("\(selected.3)-simulator.app", isDirectory: true)
let environment = ProcessInfo.processInfo.environment
let profilePath = environment["PROVISIONING_PROFILE"] ?? NSHomeDirectory() + "/Library/Developer/Xcode/UserData/Provisioning Profiles/62c095c5-8e61-4208-a0a8-b799692976be.mobileprovision"
let identity = environment["CODE_SIGN_IDENTITY"] ?? "F6DAB165255781A27F0377ACA75933AFAD6296F9"

do {
    defer { try? fileManager.removeItem(at: temporary) }
    try fileManager.createDirectory(at: app, withIntermediateDirectories: true)
    try fileManager.createDirectory(at: artifacts, withIntermediateDirectories: true)
    let sdkName = simulator ? "iphonesimulator" : "iphoneos"
    let platform = simulator ? "iPhoneSimulator" : "iPhoneOS"
    let target = simulator ? "arm64-apple-ios27.0-simulator" : "arm64-apple-ios27.0"
    let sdk = try run("/usr/bin/xcrun", ["--sdk", sdkName, "--show-sdk-path"], capture: true)
    try run("/usr/bin/xcrun", ["--sdk", sdkName, "swiftc", "-parse-as-library",
        "-target", target, "-sdk", sdk,
        directory.appendingPathComponent(selected.0).path,
        "-o", app.appendingPathComponent(selected.3).path])
    let info: [String: Any] = [
        "CFBundleExecutable": selected.3,
        "CFBundleIdentifier": selected.2,
        "CFBundleName": selected.3,
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": "1.0",
        "CFBundleVersion": "1",
        "MinimumOSVersion": "27.0",
        "DTSDKName": simulator ? "iphonesimulator27.0" : "iphoneos27.0",
        "DTPlatformName": simulator ? "iphonesimulator" : "iphoneos",
        "DTPlatformVersion": "27.0",
        "CFBundleSupportedPlatforms": [platform],
        "LSRequiresIPhoneOS": true,
        "UIDeviceFamily": [1, 2],
        "UIRequiredDeviceCapabilities": ["arm64"],
        "UIApplicationSceneManifest": [
            "UIApplicationSupportsMultipleScenes": false,
            "UISceneConfigurations": [
                "UIWindowSceneSessionRoleApplication": [
                    [
                        "UISceneConfigurationName": "Default Configuration",
                        "UISceneDelegateClassName": "SwiftUI.AppSceneDelegate"
                    ]
                ]
            ]
        ] as [String: Any],
        "UILaunchScreen": [:] as [String: String]
    ]
    let plist = try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
    try plist.write(to: app.appendingPathComponent("Info.plist"))
    if simulator {
        if fileManager.fileExists(atPath: simulatorApp.path) {
            try fileManager.removeItem(at: simulatorApp)
        }
        try fileManager.copyItem(at: app, to: simulatorApp)
        print("Created \(simulatorApp.path) (variant: \(variant), simulator)")
        try fileManager.removeItem(at: temporary)
        exit(0)
    }
    let profile = URL(fileURLWithPath: profilePath)
    let decoded = temporary.appendingPathComponent("profile.plist")
    try run("/usr/bin/security", ["cms", "-D", "-i", profile.path, "-o", decoded.path])
    let profileData = try Data(contentsOf: decoded)
    guard let profileInfo = try PropertyListSerialization.propertyList(from: profileData, format: nil) as? [String: Any],
          let expiration = profileInfo["ExpirationDate"] as? Date, expiration > Date(),
          let profileEntitlements = profileInfo["Entitlements"] as? [String: Any],
          let applicationID = profileEntitlements["application-identifier"] as? String,
          let team = profileEntitlements["com.apple.developer.team-identifier"] as? String,
          applicationID == "\(team).*" || applicationID == "\(team).\(selected.2)",
          profileEntitlements["get-task-allow"] as? Bool == true else {
        throw NSError(domain: "Build", code: 1, userInfo: [NSLocalizedDescriptionKey: "Provisioning profile is expired or incompatible with the app."])
    }
    try fileManager.copyItem(at: profile, to: app.appendingPathComponent("embedded.mobileprovision"))
    let entitlements: [String: Any] = ["application-identifier": "\(team).\(selected.2)", "com.apple.developer.team-identifier": team, "get-task-allow": true]
    let entitlementsURL = temporary.appendingPathComponent("entitlements.plist")
    try PropertyListSerialization.data(fromPropertyList: entitlements, format: .xml, options: 0).write(to: entitlementsURL)
    try run("/usr/bin/codesign", ["--force", "--sign", identity, "--entitlements", entitlementsURL.path, "--timestamp=none", app.path])
    try run("/usr/bin/codesign", ["--verify", "--strict", "--verbose=2", app.path])
    let stagedIPA = temporary.appendingPathComponent("SwiftUIHelloWorld.ipa")
    try run("/usr/bin/ditto", ["-c", "-k", "--norsrc", "--noextattr", "--noqtn", "--keepParent", temporary.appendingPathComponent("Payload").path, stagedIPA.path])
    if fileManager.fileExists(atPath: ipa.path) { try fileManager.removeItem(at: ipa) }
    try fileManager.moveItem(at: stagedIPA, to: ipa)
    print("Created \(ipa.path) (variant: \(variant))")
} catch {
    fputs("Build failed: \(error.localizedDescription)\n", stderr)
    exit(1)
}
