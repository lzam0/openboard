import AppKit
import SwiftUI

/// Draws the chosen icon, in the chosen look (Settings › Icon), in the Dock while the app runs. The
/// look is the user's choice, not the system's light or dark mode.
enum DockIcon {
    private static var shown: (style: AppIconStyle, look: AppIconLook)?
    private static var observers: [NSObjectProtocol] = []

    private static var defaults = UserDefaults.standard

    static func follow(_ defaults: UserDefaults) {
        Self.defaults = defaults
        refresh()
        observers = [
            NotificationCenter.default.addObserver(
                forName: UserDefaults.didChangeNotification, object: defaults, queue: .main
            ) { _ in MainActor.assumeIsolated { refresh() } },
        ]
    }

    private static func refresh() {
        apply(defaults.choice(SettingKey.appIcon, default: AppIconStyle.standard),
              look: defaults.choice(SettingKey.appIconLook, default: AppIconLook.light))
    }

    /// Always drawn by the app, even when it matches the bundle's icon, so the Dock shows it exactly as
    /// drawn and never in macOS 26's gray box.
    private static func apply(_ style: AppIconStyle, look: AppIconLook) {
        guard shown?.style != style || shown?.look != look else { return }
        shown = (style, look)
        NSApp.applicationIconImage = render(AppIconCanvas(style: style, isDark: look.isDark, isPrototype: Launch.isPrototype))
    }

    /// 128 points at 2x covers the largest Dock icon (magnified, the Dock tops out at 128 points) and
    /// the app switcher. SwiftUI renders in extended range (8 bytes a pixel); copying into an 8-bit
    /// context keeps the image at 256 KB.
    private static func render(_ icon: some View) -> NSImage? {
        let side = 128
        let pixels = side * 2
        return autoreleasepool {
            let renderer = ImageRenderer(content: icon.frame(width: CGFloat(side), height: CGFloat(side)))
            renderer.scale = 2
            guard let rendered = renderer.cgImage,
                  let space = CGColorSpace(name: CGColorSpace.sRGB),
                  let context = CGContext(
                      data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0, space: space,
                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
                  )
            else { return nil }
            context.draw(rendered, in: CGRect(x: 0, y: 0, width: pixels, height: pixels))
            return context.makeImage().map { NSImage(cgImage: $0, size: NSSize(width: side, height: side)) }
        }
    }
}
