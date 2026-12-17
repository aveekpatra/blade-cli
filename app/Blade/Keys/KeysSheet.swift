import SwiftUI

/// Every key, on `?`. Opens and closes instantly: it is a keyboard action.
struct KeysSheet: View {
    @Environment(ProjectStore.self) private var store

    private typealias Row = (keys: [Key], action: String)

    private let watch: [Row] = [
        ([.text("Space")], "Play or pause"),
        ([.text("J"), .text("K"), .text("L")], "Back, pause, forward"),
        ([.symbol("arrow.left"), .symbol("arrow.right")], "One frame"),
        ([.symbol("shift"), .symbol("arrow.left"), .symbol("arrow.right")], "One second"),
        ([.symbol("arrow.up"), .symbol("arrow.down")], "Previous or next cut"),
    ]
    private let notes: [Row] = [
        ([.text("M")], "Note here"),
        ([.text("["), .text("]")], "Previous or next note"),
        ([.symbol("return")], "Reply"),
        ([.text("D")], "Done"),
        ([.symbol("shift"), .symbol("delete.left")], "Delete note"),
    ]
    private let cut: [Row] = [
        ([.text("I"), .text("O")], "Select from, to"),
        ([.text("X")], "Select clip"),
        ([.text("B")], "Cut here"),
        ([.symbol("delete.left")], "Remove and close the gap"),
        ([.symbol("command"), .text("Z")], "Undo"),
    ]
    private let polish: [Row] = [
        ([.text("Z")], "Zoom the picture here"),
        ([.symbol("option"), .text("click")], "Aim the zoom"),
        ([.text("T")], "Dissolve at the cut"),
        ([.symbol("shift"), .text("T")], "Dip to black at the cut"),
    ]
    private let other: [Row] = [
        ([.symbol("command"), .text(".")], "Take over from the agent"),
        ([.symbol("command"), .symbol("return")], "Hand back to the agent"),
        ([.symbol("command"), .text("E")], "Export"),
        ([.symbol("command"), .text("+"), .text("-")], "Zoom"),
        ([.text("?")], "These keys"),
    ]

    var body: some View {
        ZStack {
            Color.black.opacity(0.45)
                .contentShape(Rectangle())
                .onTapGesture { store.showKeys = false }
            HStack(alignment: .top, spacing: 40) {
                VStack(alignment: .leading, spacing: 22) {
                    section("Watch", watch)
                    section("Notes", notes)
                    section("Polish", polish)
                }
                VStack(alignment: .leading, spacing: 22) {
                    section("Cut", cut)
                    section("Other", other)
                }
            }
            .padding(28)
            .background(Theme.card, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
            .shadow(color: .black.opacity(0.4), radius: 30, y: 10)
        }
    }

    private func section(_ title: String, _ rows: [Row]) -> some View {
        VStack(alignment: .leading, spacing: 9) {
            Text(title).font(.system(size: 11, weight: .medium)).foregroundStyle(Theme.tertiary)
            ForEach(rows.indices, id: \.self) { i in
                HStack(spacing: 14) {
                    Keycap(rows[i].keys).frame(width: 78, alignment: .leading)
                    Text(rows[i].action).font(.system(size: 13)).foregroundStyle(Theme.primary)
                }
            }
        }
    }
}

enum Key: Hashable {
    case text(String)
    case symbol(String)
}

/// Small key shapes. Symbols come from SF Symbols, so key glyphs need no special characters.
struct Keycap: View {
    let keys: [Key]

    init(_ keys: [Key]) { self.keys = keys }
    init(symbols: [String]) { self.keys = symbols.map(Key.symbol) }

    var body: some View {
        HStack(spacing: 3) {
            ForEach(keys, id: \.self) { key in
                Group {
                    switch key {
                    case .text(let text): Text(text).font(.system(size: 11, weight: .medium))
                    case .symbol(let name): Image(systemName: name).font(.system(size: 9.5, weight: .semibold))
                    }
                }
                .foregroundStyle(Theme.secondary)
                .frame(minWidth: 20, minHeight: 20)
                .padding(.horizontal, 3)
                .background(.white.opacity(0.07), in: RoundedRectangle(cornerRadius: 5, style: .continuous))
            }
        }
    }
}
