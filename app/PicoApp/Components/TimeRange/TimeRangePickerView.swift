import SwiftUI

/// Native adaptive time-range picker supporting:
/// - Rolling toolbar presets (`1m / 5m / 1h / 6h / 12h`, switching cleanly to menu when compact)
/// - Calendar quick presets (`today / yesterday / this_week / last_week / this_month / last_month`)
/// - Custom local range popover with live DST ambiguity/nonexistence handling & granularity preview
public struct TimeRangePickerView: View {
    @Environment(\.picoTheme) private var theme

    public let activeIntent: RangeIntent
    public let compact: Bool
    public let language: String
    public let retentionMinuteDays: UInt32
    public let retentionHourDays: UInt32
    public let service: any PicoTrafficService
    public let clock: any PicoClock
    public let onSelectIntent: (RangeIntent) -> Void

    @State private var showPopover = false
    @State private var draftModel: TimeRangeDraftModel?

    public init(
        activeIntent: RangeIntent,
        compact: Bool = false,
        language: String = "zh",
        retentionMinuteDays: UInt32 = 7,
        retentionHourDays: UInt32 = 90,
        service: any PicoTrafficService,
        clock: any PicoClock = SystemPicoClock(),
        onSelectIntent: @escaping (RangeIntent) -> Void
    ) {
        self.activeIntent = activeIntent
        self.compact = compact
        self.language = language
        self.retentionMinuteDays = retentionMinuteDays
        self.retentionHourDays = retentionHourDays
        self.service = service
        self.clock = clock
        self.onSelectIntent = onSelectIntent
    }

    public var body: some View {
        let s = PicoStrings(language: language)
        let activeRolling = activeIntent.rollingPreset

        HStack(spacing: 6) {
            if compact {
                Menu {
                    ForEach(TimeRangeHelpers.toolbarRollingPresets, id: \.self) { preset in
                        Button {
                            onSelectIntent(.rolling(preset: preset))
                        } label: {
                            if activeRolling == preset {
                                Label(preset, systemImage: "checkmark")
                            } else {
                                Text(preset)
                            }
                        }
                    }
                    Divider()
                    ForEach(TimeRangeHelpers.commandPaletteRollingPresets, id: \.self) { preset in
                        Button(preset) {
                            onSelectIntent(.rolling(preset: preset))
                        }
                    }
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "clock")
                            .font(.system(size: 11.5))
                        Text(TimeRangeHelpers.label(for: activeIntent, language: language))
                            .font(PicoTypography.control)
                        Image(systemName: "chevron.down")
                            .font(.system(size: 9.5, weight: .semibold))
                            .opacity(0.7)
                    }
                    .foregroundStyle(theme.labelPrimary.color)
                    .padding(.horizontal, 9)
                    .frame(height: 28)
                    .background(RoundedRectangle(cornerRadius: 7).fill(theme.surfaceControl.color))
                    .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(theme.separator.color, lineWidth: 0.5))
                }
                .menuStyle(.borderlessButton)
                .fixedSize()
            } else {
                PicoSegmentedControl(
                    options: TimeRangeHelpers.toolbarRollingPresets.map {
                        PicoSegmentedOption(value: $0, label: $0)
                    },
                    selection: activeRolling ?? "",
                    monospaced: true,
                    onSelect: { preset in
                        onSelectIntent(.rolling(preset: preset))
                    }
                )
            }

            let isCustomOrCal = activeRolling == nil || !TimeRangeHelpers.toolbarRollingPresets.contains(activeRolling!)
            PicoToolbarPill(
                active: isCustomOrCal,
                action: {
                    let model = TimeRangeDraftModel(service: service, clock: clock, initialIntent: activeIntent)
                    draftModel = model
                    model.scheduleValidation()
                    showPopover = true
                }
            ) {
                HStack(spacing: 5) {
                    Image(systemName: "calendar")
                        .font(.system(size: 11.5))
                    Text(
                        isCustomOrCal
                            ? TimeRangeHelpers.label(for: activeIntent, language: language)
                            : s.t("time.custom")
                    )
                    .lineLimit(1)
                    Image(systemName: "chevron.down")
                        .font(.system(size: 9.5, weight: .semibold))
                        .opacity(0.7)
                }
            }
            .popover(isPresented: $showPopover, arrowEdge: .bottom) {
                if let draft = draftModel {
                    customRangePopover(draft: draft, s: s)
                }
            }
        }
    }

    @ViewBuilder
    private func customRangePopover(draft: TimeRangeDraftModel, s: PicoStrings) -> some View {
        let isEn = s.isEn
        VStack(alignment: .leading, spacing: 12) {
            Text(isEn ? "Quick Calendar" : "快捷日历")
                .font(PicoTypography.section)

            LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible()), GridItem(.flexible())], spacing: 6) {
                ForEach(TimeRangeHelpers.calendarQuickPresets, id: \.self) { preset in
                    let isSelected = activeIntent == .calendar(preset: preset)
                    Button(TimeRangeHelpers.label(for: .calendar(preset: preset), language: language)) {
                        draft.cancelPendingValidation()
                        showPopover = false
                        onSelectIntent(.calendar(preset: preset))
                    }
                    .buttonStyle(.bordered)
                    .tint(isSelected ? theme.accent.color : nil)
                    .controlSize(.small)
                }
            }

            Divider()

            Text(isEn ? "Custom Local Range" : "自定义本地时间段")
                .font(PicoTypography.section)

            Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 8) {
                GridRow {
                    Text(isEn ? "Start" : "开始")
                        .font(PicoTypography.control)
                        .foregroundStyle(theme.labelSecondary.color)
                    TextField("YYYY-MM-DD", text: Binding(get: { draft.startDate }, set: { draft.updateStartDate($0) }))
                        .textFieldStyle(.roundedBorder)
                        .font(PicoTypography.controlMonoDigits)
                        .frame(width: 112)
                    TextField("00:00", text: Binding(get: { draft.startTime }, set: { draft.updateStartTime($0) }))
                        .textFieldStyle(.roundedBorder)
                        .font(PicoTypography.controlMonoDigits)
                        .frame(width: 68)
                }
                GridRow {
                    Text(isEn ? "End" : "结束")
                        .font(PicoTypography.control)
                        .foregroundStyle(theme.labelSecondary.color)
                    TextField("YYYY-MM-DD", text: Binding(get: { draft.endDate }, set: { draft.updateEndDate($0) }))
                        .textFieldStyle(.roundedBorder)
                        .font(PicoTypography.controlMonoDigits)
                        .frame(width: 112)
                    TextField("23:59", text: Binding(get: { draft.endTime }, set: { draft.updateEndTime($0) }))
                        .textFieldStyle(.roundedBorder)
                        .font(PicoTypography.controlMonoDigits)
                        .frame(width: 68)
                }
            }

            // Validation feedback: DST ambiguity, nonexistent time, clippedToNow, estimated tier
            validationStatusSection(draft: draft, isEn: isEn)

            HStack {
                Spacer()
                Button(isEn ? "Cancel" : "取消") {
                    draft.cancelPendingValidation()
                    showPopover = false
                }
                .keyboardShortcut(.cancelAction)

                Button(isEn ? "Apply" : "应用") {
                    if let validated = draft.buildValidatedIntent() {
                        showPopover = false
                        onSelectIntent(validated)
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(!draft.canApply)
                .keyboardShortcut(.defaultAction)
            }
        }
        .padding(14)
        .frame(width: 340)
    }

    @ViewBuilder
    private func validationStatusSection(draft: TimeRangeDraftModel, isEn: Bool) -> some View {
        if draft.isValidating {
            HStack(spacing: 6) {
                ProgressView().controlSize(.small)
                Text(isEn ? "Validating range…" : "正在校验时间段…")
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.labelSecondary.color)
            }
        } else if let v = draft.validation {
            if !v.ok {
                VStack(alignment: .leading, spacing: 6) {
                    Text(validationErrorMessage(code: v.errorCode, isEn: isEn))
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.statusDanger.color)

                    if !v.startOffsetCandidates.isEmpty {
                        HStack(spacing: 6) {
                            Text(isEn ? "Start offset:" : "开始时区偏移：")
                                .font(PicoTypography.micro)
                            ForEach(v.startOffsetCandidates, id: \.offsetSec) { cand in
                                Button(cand.label) { draft.selectStartOffset(cand.offsetSec) }
                                    .buttonStyle(.bordered)
                                    .controlSize(.mini)
                            }
                        }
                    }
                    if !v.endOffsetCandidates.isEmpty {
                        HStack(spacing: 6) {
                            Text(isEn ? "End offset:" : "结束时区偏移：")
                                .font(PicoTypography.micro)
                            ForEach(v.endOffsetCandidates, id: \.offsetSec) { cand in
                                Button(cand.label) { draft.selectEndOffset(cand.offsetSec) }
                                    .buttonStyle(.bordered)
                                    .controlSize(.mini)
                            }
                        }
                    }
                    if let sSugg = v.suggestedStartTime {
                        Button(isEn ? "Use suggested start \(sSugg)" : "采用建议开始时间 \(sSugg)") {
                            draft.acceptSuggestedStartTime()
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.mini)
                    }
                    if let eSugg = v.suggestedEndTime {
                        Button(isEn ? "Use suggested end \(eSugg)" : "采用建议结束时间 \(eSugg)") {
                            draft.acceptSuggestedEndTime()
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.mini)
                    }
                }
            } else {
                VStack(alignment: .leading, spacing: 4) {
                    if v.clippedToNow, let endTs = v.endTs {
                        let clippedLabel = TrafficFormatters.formatShortDateTime(ts: endTs, language: language)
                        Text(
                            isEn
                                ? "End time clipped to now (\(clippedLabel))"
                                : "结束时间已截断至当前（\(clippedLabel)）"
                        )
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.statusWarn.color)
                    }
                    if let tier = draft.estimatedTier(
                        retentionMinuteDays: retentionMinuteDays,
                        retentionHourDays: retentionHourDays
                    ) {
                        Text(
                            isEn
                                ? "Estimated granularity: \(tier.rawValue) (confirmed by core)"
                                : "预计精度：\(tierLabelZh(tier))（以核心返回为准）"
                        )
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.labelSecondary.color)
                    }
                }
            }
        } else if let err = draft.validationError {
            Text(err)
                .font(PicoTypography.micro)
                .foregroundStyle(theme.statusDanger.color)
        }
    }

    private func tierLabelZh(_ tier: EstimatedDataTier) -> String {
        switch tier {
        case .minute: return "分钟级"
        case .hour: return "小时级"
        case .day: return "天级"
        }
    }

    private func validationErrorMessage(code: String?, isEn: Bool) -> String {
        switch code {
        case "future_start":
            return isEn ? "Start time cannot be in the future." : "开始时间不能晚于当前时间。"
        case "inverted_or_empty_range":
            return isEn ? "End time must be after start time." : "结束时间必须晚于开始时间。"
        case "ambiguous_local_time":
            return isEn ? "Local time falls in a DST fallback hour. Choose a UTC offset." : "本地时间处于夏令时重复小时，请选择具体时区偏移。"
        case "nonexistent_local_time":
            return isEn ? "Local time was skipped by DST spring-forward." : "本地时间因夏令时跳变不存在，请采用建议时间。"
        default:
            return isEn ? "Invalid date or time format." : "日期或时间格式无效。"
        }
    }
}
