import DorureDesign
import SwiftUI
import Testing

struct DesignTests {
  @Test(arguments: PhosphorIcon.allCases)
  func drawsEveryIcon(icon: PhosphorIcon) {
    let bounds = icon.path.boundingRect
    #expect(bounds.width > 0 && bounds.height > 0)
    // A few icons of Phosphor pass their own box, by 0.26 at most.
    let box = CGRect(x: 0, y: 0, width: 256, height: 256).insetBy(dx: -0.3, dy: -0.3)
    #expect(box.contains(bounds))
  }

  @Test func anUnknownIconOrColourIsNil() {
    #expect(PhosphorIcon(rawValue: "nope") == nil)
    #expect(SwatchColor(rawValue: "nope") == nil)
  }

  @Test func loadsEveryEmoji() throws {
    #expect(Emoji.all.count > 1800)
    #expect(Set(Emoji.all.map(\.id)).count == Emoji.all.count)
    let first = try #require(Emoji.all.first)
    #expect(first == Emoji.all.first { $0.group == "smileys-emotion" })
    #expect(!first.id.isEmpty && !first.label.isEmpty)
  }

  @Test func hasTheLicences() {
    #expect(thirdPartyLicences.contains("Copyright (c) 2023 Phosphor Icons"))
    #expect(thirdPartyLicences.contains("Copyright (c) 2017-2019 Miles Johnson"))
    #expect(thirdPartyLicences.contains("Sparkle"))
    #expect(thirdPartyLicences.contains("Used by reqwest"))
  }

  // SwiftUI waits for the main thread to resolve a colour of the platform.
  @MainActor @Test func aColourFollowsTheAppearance() {
    func red(_ scheme: ColorScheme) -> Float {
      var environment = EnvironmentValues()
      environment.colorScheme = scheme
      return (Color.dorure.background.resolve(in: environment).red * 255).rounded()
    }
    #expect(red(.light) == 0xFF)
    #expect(red(.dark) == 0x15)
  }

  /// The image has a fixed size, so a tab bar or a menu gets a template that is not empty.
  @MainActor @Test func drawsTheImageOfAnIcon() throws {
    let renderer = ImageRenderer(content: PhosphorIcon.checkBold.image.foregroundStyle(.red))
    let image = try #require(renderer.cgImage)
    #expect(image.width == 24 && image.height == 24)
    let data = try #require(image.dataProvider?.data) as Data
    #expect(data.contains { $0 != 0 })
  }
}
