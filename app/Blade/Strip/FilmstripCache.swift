import CoreGraphics
import ImageIO
import Foundation
import Observation

/// Thumbnails cut from the engine's filmstrip sprites. A sprite for an hour
/// of footage is about 8160x6390, 210 MB decoded, so it is decoded on a
/// background queue the first time it is asked for. Until then the clip
/// keeps its plain color; `ready` changes when the sprite lands, and the
/// strip redraws. Both caches drop what was used least recently.
@MainActor
@Observable
final class FilmstripCache {
    static let shared = FilmstripCache()

    /// Changes each time a sprite finishes decoding.
    private(set) var ready = 0

    /// Decoded sprites, at most this many bytes.
    static let spriteLimit = 640 * 1024 * 1024
    /// Cut tiles, at most this many.
    static let tileLimit = 4096

    struct TileKey: Hashable {
        var path: String
        var index: Int
    }

    private struct Sprite {
        var image: CGImage
        var bytes: Int
        var used: UInt64
    }

    private struct Tile {
        var image: CGImage
        var used: UInt64
    }

    @ObservationIgnored private var sprites: [String: Sprite] = [:]
    @ObservationIgnored private var spriteBytes = 0
    @ObservationIgnored private var tiles: [TileKey: Tile] = [:]
    @ObservationIgnored private var decoding: Set<String> = []
    /// Sprites that failed to decode, and when, so a broken file is not
    /// read again on every draw.
    @ObservationIgnored private var failed: [String: Date] = [:]
    @ObservationIgnored private var clock: UInt64 = 0

    private static let queue = DispatchQueue(label: "blade.filmstrip", qos: .userInitiated)

    /// The thumbnail nearest a time in the source, or nil while its sprite decodes.
    func tile(_ info: FilmstripInfo, seconds: Double) -> CGImage? {
        guard info.count > 0, info.cols > 0, info.interval > 0 else { return nil }
        let index = min(max(Int(seconds / info.interval), 0), info.count - 1)
        clock &+= 1
        let key = TileKey(path: info.path, index: index)
        if tiles[key] != nil {
            tiles[key]!.used = clock
            return tiles[key]!.image
        }
        guard let sprite = sprite(info.path) else { return nil }
        let rect = CGRect(x: (index % info.cols) * info.tileWidth, y: (index / info.cols) * info.tileHeight,
                          width: info.tileWidth, height: info.tileHeight)
        guard let tile = sprite.cropping(to: rect) else { return nil }
        tiles[key] = Tile(image: tile, used: clock)
        if tiles.count > Self.tileLimit { evictTiles() }
        return tile
    }

    private func sprite(_ path: String) -> CGImage? {
        if sprites[path] != nil {
            sprites[path]!.used = clock
            return sprites[path]!.image
        }
        if decoding.contains(path) { return nil }
        if let when = failed[path], Date().timeIntervalSince(when) < 10 { return nil }
        decoding.insert(path)
        Self.queue.async {
            let image = Self.decode(path)
            DispatchQueue.main.async {
                MainActor.assumeIsolated { FilmstripCache.shared.loaded(path, image) }
            }
        }
        return nil
    }

    nonisolated private static func decode(_ path: String) -> CGImage? {
        guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil) else { return nil }
        let options = [kCGImageSourceShouldCacheImmediately: true] as CFDictionary
        return CGImageSourceCreateImageAtIndex(source, 0, options)
    }

    private func loaded(_ path: String, _ image: CGImage?) {
        decoding.remove(path)
        guard let image else {
            failed[path] = Date()
            return
        }
        failed[path] = nil
        clock &+= 1
        let bytes = image.bytesPerRow * image.height
        sprites[path] = Sprite(image: image, bytes: bytes, used: clock)
        spriteBytes += bytes
        evictSprites(keeping: path)
        ready &+= 1
    }

    /// Drops the least recently used sprites over the limit, with their
    /// tiles, which share the sprite's pixels.
    private func evictSprites(keeping path: String) {
        while spriteBytes > Self.spriteLimit {
            guard let oldest = sprites.filter({ $0.key != path }).min(by: { $0.value.used < $1.value.used })?.key,
                  let sprite = sprites.removeValue(forKey: oldest) else { return }
            spriteBytes -= sprite.bytes
            tiles = tiles.filter { $0.key.path != oldest }
        }
    }

    /// Drops the least recently used quarter of the tiles at once, so this runs rarely.
    private func evictTiles() {
        let oldest = tiles.sorted { $0.value.used < $1.value.used }.prefix(tiles.count / 4)
        for (key, _) in oldest { tiles[key] = nil }
    }
}
