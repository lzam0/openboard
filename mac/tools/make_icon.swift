import AppKit
import SwiftUI

// Built by build.sh together with Sources/OpenBoard/AppIconArt.swift.
// Usage: make_icon <style> <output.iconset> [light|dark] [prototype]   the app icon set for one style and
//                                                     look (prototype adds the PROTOTYPE band)
//        make_icon --gallery <output.png>      every style, light and dark, side by side
//        make_icon --tiles <folder>            every style as <style>-light.png and <style>-dark.png tiles

@main
struct MakeIcon {
    static func main() throws {
        let arguments = CommandLine.arguments.dropFirst()
        guard (2...4).contains(arguments.count), let first = arguments.first else {
            fail("usage: make_icon <style> <output.iconset> [light|dark] [prototype] | --gallery <output.png>")
        }
        let last = Array(arguments)[1]
        let look = arguments.count >= 3 ? AppIconLook(rawValue: Array(arguments)[2]) ?? .light : .light
        let isPrototype = arguments.count == 4 && Array(arguments)[3] == "prototype"
        try MainActor.assumeIsolated {
            if first == "--gallery" {
                try writeGallery(to: URL(fileURLWithPath: last))
            } else if first == "--tiles" {
                try writeTiles(to: URL(fileURLWithPath: last, isDirectory: true))
            } else if let style = AppIconStyle(rawValue: first) {
                try writeIconSet(style, look: look, isPrototype: isPrototype, to: URL(fileURLWithPath: last, isDirectory: true))
            } else {
                fail("unknown style \(first); one of \(AppIconStyle.allCases.map(\.rawValue).joined(separator: ", "))")
            }
        }
    }

    @MainActor
    static func writeIconSet(_ style: AppIconStyle, look: AppIconLook, isPrototype: Bool, to folder: URL) throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for points in [16, 32, 128, 256, 512] {
            for factor in [1, 2] {
                let suffix = factor == 2 ? "@2x" : ""
                try write(AppIconBundleArt(style: style, isDark: look.isDark, isPrototype: isPrototype), side: CGFloat(points * factor),
                          to: folder.appending(path: "icon_\(points)x\(points)\(suffix).png"))
            }
        }
    }

    @MainActor
    static func writeTiles(to folder: URL) throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for style in AppIconStyle.allCases {
            for isDark in [false, true] {
                try write(AppIconTile(style: style, isDark: isDark), side: 256,
                          to: folder.appending(path: "\(style.rawValue)-\(isDark ? "dark" : "light").png"))
            }
        }
    }

    @MainActor
    static func writeGallery(to file: URL) throws {
        let gallery = VStack(spacing: 0) {
            ForEach([false, true], id: \.self) { isDark in
                HStack(spacing: 28) {
                    ForEach(Array(AppIconStyle.allCases.enumerated()), id: \.element) { index, style in
                        VStack(spacing: 10) {
                            AppIconTile(style: style, isDark: isDark)
                                .frame(width: 128, height: 128)
                                .shadow(color: .black.opacity(0.18), radius: 6, y: 3)
                            Text("\(index + 1). \(style.title)")
                                .font(.system(size: 15, weight: .medium))
                                .foregroundStyle(isDark ? .white : .black)
                        }
                    }
                }
                .padding(32)
                .background(isDark ? Color(white: 0.12) : Color(white: 0.97))
            }
        }
        try write(gallery, scale: 2, to: file)
    }

    @MainActor
    static func write(_ view: some View, side: CGFloat, to file: URL) throws {
        try write(view.frame(width: 1024, height: 1024), scale: side / 1024, to: file)
    }

    @MainActor
    static func write(_ view: some View, scale: CGFloat, to file: URL) throws {
        let renderer = ImageRenderer(content: view)
        renderer.scale = scale
        // Full color, though the icons are black and white: macOS 26 puts an icon stored as grayscale in a
        // gray box.
        guard let image = renderer.cgImage, let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
        else { fail("could not render \(file.lastPathComponent)") }
        try png.write(to: file)
    }

    static func fail(_ message: String) -> Never {
        FileHandle.standardError.write(Data((message + "\n").utf8))
        exit(1)
    }
}
