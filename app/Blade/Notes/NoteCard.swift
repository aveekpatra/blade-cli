import SwiftUI

/// A note above the strip: who, where, what, and replies. The same card, with
/// a field, writes a new note, a reply, or a message for a waiting agent.
/// Return saves, Escape cancels. No buttons.
struct NoteCard: View {
    static let width: CGFloat = 300

    let note: Marker?
    let composer: ProjectStore.Composer?
    let place: String

    @Environment(ProjectStore.self) private var store
    @State private var draft = ""
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            header
            if let note {
                Text(note.text)
                    .font(.system(size: 13))
                    .foregroundStyle(note.isOpen ? Theme.primary : Theme.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                ForEach(Array(note.replies.enumerated()), id: \.offset) { _, reply in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(reply.who).font(.system(size: 11, weight: .medium))
                            .foregroundStyle(reply.by == "agent" ? Ink.agent : Ink.you)
                        Text(reply.text).font(.system(size: 12.5)).foregroundStyle(Theme.primary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(.leading, 9)
                    .overlay(alignment: .leading) { Capsule().fill(Theme.tertiary).frame(width: 1.5) }
                }
            }
            if composer != nil {
                TextField(placeholder, text: $draft)
                    .textFieldStyle(.plain)
                    .font(.system(size: 13))
                    .focused($focused)
                    .onSubmit { store.commit(draft) }
                    .onExitCommand { store.composer = nil }
                    .onAppear { focused = true }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .frame(width: Self.width, alignment: .leading)
        .background(Theme.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .shadow(color: .black.opacity(0.35), radius: 16, y: 6)
    }

    private var header: some View {
        HStack(spacing: 6) {
            Circle().fill(color).frame(width: 6, height: 6)
            Text(who).font(.system(size: 11, weight: .medium)).foregroundStyle(Theme.secondary)
            if !place.isEmpty {
                Text(place).font(.mono(11)).foregroundStyle(Theme.tertiary)
            }
            Spacer(minLength: 0)
            if let note, !note.isOpen {
                Text("done").font(.system(size: 11)).foregroundStyle(Theme.tertiary)
            }
        }
    }

    private var color: Color {
        if let note { return Ink.of(note) }
        return composer == .handoff ? Ink.agent : Ink.you
    }

    private var who: String {
        if let note { return note.who }
        if composer == .handoff { return store.activity?.who ?? "agent" }
        return "You"
    }

    private var placeholder: String {
        switch composer {
        case .reply: "Reply"
        case .handoff: "Message, or just Return"
        default: "Note"
        }
    }
}
