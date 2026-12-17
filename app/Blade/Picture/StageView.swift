import SwiftUI
import AVFoundation
import QuartzCore

/// The picture as it will export: the video moved and scaled by the camera,
/// framed by the look, with transitions over it. Plain layers, so decoding
/// and display stay on the hardware path; a display link moves them once
/// per screen refresh from the player's time. See docs/spec/12-effects.md.
struct StageView: NSViewRepresentable {
    let player: AVPlayer
    let size: Size
    let fps: Fps
    let scene: PictureScene?
    var cornerRadius: CGFloat = 0

    func makeNSView(context: Context) -> StageLayerView {
        StageLayerView(player: player)
    }

    func updateNSView(_ view: StageLayerView, context: Context) {
        view.configure(player: player, size: size, fps: fps, scene: scene, cornerRadius: cornerRadius)
    }
}

final class StageLayerView: NSView {
    private let root = CALayer()
    /// The output frame, fitted into the view.
    private let canvas = CALayer()
    private let gradient = CAGradientLayer()
    private let image = CALayer()
    private let shadowLayer = CALayer()
    /// Where the picture shows; it clips the video to the rounded corners.
    private let picture = CALayer()
    private let playerLayer: AVPlayerLayer
    /// A dissolve's held frame, laid over the video and moved with it.
    private let held = CALayer()
    /// Black or white over everything, for dips and fades.
    private let cover = CALayer()

    private var size = Size(width: 1920, height: 1080)
    private var fps = Fps(30)
    private var scene: PictureScene?
    private var link: CADisplayLink?
    /// Held frames by timeline frame, for the player item they came from.
    private var frames: [Int: CGImage] = [:]
    private weak var framesItem: AVPlayerItem?
    private var framesBlends: [PictureScene.Blend] = []
    private var loading: Task<Void, Never>?
    private var backgroundPath: String?

    init(player: AVPlayer) {
        playerLayer = AVPlayerLayer(player: player)
        super.init(frame: .zero)
        layer = root
        wantsLayer = true
        root.isGeometryFlipped = true
        root.backgroundColor = NSColor.black.cgColor
        root.masksToBounds = true
        root.cornerCurve = .continuous
        canvas.masksToBounds = true
        // A gradient's unit square is not flipped with the geometry: (0, 1)
        // is the top left.
        gradient.startPoint = CGPoint(x: 0, y: 1)
        gradient.endPoint = CGPoint(x: 1, y: 0)
        image.contentsGravity = .resizeAspectFill
        image.masksToBounds = true
        shadowLayer.shadowColor = NSColor.black.cgColor
        shadowLayer.shadowOpacity = Float(Look.shadowAlpha)
        picture.masksToBounds = true
        picture.cornerCurve = .continuous
        picture.backgroundColor = NSColor.black.cgColor
        playerLayer.videoGravity = .resizeAspect
        playerLayer.backgroundColor = NSColor.clear.cgColor
        held.contentsGravity = .resizeAspect
        held.isHidden = true
        cover.isHidden = true
        for layer in [gradient, image, shadowLayer, picture, cover] { canvas.addSublayer(layer) }
        picture.addSublayer(playerLayer)
        picture.addSublayer(held)
        root.addSublayer(canvas)
        // No implicit animations: every change lands on the frame it is for.
        for layer in [root, canvas, gradient, image, shadowLayer, picture, playerLayer, held, cover] {
            layer.actions = ["position": NSNull(), "bounds": NSNull(), "frame": NSNull(), "opacity": NSNull(),
                             "hidden": NSNull(), "contents": NSNull(), "shadowPath": NSNull(), "cornerRadius": NSNull(),
                             "colors": NSNull(), "backgroundColor": NSNull()]
        }
    }

    required init?(coder: NSCoder) { fatalError("not used") }

    func configure(player: AVPlayer, size: Size, fps: Fps, scene: PictureScene?, cornerRadius: CGFloat) {
        if playerLayer.player !== player { playerLayer.player = player }
        root.cornerRadius = cornerRadius
        let changed = self.size != size || self.fps != fps || self.scene != scene
        self.size = size
        self.fps = fps
        self.scene = (scene?.isEmpty ?? true) ? nil : scene
        if changed {
            framesItem = nil
            needsLayout = true
        }
        // The link runs only while something on screen can move.
        let moving = !(self.scene.map { ($0.moves ?? []).isEmpty && ($0.covers ?? []).isEmpty && ($0.blends ?? []).isEmpty } ?? true)
        if moving, link == nil {
            let link = displayLink(target: self, selector: #selector(tick))
            link.add(to: .main, forMode: .common)
            self.link = link
        } else if !moving, let link {
            link.invalidate()
            self.link = nil
        }
        update()
    }

    override func removeFromSuperview() {
        link?.invalidate()
        link = nil
        super.removeFromSuperview()
    }

    override func layout() {
        super.layout()
        update()
    }

    @objc private func tick() { update() }

    /// The output frame fitted into the view, from the top left.
    private var canvasFrame: CGRect {
        let w = CGFloat(max(size.width, 1)), h = CGFloat(max(size.height, 1))
        let scale = min(bounds.width / w, bounds.height / h)
        let fit = CGSize(width: w * scale, height: h * scale)
        return CGRect(x: (bounds.width - fit.width) / 2, y: (bounds.height - fit.height) / 2, width: fit.width, height: fit.height)
    }

    /// Where the picture shows inside the canvas, from its top left.
    var pictureFrame: CGRect {
        let c = canvasFrame
        guard let look = scene?.look else { return CGRect(origin: .zero, size: c.size) }
        return look.pictureRect(in: c.size)
    }

    /// The timeline frame showing now, with a fraction while playing.
    private var now: Double {
        let seconds = playerLayer.player?.currentTime().seconds ?? 0
        return seconds.isFinite ? seconds * fps.value : 0
    }

    private func update() {
        // Before the first layout there is nothing to place.
        guard bounds.width > 1, bounds.height > 1 else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        let c = canvasFrame
        canvas.frame = c
        let short = min(c.width, c.height)
        let look = scene?.look
        let pic = pictureFrame

        gradient.isHidden = look == nil || look?.background.image != nil
        image.isHidden = look?.background.image == nil
        shadowLayer.isHidden = look == nil || (look?.shadow ?? 0) <= 0
        if let look {
            gradient.frame = CGRect(origin: .zero, size: c.size)
            let colors = look.background.cgColors
            gradient.colors = colors.count == 1 ? [colors[0], colors[0]] : colors
            if let path = look.background.image {
                image.frame = CGRect(origin: .zero, size: c.size)
                if backgroundPath != path {
                    backgroundPath = path
                    image.contents = NSImage(contentsOfFile: path)
                }
            }
            let radius = look.radius * short
            picture.cornerRadius = radius
            if look.shadow > 0 {
                let blur = look.shadow * Look.shadowBlur * short
                shadowLayer.frame = pic
                shadowLayer.shadowPath = CGPath(roundedRect: CGRect(origin: .zero, size: pic.size), cornerWidth: radius, cornerHeight: radius, transform: nil)
                shadowLayer.shadowRadius = blur
                // Geometry is flipped: a positive offset drops it down.
                shadowLayer.shadowOffset = CGSize(width: 0, height: blur / 3)
            }
        } else {
            picture.cornerRadius = 0
        }
        picture.frame = pic

        // The camera: the part of the picture on screen, scaled up to fill it.
        let t = now
        let camera = scene?.camera(at: t) ?? .full
        let video = CGRect(x: -camera.x / camera.w * pic.width, y: -camera.y / camera.h * pic.height,
                           width: pic.width / camera.w, height: pic.height / camera.h)
        playerLayer.frame = video
        held.frame = video

        if let blend = scene?.blend(at: t), let frame = frames[blend.frame] {
            held.contents = frame
            held.opacity = Float(blend.alpha)
            held.isHidden = false
        } else {
            held.isHidden = true
        }
        loadHeldFrames()

        cover.frame = CGRect(origin: .zero, size: c.size)
        if let shade = scene?.cover(at: t) {
            cover.backgroundColor = shade.white ? NSColor.white.cgColor : NSColor.black.cgColor
            cover.opacity = Float(shade.alpha)
            cover.isHidden = false
        } else {
            cover.isHidden = true
        }
    }

    /// Decodes the frames dissolves hold from the item playing now, once
    /// per item and set of dissolves.
    private func loadHeldFrames() {
        let blends = scene?.blends ?? []
        guard let item = playerLayer.player?.currentItem else { return }
        if blends.isEmpty { frames = [:]; return }
        guard framesItem !== item || framesBlends != blends else { return }
        framesItem = item
        framesBlends = blends
        loading?.cancel()
        let asset = item.asset
        let wanted = Array(Set(blends.map(\.frame)))
        let fps = fps
        loading = Task { [weak self] in
            let generator = AVAssetImageGenerator(asset: asset)
            generator.requestedTimeToleranceBefore = .zero
            generator.requestedTimeToleranceAfter = .zero
            generator.maximumSize = CGSize(width: 1920, height: 1920)
            var found: [Int: CGImage] = [:]
            for frame in wanted {
                if Task.isCancelled { return }
                if let (image, _) = try? await generator.image(at: CompositionBuilder.time(frame, fps)) {
                    found[frame] = image
                }
            }
            await MainActor.run { self?.frames = found }
        }
    }
}
