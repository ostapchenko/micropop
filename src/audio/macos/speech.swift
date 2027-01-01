// The speech recognition of macOS, which only Swift can reach, as plain functions for `macos.rs`.
//
// A session belongs to whoever started it, and lasts until `micropop_speech_cancel`.

import AVFoundation
import Speech

/// What a session reports. `macos.rs` knows the same numbers.
enum Event: Int32 {
    /// Taking audio.
    case ready = 0
    /// The current phrase so far.
    case interim = 1
    /// A phrase that will not change any more.
    case final = 2
    /// Every result has arrived.
    case finished = 3
    /// The language, which is named, is being downloaded. The session is over.
    case downloading = 4
    /// The last download of the language, which is named, failed. The session is over.
    case notDownloaded = 5
    /// macOS can't recognize the language, which is named. The session is over.
    case unsupported = 6
    /// Recognizing failed. The session is over.
    case failed = 7
}

/// Who a session reports to. It is let go of once nothing more can be reported.
final class Listener: @unchecked Sendable {
    private let context: UnsafeMutableRawPointer
    private let report: @convention(c) (UnsafeMutableRawPointer, Int32, UnsafePointer<CChar>) -> Void
    private let release: @convention(c) (UnsafeMutableRawPointer) -> Void

    init(
        _ context: UnsafeMutableRawPointer,
        _ report: @escaping @convention(c) (UnsafeMutableRawPointer, Int32, UnsafePointer<CChar>) -> Void,
        _ release: @escaping @convention(c) (UnsafeMutableRawPointer) -> Void
    ) {
        self.context = context
        self.report = report
        self.release = release
    }

    deinit { release(context) }

    func tell(_ event: Event, _ text: String = "") {
        text.withCString { report(context, event.rawValue, $0) }
    }
}

/// The languages being downloaded, which goes on after the session that needed one.
actor Downloads {
    static let shared = Downloads()

    private var running: Set<String> = []
    private var failed: Set<String> = []

    /// Downloads what a request is for, unless that is going on. Returns whether the last try
    /// failed.
    func start(_ request: AssetInstallationRequest?, for language: String) -> Bool {
        let failedBefore = failed.remove(language) != nil
        if let request, running.insert(language).inserted {
            Task {
                do {
                    try await request.downloadAndInstall()
                    self.ended(language, well: true)
                } catch {
                    self.ended(language, well: false)
                }
            }
        }
        return failedBefore
    }

    private func ended(_ language: String, well: Bool) {
        running.remove(language)
        if !well { failed.insert(language) }
    }
}

final class Session: Sendable {
    private let audio: AsyncStream<AnalyzerInput>.Continuation
    private let work: Task<Void, Never>

    /// Listens for a language such as `es`, or for that of this Mac if it is empty.
    init(language: String, listener: Listener) {
        let (stream, audio) = AsyncStream<AnalyzerInput>.makeStream()
        self.audio = audio
        work = Task {
            do {
                try await listen(to: stream, for: wanted(language), listener)
            } catch {
                if !Task.isCancelled { listener.tell(.failed) }
            }
        }
    }

    func feed(_ samples: UnsafeBufferPointer<Int16>) {
        guard let source = samples.baseAddress, samples.count > 0,
            let buffer = AVAudioPCMBuffer(
                pcmFormat: format, frameCapacity: AVAudioFrameCount(samples.count)),
            let target = buffer.int16ChannelData?[0]
        else { return }
        target.update(from: source, count: samples.count)
        buffer.frameLength = AVAudioFrameCount(samples.count)
        audio.yield(AnalyzerInput(buffer: buffer))
    }

    func finish() { audio.finish() }

    func cancel() {
        audio.finish()
        work.cancel()
    }
}

/// What both kinds of recognizers can tell.
protocol Recognizer: LocaleDependentSpeechModule {
    static var installedLocales: [Locale] { get async }
}

extension SpeechTranscriber: Recognizer {}
extension DictationTranscriber: Recognizer {}

/// What Micropop records.
private let format = AVAudioFormat(
    commonFormat: .pcmFormatInt16, sampleRate: 16_000, channels: 1, interleaved: true)!

/// The language as it is spoken where the owner lives, if that is their own, or else where most
/// people speak it. Without a region, macOS takes any.
private func wanted(_ language: String) -> Locale {
    let own = Locale.current
    if language.isEmpty || language == own.language.languageCode?.identifier { return own }
    let full = Locale.Language(identifier: Locale.Language(identifier: language).maximalIdentifier)
    guard !language.contains("-"), let region = full.region else {
        return Locale(identifier: language)
    }
    return Locale(identifier: "\(language)-\(region.identifier)")
}

private func listen(
    to audio: AsyncStream<AnalyzerInput>, for wanted: Locale, _ listener: Listener
) async throws {
    // The better one knows fewer languages.
    if let locale = await supported(wanted, by: SpeechTranscriber.self) {
        let module = SpeechTranscriber(
            locale: locale, transcriptionOptions: [],
            reportingOptions: [.volatileResults, .fastResults], attributeOptions: [])
        try await listen(to: audio, for: locale, with: module, listener) { $0.text }
    } else if let locale = await supported(wanted, by: DictationTranscriber.self) {
        let module = DictationTranscriber(locale: locale, preset: .progressiveLongDictation)
        try await listen(to: audio, for: locale, with: module, listener) { $0.text }
    } else {
        listener.tell(.unsupported, name(wanted))
    }
}

private func supported<M: Recognizer>(
    _ wanted: Locale, by module: M.Type
) async -> Locale? {
    // It also names locales that are not supported.
    guard let locale = await M.supportedLocale(equivalentTo: wanted) else { return nil }
    return contains(await M.supportedLocales, locale) ? locale : nil
}

private func contains(_ locales: [Locale], _ locale: Locale) -> Bool {
    locales.contains { $0.identifier(.bcp47) == locale.identifier(.bcp47) }
}

private func listen<M: Recognizer>(
    to audio: AsyncStream<AnalyzerInput>, for locale: Locale, with module: M, _ listener: Listener,
    text: @escaping @Sendable (M.Result) -> AttributedString
) async throws {
    guard try await prepare(module, for: locale, listener) else { return }
    guard
        let best = await SpeechAnalyzer.bestAvailableAudioFormat(
            compatibleWith: [module], considering: format), best == format
    else { return listener.tell(.failed) }

    let analyzer = SpeechAnalyzer(modules: [module])
    let results = Task {
        for try await result in module.results {
            listener.tell(
                result.isFinal ? .final : .interim,
                String(text(result).characters).trimmingCharacters(in: .whitespacesAndNewlines))
        }
    }
    try await withTaskCancellationHandler {
        listener.tell(.ready)
        do {
            if let end = try await analyzer.analyzeSequence(audio), !Task.isCancelled {
                try await analyzer.finalizeAndFinish(through: end)
                try await results.value
            } else {
                // Without any audio, the results would never end.
                results.cancel()
                await analyzer.cancelAndFinishNow()
            }
        } catch {
            await analyzer.cancelAndFinishNow()
            throw error
        }
    } onCancel: {
        results.cancel()
    }
    if !Task.isCancelled { listener.tell(.finished) }
}

/// Makes sure that the language is there. Otherwise says why not, and has it downloaded.
private func prepare<M: Recognizer>(
    _ module: M, for locale: Locale, _ listener: Listener
) async throws -> Bool {
    if await AssetInventory.status(forModules: [module]) == .installed { return true }
    // macOS keeps only some languages for each app.
    let kept = await AssetInventory.reservedLocales
    if !contains(kept, locale), kept.count >= AssetInventory.maximumReservedLocales,
        let oldest = kept.first
    {
        await AssetInventory.release(reservedLocale: oldest)
    }
    let request = try await AssetInventory.assetInstallationRequest(supporting: [module])
    // Another app may have brought it, and then this takes no time.
    if contains(await M.installedLocales, locale) {
        try await request?.downloadAndInstall()
        return true
    }
    let failedBefore = await Downloads.shared.start(request, for: locale.identifier(.bcp47))
    listener.tell(failedBefore ? .notDownloaded : .downloading, name(locale))
    return false
}

/// What a language is called in English, as Micropop is.
private func name(_ locale: Locale) -> String {
    let code = locale.language.languageCode?.identifier ?? locale.identifier
    return Locale(identifier: "en").localizedString(forLanguageCode: code) ?? code
}

/// Starts a session. `report` is called on any thread with `context`, an event and its text,
/// one at a time, and `release` once after the last of them.
@_cdecl("micropop_speech_start")
public func start(
    _ language: UnsafePointer<CChar>, _ context: UnsafeMutableRawPointer,
    _ report: @escaping @convention(c) (UnsafeMutableRawPointer, Int32, UnsafePointer<CChar>) -> Void,
    _ release: @escaping @convention(c) (UnsafeMutableRawPointer) -> Void
) -> UnsafeMutableRawPointer {
    let session = Session(
        language: String(cString: language), listener: Listener(context, report, release))
    return Unmanaged.passRetained(session).toOpaque()
}

/// Adds 16 kHz mono audio.
@_cdecl("micropop_speech_feed")
public func feed(_ session: UnsafeRawPointer, _ samples: UnsafePointer<Int16>, _ count: Int) {
    Unmanaged<Session>.fromOpaque(session).takeUnretainedValue()
        .feed(UnsafeBufferPointer(start: samples, count: count))
}

/// Says that no more audio is coming.
@_cdecl("micropop_speech_finish")
public func finish(_ session: UnsafeRawPointer) {
    Unmanaged<Session>.fromOpaque(session).takeUnretainedValue().finish()
}

/// Ends the session, which must not be used after this.
@_cdecl("micropop_speech_cancel")
public func cancel(_ session: UnsafeRawPointer) {
    Unmanaged<Session>.fromOpaque(session).takeRetainedValue().cancel()
}
