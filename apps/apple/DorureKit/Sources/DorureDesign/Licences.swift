import Foundation

/// The notices of all that the apps contain. A blank line separates two paragraphs.
public let thirdPartyLicences: String = {
  guard let url = Bundle.module.url(forResource: "licences", withExtension: "txt"),
    let text = try? String(contentsOf: url, encoding: .utf8)
  else { preconditionFailure("the bundle has no licences.txt") }
  return text
}()
