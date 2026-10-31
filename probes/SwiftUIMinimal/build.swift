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
let temporary = fileManager.temporaryDirectory.appendingPathComponent("SwiftUIHelloWorld-\(UUID().uuidString)", isDirectory: true)
let app = temporary.appendingPathComponent("Payload/SwiftUIHelloWorld.app", isDirectory: true)
let ipa = artifacts.appendingPathComponent("SwiftUIHelloWorld-unsigned.ipa")

do {
    defer { try? fileManager.removeItem(at: temporary) }
    try fileManager.createDirectory(at: app, withIntermediateDirectories: true)
    try fileManager.createDirectory(at: artifacts, withIntermediateDirectories: true)
    let sdk = try run("/usr/bin/xcrun", ["--sdk", "iphoneos", "--show-sdk-path"], capture: true)
    try run("/usr/bin/xcrun", ["--sdk", "iphoneos", "swiftc", "-parse-as-library",
        "-target", "arm64-apple-ios16.0", "-sdk", sdk,
        directory.appendingPathComponent("SwiftUIHelloWorld.swift").path,
        "-o", app.appendingPathComponent("SwiftUIHelloWorld").path])
    let info: [String: Any] = [
        "CFBundleExecutable": "SwiftUIHelloWorld",
        "CFBundleIdentifier": "com.example.SwiftUIHelloWorld",
        "CFBundleName": "SwiftUIHelloWorld",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": "1.0",
        "CFBundleVersion": "1",
        "MinimumOSVersion": "16.0",
        "LSRequiresIPhoneOS": true,
        "UIDeviceFamily": [1, 2],
        "UILaunchScreen": [:] as [String: String]
    ]
    let plist = try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
    try plist.write(to: app.appendingPathComponent("Info.plist"))
    let stagedIPA = temporary.appendingPathComponent("SwiftUIHelloWorld-unsigned.ipa")
    try run("/usr/bin/ditto", ["-c", "-k", "--keepParent", temporary.appendingPathComponent("Payload").path, stagedIPA.path])
    if fileManager.fileExists(atPath: ipa.path) { try fileManager.removeItem(at: ipa) }
    try fileManager.moveItem(at: stagedIPA, to: ipa)
    print("Created \(ipa.path)")
} catch {
    fputs("Build failed: \(error.localizedDescription)\n", stderr)
    exit(1)
}
