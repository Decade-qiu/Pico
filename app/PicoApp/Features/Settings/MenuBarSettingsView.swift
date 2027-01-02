import SwiftUI

struct MenuBarSettingsView: View {
    @ObservedObject var model: PicoAppModel
    let settings: MonitorSettings
    @Environment(\.picoTheme) private var theme
    @State private var interfaces: [String] = []
    @State private var sensors: [String] = []
    @State private var saving = false
    @State private var detecting = false
    @State private var dragged: String?
    private var s: PicoStrings { model.strings }

    var body: some View {
        SettingsGroup(s.t("monitor.settings"), actions: AnyView(actions)) {
            if settings.rawFuture != nil {
                Text(s.t("monitor.future")).padding(16)
            } else {
                SettingsRow(s.t("monitor.preview")) { preview }
                SettingsRow(s.t("monitor.showIcon")) {
                    PicoSwitch(isOn: Binding(get: { settings.showIcon || settings.enabled.isEmpty },
                                             set: { value in change { $0.showIcon = value } }),
                               disabled: settings.enabled.isEmpty)
                }
                ForEach(Array(settings.order.enumerated()), id: \.element) { index, key in
                    metricRow(key, index: index)
                }
                HStack {
                    Text(s.t("monitor.interval"))
                    Picker("", selection: Binding(get: { settings.intervalSec }, set: { value in change { $0.intervalSec = value } })) {
                        ForEach([UInt64(1), 2, 3, 5], id: \.self) { Text("\($0)s").tag($0) }
                    }
                    .labelsHidden().fixedSize()
                    Spacer()
                    Text(s.t("monitor.leftClick"))
                    choice(settings.leftClick, ["showMain", "system", "popover"]) { value in change { $0.leftClick = value } }
                }
                .font(PicoTypography.bodyMedium).padding(16)
            }
        }
        .disabled(saving)
        .task { await detect(retry: false) }
    }

    private var actions: some View {
        HStack(spacing: 14) {
            Button(s.t("monitor.retry")) { Task { await detect(retry: true) } }.disabled(detecting)
            Button(s.t("monitor.reset")) { change { $0 = MonitorSettings() } }
                .disabled(settings.rawFuture != nil)
        }
        .buttonStyle(.plain).foregroundStyle(theme.accent.color)
    }

    private var preview: some View {
        HStack(spacing: 10) {
            if settings.showIcon || settings.enabled.isEmpty {
                Image(systemName: "paperplane.fill")
            }
            ForEach(settings.order.filter { settings.enabled.contains($0) }, id: \.self) { key in
                VStack(spacing: 0) {
                    Text(example(key)).font(.system(size: 11, weight: .medium).monospacedDigit())
                    Text(["network": "NET", "cpu": "CPU", "memory": "MEM", "temperature": "SEN", "disk": "DISK"][key] ?? "")
                        .font(.system(size: 8, weight: .medium))
                }
            }
        }
        .padding(7).background(theme.surfaceControl.color, in: RoundedRectangle(cornerRadius: 10))
    }

    private func example(_ key: String) -> String {
        switch key {
        case "network": return settings.network.mode == "dual" ? "↓5M ↑1M" : "↓5M"
        case "cpu": return "20%"
        case "memory": return settings.memoryMode == "used" ? "8 GB" : "76%"
        case "temperature": return "43°C"
        default: return "68%"
        }
    }

    private func metricRow(_ key: String, index: Int) -> some View {
        let enabled = settings.enabled.contains(key)
        return HStack(spacing: 9) {
            VStack(spacing: 2) {
                ForEach(0..<3) { _ in
                    HStack(spacing: 2) {
                        Circle().frame(width: 2, height: 2)
                        Circle().frame(width: 2, height: 2)
                    }
                }
            }
                .foregroundStyle(theme.labelTertiary.color)
                .frame(width: 14, height: 22)
                .contentShape(Rectangle())
                .onDrag {
                    dragged = key
                    return NSItemProvider(object: key as NSString)
                }
            Text(s.t("monitor." + key)).font(PicoTypography.bodyMedium)
            Spacer(minLength: 0)
            switch key {
            case "network":
                choice(settings.network.source, model.privacyMode ? ["mihomo", "physical"] : ["mihomo", "physical", "interface"]) { value in
                    change {
                        $0.network.source = value
                        if value == "interface" { $0.network.interfaceKey = interfaces.first }
                    }
                }
                if settings.network.source == "interface", !model.privacyMode {
                    Picker("", selection: Binding(get: { settings.network.interfaceKey ?? "" },
                                                  set: { value in change { $0.network.interfaceKey = value } })) {
                        if !interfaces.contains(settings.network.interfaceKey ?? "") {
                            Text(s.t("monitor.choose")).tag(settings.network.interfaceKey ?? "")
                        }
                        ForEach(interfaces, id: \.self) { Text($0).tag($0) }
                    }
                    .labelsHidden().frame(maxWidth: 95)
                }
                choice(settings.network.mode, ["downloadFirst", "dominant", "dual"]) { value in change { $0.network.mode = value } }
            case "memory":
                choice(settings.memoryMode, ["percent", "used"]) { value in change { $0.memoryMode = value } }
            case "temperature":
                choice(settings.temperatureSource, ["cpuMax", "gpuMax", "ssd", "battery"]) { value in change { $0.temperatureSource = value } }
                    .help(sensors.isEmpty ? s.t("monitor.noSensor") : sensors.joined(separator: ", "))
            case "disk":
                Text(s.t("monitor.diskUsed")).foregroundStyle(theme.labelSecondary.color)
            default: EmptyView()
            }
            ForEach([-1, 1], id: \.self) { offset in
                Button { move(index, to: index + offset) } label: {
                    Image(systemName: offset < 0 ? "chevron.up" : "chevron.down")
                        .font(.system(size: 10, weight: .medium)).frame(width: 16, height: 20)
                }
                .buttonStyle(.plain)
                .disabled(!settings.order.indices.contains(index + offset))
                .help(s.t(offset < 0 ? "monitor.moveUp" : "monitor.moveDown"))
            }
            PicoSwitch(isOn: Binding(get: { enabled }, set: { on in
                change { next in
                    next.enabled.removeAll { $0 == key }
                    if on { next.enabled.append(key) }
                }
            }))
        }
        .font(PicoTypography.control)
        .padding(.horizontal, 16).frame(minHeight: 49)
        .overlay(alignment: .bottom) { Rectangle().fill(theme.separator.color).frame(height: 1) }
        .dropDestination(for: String.self) { values, _ in
            guard let key = values.first, key == dragged, let from = settings.order.firstIndex(of: key) else { return false }
            dragged = nil
            move(from, to: index)
            return true
        }
    }

    private func move(_ from: Int, to index: Int) {
        guard from != index, settings.order.indices.contains(index) else { return }
        change { next in
            let moved = next.order.remove(at: from)
            next.order.insert(moved, at: index)
        }
    }

    private func choice(_ value: String, _ values: [String], select: @escaping @MainActor @Sendable (String) -> Void) -> some View {
        Picker("", selection: Binding(get: { value }, set: select)) {
            ForEach(values, id: \.self) { item in
                Text(s.t("monitor." + (item == "used" ? "usedGB" : item))).tag(item)
            }
        }
        .labelsHidden().fixedSize().controlSize(.small)
    }

    private func change(_ edit: (inout MonitorSettings) -> Void) {
        guard !saving, settings.rawFuture == nil else { return }
        var next = settings
        edit(&next)
        guard let data = try? JSONEncoder().encode(next), let json = try? JSONDecoder().decode(JSONValue.self, from: data) else { return }
        saving = true
        Task {
            await model.patchSettings(["monitor": json])
            saving = false
        }
    }

    private func detect(retry: Bool) async {
        detecting = true
        defer { detecting = false }
        do {
            let capabilities = try await model.client.getSystemCapabilities(retry: retry)
            interfaces = capabilities["interfaces"]?.arrayValue?.compactMap(\.stringValue) ?? []
            sensors = capabilities["sensors"]?.arrayValue?.compactMap(\.stringValue) ?? []
        } catch {
            if !Task.isCancelled { model.bannerError = s.t("monitor.error") }
        }
    }
}
