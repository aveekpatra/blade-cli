import SwiftUI

/// Marker cards and the comment composer. Open markers are the agent's to-do list.
struct MarkersPane: View {
    @State private var store = ProjectStore.shared
    @State private var draft = ""
    @FocusState private var composing: Bool

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Markers").font(.system(size: 15, weight: .semibold))
                Spacer()
                Picker("", selection: $store.showDoneMarkers) {
                    Text("Open").tag(false)
                    Text("All").tag(true)
                }
                .pickerStyle(.segmented).labelsHidden().frame(width: 110)
            }
            .padding(.horizontal, 14).padding(.top, 14).padding(.bottom, 10)

            ScrollView {
                LazyVStack(spacing: 6) {
                    ForEach(store.visibleMarkers) { marker in
                        MarkerCard(marker: marker, selected: store.selectedMarker == marker.id)
                            .onTapGesture { store.select(marker) }
                    }
                }
                .padding(.horizontal, 10)
            }

            composer
        }
        .onChange(of: store.composerRequests) { composing = true }
    }

    private var composer: some View {
        HStack(spacing: 8) {
            TextField("Comment at \(store.fps.clock(store.playhead))", text: $draft, axis: .vertical)
                .textFieldStyle(.plain)
                .font(.system(size: 12.5))
                .lineLimit(1...4)
                .focused($composing)
                .onSubmit(submit)
            Button(action: submit) {
                Image(systemName: "arrow.up").font(.system(size: 11, weight: .bold))
                    .frame(width: 22, height: 22)
                    .background(draft.isEmpty ? Color.white.opacity(0.08) : Color.accentColor, in: Circle())
            }
            .buttonStyle(PressableStyle())
            .disabled(draft.isEmpty)
            .help("Add comment (Return)")
        }
        .padding(10)
        .background(Shell.cardFill, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(Shell.cardStroke))
        .padding(10)
    }

    private func submit() {
        store.addComment(draft)
        draft = ""
        composing = false
    }
}

private struct MarkerCard: View {
    let marker: Marker
    let selected: Bool
    @State private var store = ProjectStore.shared
    @State private var hovered = false

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack(spacing: 7) {
                Button { store.toggleDone(marker) } label: {
                    Image(systemName: marker.isOpen ? "circle" : "checkmark.circle.fill")
                        .font(.system(size: 14))
                        .foregroundStyle(marker.isOpen ? color : Ink.doneMarker)
                }
                .buttonStyle(.plain)
                .help(marker.isOpen ? "Mark done" : "Reopen")
                Text(marker.id).font(.mono(11, weight: .semibold)).foregroundStyle(Shell.muted)
                Chip(text: place, mono: true)
                Spacer(minLength: 0)
                Chip(text: marker.byAgent ? "Agent" : "You", dot: color)
            }
            Text(marker.text)
                .font(.system(size: 13))
                .foregroundStyle(marker.isOpen ? .white : .white.opacity(0.55))
                .fixedSize(horizontal: false, vertical: true)
            ForEach(Array(marker.replies.enumerated()), id: \.offset) { _, reply in
                HStack(alignment: .top, spacing: 6) {
                    Rectangle().fill(Shell.hairline).frame(width: 2)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(reply.by == "agent" ? "Agent" : "You").font(.system(size: 10.5, weight: .semibold)).foregroundStyle(Shell.muted)
                        Text(reply.text).font(.system(size: 12)).foregroundStyle(.white.opacity(0.8))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
        .padding(10)
        .background(selected ? Shell.cardHover : hovered ? Shell.cardHover : Shell.cardFill, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(selected ? Color.white.opacity(0.25) : Shell.cardStroke))
        .onHover { hovered = $0 }
        .contentShape(Rectangle())
    }

    private var color: Color {
        !marker.isOpen ? Ink.doneMarker : marker.byAgent ? Ink.agentMarker : Ink.personMarker
    }

    /// `1:02.563`, a range, or where it was last seen if its footage was cut.
    private var place: String {
        let fps = store.fps
        guard let span = store.project.span(of: marker) else {
            return "cut, was \(fps.clock(marker.seen ?? 0))"
        }
        if span.count > 1 { return "\(fps.clock(span.lowerBound))..\(fps.clock(span.upperBound))" }
        return fps.clock(span.lowerBound)
    }
}
