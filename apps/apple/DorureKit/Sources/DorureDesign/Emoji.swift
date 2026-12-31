import Foundation

public struct Emoji: Identifiable, Hashable, Sendable {
  /// The group of Unicode, such as `food-drink`.
  public let group: String
  /// The emoji itself, which is what a project stores.
  public let id: String
  /// The English name.
  public let label: String

  /// Every emoji that a project can have, in the order of the picker.
  public static let all: [Emoji] = {
    guard let url = Bundle.module.url(forResource: "emoji", withExtension: "tsv"),
      let text = try? String(contentsOf: url, encoding: .utf8)
    else { preconditionFailure("the bundle has no emoji.tsv") }
    return text.split(separator: "\n").map { line in
      let fields = line.split(separator: "\t").map(String.init)
      precondition(fields.count == 3, "a wrong line in emoji.tsv: \(line)")
      return Emoji(group: fields[0], id: fields[1], label: fields[2])
    }
  }()
}
