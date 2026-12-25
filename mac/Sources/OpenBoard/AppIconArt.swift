import SwiftUI

// Shared by the app and tools/make_icon.swift, so it imports SwiftUI only.
// The glyphs are drawn shapes, not SF Symbols: Apple's license does not allow symbols in app icons.

/// The icon's look, chosen in Settings › Icon: a white tile with black art, or the reverse. It doesn't
/// follow the system's light or dark mode.
enum AppIconLook: String, CaseIterable, Identifiable {
    case light, dark

    var id: String { rawValue }
    var isDark: Bool { self == .dark }

    var title: String {
        switch self {
        case .light: "Light"
        case .dark: "Dark"
        }
    }
}

enum AppIconStyle: String, CaseIterable, Identifiable {
    case columns, roadmap, checkmark, stack, cycle, forward, modules, progress, checklist, focus

    static let standard = AppIconStyle.columns

    var id: String { rawValue }

    var title: String {
        switch self {
        case .columns: "Columns"
        case .roadmap: "Roadmap"
        case .checkmark: "Check"
        case .stack: "Stack"
        case .cycle: "Cycle"
        case .forward: "Forward"
        case .modules: "Modules"
        case .progress: "Progress"
        case .checklist: "Checklist"
        case .focus: "Focus"
        }
    }
}

/// A full-bleed icon tile in black and white: a white tile with a black mark in light mode,
/// inverted in dark mode.
struct AppIconTile: View {
    let style: AppIconStyle
    let isDark: Bool
    /// The thin outline that sets a light tile off a light background. The bundle's icon goes without:
    /// macOS 26 boxes an icon with a line along its edge.
    var hasEdge = true
    /// An orange band along the bottom that reads PROTOTYPE (`mac/build.sh --prototype`), so a test
    /// build never passes for the app in daily use.
    var isPrototype = false

    var body: some View {
        GeometryReader { proxy in
            let side = min(proxy.size.width, proxy.size.height)
            let shape = RoundedRectangle(cornerRadius: side * 0.225, style: .continuous)
            ZStack {
                shape.fill(tileFill)
                if hasEdge { shape.strokeBorder(edge, lineWidth: max(side * 0.008, 0.5)) }
                AppIconGlyph(style: style, color: isDark ? .white : Color(white: 0.06))
                    .frame(width: side * 0.58, height: side * 0.58)
                if isPrototype {
                    Text("PROTOTYPE")
                        .font(.system(size: side * 0.1, weight: .heavy, design: .rounded))
                        .kerning(side * 0.006)
                        .foregroundStyle(.white)
                        .frame(width: side, height: side * 0.2)
                        .background(Color(red: 1, green: 0.48, blue: 0.08))
                        .frame(maxHeight: .infinity, alignment: .bottom)
                        .clipShape(shape)
                }
            }
            .frame(width: side, height: side)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .aspectRatio(1, contentMode: .fit)
    }

    private var tileFill: LinearGradient {
        let colors = isDark ? [Color(white: 0.16), Color(white: 0.04)] : [.white, Color(white: 0.91)]
        return LinearGradient(colors: colors, startPoint: .top, endPoint: .bottom)
    }

    private var edge: Color {
        isDark ? .white.opacity(0.12) : .black.opacity(0.10)
    }
}

/// The mark alone, drawn in a 100 × 100 grid.
struct AppIconGlyph: View {
    let style: AppIconStyle
    let color: Color

    var body: some View {
        Canvas { context, size in
            context.scaleBy(x: size.width / 100, y: size.height / 100)
            draw(in: &context)
        }
    }

    private func draw(in context: inout GraphicsContext) {
        let full = GraphicsContext.Shading.color(color)
        let soft = GraphicsContext.Shading.color(color.opacity(0.5))
        func box(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ r: CGFloat) -> Path {
            Path(roundedRect: CGRect(x: x, y: y, width: w, height: h), cornerRadius: r, style: .continuous)
        }
        func circle(_ x: CGFloat, _ y: CGFloat, _ r: CGFloat) -> Path {
            Path(ellipseIn: CGRect(x: x - r, y: y - r, width: r * 2, height: r * 2))
        }
        func stroke(_ path: Path, _ shading: GraphicsContext.Shading, _ width: CGFloat) {
            context.stroke(path, with: shading, style: StrokeStyle(lineWidth: width, lineCap: .round, lineJoin: .round))
        }

        switch style {
        case .columns:
            context.fill(box(12, 12, 21, 76, 8), with: full)
            context.fill(box(39.5, 12, 21, 52, 8), with: full)
            context.fill(box(67, 12, 21, 30, 8), with: full)
        case .roadmap:
            context.fill(box(10, 16, 46, 16, 8), with: full)
            context.fill(box(28, 42, 50, 16, 8), with: full)
            context.fill(box(50, 68, 40, 16, 8), with: soft)
        case .checkmark:
            stroke(circle(50, 50, 38), full, 9)
            var check = Path()
            check.addLines([CGPoint(x: 32, y: 51), CGPoint(x: 45, y: 64), CGPoint(x: 69, y: 38)])
            stroke(check, full, 10)
        case .stack:
            context.fill(box(24, 12, 52, 9, 4.5), with: .color(color.opacity(0.4)))
            context.fill(box(16, 26, 68, 10, 5), with: .color(color.opacity(0.7)))
            context.fill(box(8, 42, 84, 46, 11), with: full)
        case .cycle:
            var arc = Path()
            arc.addArc(center: CGPoint(x: 50, y: 50), radius: 34,
                       startAngle: .degrees(-50), endAngle: .degrees(250), clockwise: false)
            stroke(arc, full, 11)
            context.fill(circle(50 + 34 * cos(.pi * -70 / 180), 50 + 34 * sin(.pi * -70 / 180), 9), with: full)
        case .forward:
            var near = Path()
            near.addLines([CGPoint(x: 22, y: 22), CGPoint(x: 48, y: 50), CGPoint(x: 22, y: 78)])
            stroke(near, soft, 12)
            var far = Path()
            far.addLines([CGPoint(x: 50, y: 22), CGPoint(x: 76, y: 50), CGPoint(x: 50, y: 78)])
            stroke(far, full, 12)
        case .modules:
            stroke(box(16, 16, 28, 28, 8), full, 7)
            stroke(box(56, 16, 28, 28, 8), full, 7)
            stroke(box(16, 56, 28, 28, 8), full, 7)
            context.fill(box(52.5, 52.5, 35, 35, 10), with: full)
        case .progress:
            stroke(circle(50, 50, 37), full, 9)
            var half = Path()
            half.addArc(center: CGPoint(x: 50, y: 50), radius: 23,
                        startAngle: .degrees(90), endAngle: .degrees(270), clockwise: false)
            half.closeSubpath()
            context.fill(half, with: full)
        case .checklist:
            for (index, y) in [CGFloat(20), 50, 80].enumerated() {
                let isDone = index < 2
                if isDone {
                    context.fill(circle(20, y, 9), with: full)
                } else {
                    stroke(circle(20, y, 7.5), full, 4.5)
                }
                context.fill(box(38, y - 6, index == 1 ? 40 : 52, 12, 6), with: isDone ? soft : full)
            }
        case .focus:
            stroke(circle(50, 50, 37), full, 9)
            stroke(circle(50, 50, 19), soft, 9)
            context.fill(circle(50, 50, 7), with: full)
        }
    }
}

/// The tile placed on macOS's icon grid: an 824-point tile with a soft shadow on a 1024-point canvas.
struct AppIconCanvas: View {
    let style: AppIconStyle
    let isDark: Bool
    var isPrototype = false

    var body: some View {
        GeometryReader { proxy in
            let side = min(proxy.size.width, proxy.size.height)
            AppIconTile(style: style, isDark: isDark, isPrototype: isPrototype)
                .frame(width: side * 824 / 1024, height: side * 824 / 1024)
                .shadow(color: .black.opacity(0.28), radius: side * 0.012, y: side * 0.01)
                .frame(width: side, height: side)
        }
        .aspectRatio(1, contentMode: .fit)
    }
}

/// The icon for the app bundle's .icns: the tile on Apple's 824-in-1024 grid, no shadow or outline. macOS 26
/// shows such an icon as it is; with a shadow outside the tile (as `AppIconCanvas` has, for the Dock icon
/// set at run time) it puts the icon in a gray box.
struct AppIconBundleArt: View {
    let style: AppIconStyle
    let isDark: Bool
    var isPrototype = false

    var body: some View {
        GeometryReader { proxy in
            let side = min(proxy.size.width, proxy.size.height)
            AppIconTile(style: style, isDark: isDark, hasEdge: false, isPrototype: isPrototype)
                .frame(width: side * 824 / 1024, height: side * 824 / 1024)
                .frame(width: side, height: side)
        }
        .aspectRatio(1, contentMode: .fit)
    }
}
