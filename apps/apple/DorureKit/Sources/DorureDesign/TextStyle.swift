import SwiftUI

extension View {
  /// The font and the line height of a design token. Both grow with Dynamic Type.
  public func textStyle(_ style: DorureTextStyle) -> some View {
    modifier(TextStyleModifier(style: style))
  }
}

private struct TextStyleModifier: ViewModifier {
  private let weight: Font.Weight
  @ScaledMetric private var size: CGFloat
  @ScaledMetric private var leading: CGFloat

  init(style: DorureTextStyle) {
    /// The height of a line of San Francisco, for a font size of 1.
    let natural = 1.193
    weight = style.weight
    _size = ScaledMetric(wrappedValue: style.size, relativeTo: style.relativeTo)
    _leading = ScaledMetric(
      wrappedValue: max(0, style.lineHeight - style.size * natural), relativeTo: style.relativeTo)
  }

  func body(content: Content) -> some View {
    content
      .font(.system(size: size, weight: weight))
      .lineSpacing(leading)
      // SwiftUI adds the spacing between lines only. With this, one line has the full height too.
      .padding(.vertical, leading / 2)
  }
}
