import SwiftUI

public struct MenuPopoverView: View {
    public let statusText: String
    public let proxyText: String
    public let directText: String
    public let systemSummary: String
    public let onOpenMain: () -> Void

    public init(
        statusText: String,
        proxyText: String,
        directText: String,
        systemSummary: String,
        onOpenMain: @escaping () -> Void
    ) {
        self.statusText = statusText
        self.proxyText = proxyText
        self.directText = directText
        self.systemSummary = systemSummary
        self.onOpenMain = onOpenMain
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(statusText)
                .font(.headline)
                .monospacedDigit()
            if !proxyText.isEmpty {
                Text(proxyText)
                    .font(.caption)
                    .monospacedDigit()
            }
            if !directText.isEmpty {
                Text(directText)
                    .font(.caption)
                    .monospacedDigit()
            }
            Divider()
            Text(systemSummary)
                .font(.caption2)
                .foregroundStyle(.secondary)
                .monospacedDigit()
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button("Pico") {
                    onOpenMain()
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
            }
        }
        .padding(14)
        .frame(width: 288)
    }
}
