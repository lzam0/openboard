import OpenBoardCore
import SwiftUI

/// The sidebar works like Arc's: Home stays pinned on top, the middle shows one project at a time
/// (its sections, pins, modules, and labels), and the project icons along the bottom switch between them.
/// A two-finger swipe in the sidebar (or the mouse's back and forward buttons) slides to the next or
/// previous project, and the theme color blends from one project to the other under the fingers.
struct SidebarView: View {
    @Bindable var model: AppModel
    @AppStorage(SettingKey.themeTint) private var tint: ThemeTint = .window
    @Environment(\.colorScheme) private var systemScheme

    /// A project's light or dark mode, once its page leads.
    private var forcedScheme: ColorScheme? {
        model.spaceScheme(tint: tint)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header
            PagerPages(model: model)
            SpaceBar(model: model)
        }
        .environment(\.colorScheme, forcedScheme ?? systemScheme)
        .background(SwipeCatcher { event, inside in
            model.pager.handle(event, inside: inside, model: model)
        })
        .background(SidebarMenuFallback { model.sidebarFallbackMenu() })
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 12) {
            // The title bar row: room for the traffic lights and the sidebar button, which the window
            // keeps in its corner (`CornerSidebarToggle`), so they stay put while the sidebar hides,
            // peeks, or slides. Drags the window.
            HStack(spacing: Sidebar.headerSpacing) {
                Color.clear.frame(width: Sidebar.toggleLeading(isFullScreen: model.isFullScreen) - Sidebar.headerInset + SidebarToggle.size)
                Spacer()
                // Across from the sidebar button and away from the project's own pages: Home is for all projects.
                HomeButton(model: model)
                    // On the search field's right edge.
                    .padding(.trailing, -6)
            }
            .frame(height: Sidebar.titleBarRowHeight)
            .contentShape(Rectangle())
            .gesture(WindowDragGesture())
            .allowsWindowActivationEvents(true)
            // Down onto the traffic lights' line, with the search field where it was.
            .padding(.top, -4 + Sidebar.titleBarRowDrop)
            .padding(.bottom, 2 - Sidebar.titleBarRowDrop)
            SearchButton { model.isSearching = true }
                .focusEffectDisabled()
                // The header is inset 16 points, the rows 10: reach out to the rows' edges.
                .padding(.horizontal, -6)
        }
        .padding(.horizontal, Sidebar.headerInset)
        .padding(.top, 4)
        .padding(.bottom, 10)
    }
}

extension AppModel {
    /// The light or dark mode of the project whose page leads the sidebar; `nil` follows the system.
    func spaceScheme(tint: ThemeTint) -> ColorScheme? {
        guard tint != .off else { return nil }
        let id = pager.leadingID ?? pager.currentID(model: self)
        return SpaceTheme(id.flatMap(project(withID:))).colorScheme
    }

    /// The page frame setting, for the menu (views read it with `@AppStorage`).
    var showsPageFrame: Bool {
        get { defaults.bool(forKey: SettingKey.pageFrame) }
        set { defaults.set(newValue, forKey: SettingKey.pageFrame) }
    }

    /// Instant, with no slide: showing and hiding the sidebar is something you do all the time.
    func toggleSidebar() {
        var instant = Transaction()
        instant.disablesAnimations = true
        withTransaction(instant) { isSidebarVisible.toggle() }
    }
}

/// The theme of the current project blended toward the neighbor. Its own view, so a scroll event
/// redraws only this and the pages.
struct PagerBackground: View {
    let model: AppModel
    let isWash: Bool

    var body: some View {
        let pager = model.pager
        ThemeBackground(
            theme: SpaceTheme(pager.currentID(model: model).flatMap(model.project(withID:))),
            other: pager.neighborID.flatMap(model.project(withID:)).map(SpaceTheme.init),
            progress: pager.progress,
            isWash: isWash
        )
    }
}

/// The current project's page, and its neighbor while one slides in.
private struct PagerPages: View {
    let model: AppModel

    var body: some View {
        let pager = model.pager
        GeometryReader { geometry in
            ZStack(alignment: .top) {
                // Both pages move as one strip, so they can never drift apart mid-animation.
                ZStack(alignment: .top) {
                    ForEach(visiblePages, id: \.id) { page in
                        Group {
                            if page.id == SpacePager.draftID {
                                if model.projectDraft != nil {
                                    NewProjectPage(model: model)
                                } else {
                                    PlusPage(model: model)
                                }
                            } else if let project = model.project(withID: page.id) {
                                SpacePage(model: model, project: project, isCurrent: page.isCurrent)
                            }
                        }
                        .frame(width: geometry.size.width, height: geometry.size.height, alignment: .top)
                        .offset(x: page.isCurrent ? 0 : pager.neighborSide * geometry.size.width)
                    }
                }
                .offset(x: pager.offset)
                if model.projects.isEmpty && model.projectDraft == nil && pager.neighborID == nil {
                    ContentUnavailableView {
                        Label("No Projects", systemImage: "folder")
                    } description: {
                        Text("Projects show here one at a time.")
                    } actions: {
                        Button("New Project") { model.beginNewProject() }
                            .glassButton(prominent: true)
                    }
                }
            }
            .frame(width: geometry.size.width, height: geometry.size.height, alignment: .top)
            .onChange(of: geometry.size.width, initial: true) { pager.width = max(1, geometry.size.width) }
        }
        .clipped()
    }

    private var visiblePages: [(id: String, isCurrent: Bool)] {
        var pages: [(id: String, isCurrent: Bool)] = []
        let currentID = model.pager.currentID(model: model)
        if let currentID, currentID == SpacePager.draftID || model.project(withID: currentID) != nil {
            pages.append((currentID, true))
        }
        if let id = model.pager.neighborID, id != currentID {
            pages.append((id, false))
        }
        return pages
    }
}

/// One project's sidebar page: its tabs, pins, modules, and labels.
private struct SpacePage: View {
    let model: AppModel
    let project: Project
    let isCurrent: Bool
    @AppStorage(SettingKey.sidebarShowsPlanning) private var showsPlanning = true

    private var isOpen: Bool {
        model.destination == .project(project.id)
    }


    private var modules: [Module] {
        model.modules(forProject: project.id).filter { !$0.archived }
    }

    private var labels: [TaskLabel] {
        model.labels(forProject: project.id)
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 1) {
                // The project's name lives in the page breadcrumb; this anchors the theme editor beside the sidebar.
                Color.clear
                    .frame(height: 1)
                    .appKitPopover(isPresented: isEditingTheme, arrowEdge: .trailing) {
                        ThemeEditor(model: model, project: project)
                    }

                ForEach(ProjectTab.allCases) { tab in
                    SidebarRow(title: tab.title, symbol: tab.symbol, isSelected: isSelected(tab)) { open(tab) }
                }

                PinnedSection(model: model, project: project)

                if showsPlanning && !modules.isEmpty {
                    SidebarSection(model: model, id: "modules", title: "Modules") {
                        ForEach(modules, id: \.id) { module in
                            SidebarRow(
                                title: module.name,
                                symbol: "shippingbox",
                                isSelected: isOpen && model.projectTab == .workItems && model.moduleFilter == module.id
                            ) {
                                openFiltered { model.showWorkItems(module: module) }
                            }
                            .contextMenu {
                                PinMenuItem(model: model, kind: .module, itemID: module.id, projectID: project.id)
                            }
                        }
                    }
                }
                if !labels.isEmpty {
                    SidebarSection(model: model, id: "labels", title: "Labels") {
                        ForEach(labels, id: \.id) { label in
                            SidebarRow(
                                title: label.name,
                                symbol: "circle.fill",
                                tint: Palette.color(label.color),
                                isSelected: isOpen && model.projectTab == .workItems && model.labelFilter == [label.id]
                            ) {
                                openFiltered { model.showWorkItems(label: label) }
                            }
                        }
                    }
                }
            }
            .padding(.horizontal, 10)
            .padding(.bottom, 12)
        }
        .scrollIndicators(.never)
        .contextMenu {
            ProjectMenu(model: model, project: project)
            Divider()
            Button("New Project…") { model.beginNewProject() }
        }
    }

    private var isEditingTheme: Binding<Bool> {
        Binding(
            get: { isCurrent && model.themeEditorProjectID == project.id },
            set: { if !$0 && model.themeEditorProjectID == project.id { model.themeEditorProjectID = nil } }
        )
    }

    private func isSelected(_ tab: ProjectTab) -> Bool {
        guard isOpen, model.projectTab == tab else { return false }
        return tab != .workItems || (model.moduleFilter == nil && model.labelFilter.isEmpty)
    }

    private func open(_ tab: ProjectTab) {
        model.destination = .project(project.id)
        if tab == .workItems {
            model.labelFilter = []
            model.moduleFilter = nil
        }
        model.projectTab = tab
    }

    private func openFiltered(_ apply: () -> Void) {
        model.destination = .project(project.id)
        apply()
    }
}

/// A sidebar line with an icon, a title, and an optional trailing detail. The open one sits on a pill.
struct SidebarRow: View {
    let title: String
    let symbol: String
    var detail: String?
    /// Colors the icon, for labels.
    var tint: Color?
    let isSelected: Bool
    let action: () -> Void
    @ViewState private var isHovered = false

    /// A tap target with a button's accessibility, not a `Button`: a button brings its own keyboard
    /// focus view and focus ring, about 80 KB a row, and the sidebar rebuilds its rows on every
    /// project switch. (⌘1 to ⌘4 and the Go menu reach the same places from the keyboard.)
    var body: some View {
        label
            .onTapGesture(perform: action)
            .onHover { isHovered = $0 }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
            .accessibilityAction(.default, action)
    }

    private var label: some View {
        HStack(spacing: 8) {
            Image(systemName: symbol)
                .font(.system(size: tint == nil ? 13 : 8))
                .frame(width: 18)
                .foregroundStyle(tint.map { AnyShapeStyle($0) } ?? (isSelected ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary)))
            Text(title)
                .lineLimit(1)
            Spacer(minLength: 4)
            if let detail {
                Text(detail)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 8)
        .frame(height: 28)
        .background {
            // The selected row sits on glass, like the sidebar's other controls.
            if isSelected {
                Color.clear.liquidGlass(in: RoundedRectangle(cornerRadius: 9, style: .continuous))
            } else {
                RoundedRectangle(cornerRadius: 9, style: .continuous).fill(isHovered ? Color.primary.opacity(0.07) : .clear)
            }
        }
        .contentShape(Rectangle())
    }
}

struct SearchButton: View {
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            // The same shape as the selected sidebar row, so the two line up.
            let shape = RoundedRectangle(cornerRadius: 9, style: .continuous)
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 13))
                    .frame(width: 18)
                Text("Search")
                Spacer(minLength: 8)
                Text("⌘K")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.tertiary)
            }
            .foregroundStyle(.secondary)
            .padding(.horizontal, 8)
            .frame(maxWidth: .infinity, minHeight: 30)
            .contentShape(shape)
            .liquidGlass(in: shape, interactive: true)
        }
        .buttonStyle(.plain)
        .help("Search work items and projects (⌘K)")
    }
}

extension ProjectTab {
    var symbol: String {
        switch self {
        case .overview: "square.grid.2x2"
        case .workItems: "square.stack.3d.up"
        case .sprint: "flag.checkered"
        case .labels: "tag"
        case .modules: "shippingbox"
        }
    }
}
