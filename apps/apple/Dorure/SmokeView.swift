import DorureCore
import DorureDesign
import SwiftUI

/// Shows that the Rust core and the design system work. The app shell replaces it.
/// Android has the same texts and identifiers, because one flow tests both.
struct SmokeView: View {
  @State private var showsLicences = false
  private let line = Result {
    try parseQuickAdd(
      input: "Hello Dorure p1",
      context: QuickAddContext(
        now: "2026-01-01T09:00", projects: [], labels: [], people: [], plain: []))
  }
  private let emoji = Emoji.all.first { $0.id == "🚀" }

  var body: some View {
    VStack(spacing: Spacing.xxl) {
      switch line {
      case .success(let line): task(line)
      case .failure(let error): Text(error.localizedDescription).textStyle(.body)
      }
      HStack(spacing: Spacing.xl) {
        IconView(.deviceMobile, label: "Device", size: 32, relativeTo: .title3)
          .foregroundStyle(SwatchColor.green.color)
          .accessibilityIdentifier("smoke-icon")
        if let emoji {
          Text(emoji.id)
            .textStyle(.largeTitle)
            .accessibilityLabel(emoji.label)
            .accessibilityIdentifier("smoke-emoji")
        }
      }
      Button("Licences") { showsLicences = true }
        .accessibilityIdentifier("smoke-licences")
    }
    .foregroundStyle(Color.dorure.text)
    .padding(Spacing.screen)
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background(Color.dorure.background)
    .sheet(isPresented: $showsLicences) { LicencesView() }
  }

  private func task(_ line: QuickAdd) -> some View {
    HStack(spacing: Spacing.lg) {
      if line.priority == .p1 {
        Text("P1")
          .textStyle(.chip)
          .foregroundStyle(Color.dorure.p1)
          .padding(Spacing.sm)
          .overlay(Circle().stroke(Color.dorure.p1, lineWidth: 2))
          .accessibilityIdentifier("smoke-priority")
      }
      Text(line.title)
        .textStyle(.title)
        .accessibilityIdentifier("smoke-title")
    }
  }
}

#Preview {
  SmokeView()
}
