import AppKit
import SwiftUI

// The main window's AppKit side: its traffic lights, and its frame saved without Resume.

/// Keeps the window out of macOS's Resume: AppKit would otherwise photograph the whole window after
/// every state change to save with it (a 19 MB image plus a 19 MB copy each time, which left the app
/// 40 to 80 MB heavier after a while). The window's frame is saved by name instead.
struct MainWindowSetup: NSViewRepresentable {
    /// Where the traffic lights' center line is in full screen while the menu bar shows them, from the
    /// window's top; `nil` while they're away (and outside full screen).
    let onFullScreenLights: (CGFloat?) -> Void

    final class Probe: NSView {
        private var lights: TrafficLights?
        var onFullScreenLights: ((CGFloat?) -> Void)?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            // Once per window. (SwiftUI may already have turned `isRestorable` off, so that can't tell.)
            guard let window, lights == nil else { return }
            window.isRestorable = false
            lights = TrafficLights(window: window) { [weak self] in self?.onFullScreenLights?($0) }
            if !Launch.isTest {
                window.setFrameUsingName("Main")
                window.setFrameAutosaveName("Main")
            }
        }
    }

    func makeNSView(context: Context) -> Probe {
        let view = Probe()
        view.onFullScreenLights = onFullScreenLights
        return view
    }

    func updateNSView(_ view: Probe, context: Context) { view.onFullScreenLights = onFullScreenLights }
}

/// Sets the close, minimize, and zoom buttons further in from the corner, where macOS's own apps with
/// a toolbar have them, instead of tight in a 28-point title bar. SwiftUI drops a real toolbar from a
/// window with a hidden title bar, so this moves the buttons itself, again whenever AppKit puts them
/// back (a resize, leaving full screen, a change of key window).
///
/// In full screen AppKit moves them to a bar of its own, which slides down with the menu bar and covers
/// the top of the window with a gray strip. The strip is hidden, so only the buttons show, in the
/// sidebar's corner, on a capsule that `ContentView` draws under them (`FullScreenLights`).
@MainActor
final class TrafficLights {
    /// The close button's center, from the window's top left. Its line is the page header's middle (the
    /// project's title and tab, with the default page frame), so the buttons read as part of that row.
    static let center = CGPoint(x: 22, y: 32)
    /// The buttons' center line in full screen, in AppKit's own bar that slides down with the menu bar.
    static let fullScreenY = 24.0
    /// From one button's center to the next.
    static let spacing = 22.0
    /// The close button's center in full screen: further in, for the capsule around the buttons.
    static let fullScreenX = 29.0

    private weak var window: NSWindow?
    // Read in deinit to remove them; only touched on the main thread.
    nonisolated(unsafe) private var observers: [NSObjectProtocol] = []
    private var isPlacing = false
    private var isPlacingAgain = false
    private var appearance: NSKeyValueObservation?
    private let onFullScreenLights: (CGFloat?) -> Void
    private var fullScreenY: CGFloat?
    /// The bar's background views, hidden while the window is in full screen.
    private var hiddenStrip: [NSView] = []

    init(window: NSWindow, onFullScreenLights: @escaping (CGFloat?) -> Void) {
        self.window = window
        self.onFullScreenLights = onFullScreenLights
        let center = NotificationCenter.default
        for name in [NSWindow.didResizeNotification, NSWindow.didEnterFullScreenNotification,
                     NSWindow.willExitFullScreenNotification, NSWindow.didExitFullScreenNotification,
                     NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification,
                     NSWindow.didBecomeMainNotification, NSWindow.didChangeScreenNotification] {
            observers.append(center.addObserver(forName: name, object: window, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.place() }
            })
        }
        // The buttons, and the title bar views around them: a change of light and dark mode (or an
        // inactive app) lays the title bar out again at its own 28-point height without moving the
        // buttons themselves, which left them pressed against the top edge.
        let close = window.standardWindowButton(.closeButton)
        let views = Self.kinds.compactMap { window.standardWindowButton($0) } + [close?.superview, close?.superview?.superview].compactMap { $0 }
        for view in views {
            view.postsFrameChangedNotifications = true
            observers.append(center.addObserver(forName: NSView.frameDidChangeNotification, object: view, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.place() }
            })
        }
        appearance = window.observe(\.effectiveAppearance) { [weak self] _, _ in
            DispatchQueue.main.async { MainActor.assumeIsolated { self?.place() } }
        }
        place()
    }

    deinit {
        for observer in observers { NotificationCenter.default.removeObserver(observer) }
    }

    private static let kinds: [NSWindow.ButtonType] = [.closeButton, .miniaturizeButton, .zoomButton]

    func place() {
        guard !isPlacing, let window,
              let close = window.standardWindowButton(.closeButton),
              let bar = close.superview, let container = bar.superview
        else { return }
        // AppKit's own bar, in a window of its own, holds the buttons in full screen. On the way in they are
        // still in this one, where AppKit undoes every change: leave them alone until they have moved.
        let isFullScreen = bar.window !== window
        guard isFullScreen || !window.styleMask.contains(.fullScreen) else { return }
        isPlacing = true
        defer { isPlacing = false }
        if isFullScreen {
            for view in container.subviews where view !== bar && !view.isHidden {
                view.isHidden = true
                hiddenStrip.append(view)
            }
        } else {
            for view in hiddenStrip { view.isHidden = false }
            hiddenStrip = []
            // The title bar grows to hold the buttons at their new height, so they stay clickable.
            let height = Self.center.y * 2
            var frame = container.frame
            if frame.height != height {
                frame.size.height = height
                frame.origin.y = window.frame.height - height
                container.frame = frame
            }
        }
        updateFullScreenLights(isFullScreen ? container : nil, in: window)
        let firstX = isFullScreen ? Self.fullScreenX : Self.center.x
        let centerY = isFullScreen ? Self.fullScreenY : Self.center.y
        var isRefused = false
        for (index, kind) in Self.kinds.enumerated() {
            guard let button = window.standardWindowButton(kind) else { continue }
            let size = button.frame.size
            let origin = CGPoint(
                x: firstX + Self.spacing * Double(index) - size.width / 2,
                y: bar.isFlipped ? centerY - size.height / 2 : bar.bounds.height - centerY - size.height / 2
            )
            if button.frame.origin != origin { button.setFrameOrigin(origin) }
            if button.frame.origin != origin { isRefused = true }
        }
        // AppKit ignores a move of the button it is moving itself. Laying out the title bar, it moves the
        // zoom button last, so no later move put that one back: place them again once AppKit is done.
        guard isRefused, !isPlacingAgain else { return }
        isPlacingAgain = true
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated {
                self?.place()
                self?.isPlacingAgain = false
            }
        }
    }

    /// Reports the buttons once the bar has slid more than halfway in, and again when it leaves. The bar
    /// sits under the menu bar, which covers the window's top on a screen without a notch.
    private func updateFullScreenLights(_ container: NSView?, in window: NSWindow) {
        var y: CGFloat?
        if let container, let barWindow = container.window, let content = container.superview {
            let frame = content.convert(container.frame, to: nil)
            if frame.minY < barWindow.frame.height / 2 {
                y = window.frame.maxY - barWindow.frame.maxY + Self.fullScreenY
            }
        }
        guard y != fullScreenY else { return }
        fullScreenY = y
        // Not while SwiftUI or AppKit is laying out.
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.onFullScreenLights(self.fullScreenY)
            }
        }
    }
}
