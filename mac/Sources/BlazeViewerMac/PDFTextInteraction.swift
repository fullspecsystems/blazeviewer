import AppKit
import Observation
import BlazeCatch
import PDFKit
import BlazeMacFfi
import BlazePDFText

// The generated binding cannot express Rust's Send. The job owns a detached
// Arc<dyn ItemSource + Send + Sync> and only the serial worker calls its methods.
private struct ReadJob: @unchecked Sendable {
    let input: PdfTextInput
}

/// The worker owns its input. PDFKit only sees bytes, never a URL. Keep the
/// Rust buffer alive as long as the immutable data provider might read it.
private func readPage(_ input: PdfTextInput, page: Int) -> PageText? {
    autoreleasepool {
        let bytes = input.pdf_bytes()
        guard !bytes.isEmpty, let ptr = bytes.baseAddress else { return nil }
        let data = Data(bytesNoCopy: UnsafeMutableRawPointer(mutating: ptr), count: bytes.count,
                        deallocator: .custom { [input] _, _ in withExtendedLifetime(input) {} })
        var result: PageText?
        let error = BlazeCatchException {
            guard let doc = PDFDocument(data: data) else { return }
            if doc.isLocked {
                let password = input.pdf_password().toString()
                guard !password.isEmpty, doc.unlock(withPassword: password) else { return }
            }
            result = PageText(document: doc, page: page)
        }
        return error == nil ? result : nil
    }
}

/// PDFKit provides the text layer only. Metal still draws and pans the page.
/// All geometry is in the same top-left physical pixels as the core's pointer.
@MainActor @Observable
final class PDFTextInteraction {
    private struct Key: Equatable {
        let generation: UInt64
        let item: UInt
        let page: UInt32
    }

    @ObservationIgnored private var key: Key?
    @ObservationIgnored private var pending: Timer?
    @ObservationIgnored private weak var handle: AppCoreHandle?
    @ObservationIgnored private let queue: OperationQueue = {
        let queue = OperationQueue()
        queue.maxConcurrentOperationCount = 1
        queue.qualityOfService = .userInitiated
        return queue
    }()
    private var layout: PageText?
    @ObservationIgnored private var selection: (start: Int, end: Int)?
    @ObservationIgnored private(set) var dragging = false
    @ObservationIgnored private var anchor = 0
    @ObservationIgnored private var lastPlacement: PagePlacement?
    @ObservationIgnored private var highlight: CAShapeLayer?

    var documentText: String? { layout?.text }
    var hasSelection: Bool { selection != nil }
    var selectedText: String? {
        guard let selection else { return nil }
        return layout?.selection(selection.start, selection.end)
    }

    /// Called on a presentation change. Reuse one delay while scrubbing so we
    /// never queue parsing work for a whole run of pages the user skipped.
    func update(_ core: AppCoreHandle, immediate: Bool = false) {
        let p = core.pdf_page_key()
        let next = p.valid ? Key(generation: p.generation, item: p.item, page: p.page) : nil
        if next != key {
            key = next
            queue.cancelAllOperations()
            layout = nil
            clear()
            guard next != nil else {
                pending?.invalidate()
                pending = nil
                return
            }
            if let pending {
                pending.fireDate = Date(timeIntervalSinceNow: 0.18)
            } else {
                handle = core
                pending = Timer.scheduledTimer(withTimeInterval: 0.18, repeats: false) { [weak self] _ in
                    MainActor.assumeIsolated {
                        if let core = self?.handle { self?.load(core) }
                    }
                }
            }
        }
        if immediate, pending != nil { load(core) }
    }

    private func load(_ core: AppCoreHandle) {
        pending?.invalidate()
        pending = nil
        guard let key, let input = core.pdf_text_input() else { return }
        let job = ReadJob(input: input)
        queue.addOperation { [weak self] in
            let result = readPage(job.input, page: Int(key.page))
            DispatchQueue.main.async {
                guard let self, self.key == key else { return }
                self.layout = result
            }
        }
    }

    private func placement(_ model: CoreModel) -> PagePlacement? {
        // The native video layer uses the exact same still renderer placement.
        let p = model.videoPlacement()
        guard p.valid, p.w > 0, p.h > 0 else { return nil }
        return PagePlacement(rect: CGRect(x: CGFloat(p.x), y: CGFloat(p.y),
                                          width: CGFloat(p.w), height: CGFloat(p.h)),
                             turns: Int(p.rotation))
    }

    func hit(_ point: CGPoint, model: CoreModel) -> Int? {
        guard let layout, let place = placement(model) else { return nil }
        return layout.hit(point, in: place, backingScale: model.canvasView?.window?.backingScaleFactor ?? 2)
    }

    func begin(at point: CGPoint, model: CoreModel, pan: Bool) -> Bool {
        clear()
        guard !pan, let hit = hit(point, model: model) else { return false }
        anchor = hit
        dragging = true
        return true
    }

    func drag(to point: CGPoint, model: CoreModel) {
        guard dragging, let layout, let place = placement(model) else { return }
        let end = layout.nearest(place.pagePoint(point))
        guard selection?.end != end else { return }
        selection = (anchor, end)
        lastPlacement = nil
        relayout(model)
    }

    func end() { dragging = false }

    func clear() {
        dragging = false
        selection = nil
        lastPlacement = nil
        highlight?.removeFromSuperlayer()
        highlight = nil
    }

    func relayout(_ model: CoreModel) {
        guard let selection, let layout, let canvas = model.canvasView, let layer = canvas.layer,
              let place = placement(model), lastPlacement != place else { return }
        lastPlacement = place
        let scale = canvas.window?.backingScaleFactor ?? 2
        let toLayer = CGAffineTransform(a: 1 / scale, b: 0, c: 0, d: -1 / scale,
                                       tx: 0, ty: canvas.bounds.height)
        let transform = place.transform.concatenating(toLayer)
        let path = CGMutablePath()
        for box in layout.highlights(selection.start, selection.end) {
            path.addRect(box.applying(transform))
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let shape = highlight ?? CAShapeLayer()
        shape.frame = layer.bounds
        shape.contentsScale = scale
        shape.fillColor = NSColor.controlAccentColor.withAlphaComponent(0.32).cgColor
        shape.path = path
        if highlight == nil { layer.addSublayer(shape) }
        highlight = shape
        CATransaction.commit()
    }
}
