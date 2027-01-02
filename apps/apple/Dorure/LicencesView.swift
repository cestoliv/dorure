import DorureDesign
import SwiftUI

struct LicencesView: View {
  /// Lazy, because the text is long and a single view of it takes seconds.
  private static let paragraphs = thirdPartyLicences.components(separatedBy: "\n\n")

  @Environment(\.dismiss) private var dismiss

  var body: some View {
    NavigationStack {
      ScrollView {
        LazyVStack(alignment: .leading, spacing: Spacing.lg) {
          ForEach(Self.paragraphs.indices, id: \.self) { Text(Self.paragraphs[$0]) }
        }
        .textStyle(.body)
        .foregroundStyle(Color.dorure.text)
        .textSelection(.enabled)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(Spacing.screen)
      }
      .accessibilityIdentifier("licences-text")
      .background(Color.dorure.background)
      .navigationTitle("Licences")
      .toolbar {
        ToolbarItem(placement: .confirmationAction) {
          Button("Done") { dismiss() }
        }
      }
    }
    #if os(macOS)
      .frame(width: 480, height: 480)
    #endif
  }
}

#Preview {
  LicencesView()
}
