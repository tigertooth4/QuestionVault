import Foundation
import SwiftUI
import PhotosUI
import PDFKit
import UniformTypeIdentifiers

/// 导入题目 lite（v0.48.0）：拍照 / 相册多选 / ≤100 页 PDF。
/// PDF 由 Swift 侧 PDFKit 逐页渲染成 PNG（core 的 poppler 拆页是桌面端方案，iOS 不可用），
/// 统一以 Images 输入进 core 导入管线（云端 OCR → 结构化 → 语义查重 → 待入库）。
struct ImportView: View {

    @StateObject private var store = ImportStore.shared

    @State private var source = "试卷"
    @State private var sourceDetail = ""
    @State private var screenExercises = true
    @State private var skipExamples = false
    @State private var pickedPhotos: [PhotosPickerItem] = []
    @State private var showCamera = false
    @State private var showInbox = false
    @State private var preparing = false

    var body: some View {
        List {
            Section {
                Picker("题目来源", selection: $source) {
                    ForEach(["教科书", "习题集", "试卷", "网络资源", "竞赛", "考研真题", "自拟题目", "其它"], id: \.self) {
                        Text($0).tag($0)
                    }
                }
                if source != "其它" {
                    TextField("来源说明（如：2025 期末试卷）", text: $sourceDetail)
                        .autocapitalization(.none)
                }
                Toggle("智能筛选习题页", isOn: $screenExercises)
                Toggle("不导入例题", isOn: $skipExamples)
            } header: {
                Text("来源")
            } footer: {
                Text("导入走云端转写与结构化，需要先在「设置」里配置大模型与 OCR")
            }

            Section {
                Button {
                    showCamera = true
                } label: {
                    Label("拍照导入", systemImage: "camera")
                }
                .disabled(store.running || preparing)

                PhotosPicker(
                    selection: $pickedPhotos,
                    maxSelectionCount: 50,
                    matching: .images
                ) {
                    Label("从相册选择（可多选）", systemImage: "photo.on.rectangle")
                }
                .disabled(store.running || preparing)
                .onChange(of: pickedPhotos.count) { _ in
                    guard !pickedPhotos.isEmpty else { return }
                    let captured = pickedPhotos
                    pickedPhotos = []   // 重置，允许下次选同样数量也能触发
                    startImportFromPhotos(captured)
                }

                Button {
                    pickPDF()
                } label: {
                    Label("导入 PDF（不超过 100 页）", systemImage: "doc.richtext")
                }
                .disabled(store.running || preparing)
            } header: {
                Text("导入方式")
            }

            if store.running || preparing {
                Section {
                    VStack(alignment: .leading, spacing: 6) {
                        ProgressView(value: store.total > 0 ? Double(store.current) / Double(store.total) : 0)
                        HStack {
                            Text(store.phase)
                            if store.total > 0 { Text("\(store.current)/\(store.total)") }
                        }
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        if !store.message.isEmpty {
                            Text(store.message)
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                                .lineLimit(2)
                        }
                    }
                    if store.running {
                        Button("中断导入", role: .destructive) { store.cancel() }
                    }
                }
            }

            if let banner = store.banner {
                Section {
                    Text(banner).font(.footnote).foregroundStyle(.secondary)
                }
            }

            Section {
                Button {
                    showInbox = true
                } label: {
                    HStack {
                        Label("待入库队列", systemImage: "tray.and.arrow.down")
                        Spacer()
                        if !store.inboxItems.isEmpty {
                            Text("\(store.inboxItems.count)")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        }
                        Image(systemName: "chevron.right")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle("导入题目")
        .onAppear { store.loadInbox() }
        .sheet(isPresented: $showCamera) {
            CameraPicker { image in
                if let image { startImportFromImages([image]) }
            }
        }
        .sheet(isPresented: $showPdfPicker) {
            PDFPicker { url in
                showPdfPicker = false
                guard let url else { return }
                renderPDFAndStart(url)
            }
        }
        .sheet(isPresented: $showInbox) {
            NavigationStack {
                InboxView()
            }
        }
    }

    // MARK: 相册图片

    private func startImportFromPhotos(_ items: [PhotosPickerItem]) {
        preparing = true
        Task.detached {
            var images: [UIImage] = []
            for item in items {
                if let data = try? await item.loadTransferable(type: Data.self),
                   let img = UIImage(data: data) {
                    images.append(img)
                }
            }
            let paths = writePages(images)
            await MainActor.run { preparing = false }
            guard !paths.isEmpty else {
                await MainActor.run { store.banner = "图片读取失败" }
                return
            }
            await MainActor.run {
                store.start(images: paths, source: source, sourceDetail: sourceDetail.trimmingCharacters(in: .whitespaces), screenExercises: screenExercises, skipExamples: skipExamples)
            }
        }
    }

    private func startImportFromImages(_ images: [UIImage]) {
        preparing = true
        Task.detached {
            let paths = writePages(images)
            await MainActor.run { preparing = false }
            guard !paths.isEmpty else {
                await MainActor.run { store.banner = "图片保存失败" }
                return
            }
            await MainActor.run {
                store.start(images: paths, source: source, sourceDetail: sourceDetail.trimmingCharacters(in: .whitespaces), screenExercises: false, skipExamples: skipExamples)
            }
        }
    }

    /// 把图片按顺序写成 page-001.png … 放进本次导入的临时目录。
    private func writePages(_ images: [UIImage]) -> [String] {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("qv-import-\(UUID().uuidString.prefix(8))", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        var paths: [String] = []
        for (i, img) in images.enumerated() {
            let url = dir.appendingPathComponent(String(format: "page-%03d.png", i + 1))
            let data = img.pngData()
            try? data?.write(to: url)
            paths.append(url.path)
        }
        return paths.filter { FileManager.default.fileExists(atPath: $0) }
    }

    // MARK: PDF（UIDocumentPicker 无 SwiftUI 原生封装，用 UIViewControllerRepresentable + sheet）

    private func pickPDF() {
        showPdfPicker = true
    }

    @State private var showPdfPicker = false

    /// PDFKit 逐页渲染成 PNG；>100 页拒绝。渲染完成直接启动导入。
    private func renderPDFAndStart(_ url: URL) {
        preparing = true
        store.banner = nil
        Task.detached {
            defer { Task { @MainActor in self.preparing = false } }
            guard let doc = PDFDocument(url: url) else {
                await MainActor.run { store.banner = "PDF 打开失败" }
                return
            }
            let pageCount = doc.pageCount
            guard pageCount >= 1 else {
                await MainActor.run { store.banner = "PDF 没有页面" }
                return
            }
            guard pageCount <= 100 else {
                await MainActor.run { store.banner = "PDF 共 \(pageCount) 页，超过 lite 版 100 页上限" }
                return
            }
            let dir = FileManager.default.temporaryDirectory
                .appendingPathComponent("qv-import-\(UUID().uuidString.prefix(8))", isDirectory: true)
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            var paths: [String] = []
            let scale: CGFloat = 2.0
            for i in 0..<pageCount {
                guard let page = doc.page(at: i) else { continue }
                let bounds = page.bounds(for: .mediaBox)
                let size = CGSize(width: bounds.width * scale, height: bounds.height * scale)
                let renderer = UIGraphicsImageRenderer(size: size)
                let img = renderer.image { ctx in
                    UIColor.white.setFill()
                    ctx.fill(CGRect(origin: .zero, size: size))
                    ctx.cgContext.saveGState()
                    ctx.cgContext.scaleBy(x: scale, y: scale)
                    page.draw(with: .mediaBox, to: ctx.cgContext)
                    ctx.cgContext.restoreGState()
                }
                let out = dir.appendingPathComponent(String(format: "page-%03d.png", i + 1))
                if let data = img.pngData() {
                    try? data.write(to: out)
                    paths.append(out.path)
                }
            }
            guard !paths.isEmpty else {
                await MainActor.run { store.banner = "PDF 渲染失败" }
                return
            }
            await MainActor.run {
                store.start(images: paths, source: source, sourceDetail: sourceDetail.trimmingCharacters(in: .whitespaces), screenExercises: screenExercises, skipExamples: skipExamples)
            }
        }
    }
}

/// UIDocumentPickerViewController 的 SwiftUI 封装（只选 PDF，单选，拷贝进临时目录）。
private struct PDFPicker: UIViewControllerRepresentable {
    let onPick: (URL?) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(onPick: onPick) }

    func makeUIViewController(context: Context) -> UIDocumentPickerViewController {
        let vc = UIDocumentPickerViewController(forOpeningContentTypes: [.pdf], asCopy: true)
        vc.delegate = context.coordinator
        return vc
    }

    func updateUIViewController(_ uiViewController: UIDocumentPickerViewController, context: Context) {}

    final class Coordinator: NSObject, UIDocumentPickerDelegate {
        let onPick: (URL?) -> Void
        init(onPick: @escaping (URL?) -> Void) { self.onPick = onPick }
        func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
            onPick(urls.first)
        }
        func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
            onPick(nil)
        }
    }
}

/// 相机拍摄（UIImagePickerController 封装；模拟器/无相机设备不可用）。
private struct CameraPicker: UIViewControllerRepresentable {
    let onPick: (UIImage?) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(onPick: onPick) }

    func makeUIViewController(context: Context) -> UIImagePickerController {
        let vc = UIImagePickerController()
        vc.sourceType = UIImagePickerController.isSourceTypeAvailable(.camera) ? .camera : .photoLibrary
        vc.delegate = context.coordinator
        return vc
    }

    func updateUIViewController(_ uiViewController: UIImagePickerController, context: Context) {}

    final class Coordinator: NSObject, UIImagePickerControllerDelegate, UINavigationControllerDelegate {
        let onPick: (UIImage?) -> Void
        init(onPick: @escaping (UIImage?) -> Void) { self.onPick = onPick }
        func imagePickerController(
            _ picker: UIImagePickerController,
            didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]
        ) {
            picker.dismiss(animated: true)
            onPick(info[.originalImage] as? UIImage)
        }
        func imagePickerControllerDidCancel(_ picker: UIImagePickerController) {
            picker.dismiss(animated: true)
            onPick(nil)
        }
    }
}
