import DorureDesign
import SwiftUI

struct LicencesView: View {
  @Environment(\.dismiss) private var dismiss

  var body: some View {
    NavigationStack {
      ScrollView {
        Text(thirdPartyLicences)
          .textStyle(.body)
          .foregroundStyle(Color.dorure.text)
          .textSelection(.enabled)
          .accessibilityIdentifier("licences-text")
          .frame(maxWidth: .infinity, alignment: .leading)
          .padding(Spacing.screen)
      }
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
