// Generated from design/ by `cargo run -p dorure-design`. Do not edit.

import SwiftUI

public struct DorureColors: Sendable {
  public let background = Color(light: 0xFFFFFFFF, dark: 0xFF151517)
  public let backgroundSecondary = Color(light: 0xFFF2F2F4, dark: 0xFF0D0D0F)
  public let text = Color(light: 0xFF17171A, dark: 0xFFEDEDF0)
  public let textSecondary = Color(light: 0xFF5A5A64, dark: 0xFFA6A6B0)
  public let textTertiary = Color(light: 0xFF8B8B95, dark: 0xFF72727C)
  public let line = Color(light: 0xFFE5E5E9, dark: 0xFF2A2A30)
  public let lineStrong = Color(light: 0xFFD3D3DA, dark: 0xFF393940)
  public let chip = Color(light: 0xFFEFEFF2, dark: 0xFF232327)
  public let accent = Color(light: 0xFF2F54D8, dark: 0xFF7D97FF)
  public let onAccent = Color(light: 0xFFFFFFFF, dark: 0xFF0D1330)
  public let accentSoft = Color(light: 0xFFE7ECFD, dark: 0xFF1D2547)
  public let ok = Color(light: 0xFF1D8048, dark: 0xFF4FC483)
  public let okSoft = Color(light: 0xFFE3F3EA, dark: 0xFF14301F)
  public let error = Color(light: 0xFFC9362B, dark: 0xFFFF6A5C)
  public let errorSoft = Color(light: 0xFFFDECEB, dark: 0xFF3A1A18)
  public let scrim = Color(light: 0x61141418, dark: 0x8C000000)
  public let surface = Color(light: 0xFFF2F2F4, dark: 0xFF1C1C1F)
  public let tile = Color(light: 0xFFE2E2E7, dark: 0xFF2D2D33)
  public let inverse = Color(light: 0xFF2B2B30, dark: 0xFFE6E6EA)
  public let onInverse = Color(light: 0xFFF0F0F3, dark: 0xFF18181B)
  public let inverseAccent = Color(light: 0xFFAEBDFF, dark: 0xFF2F54D8)
  public let p1 = Color(light: 0xFFD6392E, dark: 0xFFFF6A5C)
  public let p2 = Color(light: 0xFFD97100, dark: 0xFFFFA23A)
  public let p3 = Color(light: 0xFF2F54D8, dark: 0xFF7D97FF)
  public let p4 = Color(light: 0xFF8B8B95, dark: 0xFF72727C)
  public let statusDraft = Color(light: 0xFF5A5A64, dark: 0xFFA6A6B0)
  public let statusDraftBorder = Color(light: 0xFF8B8B95, dark: 0xFF72727C)
  public let statusTodo = Color(light: 0xFF5A5A64, dark: 0xFFA6A6B0)
  public let statusTodoBackground = Color(light: 0xFFEFEFF2, dark: 0xFF232327)
  public let statusInProgress = Color(light: 0xFF2F54D8, dark: 0xFF7D97FF)
  public let statusInProgressBackground = Color(light: 0xFFE7ECFD, dark: 0xFF1D2547)
  public let statusError = Color(light: 0xFFC9362B, dark: 0xFFFF6A5C)
  public let statusErrorBackground = Color(light: 0xFFFDECEB, dark: 0xFF3A1A18)
  public let statusCancelled = Color(light: 0xFF8B8B95, dark: 0xFF72727C)
  public let statusCancelledBackground = Color(light: 0xFFEFEFF2, dark: 0xFF232327)
  public let statusDone = Color(light: 0xFF1D8048, dark: 0xFF4FC483)
  public let statusDoneBackground = Color(light: 0xFFE3F3EA, dark: 0xFF14301F)
  public let statusWaiting = Color(light: 0xFFD97100, dark: 0xFFFFA23A)
  public let statusWaitingBackground = Color(light: 0x26D97100, dark: 0x26FFA23A)
}

extension Color {
  public static let dorure = DorureColors()
}

/// The colours that a project can have. The raw value is what a project stores.
public enum SwatchColor: String, CaseIterable, Sendable {
  case cobalt
  case teal
  case green
  case pine
  case brown
  case orange
  case rust
  case red
  case pink
  case purple
  case graphite
  case grey

  public var color: Color {
    switch self {
    case .cobalt: Color(light: 0xFF2F54D8, dark: 0xFF7D97FF)
    case .teal: Color(light: 0xFF1F6F8B, dark: 0xFF24A3D0)
    case .green: Color(light: 0xFF2F8F6F, dark: 0xFF3AD3A0)
    case .pine: Color(light: 0xFF3D7A68, dark: 0xFF52B396)
    case .brown: Color(light: 0xFF8A5A2B, dark: 0xFFCE8237)
    case .orange: Color(light: 0xFFD97100, dark: 0xFFFFA23A)
    case .rust: Color(light: 0xFFC2552D, dark: 0xFFFF7939)
    case .red: Color(light: 0xFFD6392E, dark: 0xFFFF6A5C)
    case .pink: Color(light: 0xFFA8467A, dark: 0xFFFE62B5)
    case .purple: Color(light: 0xFF6B4FB3, dark: 0xFF9D71FF)
    case .graphite: Color(light: 0xFF55555F, dark: 0xFF7B7B8B)
    case .grey: Color(light: 0xFF8A8A94, dark: 0xFFC8C8D8)
    }
  }
}

public enum Spacing {
  public static let xxs: CGFloat = 2
  public static let xs: CGFloat = 4
  public static let sm: CGFloat = 6
  public static let md: CGFloat = 8
  public static let lg: CGFloat = 12
  public static let xl: CGFloat = 16
  public static let screen: CGFloat = 18
  public static let xxl: CGFloat = 24
}

public enum Radius {
  public static let sm: CGFloat = 6
  public static let md: CGFloat = 10
  public static let lg: CGFloat = 12
  public static let sheet: CGFloat = 18
}

public struct DorureTextStyle: Sendable {
  public let size: CGFloat
  public let lineHeight: CGFloat
  public let weight: Font.Weight
  /// The system style whose Dynamic Type curve this style follows.
  public let relativeTo: Font.TextStyle

  public static let largeTitle = DorureTextStyle(
    size: 30, lineHeight: 36, weight: .bold, relativeTo: .largeTitle)
  public static let title = DorureTextStyle(
    size: 20, lineHeight: 25, weight: .semibold, relativeTo: .title3)
  public static let body = DorureTextStyle(
    size: 15, lineHeight: 20, weight: .regular, relativeTo: .body)
  public static let bodyStrong = DorureTextStyle(
    size: 15, lineHeight: 20, weight: .semibold, relativeTo: .body)
  public static let callout = DorureTextStyle(
    size: 14, lineHeight: 21, weight: .regular, relativeTo: .callout)
  public static let subhead = DorureTextStyle(
    size: 13, lineHeight: 18, weight: .semibold, relativeTo: .subheadline)
  public static let caption = DorureTextStyle(
    size: 12, lineHeight: 16, weight: .regular, relativeTo: .caption)
  public static let chip = DorureTextStyle(
    size: 11.5, lineHeight: 14, weight: .semibold, relativeTo: .caption2)
  public static let tab = DorureTextStyle(
    size: 10, lineHeight: 12, weight: .medium, relativeTo: .caption2)
}
