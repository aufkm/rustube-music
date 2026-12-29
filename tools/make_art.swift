// Рисует иконку и маскотов: swift tools/make_art.swift <папка.iconset> <папка для картинок>
// Маскот — краб в наушниках (краб — талисман Rust). Рисунок оригинальный, целиком из кода.
import AppKit

struct Look {
    var headphones = false, shades = false, sleep = false, notes = false, heart = false
    var sign: String? = nil
}

let orange = NSColor(red: 0.97, green: 0.42, blue: 0.16, alpha: 1)
let deep = NSColor(red: 0.74, green: 0.22, blue: 0.06, alpha: 1)
let ink = NSColor(red: 0.10, green: 0.09, blue: 0.14, alpha: 1)

func text(_ s: String, at p: NSPoint, size: CGFloat, color: NSColor, bold: Bool = true, centered: Bool = true) {
    let font = bold ? NSFont.boldSystemFont(ofSize: size) : NSFont.systemFont(ofSize: size)
    let str = NSAttributedString(string: s, attributes: [.font: font, .foregroundColor: color])
    let w = str.size().width
    str.draw(at: NSPoint(x: centered ? p.x - w / 2 : p.x, y: p.y))
}

/// Краб с центром в `c`; `u` — ширина панциря.
func crab(_ c: NSPoint, _ u: CGFloat, _ look: Look) {
    // Ножки.
    for side in [CGFloat(-1), 1] {
        for i in 0..<3 {
            let p = NSBezierPath()
            let x = c.x + side * u * (0.20 + 0.11 * CGFloat(i))
            p.move(to: NSPoint(x: x, y: c.y - u * 0.20))
            p.line(to: NSPoint(x: x + side * u * 0.11, y: c.y - u * 0.39))
            p.lineWidth = u * 0.065
            p.lineCapStyle = .round
            deep.setStroke()
            p.stroke()
        }
    }
    // Клешни: рука и «пакман»-захват, раскрытый вверх.
    for side in [CGFloat(-1), 1] {
        let shoulder = NSPoint(x: c.x + side * u * 0.40, y: c.y)
        let elbow = NSPoint(x: c.x + side * u * 0.70, y: c.y + u * 0.14)
        let hand = NSPoint(x: c.x + side * u * 0.66, y: c.y + u * 0.44)
        let arm = NSBezierPath()
        arm.move(to: shoulder)
        arm.line(to: elbow)
        arm.line(to: hand)
        arm.lineWidth = u * 0.085
        arm.lineCapStyle = .round
        arm.lineJoinStyle = .round
        deep.setStroke()
        arm.stroke()
        let mouth: CGFloat = side < 0 ? 70 : 110
        let claw = NSBezierPath()
        claw.move(to: hand)
        claw.appendArc(withCenter: hand, radius: u * 0.165, startAngle: mouth + 26, endAngle: mouth - 26 + 360)
        claw.close()
        orange.setFill()
        claw.fill()
    }
    // Шипы на панцире.
    for i in 0..<5 {
        let k = CGFloat(i) - 2
        let x = c.x + k * u * 0.165
        let y = c.y + u * 0.285 - abs(k) * u * 0.045
        let spike = NSBezierPath()
        spike.move(to: NSPoint(x: x - u * 0.07, y: y - u * 0.03))
        spike.line(to: NSPoint(x: x, y: y + u * 0.10))
        spike.line(to: NSPoint(x: x + u * 0.07, y: y - u * 0.03))
        spike.close()
        orange.setFill()
        spike.fill()
    }
    // Панцирь.
    let body = NSBezierPath(ovalIn: NSRect(x: c.x - u * 0.5, y: c.y - u * 0.31, width: u, height: u * 0.62))
    NSGradient(colors: [orange, deep])!.draw(in: body, angle: -90)
    // Глаза.
    for side in [CGFloat(-1), 1] {
        let e = NSPoint(x: c.x + side * u * 0.17, y: c.y + u * 0.05)
        if look.sleep {
            let lid = NSBezierPath()
            lid.appendArc(withCenter: NSPoint(x: e.x, y: e.y + u * 0.03), radius: u * 0.085, startAngle: 200, endAngle: 340)
            lid.lineWidth = u * 0.035
            lid.lineCapStyle = .round
            ink.setStroke()
            lid.stroke()
            continue
        }
        if look.shades { continue }
        NSColor.white.setFill()
        NSBezierPath(ovalIn: NSRect(x: e.x - u * 0.12, y: e.y - u * 0.12, width: u * 0.24, height: u * 0.24)).fill()
        ink.setFill()
        NSBezierPath(ovalIn: NSRect(x: e.x - u * 0.065 + side * u * 0.012, y: e.y - u * 0.07, width: u * 0.13, height: u * 0.13)).fill()
        NSColor.white.setFill()
        NSBezierPath(ovalIn: NSRect(x: e.x + u * 0.005, y: e.y + u * 0.005, width: u * 0.045, height: u * 0.045)).fill()
    }
    if look.shades {
        ink.setFill()
        for side in [CGFloat(-1), 1] {
            NSBezierPath(roundedRect: NSRect(x: c.x + side * u * 0.17 - u * 0.145, y: c.y - u * 0.06, width: u * 0.29, height: u * 0.22),
                         xRadius: u * 0.06, yRadius: u * 0.06).fill()
        }
        NSBezierPath(rect: NSRect(x: c.x - u * 0.05, y: c.y + u * 0.075, width: u * 0.10, height: u * 0.04)).fill()
        NSColor.white.withAlphaComponent(0.35).setFill()
        for side in [CGFloat(-1), 1] {
            NSBezierPath(roundedRect: NSRect(x: c.x + side * u * 0.17 - u * 0.11, y: c.y + u * 0.075, width: u * 0.10, height: u * 0.035),
                         xRadius: u * 0.015, yRadius: u * 0.015).fill()
        }
    }
    // Улыбка.
    let smile = NSBezierPath()
    smile.appendArc(withCenter: NSPoint(x: c.x, y: c.y - u * 0.07), radius: u * 0.085, startAngle: 205, endAngle: 335)
    smile.lineWidth = u * 0.032
    smile.lineCapStyle = .round
    ink.setStroke()
    smile.stroke()
    // Наушники.
    if look.headphones {
        let band = NSBezierPath()
        band.appendArc(withCenter: NSPoint(x: c.x, y: c.y + u * 0.02), radius: u * 0.545, startAngle: 12, endAngle: 168)
        band.lineWidth = u * 0.075
        band.lineCapStyle = .round
        ink.setStroke()
        band.stroke()
        for side in [CGFloat(-1), 1] {
            let cup = NSRect(x: c.x + side * u * 0.54 - u * 0.095, y: c.y - u * 0.17, width: u * 0.19, height: u * 0.36)
            ink.setFill()
            NSBezierPath(roundedRect: cup, xRadius: u * 0.08, yRadius: u * 0.08).fill()
            NSColor(red: 0.45, green: 0.85, blue: 1.0, alpha: 1).setFill()
            NSBezierPath(roundedRect: cup.insetBy(dx: u * 0.06, dy: u * 0.10), xRadius: u * 0.03, yRadius: u * 0.03).fill()
        }
    }
    if look.notes {
        text("♪", at: NSPoint(x: c.x + u * 0.36, y: c.y + u * 0.50), size: u * 0.26, color: .white)
        text("♫", at: NSPoint(x: c.x - u * 0.34, y: c.y + u * 0.56), size: u * 0.20, color: NSColor(red: 0.45, green: 0.85, blue: 1.0, alpha: 1))
    }
    if look.heart {
        text("♥", at: NSPoint(x: c.x, y: c.y + u * 0.48), size: u * 0.30, color: NSColor(red: 1.0, green: 0.30, blue: 0.45, alpha: 1))
    }
    if look.sleep {
        text("z", at: NSPoint(x: c.x + u * 0.30, y: c.y + u * 0.42), size: u * 0.16, color: .white)
        text("Z", at: NSPoint(x: c.x + u * 0.44, y: c.y + u * 0.54), size: u * 0.24, color: .white)
    }
    if let sign = look.sign {
        let board = NSRect(x: c.x - u * 0.34, y: c.y + u * 0.50, width: u * 0.68, height: u * 0.27)
        NSColor.white.setFill()
        NSBezierPath(roundedRect: board, xRadius: u * 0.05, yRadius: u * 0.05).fill()
        text(sign, at: NSPoint(x: c.x, y: board.minY + u * 0.045), size: u * 0.16, color: ink)
    }
}

func render(_ w: Int, _ h: Int, _ body: (CGFloat, CGFloat) -> Void) -> Data {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: w, pixelsHigh: h, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    body(CGFloat(w), CGFloat(h))
    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:])!
}

func night(_ rect: NSBezierPath) {
    NSGradient(colors: [NSColor(red: 0.20, green: 0.12, blue: 0.38, alpha: 1), NSColor(red: 0.05, green: 0.04, blue: 0.10, alpha: 1)])!
        .draw(in: rect, angle: -90)
}

func icon(_ px: Int) -> Data {
    render(px, px) { s, _ in
        let plate = NSBezierPath(roundedRect: NSRect(x: s * 0.1, y: s * 0.1, width: s * 0.8, height: s * 0.8), xRadius: s * 0.18, yRadius: s * 0.18)
        night(plate)
        // Тёплое свечение за крабом.
        plate.addClip()
        NSGradient(colors: [NSColor(red: 1.0, green: 0.45, blue: 0.15, alpha: 0.55), NSColor(red: 1.0, green: 0.45, blue: 0.15, alpha: 0)])!
            .draw(in: NSBezierPath(ovalIn: NSRect(x: s * 0.12, y: s * 0.06, width: s * 0.76, height: s * 0.76)), relativeCenterPosition: .zero)
        crab(NSPoint(x: s * 0.5, y: s * 0.44), s * 0.44, Look(headphones: true, notes: true))
    }
}

let iconset = CommandLine.arguments[1], art = CommandLine.arguments[2]
for dir in [iconset, art] { try! FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true) }
for (name, px) in [("16x16", 16), ("16x16@2x", 32), ("32x32", 32), ("32x32@2x", 64), ("128x128", 128),
                   ("128x128@2x", 256), ("256x256", 256), ("256x256@2x", 512), ("512x512", 512), ("512x512@2x", 1024)] {
    try! icon(px).write(to: URL(fileURLWithPath: "\(iconset)/icon_\(name).png"))
}
try! icon(256).write(to: URL(fileURLWithPath: "\(art)/icon.png"))

// Баннер для README: вся команда маскотов.
let crew: [(Look, String)] = [
    (Look(headphones: true, notes: true), "plays your music"),
    (Look(shades: true), "~30 MB of RAM"),
    (Look(sign: "0.5 MB"), "the whole binary"),
    (Look(heart: true), "your library & likes"),
    (Look(sleep: true), "no browser inside"),
]
let banner = render(1600, 560) { w, h in
    night(NSBezierPath(roundedRect: NSRect(x: 0, y: 0, width: w, height: h), xRadius: 36, yRadius: 36))
    text("RusTube Music", at: NSPoint(x: w / 2, y: h - 110), size: 68, color: .white)
    text("a lightweight native YouTube Music player for macOS, written in Rust", at: NSPoint(x: w / 2, y: h - 160), size: 26,
         color: NSColor.white.withAlphaComponent(0.7), bold: false)
    for (i, (look, caption)) in crew.enumerated() {
        let x = w * (CGFloat(i) + 0.5) / CGFloat(crew.count)
        crab(NSPoint(x: x, y: 190), 150, look)
        text(caption, at: NSPoint(x: x, y: 60), size: 22, color: NSColor.white.withAlphaComponent(0.85), bold: false)
    }
}
try! banner.write(to: URL(fileURLWithPath: "\(art)/banner.png"))
for (i, (look, _)) in crew.enumerated() {
    let one = render(360, 360) { w, h in crab(NSPoint(x: w / 2, y: h * 0.42), w * 0.5, look) }
    try! one.write(to: URL(fileURLWithPath: "\(art)/mascot-\(i + 1).png"))
}
