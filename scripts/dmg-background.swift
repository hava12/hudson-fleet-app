// dmg 창 바탕 그림 만들기: 앱(왼쪽) → 응용 프로그램(오른쪽) 사이 화살표와 안내 글.
//   swift scripts/dmg-background.swift scripts/dmg   →  background.png (560×340) · background@2x.png (1120×680)
// 창 크기·아이콘 자리는 scripts/dmg-settings.py 와 맞춘다 (아이콘 가운데 x 140·420, y 160)
import AppKit

let out = CommandLine.arguments.dropFirst().first ?? "scripts/dmg"
let size = CGSize(width: 560, height: 340)

func draw(scale: CGFloat) -> Data? {
    let px = CGSize(width: size.width * scale, height: size.height * scale)
    guard let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(px.width), pixelsHigh: Int(px.height), bitsPerSample: 8, samplesPerPixel: 4,
                                     hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0) else { return nil }
    rep.size = size // 점 단위 (2배 그림은 Retina 에서 또렷하게)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    // 바탕
    NSColor(calibratedRed: 0.973, green: 0.976, blue: 0.980, alpha: 1).setFill()
    NSRect(origin: .zero, size: size).fill()
    // 화살표 (아래가 0 인 좌표: 아이콘 가운데 y 160 → 340-160)
    let y = size.height - 160
    let arrow = NSBezierPath()
    arrow.move(to: NSPoint(x: 222, y: y))
    arrow.line(to: NSPoint(x: 330, y: y))
    arrow.lineWidth = 6
    arrow.lineCapStyle = .round
    NSColor(calibratedRed: 0.70, green: 0.72, blue: 0.75, alpha: 1).setStroke()
    arrow.stroke()
    let head = NSBezierPath()
    head.move(to: NSPoint(x: 316, y: y + 16))
    head.line(to: NSPoint(x: 338, y: y))
    head.line(to: NSPoint(x: 316, y: y - 16))
    head.lineWidth = 6
    head.lineCapStyle = .round
    head.lineJoinStyle = .round
    head.stroke()
    // 안내 글
    func text(_ s: String, size fs: CGFloat, weight: NSFont.Weight, color: NSColor, top: CGFloat) {
        let style = NSMutableParagraphStyle()
        style.alignment = .center
        let attrs: [NSAttributedString.Key: Any] = [.font: NSFont.systemFont(ofSize: fs, weight: weight), .foregroundColor: color, .paragraphStyle: style]
        let h = fs * 1.4
        NSAttributedString(string: s, attributes: attrs).draw(in: NSRect(x: 0, y: size.height - top - h, width: size.width, height: h))
    }
    text("hudson-fleet 을 응용 프로그램 폴더로 끌어다 놓으세요", size: 14, weight: .medium, color: NSColor(calibratedWhite: 0.27, alpha: 1), top: 250)
    text("Drag hudson-fleet to Applications to install", size: 12, weight: .regular, color: NSColor(calibratedWhite: 0.55, alpha: 1), top: 274)
    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:])
}

try? FileManager.default.createDirectory(atPath: out, withIntermediateDirectories: true)
for (scale, name) in [(CGFloat(1), "background.png"), (CGFloat(2), "background@2x.png")] {
    guard let d = draw(scale: scale) else { fatalError("그리지 못했어요") }
    try! d.write(to: URL(fileURLWithPath: "\(out)/\(name)"))
    print("만듦: \(out)/\(name)")
}
