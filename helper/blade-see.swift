// blade-see: reads what is on screen and what is said, on device.
//
//   blade-see text <video> <seconds>...   text on screen at each time (Vision)
//   blade-see transcribe <media> [locale] words with times (SpeechAnalyzer)
//
// Times are seconds after the start of the video track, like the engine's.
// Output is JSON, one object per line: {"progress": 0..1} while working,
// then one result object per frame or per sentence, then {"done": true}.
// Errors go to stderr with exit code 1. The engine runs this; see
// docs/spec/07-media.md.

import AVFoundation
import CoreMedia
import Foundation
import Speech
import Vision

@main
struct BladeSee {
    static func main() async {
        let args = Array(CommandLine.arguments.dropFirst())
        do {
            switch args.first {
            case "text" where args.count >= 3:
                let times = args.dropFirst(2).compactMap(Double.init)
                try await readText(URL(fileURLWithPath: args[1]), times: times)
            case "transcribe" where args.count >= 2:
                let locale = args.count >= 3 ? Locale(identifier: args[2]) : Locale.current
                try await transcribe(URL(fileURLWithPath: args[1]), locale: locale)
            default:
                fail("usage: blade-see text <video> <seconds>... | blade-see transcribe <media> [locale]")
            }
            emit(["done": true])
        } catch {
            fail(error.localizedDescription)
        }
    }

    static func emit(_ object: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: object),
            let line = String(data: data, encoding: .utf8)
        else { return }
        print(line)
        fflush(stdout)
    }

    static func fail(_ message: String) -> Never {
        FileHandle.standardError.write(Data((message + "\n").utf8))
        exit(1)
    }

    static func rounded(_ value: Double, _ places: Double = 1000) -> Double {
        (value * places).rounded() / places
    }

    // MARK: Text on screen

    /// Frames decoded ahead of recognition, at most. Bounds memory: a
    /// full-size frame is several MB.
    static let decodeWindow = 8
    /// Vision reads running at once. On an M1 Pro, 300 frames of a 1080p
    /// recording took 18 s with 4, 13.6 s with 6 and 12 s with 8 (282 MB).
    static let readers = 8

    /// Decodes each frame at full size and reads its text with Vision's
    /// accurate recognizer. Frames decode in time order in windows of
    /// `decodeWindow`, while up to `readers` frames are read, so the decoder
    /// and Vision work at the same time. Results print in time order.
    static func readText(_ url: URL, times: [Double]) async throws {
        let asset = AVURLAsset(url: url)
        guard let track = try await asset.loadTracks(withMediaType: .video).first else {
            fail("\(url.path) has no video track")
        }
        let start = try await track.load(.timeRange).start.seconds
        let generator = AVAssetImageGenerator(asset: asset)
        generator.appliesPreferredTrackTransform = true
        generator.requestedTimeToleranceBefore = .zero
        generator.requestedTimeToleranceAfter = .zero

        let sorted = times.sorted()
        let requested = sorted.map { CMTime(seconds: start + $0, preferredTimescale: 600) }
        try await withThrowingTaskGroup(of: (Int, [[String: Any]]).self) { group in
            var running = 0
            var finished: [Int: [[String: Any]]] = [:]
            var emitted = 0
            // Prints every result that is next in time order.
            func flush() {
                while let lines = finished.removeValue(forKey: emitted) {
                    emit(["t": rounded(sorted[emitted]), "lines": lines])
                    emitted += 1
                    // Progress after every 4 results, as before readers ran at once.
                    if emitted % 4 == 0 || emitted == sorted.count {
                        emit(["progress": rounded(Double(emitted) / Double(sorted.count))])
                    }
                }
            }
            func collect() async throws {
                if let (index, lines) = try await group.next() {
                    running -= 1
                    finished[index] = lines
                    flush()
                }
            }
            var first = 0
            while first < requested.count {
                let window = first..<min(first + decodeWindow, requested.count)
                // Results come back keyed by the requested time.
                var slots: [Int64: [Int]] = [:]
                for index in window.reversed() { slots[requested[index].value, default: []].append(index) }
                for await result in generator.images(for: Array(requested[window])) {
                    let (asked, image): (CMTime, CGImage)
                    switch result {
                    case let .success(requestedTime, cgImage, _): (asked, image) = (requestedTime, cgImage)
                    case let .failure(_, error): throw error
                    }
                    guard let index = slots[asked.value]?.popLast() else {
                        fail("got a frame nobody asked for at \(asked.seconds)")
                    }
                    while running >= readers { try await collect() }
                    group.addTask { (index, try await lines(in: image)) }
                    running += 1
                }
                first = window.upperBound
            }
            while running > 0 { try await collect() }
        }
    }

    /// Lines of text with boxes from the top left, 0..1 of the frame.
    static func lines(in image: CGImage) async throws -> [[String: Any]] {
        var request = RecognizeTextRequest()
        request.recognitionLevel = .accurate
        // Off: correction is slower and rewrites code, paths and names.
        request.usesLanguageCorrection = false
        let observations = try await request.perform(on: image)
        return observations.compactMap { observation in
            guard let best = observation.topCandidates(1).first else { return nil }
            let box = observation.boundingBox.cgRect
            return [
                "text": best.string,
                "x": rounded(box.minX), "y": rounded(1 - box.maxY),
                "w": rounded(box.width), "h": rounded(box.height),
                "confidence": rounded(Double(best.confidence), 100),
            ]
        }
    }

    // MARK: Speech

    /// Reads the first audio track into the analyzer's preferred format and
    /// prints one object per finished sentence, with word times.
    static func transcribe(_ url: URL, locale: Locale) async throws {
        guard let supported = await SpeechTranscriber.supportedLocale(equivalentTo: locale) else {
            fail("no on-device speech model for \(locale.identifier)")
        }
        let installed = await SpeechTranscriber.installedLocales
        guard installed.contains(where: { $0.identifier == supported.identifier }) else {
            fail("the speech model for \(supported.identifier) is not installed. Turn on Dictation for that language in System Settings")
        }
        let transcriber = SpeechTranscriber(
            locale: supported, transcriptionOptions: [], reportingOptions: [],
            attributeOptions: [.audioTimeRange])
        let analyzer = SpeechAnalyzer(modules: [transcriber])
        guard let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [transcriber]) else {
            fail("no audio format the speech model accepts")
        }

        let asset = AVURLAsset(url: url)
        guard let track = try await asset.loadTracks(withMediaType: .audio).first else {
            fail("\(url.path) has no audio track")
        }
        let duration = try await asset.load(.duration).seconds
        let reader = try AVAssetReader(asset: asset)
        var settings = format.settings
        settings[AVFormatIDKey] = kAudioFormatLinearPCM
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: settings)
        reader.add(output)
        guard reader.startReading() else {
            fail(reader.error?.localizedDescription ?? "could not read the audio")
        }

        let (inputs, feed) = AsyncStream<AnalyzerInput>.makeStream()
        let results = Task {
            for try await result in transcriber.results {
                var words: [[String: Any]] = []
                for run in result.text.runs {
                    guard let range = run.audioTimeRange else { continue }
                    let text = String(result.text[run.range].characters)
                        .trimmingCharacters(in: .whitespaces)
                    if text.isEmpty { continue }
                    words.append([
                        "start": rounded(range.start.seconds),
                        "end": rounded(range.end.seconds), "text": text,
                    ])
                }
                let text = String(result.text.characters).trimmingCharacters(in: .whitespaces)
                if text.isEmpty { continue }
                emit([
                    "start": rounded(result.range.start.seconds),
                    "end": rounded(result.range.end.seconds),
                    "text": text, "words": words,
                ])
                if duration > 0 {
                    emit(["progress": rounded(min(1, result.range.end.seconds / duration))])
                }
            }
        }
        try await analyzer.start(inputSequence: inputs)
        while let sample = output.copyNextSampleBuffer() {
            if let buffer = pcmBuffer(sample, format: format) {
                feed.yield(AnalyzerInput(buffer: buffer))
            }
        }
        feed.finish()
        try await analyzer.finalizeAndFinishThroughEndOfInput()
        try await results.value
    }

    static func pcmBuffer(_ sample: CMSampleBuffer, format: AVAudioFormat) -> AVAudioPCMBuffer? {
        let frames = AVAudioFrameCount(CMSampleBufferGetNumSamples(sample))
        guard frames > 0, let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: frames) else {
            return nil
        }
        buffer.frameLength = frames
        let status = CMSampleBufferCopyPCMDataIntoAudioBufferList(
            sample, at: 0, frameCount: Int32(frames), into: buffer.mutableAudioBufferList)
        return status == noErr ? buffer : nil
    }
}
