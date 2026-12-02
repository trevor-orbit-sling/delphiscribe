import AppKit
import QuartzCore

enum RimColor: String, CaseIterable {
    case ice = "Ice"
    case mint = "Mint"
    case amber = "Amber"
    case orchid = "Orchid"
    case rainbow = "Rainbow"

    var stops: [NSColor] {
        switch self {
        case .ice: [Self.rgb(0x8FCFFF), Self.rgb(0x79F0E2)]
        case .mint: [Self.rgb(0x6FE7BE), Self.rgb(0xB0F1D1)]
        case .amber: [Self.rgb(0xFFB655), Self.rgb(0xFFE395)]
        case .orchid: [Self.rgb(0xB8A1FF), Self.rgb(0xF4ADE4)]
        case .rainbow: [Self.rgb(0xF294BC), Self.rgb(0xFFD793), Self.rgb(0x87ECC3), Self.rgb(0x91C6FF), Self.rgb(0xC6A9FF)]
        }
    }

    private static func rgb(_ value: Int) -> NSColor {
        NSColor(
            srgbRed: CGFloat(value >> 16 & 255) / 255,
            green: CGFloat(value >> 8 & 255) / 255,
            blue: CGFloat(value & 255) / 255,
            alpha: 1
        )
    }
}

@MainActor
final class RecordingOverlay: NSPanel {
    private let drawing = WaveView(frame: .zero)

    init() {
        super.init(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        contentView = drawing
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        ignoresMouseEvents = true
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        hidesOnDeactivate = false
    }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    func place(over target: CGRect) {
        let outline = target.insetBy(dx: -12, dy: -12)
        if frame != outline { setFrame(outline, display: true) }
        if !isVisible { orderFrontRegardless() }
    }

    func drawLevel(_ level: Double, recording: Bool, color: RimColor, particles: Bool) {
        drawing.update(level: level, recording: recording, color: color, particles: particles)
    }
}

@MainActor
private final class WaveView: NSView {
    private struct Particle {
        let x: CGFloat
        let started: CFTimeInterval
        let drift: CGFloat
    }

    private var level = 0.0
    private var recording = false
    private var reduceMotion = false
    private var rim = RimColor.ice
    private var time: CFTimeInterval = 0
    private var lastSpawn: CFTimeInterval = 0
    private var particles: [Particle] = []

    func update(level: Double, recording: Bool, color: RimColor, particles enabled: Bool) {
        time = CACurrentMediaTime()
        let reduced = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        let amplitude = recording && !reduced ? self.level * 0.65 + level * 0.35 : 0
        let hadParticles = !particles.isEmpty
        if amplitude > 0.13, enabled, time - lastSpawn > 0.065, particles.count < 10 {
            particles.append(Particle(
                x: .random(in: -42...42),
                started: time,
                drift: .random(in: -12...12)
            ))
            lastSpawn = time
        }
        if !recording || reduced || !enabled {
            particles.removeAll(keepingCapacity: true)
        } else {
            particles.removeAll { time - $0.started > 0.34 }
        }
        let redraw = amplitude > 0.008 || self.level > 0.008 || hadParticles || !particles.isEmpty ||
            rim != color || self.recording != recording || reduceMotion != reduced
        self.level = amplitude
        self.recording = recording
        rim = color
        reduceMotion = reduced
        if redraw { needsDisplay = true }
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let context = NSGraphicsContext.current?.cgContext else { return }
        context.clear(bounds)
        let edges = bounds.insetBy(dx: 12, dy: 12)
        guard edges.width > 0, edges.height > 0,
              let gradient = CGGradient(
                colorsSpace: CGColorSpaceCreateDeviceRGB(),
                colors: rim.stops.map(\.cgColor) as CFArray,
                locations: nil
              ) else { return }
        let outline = CGPath(roundedRect: edges, cornerWidth: 12, cornerHeight: 12, transform: nil)
        let opacity = recording ? 1.0 : 0.48
        if !reduceMotion {
            for (width, alpha) in [(11.0, 0.045), (7.0, 0.075), (4.0, 0.16)] {
                stroke(outline, gradient: gradient, in: edges, context: context, width: width, alpha: alpha * opacity)
            }
        }
        stroke(outline, gradient: gradient, in: edges, context: context, width: 1.5, alpha: 0.82 * opacity)

        guard recording, !reduceMotion, level >= 0.008 || !particles.isEmpty else { return }
        if level >= 0.008 {
            let spread = min(124.0, edges.width * 0.37)
            let waveRect = CGRect(x: edges.midX - spread, y: edges.minY, width: spread * 2, height: 0)
            let path = CGMutablePath()
            for point in 0...80 {
                let step = Double(point) / 80
                let x = waveRect.minX + step * waveRect.width
                let envelope = pow(sin(step * .pi), 2) * min(1, level * 3)
                let phase = step * .pi * 7 + time * 6
                let y = edges.minY + sin(phase) * 15 * envelope
                if point == 0 { path.move(to: CGPoint(x: x, y: y)) }
                else { path.addLine(to: CGPoint(x: x, y: y)) }
            }
            stroke(path, gradient: gradient, in: waveRect, context: context, width: 6, alpha: 0.17)
            stroke(path, gradient: gradient, in: waveRect, context: context, width: 1.8, alpha: 0.97)
        }
        context.setFillColor(rim.stops.last?.cgColor ?? NSColor.white.cgColor)
        for particle in particles {
            let elapsed = (time - particle.started) / 0.34
            let x = edges.midX + particle.x + particle.drift * elapsed
            let y = edges.minY + 6 + elapsed * 24
            context.setAlpha((1 - elapsed) * 0.55)
            context.fillEllipse(in: CGRect(x: x, y: y, width: 2.5, height: 2.5))
        }
    }

    private func stroke(_ path: CGPath, gradient: CGGradient, in frame: CGRect, context: CGContext, width: CGFloat, alpha: CGFloat) {
        context.saveGState()
        context.addPath(path)
        context.setLineWidth(width)
        context.setLineJoin(.round)
        context.setLineCap(.round)
        context.replacePathWithStrokedPath()
        context.clip()
        context.setAlpha(alpha)
        context.drawLinearGradient(
            gradient,
            start: CGPoint(x: frame.minX, y: frame.midY),
            end: CGPoint(x: frame.maxX, y: frame.midY),
            options: [.drawsBeforeStartLocation, .drawsAfterEndLocation]
        )
        context.restoreGState()
    }
}
