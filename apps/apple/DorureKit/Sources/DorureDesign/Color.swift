import SwiftUI

extension Color {
  /// Both are 0xAARRGGBB.
  init(light: UInt32, dark: UInt32) {
    #if os(macOS)
      self.init(
        nsColor: NSColor(name: nil) { appearance in
          let isDark = appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
          return NSColor(Color(argb: isDark ? dark : light))
        })
    #else
      self.init(
        uiColor: UIColor { traits in
          UIColor(Color(argb: traits.userInterfaceStyle == .dark ? dark : light))
        })
    #endif
  }

  private init(argb: UInt32) {
    func channel(_ shift: UInt32) -> Double { Double((argb >> shift) & 0xFF) / 255 }
    self.init(
      .sRGB, red: channel(16), green: channel(8), blue: channel(0), opacity: channel(24))
  }
}
