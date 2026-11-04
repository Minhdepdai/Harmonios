import Foundation
import Vision
import ImageIO

// Analysis only: image pixels are never substituted into the guest renderer.
let args = CommandLine.arguments
if args.count != 6 { exit(2) }
let request = VNRecognizeTextRequest()
request.recognitionLevel = .accurate
request.usesLanguageCorrection = false
request.recognitionLanguages = ["en-US", "zh-Hans"]
let numbers = args[2...5].compactMap(Double.init)
if numbers.count != 4 { exit(2) }
request.regionOfInterest = CGRect(x: numbers[0], y: numbers[1], width: numbers[2], height: numbers[3])
do {
    try VNImageRequestHandler(url: URL(fileURLWithPath: args[1])).perform([request])
    let strings = (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }
    let bytes = try JSONSerialization.data(withJSONObject: strings)
    print(String(data: bytes, encoding: .utf8)!)
} catch {
    fputs("\(error)\n", stderr)
    exit(1)
}
