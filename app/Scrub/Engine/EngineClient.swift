import Foundation
import Darwin

/// The app's connection to the engine: a Unix socket carrying JSON lines.
/// Answers carry the request's id; events carry "event". The app starts the
/// engine when it cannot connect, and reconnects with backoff.
/// See docs/spec/08-protocol.md.
@MainActor
@Observable
final class EngineClient {
    static let shared = EngineClient()

    enum Status: Equatable, Sendable {
        case connecting
        case connected(version: String)
        case offline(String)
    }

    struct Failure: Error, Sendable {
        var code: String
        var message: String
    }

    private(set) var status: Status = .connecting
    @ObservationIgnored private var started = false
    @ObservationIgnored private let wire = Wire()

    func start() {
        guard !started else { return }
        started = true
        let (path, wire) = (Self.socketPath, wire)
        Thread {
            Self.run(socketPath: path, wire: wire)
        }.start()
    }

    /// SCRUB_DEMO=1: no engine, say so.
    func markDemo() { status = .offline("Demo") }

    /// Sends one request as the person (`by: you`) and waits for the answer.
    func send(_ cmd: String, project: String?, args: [String: Any] = [:]) async -> Result<[String: Any], Failure> {
        var request: [String: Any] = ["cmd": cmd, "by": "you", "args": args]
        if let project { request["project"] = project }
        let answer = await wire.request(request)
        guard let answer else { return .failure(Failure(code: "engine_unavailable", message: "The engine is not running")) }
        if answer["ok"] as? Bool == true {
            return .success(answer["result"] as? [String: Any] ?? [:])
        }
        let error = answer["error"] as? [String: Any]
        return .failure(Failure(code: error?["code"] as? String ?? "error", message: error?["message"] as? String ?? "failed"))
    }

    // MARK: Socket loop, off the main thread

    nonisolated static var socketPath: String {
        if let path = ProcessInfo.processInfo.environment["SCRUB_SOCKET"] { return path }
        return FileManager.default.homeDirectoryForCurrentUser
            .appending(path: "Library/Application Support/Scrub/engine.sock").path
    }

    nonisolated private static func run(socketPath: String, wire: Wire) {
        var backoff = 0.1
        var startedEngine = false
        while true {
            do {
                let fd = try openSocket(path: socketPath)
                backoff = 0.1
                startedEngine = false
                do {
                    try converse(fd: fd, wire: wire)
                } catch {}
                wire.closed()
                close(fd)
                report(.offline("Reconnecting"))
            } catch {
                wire.closed()
                if !startedEngine {
                    startedEngine = true
                    startEngine()
                }
                report(.offline("Engine offline"))
            }
            Thread.sleep(forTimeInterval: backoff)
            backoff = min(backoff * 2, 2)
        }
    }

    nonisolated private static func report(_ status: Status) {
        Task { @MainActor in EngineClient.shared.status = status }
    }

    /// Hello, subscribe to every project, then read until the socket closes.
    nonisolated private static func converse(fd: Int32, wire: Wire) throws {
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0"
        try write(fd, ["hello": ["client": "app", "version": version, "protocol": 1]])
        let reader = LineReader(fd: fd)
        guard let line = try reader.next(),
              let object = try JSONSerialization.jsonObject(with: Data(line)) as? [String: Any],
              let hello = object["hello"] as? [String: Any],
              let engine = hello["engine"] as? String
        else { throw EngineError.handshake }
        report(.connected(version: engine))

        wire.attach(fd)
        try write(fd, ["id": 1, "cmd": "subscribe", "project": "*", "by": "you"])
        while let line = try reader.next() {
            let data = Data(line)
            if data.starts(with: Array("{\"event\"".utf8)) {
                Task { @MainActor in AppModel.shared.handle(eventData: data) }
            } else if let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                      let id = object["id"] as? Int {
                wire.answer(id: id, object)
            }
        }
    }

    nonisolated static func openSocket(path: String) throws -> Int32 {
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw EngineError.system(errno) }
        var on: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))

        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        guard bytes.count < MemoryLayout.size(ofValue: address.sun_path) else {
            close(fd)
            throw EngineError.pathTooLong
        }
        withUnsafeMutableBytes(of: &address.sun_path) { raw in
            raw.copyBytes(from: bytes)
            raw[bytes.count] = 0
        }
        let length = socklen_t(MemoryLayout<sockaddr_un>.size)
        let result = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { Darwin.connect(fd, $0, length) }
        }
        guard result == 0 else {
            let code = errno
            close(fd)
            throw EngineError.system(code)
        }
        return fd
    }

    nonisolated static func write(_ fd: Int32, _ object: [String: Any]) throws {
        var data = try JSONSerialization.data(withJSONObject: object)
        data.append(0x0A)
        try data.withUnsafeBytes { (buffer: UnsafeRawBufferPointer) in
            var offset = 0
            while offset < buffer.count {
                let written = Darwin.write(fd, buffer.baseAddress! + offset, buffer.count - offset)
                guard written > 0 else { throw EngineError.system(errno) }
                offset += written
            }
        }
    }

    /// The bundled CLI first, then a dev build named by SCRUB_BIN, then ~/.local/bin.
    nonisolated private static func startEngine() {
        var candidates = [Bundle.main.bundleURL.appending(path: "Contents/Helpers/scrub")]
        if let dev = ProcessInfo.processInfo.environment["SCRUB_BIN"] {
            candidates.insert(URL(fileURLWithPath: dev), at: 0)
        }
        candidates.append(FileManager.default.homeDirectoryForCurrentUser.appending(path: ".local/bin/scrub"))
        guard let binary = candidates.first(where: { FileManager.default.isExecutableFile(atPath: $0.path) }) else { return }
        let process = Process()
        process.executableURL = binary
        process.arguments = ["serve"]
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try? process.run()
    }
}

/// The open socket and the requests waiting for answers. Used from the reader
/// thread and the main actor, so everything goes through one lock.
private final class Wire: @unchecked Sendable {
    private let lock = NSLock()
    private var fd: Int32 = -1
    private var nextID = 100
    private var waiting: [Int: CheckedContinuation<[String: Any]?, Never>] = [:]

    func attach(_ fd: Int32) {
        lock.withLock { self.fd = fd }
    }

    func request(_ body: [String: Any]) async -> [String: Any]? {
        await withCheckedContinuation { continuation in
            lock.lock()
            guard fd >= 0 else {
                lock.unlock()
                continuation.resume(returning: nil)
                return
            }
            let id = nextID
            nextID += 1
            waiting[id] = continuation
            var body = body
            body["id"] = id
            let fd = self.fd
            lock.unlock()
            do {
                try EngineClient.write(fd, body)
            } catch {
                answer(id: id, nil)
            }
        }
    }

    func answer(id: Int, _ object: [String: Any]?) {
        let continuation = lock.withLock { waiting.removeValue(forKey: id) }
        continuation?.resume(returning: object)
    }

    /// The socket is gone: every waiting request gets no answer.
    func closed() {
        let pending: [CheckedContinuation<[String: Any]?, Never>] = lock.withLock {
            fd = -1
            defer { waiting.removeAll() }
            return Array(waiting.values)
        }
        pending.forEach { $0.resume(returning: nil) }
    }
}

enum EngineError: Error {
    case system(Int32)
    case pathTooLong
    case handshake
}

/// Reads newline-terminated lines from a file descriptor.
private final class LineReader {
    private let fd: Int32
    private var buffer: [UInt8] = []

    init(fd: Int32) { self.fd = fd }

    /// The next line without its newline, or nil at the end of the stream.
    func next() throws -> [UInt8]? {
        while true {
            if let newline = buffer.firstIndex(of: 0x0A) {
                let line = Array(buffer[..<newline])
                buffer.removeFirst(newline + 1)
                return line
            }
            var chunk = [UInt8](repeating: 0, count: 64 * 1024)
            let count = read(fd, &chunk, chunk.count)
            if count == 0 { return nil }
            if count < 0 { throw EngineError.system(errno) }
            buffer.append(contentsOf: chunk[..<count])
        }
    }
}
