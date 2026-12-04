import Foundation
import Metal

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

let args = CommandLine.arguments
guard [6, 7].contains(args.count), let pid = Int(args[3]), let handle = UInt64(args[4]) else {
    fail("usage: swift replay_ca_fetch_audit.swift METALLIB HILOG PID HANDLE OUTPUT.air [--allow-live]")
}
let requireFailedPipeline = args.count == 6
let log = try String(contentsOfFile: args[2], encoding: .utf8)
let prefix = "CA_FETCH_AUDIT fragment=\(handle) ordinal="
let lines = log.split(separator: "\n").filter { line in
    let fields = line.split(separator: " ", maxSplits: 4, omittingEmptySubsequences: true)
    return fields.count == 5 && Int(fields[2]) == pid
}
guard !requireFailedPipeline || lines.contains(where: { $0.hasSuffix("CA_FETCH_AUDIT failed fragment=\(handle)") }) else {
    fail("no matching failed pipeline in log")
}
guard let device = MTLCreateSystemDefaultDevice() else { fail("no Metal device") }
let library = try device.makeLibrary(URL: URL(fileURLWithPath: args[1]))
let name = "fixed_frag_lph_cpf"
guard let entry = library.makeFunction(name: name) else { fail("missing \(name)") }
let declarations = entry.functionConstantsDictionary
let constants = MTLFunctionConstantValues()
var ordinals = Set<Int>()
var names = Set<String>()
for line in lines {
    guard let range = line.range(of: prefix) else { continue }
    let fields = line[range.upperBound...].split(separator: " ")
    guard fields.count == 4, fields[1].hasPrefix("key="), fields[2].hasPrefix("type="),
          fields[3].hasPrefix("bytes=") else { fail("malformed constant row") }
    let position = fields[0].split(separator: "/")
    guard position.count == 2, let ordinal = Int(position[0]), let count = Int(position[1]),
          count == declarations.count, (0..<count).contains(ordinal), ordinals.insert(ordinal).inserted,
          let rawType = UInt(fields[2].dropFirst(5)), let type = MTLDataType(rawValue: rawType) else {
        fail("invalid or duplicate constant ordinal/type")
    }
    let key = String(fields[1].dropFirst(4))
    let decl = Int(key).flatMap { index in declarations.values.first { $0.index == index } } ?? declarations[key]
    guard let decl, decl.type == type, names.insert(decl.name).inserted else {
        fail("unknown, duplicate or mismatched constant: \(key)")
    }
    let encoded = fields[3].dropFirst(6)
    let sizes: [MTLDataType: Int] = [.bool: 1, .uchar: 1, .uchar2: 2, .uchar4: 4]
    guard let size = sizes[type], encoded.count == size * 2 else { fail("invalid byte count: \(key)") }
    var storage: UInt32 = 0
    for byteIndex in 0..<size {
        let start = encoded.index(encoded.startIndex, offsetBy: byteIndex * 2)
        guard let byte = UInt32(encoded[start..<encoded.index(start, offsetBy: 2)], radix: 16) else {
            fail("invalid hex: \(key)")
        }
        storage |= byte << (byteIndex * 8)
    }
    storage = storage.littleEndian
    withUnsafePointer(to: &storage) { constants.setConstantValue($0, type: type, index: decl.index) }
}
guard names.count == declarations.count else { fail("incomplete constant group") }
let descriptor = MTLFunctionDescriptor()
descriptor.name = name
descriptor.constantValues = constants
let function = try library.makeFunction(descriptor: descriptor)
let selector = NSSelectorFromString("bitcodeData")
guard let object = function as? NSObject, object.responds(to: selector),
      let data = object.perform(selector)?.takeUnretainedValue() as? Data, !data.isEmpty else {
    fail("Metal did not return specialized AIR")
}
try data.write(to: URL(fileURLWithPath: args[5]), options: .withoutOverwriting)
print("pid=\(pid) fragment=\(handle) constants=\(names.count) entry=\(function.name) bytes=\(data.count)")
