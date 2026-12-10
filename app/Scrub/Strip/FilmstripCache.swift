import CoreGraphics
import ImageIO
import Foundation

/// Thumbnails cut from the engine's filmstrip sprites, kept after first use.
@MainActor
final class FilmstripCache {
    static let shared = FilmstripCache()
    private var sprites: [String: CGImage] = [:]
    private var tiles: [String: CGImage] = [:]

    /// The thumbnail nearest a time in the source.
    func tile(_ info: FilmstripInfo, seconds: Double) -> CGImage? {
        guard info.count > 0, info.cols > 0, info.interval > 0 else { return nil }
        let index = min(max(Int(seconds / info.interval), 0), info.count - 1)
        let key = "\(info.path)#\(index)"
        if let tile = tiles[key] { return tile }
        guard let sprite = sprite(info.path) else { return nil }
        let rect = CGRect(x: (index % info.cols) * info.tileWidth, y: (index / info.cols) * info.tileHeight,
                          width: info.tileWidth, height: info.tileHeight)
        let tile = sprite.cropping(to: rect)
        tiles[key] = tile
        return tile
    }

    private func sprite(_ path: String) -> CGImage? {
        if let sprite = sprites[path] { return sprite }
        guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else { return nil }
        sprites[path] = image
        return image
    }
}
