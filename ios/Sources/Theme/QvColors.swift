import SwiftUI

/// Apple 系统蓝（与桌面端主题一致：浅色 #007AFF / 深色 #0A84FE）。
enum QVColors {
    static let accent = Color(.systemBlue)
    static let pending = Color(.systemOrange)
    static let error = Color(.systemRed)
    static let synced = Color(.systemGreen)
}

extension Color {
    /// 章节计数徽标的灰底
    static let qvBadge = Color(.secondarySystemFill)
}
