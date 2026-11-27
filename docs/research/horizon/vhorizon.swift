// vhorizon <list.txt>: for each image path, Apple Vision's horizon angle (degrees) and confidence.
import Foundation
import Vision
import ImageIO
let paths = try! String(contentsOfFile: CommandLine.arguments[1], encoding: .utf8).split(separator: "\n").map(String.init)
for p in paths {
    let url = URL(fileURLWithPath: p) as CFURL
    guard let src = CGImageSourceCreateWithURL(url, nil), let img = CGImageSourceCreateImageAtIndex(src, 0, nil) else { print("\(p)\tERR"); continue }
    let t0 = Date()
    let req = VNDetectHorizonRequest()
    let h = VNImageRequestHandler(cgImage: img, options: [:])
    do { try h.perform([req]) } catch { print("\(p)\tERR"); continue }
    let ms = Date().timeIntervalSince(t0) * 1000
    if let o = req.results?.first {
        print(String(format: "%@\t%.4f\t%.3f\t%.1f", p, o.angle * 180 / .pi, o.confidence, ms))
    } else {
        print(String(format: "%@\t\t\t%.1f", p, ms))
    }
}
