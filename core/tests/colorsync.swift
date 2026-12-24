// colorsync <from.icc> <to.icc> : converts colours with Apple's ColorSync, for colorsync.rs to
// compare with. Reads "r g b" lines (0…1) and writes the converted ones.
import ColorSync
import Foundation

let a = CommandLine.arguments
func profile(_ path: String) -> ColorSyncProfile {
    ColorSyncProfileCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil)!.takeRetainedValue()
}
func step(_ p: ColorSyncProfile, _ tag: CFString) -> [CFString: Any] {
    [kColorSyncProfile.takeUnretainedValue(): p, kColorSyncRenderingIntent.takeUnretainedValue(): kColorSyncRenderingIntentRelative.takeUnretainedValue(),
     kColorSyncTransformTag.takeUnretainedValue(): tag, kColorSyncBlackPointCompensation.takeUnretainedValue(): false]
}
let sequence = [step(profile(a[1]), kColorSyncTransformDeviceToPCS.takeUnretainedValue()), step(profile(a[2]), kColorSyncTransformPCSToDevice.takeUnretainedValue())] as CFArray
let options = [kColorSyncConvertQuality.takeUnretainedValue(): kColorSyncBestQuality.takeUnretainedValue()] as CFDictionary
let transform = ColorSyncTransformCreate(sequence, options)!.takeRetainedValue()

var input: [Float] = []
while let line = readLine() { input += line.split(separator: " ").prefix(3).map { Float($0)! } }
let n = input.count / 3
var output = [Float](repeating: 0, count: n * 3)
let layout = ColorSyncDataLayout(kColorSyncByteOrder32Little) | ColorSyncDataLayout(kColorSyncAlphaNone.rawValue)
let ok = ColorSyncTransformConvert(transform, n, 1, &output, kColorSync32BitFloat, layout, n * 12, &input, kColorSync32BitFloat, layout, n * 12, nil)
if !ok { print("conversion failed"); exit(1) }
for i in 0..<n { print(String(format: "%.6f %.6f %.6f", output[i * 3], output[i * 3 + 1], output[i * 3 + 2])) }
