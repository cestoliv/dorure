import Foundation

/// The notices of the icons and the emoji. Their licences require that the app shows them.
public let thirdPartyLicences: String = {
  guard let url = Bundle.module.url(forResource: "licences", withExtension: "txt"),
    let text = try? String(contentsOf: url, encoding: .utf8)
  else { preconditionFailure("the bundle has no licences.txt") }
  return text
}()
