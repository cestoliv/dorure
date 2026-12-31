import SwiftUI

/// The side of the box that the path of an icon is drawn in.
private let box: CGFloat = 256

extension PhosphorIcon {
  /// The outline, in a box of 256 x 256.
  public var path: Path {
    // The generator writes only absolute M, L, Q, C and Z, as in "M8 8L24 8C1 2 3 4 5 6Z".
    var path = Path()
    var rest = Substring(pathData)
    while let command = rest.popFirst() {
      let end = rest.firstIndex(where: \.isLetter) ?? rest.endIndex
      let numbers = rest[..<end].split(separator: " ").compactMap { Double($0) }
      let points = stride(from: 0, to: numbers.count - 1, by: 2).map {
        CGPoint(x: numbers[$0], y: numbers[$0 + 1])
      }
      rest = rest[end...]
      switch (command, points.count) {
      case ("M", 1): path.move(to: points[0])
      case ("L", 1): path.addLine(to: points[0])
      case ("Q", 2): path.addQuadCurve(to: points[1], control: points[0])
      case ("C", 3): path.addCurve(to: points[2], control1: points[0], control2: points[1])
      case ("Z", 0): path.closeSubpath()
      default: assertionFailure("\(rawValue) has a wrong command: \(command)")
      }
    }
    return path
  }

  /// A template of 24 points for the places that take only an `Image`, such as a tab item or a menu.
  /// Its size is fixed. Elsewhere, use `IconView`, which grows with the text.
  public var image: Image {
    let side: CGFloat = 24
    let size = CGSize(width: side, height: side)
    let outline = path.applying(CGAffineTransform(scaleX: side / box, y: side / box)).cgPath
    #if os(macOS)
      let image = NSImage(size: size, flipped: true) { _ in
        NSGraphicsContext.current?.cgContext.addPath(outline)
        NSGraphicsContext.current?.cgContext.fillPath()
        return true
      }
      image.isTemplate = true
      return Image(nsImage: image).renderingMode(.template)
    #else
      let image = UIGraphicsImageRenderer(size: size).image { context in
        context.cgContext.addPath(outline)
        context.cgContext.fillPath()
      }
      return Image(uiImage: image).renderingMode(.template)
    #endif
  }
}

/// An icon in the foreground style, which grows with Dynamic Type. VoiceOver skips it without a
/// `label`.
public struct IconView: View {
  private let icon: PhosphorIcon
  private let label: LocalizedStringKey?
  @ScaledMetric private var size: CGFloat

  /// `relativeTo` is the style of the text next to it.
  public init(
    _ icon: PhosphorIcon, label: LocalizedStringKey? = nil, size: CGFloat = 20,
    relativeTo style: Font.TextStyle = .body
  ) {
    self.icon = icon
    self.label = label
    _size = ScaledMetric(wrappedValue: size, relativeTo: style)
  }

  public var body: some View {
    let shape = IconShape(icon: icon).frame(width: size, height: size)
    if let label {
      shape.accessibilityLabel(label).accessibilityAddTraits(.isImage)
    } else {
      shape.accessibilityHidden(true)
    }
  }
}

private struct IconShape: Shape {
  let icon: PhosphorIcon

  func path(in rect: CGRect) -> Path {
    icon.path.applying(
      CGAffineTransform(translationX: rect.minX, y: rect.minY)
        .scaledBy(x: rect.width / box, y: rect.height / box))
  }
}
