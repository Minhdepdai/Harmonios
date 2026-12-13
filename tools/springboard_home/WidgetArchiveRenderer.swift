import Foundation
import SwiftUI
import UIKit
import WidgetKit

// MARK: - ARM64 Swift ABI trampolines (defined in widgetkit_trampolines.S)

@_silgen_name("hm_wk_env_metadata")
private func hm_wk_env_metadata() -> UnsafeRawPointer

@_silgen_name("hm_wk_viewable_entry_metadata")
private func hm_wk_viewable_entry_metadata() -> UnsafeRawPointer

@_silgen_name("hm_wk_validation_options_metadata")
private func hm_wk_validation_options_metadata() -> UnsafeRawPointer

@_silgen_name("hm_wk_validation_options_none")
private func hm_wk_validation_options_none(_ outOptions: UnsafeMutableRawPointer)

@_silgen_name("hm_wk_env_set_widget_metrics")
private func hm_wk_env_set_widget_metrics(_ swiftUIEnvPtr: UnsafeMutableRawPointer, _ chsMetricsRetained: UnsafeMutableRawPointer)

@_silgen_name("hm_wk_env_set_widget")
private func hm_wk_env_set_widget(_ swiftUIEnvPtr: UnsafeMutableRawPointer, _ chsWidgetRetainedOrNull: UnsafeMutableRawPointer?)

@_silgen_name("hm_wk_env_set_shows_background")
private func hm_wk_env_set_shows_background(_ swiftUIEnvPtr: UnsafeMutableRawPointer, _ shows: UInt8)

@_silgen_name("hm_wk_env_set_internal_shows_background")
private func hm_wk_env_set_internal_shows_background(_ swiftUIEnvPtr: UnsafeMutableRawPointer, _ shows: UInt8)

@_silgen_name("hm_wk_env_set_widget_family")
private func hm_wk_env_set_widget_family(_ swiftUIEnvPtr: UnsafeMutableRawPointer, _ chsFamily: Int64)

@_silgen_name("hm_wk_env_set_widget_content_margins")
private func hm_wk_env_set_widget_content_margins(_ swiftUIEnvPtr: UnsafeMutableRawPointer, _ edgeInsetsPtr: UnsafeRawPointer)

@_silgen_name("HMExtractWidgetMetricsInfo")
private func HMExtractWidgetMetricsInfo(
    _ chsWidget: UnsafeMutableRawPointer?,
    _ chsMetrics: UnsafeMutableRawPointer?,
    _ outFamily: UnsafeMutablePointer<Int64>,
    _ outMargins4: UnsafeMutablePointer<Double>,
    _ outCornerRadius: UnsafeMutablePointer<Double>
)

@_silgen_name("hm_wk_collection_get_environment")
private func hm_wk_collection_get_environment(_ outWidgetEnv: UnsafeMutableRawPointer, _ collection: UnsafeMutableRawPointer)

@_silgen_name("hm_wk_widget_env_get_swiftui_at")
private func hm_wk_widget_env_get_swiftui_at(_ outOptEnv: UnsafeMutableRawPointer, _ widgetEnvPtr: UnsafeRawPointer, _ index: Int64)

@_silgen_name("hm_wk_widget_env_pretty_desc")
private func hm_wk_widget_env_pretty_desc(_ outStr16: UnsafeMutableRawPointer, _ widgetEnvPtr: UnsafeRawPointer)

@_silgen_name("hm_wk_widget_env_init_from_swiftui")
private func hm_wk_widget_env_init_from_swiftui(_ outWidgetEnv: UnsafeMutableRawPointer, _ swiftUIEnvPtr: UnsafeRawPointer)

@_silgen_name("hm_wk_timeline_request_alloc_init")
private func hm_wk_timeline_request_alloc_init(
    _ chsWidgetRetained: UnsafeMutableRawPointer,
    _ widgetEnvPtrConsumed: UnsafeMutableRawPointer,
    _ nsFileHandleRetained: UnsafeMutableRawPointer
) -> UnsafeMutableRawPointer?

@_silgen_name("hm_wk_placeholder_request_alloc_init")
private func hm_wk_placeholder_request_alloc_init(
    _ extIdentityRetained: UnsafeMutableRawPointer,
    _ kindLo: UInt64,
    _ kindHi: UInt64,
    _ widgetEnvPtrConsumed: UnsafeMutableRawPointer,
    _ nsFileHandleRetained: UnsafeMutableRawPointer
) -> UnsafeMutableRawPointer?

@_silgen_name("hm_wk_archiver_unarchive_url")
private func hm_wk_archiver_unarchive_url(
    _ urlPtr: UnsafeRawPointer,
    _ validationOptionsPtr: UnsafeRawPointer,
    _ outSwiftError: UnsafeMutablePointer<UnsafeMutableRawPointer?>
) -> UnsafeMutableRawPointer?

@_silgen_name("hm_wk_collection_viewable_entry_at_index")
private func hm_wk_collection_viewable_entry_at_index(
    _ outOptEntry: UnsafeMutableRawPointer,
    _ collection: UnsafeMutableRawPointer,
    _ index: Int64,
    _ swiftUIEnvPtr: UnsafeRawPointer,
    _ emptyKeysArray: UnsafeMutableRawPointer,
    _ outSwiftError: UnsafeMutablePointer<UnsafeMutableRawPointer?>
)

@_silgen_name("hm_wk_entry_get_view")
private func hm_wk_entry_get_view(_ entryPtr: UnsafeRawPointer) -> UnsafeMutableRawPointer?

@_silgen_name("hm_wk_descriptor_fetch_result_widgets")
private func hm_wk_descriptor_fetch_result_widgets(_ fetchResult: UnsafeMutableRawPointer) -> UnsafeMutableRawPointer?

@_silgen_name("hm_wk_register_archivable_decoders")
private func hm_wk_register_archivable_decoders()

@_silgen_name("hm_wk_call_static_void")
private func hm_wk_call_static_void(_ metadataAccessor: UnsafeMutableRawPointer, _ staticMethod: UnsafeMutableRawPointer)

private let registerWidgetKitDecodersOnce: Void = {
    var wrOk = 0
    if let hWR = dlopen("/System/Library/PrivateFrameworks/WidgetRenderer.framework/WidgetRenderer", RTLD_NOW),
       let ma = dlsym(hWR, "$s14WidgetRenderer12ViewDecodersCMa"),
       let fn = dlsym(hWR, "$s14WidgetRenderer12ViewDecodersC018registerArchivablecD0yyFZ") {
        hm_wk_call_static_void(ma, fn)
        wrOk = 1
    }
    var bcOk = 0
    if let hBC = dlopen("/System/Library/PrivateFrameworks/BatteryCenterUI.framework/BatteryCenterUI", RTLD_NOW),
       let fnPtr = dlsym(hBC, "$s15BatteryCenterUI26registerWidgetViewDecodersyyF") {
        typealias VoidFn = @convention(c) () -> Void
        let fn = unsafeBitCast(fnPtr, to: VoidFn.self)
        fn()
        bcOk = 1
    }
    hm_wk_register_archivable_decoders()
    fputs("VPM [WidgetArchiveRenderer] Registered decoders: WidgetRenderer=\(wrOk) BatteryCenterUI=\(bcOk) WidgetKit=8\n", stderr)
}()

// MARK: - Swift ValueWitnessTable helpers (exact runtime size/stride/destroy for resilient structs)

private struct SwiftValueWitnessLayout {
    // Offsets in Swift ARM64 ValueWitnessTable:
    // +0: initializeBufferWithCopyOfBuffer
    // +8: destroy (void (*)(void *object, Metadata *self))
    // +16: initializeWithCopy
    // +24: assignWithCopy
    // +32: initializeWithTake
    // +40: assignWithTake
    // +48: getEnumTagSinglePayload (unsigned (*)(const void *enumAddr, unsigned emptyCases, Metadata *self))
    // +56: storeEnumTagSinglePayload
    // +64: size (size_t)
    // +72: stride (size_t)
    // +80: flags (uint32_t)
    // +84: extraInhabitantCount (uint32_t)
    static func vwt(for metadata: UnsafeRawPointer) -> UnsafeRawPointer {
        return metadata.advanced(by: -8).load(as: UnsafeRawPointer.self)
    }

    static func size(for metadata: UnsafeRawPointer) -> Int {
        return vwt(for: metadata).advanced(by: 64).load(as: Int.self)
    }

    static func alignment(for metadata: UnsafeRawPointer) -> Int {
        let flags = vwt(for: metadata).advanced(by: 80).load(as: UInt32.self)
        return Int(flags & 0xff) + 1
    }

    static func destroy(_ ptr: UnsafeMutableRawPointer, metadata: UnsafeRawPointer) {
        let fnPtr = vwt(for: metadata).advanced(by: 8).load(as: UnsafeRawPointer.self)
        typealias DestroyFn = @convention(c) (UnsafeMutableRawPointer, UnsafeRawPointer) -> Void
        let fn = unsafeBitCast(fnPtr, to: DestroyFn.self)
        fn(ptr, metadata)
    }

    static func getEnumTagSinglePayload(_ ptr: UnsafeRawPointer, emptyCases: UInt32, payloadMetadata: UnsafeRawPointer) -> UInt32 {
        let fnPtr = vwt(for: payloadMetadata).advanced(by: 48).load(as: UnsafeRawPointer.self)
        typealias GetTagFn = @convention(c) (UnsafeRawPointer, UInt32, UnsafeRawPointer) -> UInt32
        let fn = unsafeBitCast(fnPtr, to: GetTagFn.self)
        return fn(ptr, emptyCases, payloadMetadata)
    }
}

private func applyWidgetEnvironment(
    _ env: inout EnvironmentValues,
    chsWidget: AnyObject?,
    chsMetrics: AnyObject?,
    isDark: Bool,
    scale: Double
) {
    env.colorScheme = isDark ? .dark : .light
    env.displayScale = CGFloat(scale > 0 ? scale : 3.0)
    var fam: Int64 = 1
    var m4: [Double] = [16.0, 16.0, 16.0, 16.0]
    var cr: Double = 22.0
    let wPtr = chsWidget.map { Unmanaged.passUnretained($0).toOpaque() }
    let mPtr = chsMetrics.map { Unmanaged.passUnretained($0).toOpaque() }
    m4.withUnsafeMutableBufferPointer { buf in
        HMExtractWidgetMetricsInfo(wPtr, mPtr, &fam, buf.baseAddress!, &cr)
    }
    var insets = EdgeInsets(
        top: CGFloat(m4[0]),
        leading: CGFloat(m4[1]),
        bottom: CGFloat(m4[2]),
        trailing: CGFloat(m4[3])
    )
    withUnsafeMutablePointer(to: &env) { envPtr in
        hm_wk_env_set_shows_background(envPtr, 1)
        hm_wk_env_set_internal_shows_background(envPtr, 1)
        hm_wk_env_set_widget_family(envPtr, fam)
        withUnsafePointer(to: &insets) { insPtr in
            hm_wk_env_set_widget_content_margins(envPtr, insPtr)
        }
        if let m = chsMetrics {
            let retained = Unmanaged.passRetained(m).toOpaque()
            hm_wk_env_set_widget_metrics(envPtr, retained)
        }
        if let w = chsWidget {
            let retained = Unmanaged.passRetained(w).toOpaque()
            hm_wk_env_set_widget(envPtr, retained)
        }
    }
}

private func makeSwiftUIEnvironment(
    chsWidget: AnyObject?,
    chsMetrics: AnyObject?,
    isDark: Bool,
    scale: Double
) -> EnvironmentValues {
    var env = EnvironmentValues()
    applyWidgetEnvironment(&env, chsWidget: chsWidget, chsMetrics: chsMetrics, isDark: isDark, scale: scale)
    return env
}

// MARK: - C-callable entry points for HarmoniosHome (main.m)

/// Creates a real WidgetKit.TimelineRequest for HostToExtensionXPCInterface.
/// Returns a +1 retained ObjC object (caller uses __bridge_transfer).
@_cdecl("HMWidgetCreateTimelineRequest")
public func HMWidgetCreateTimelineRequest(
    _ chsWidgetPtr: UnsafeMutableRawPointer?,
    _ chsMetricsPtr: UnsafeMutableRawPointer?,
    _ fileHandlePtr: UnsafeMutableRawPointer?,
    _ isDark: Bool,
    _ scale: Double
) -> UnsafeMutableRawPointer? {
    guard let chsWidgetPtr, let fileHandlePtr else { return nil }
    let chsWidget = Unmanaged<AnyObject>.fromOpaque(chsWidgetPtr).takeUnretainedValue()
    let chsMetrics = chsMetricsPtr.map { Unmanaged<AnyObject>.fromOpaque($0).takeUnretainedValue() }
    let fileHandle = Unmanaged<FileHandle>.fromOpaque(fileHandlePtr).takeUnretainedValue()

    let swiftUIEnv = makeSwiftUIEnvironment(
        chsWidget: chsWidget,
        chsMetrics: chsMetrics,
        isDark: isDark,
        scale: scale
    )
    let wkEnvMeta = hm_wk_env_metadata()
    let wkEnvSize = max(SwiftValueWitnessLayout.size(for: wkEnvMeta), 16)
    let wkEnvAlign = max(SwiftValueWitnessLayout.alignment(for: wkEnvMeta), 8)
    let wkEnvBuf = UnsafeMutableRawPointer.allocate(byteCount: wkEnvSize, alignment: wkEnvAlign)
    defer { wkEnvBuf.deallocate() }

    let envBox = UnsafeMutablePointer<EnvironmentValues>.allocate(capacity: 1)
    envBox.initialize(to: swiftUIEnv)
    hm_wk_widget_env_init_from_swiftui(wkEnvBuf, envBox)
    // WidgetEnvironment.init(from:) consumes (+1 @owned) the EnvironmentValues
    // parameter; do NOT deinitialize envBox, only free its raw storage.
    envBox.deallocate()

    let retainedWidget = Unmanaged.passRetained(chsWidget).toOpaque()
    let retainedHandle = Unmanaged.passRetained(fileHandle).toOpaque()
    return hm_wk_timeline_request_alloc_init(retainedWidget, wkEnvBuf, retainedHandle)
}

/// Creates a real WidgetKit.PlaceholderRequest for HostToExtensionXPCInterface.
/// Returns a +1 retained ObjC object (caller uses __bridge_transfer).
@_cdecl("HMWidgetCreatePlaceholderRequest")
public func HMWidgetCreatePlaceholderRequest(
    _ extIdentityPtr: UnsafeMutableRawPointer?,
    _ kindCStr: UnsafePointer<CChar>?,
    _ chsMetricsPtr: UnsafeMutableRawPointer?,
    _ fileHandlePtr: UnsafeMutableRawPointer?,
    _ isDark: Bool,
    _ scale: Double
) -> UnsafeMutableRawPointer? {
    guard let extIdentityPtr, let kindCStr, let fileHandlePtr else { return nil }
    let extIdentity = Unmanaged<AnyObject>.fromOpaque(extIdentityPtr).takeUnretainedValue()
    let chsMetrics = chsMetricsPtr.map { Unmanaged<AnyObject>.fromOpaque($0).takeUnretainedValue() }
    let fileHandle = Unmanaged<FileHandle>.fromOpaque(fileHandlePtr).takeUnretainedValue()
    let kind = String(cString: kindCStr)

    let swiftUIEnv = makeSwiftUIEnvironment(
        chsWidget: nil,
        chsMetrics: chsMetrics,
        isDark: isDark,
        scale: scale
    )
    let wkEnvMeta = hm_wk_env_metadata()
    let wkEnvSize = max(SwiftValueWitnessLayout.size(for: wkEnvMeta), 16)
    let wkEnvAlign = max(SwiftValueWitnessLayout.alignment(for: wkEnvMeta), 8)
    let wkEnvBuf = UnsafeMutableRawPointer.allocate(byteCount: wkEnvSize, alignment: wkEnvAlign)
    defer { wkEnvBuf.deallocate() }

    let envBox = UnsafeMutablePointer<EnvironmentValues>.allocate(capacity: 1)
    envBox.initialize(to: swiftUIEnv)
    hm_wk_widget_env_init_from_swiftui(wkEnvBuf, envBox)
    envBox.deallocate()

    // Pass Swift String (16-byte owned value) as two UInt64 words (x1, x2).
    let kindBox = UnsafeMutablePointer<String>.allocate(capacity: 1)
    kindBox.initialize(to: kind)
    let (kLo, kHi): (UInt64, UInt64) = withUnsafeBytes(of: kindBox.pointee) { raw in
        let p = raw.bindMemory(to: UInt64.self)
        return (p[0], p[1])
    }
    // Do NOT deinitialize kindBox (ownership moved to callee); just deallocate raw slot.
    kindBox.deallocate()

    let retainedIdentity = Unmanaged.passRetained(extIdentity).toOpaque()
    let retainedHandle = Unmanaged.passRetained(fileHandle).toOpaque()
    return hm_wk_placeholder_request_alloc_init(retainedIdentity, kLo, kHi, wkEnvBuf, retainedHandle)
}

/// Extracts NSArray<CHSWidgetDescriptor *> from a WidgetKit.DescriptorFetchResult.
/// Returns a +1 retained NSArray (caller uses __bridge_transfer).
@_cdecl("HMWidgetUnpackDescriptorFetchResult")
public func HMWidgetUnpackDescriptorFetchResult(_ fetchResultPtr: UnsafeMutableRawPointer?) -> UnsafeMutableRawPointer? {
    guard let fetchResultPtr else { return nil }
    guard let rawArr = hm_wk_descriptor_fetch_result_widgets(fetchResultPtr) else { return nil }
    let swiftArr: [AnyObject] = unsafeBitCast(rawArr, to: [AnyObject].self)
    let nsArr = swiftArr as NSArray
    return Unmanaged.passRetained(nsArr).toOpaque()
}

/// Unarchives a real Apple WidgetKit WidgetArchiver archive file using
/// WidgetKit.WidgetArchiver.unarchive(from:validationOptions:.none), extracts
/// the real SwiftUI.AnyView from ViewableTimelineEntry, and wraps it in a real
/// SwiftUI UIHostingController.
/// Returns a +1 retained UIViewController (caller uses __bridge_transfer).
@_cdecl("HMWidgetCreateHostingControllerFromArchive")
public func HMWidgetCreateHostingControllerFromArchive(
    _ archivePathCStr: UnsafePointer<CChar>?,
    _ chsWidgetPtr: UnsafeMutableRawPointer?,
    _ chsMetricsPtr: UnsafeMutableRawPointer?,
    _ isDark: Bool,
    _ scale: Double
) -> UnsafeMutableRawPointer? {
    guard let archivePathCStr else { return nil }
    _ = registerWidgetKitDecodersOnce
    let path = String(cString: archivePathCStr)
    let url = URL(fileURLWithPath: path)
    let chsWidget = chsWidgetPtr.map { Unmanaged<AnyObject>.fromOpaque($0).takeUnretainedValue() }
    let chsMetrics = chsMetricsPtr.map { Unmanaged<AnyObject>.fromOpaque($0).takeUnretainedValue() }

    // 1. Construct WidgetArchiver.ValidationOptions.none
    let valMeta = hm_wk_validation_options_metadata()
    let valSize = max(SwiftValueWitnessLayout.size(for: valMeta), 32)
    let valAlign = max(SwiftValueWitnessLayout.alignment(for: valMeta), 8)
    let valBuf = UnsafeMutableRawPointer.allocate(byteCount: valSize, alignment: valAlign)
    defer {
        SwiftValueWitnessLayout.destroy(valBuf, metadata: valMeta)
        valBuf.deallocate()
    }
    hm_wk_validation_options_none(valBuf)

    // 2. Call WidgetKit.WidgetArchiver.unarchive(from: url, validationOptions: .none)
    var unarchiveErr: UnsafeMutableRawPointer? = nil
    var urlCopy = url
    let collectionPtr: UnsafeMutableRawPointer? = withUnsafePointer(to: &urlCopy) { uPtr in
        hm_wk_archiver_unarchive_url(uPtr, valBuf, &unarchiveErr)
    }
    if let errPtr = unarchiveErr {
        let errObj = unsafeBitCast(errPtr, to: Error.self)
        fputs("VPM [WidgetArchiveRenderer] WidgetArchiver.unarchive failed for \(path): \(errObj)\n", stderr)
        return nil
    }
    guard let collectionPtr else {
        fputs("VPM [WidgetArchiveRenderer] WidgetArchiver.unarchive returned nil for \(path)\n", stderr)
        return nil
    }
    let collectionObj = Unmanaged<AnyObject>.fromOpaque(collectionPtr).takeRetainedValue()

    // 3. Extract the exact archived SwiftUI.EnvironmentValues from collection.environment
    //    (falling back to our constructed SwiftUI.EnvironmentValues if empty).
    var swiftUIEnv = makeSwiftUIEnvironment(
        chsWidget: chsWidget,
        chsMetrics: chsMetrics,
        isDark: isDark,
        scale: scale
    )
    let wkEnvMeta = hm_wk_env_metadata()
    let wkEnvSize = max(SwiftValueWitnessLayout.size(for: wkEnvMeta), 16)
    let wkEnvAlign = max(SwiftValueWitnessLayout.alignment(for: wkEnvMeta), 8)
    let colEnvBuf = UnsafeMutableRawPointer.allocate(byteCount: wkEnvSize, alignment: wkEnvAlign)
    hm_wk_collection_get_environment(colEnvBuf, Unmanaged.passUnretained(collectionObj).toOpaque())
    defer {
        SwiftValueWitnessLayout.destroy(colEnvBuf, metadata: wkEnvMeta)
        colEnvBuf.deallocate()
    }
    let optEnvBox = UnsafeMutablePointer<EnvironmentValues?>.allocate(capacity: 1)
    hm_wk_widget_env_get_swiftui_at(optEnvBox, colEnvBuf, 0)
    if let archivedEnv = optEnvBox.move() {
        swiftUIEnv = archivedEnv
    }
    optEnvBox.deallocate()
    let entryMeta = hm_wk_viewable_entry_metadata()
    let entrySize = max(SwiftValueWitnessLayout.size(for: entryMeta), 32)
    let entryAlign = max(SwiftValueWitnessLayout.alignment(for: entryMeta), 8)
    // Reserve extra bytes for Optional<ViewableTimelineEntry> tag if no extra inhabitants.
    let optEntryBuf = UnsafeMutableRawPointer.allocate(byteCount: entrySize + 16, alignment: entryAlign)
    optEntryBuf.initializeMemory(as: UInt8.self, repeating: 0, count: entrySize + 16)
    defer { optEntryBuf.deallocate() }

    let emptyKeys: [AnyKeyPath] = []
    let emptyKeysRaw = unsafeBitCast(emptyKeys, to: UnsafeMutableRawPointer.self)
    var entryErr: UnsafeMutableRawPointer? = nil
    var envCopy = swiftUIEnv
    withUnsafePointer(to: &envCopy) { ePtr in
        hm_wk_collection_viewable_entry_at_index(
            optEntryBuf,
            Unmanaged.passUnretained(collectionObj).toOpaque(),
            0,
            ePtr,
            emptyKeysRaw,
            &entryErr
        )
    }
    if let errPtr = entryErr {
        let errObj = unsafeBitCast(errPtr, to: Error.self)
        fputs("VPM [WidgetArchiveRenderer] viewableEntry(for:0) failed for \(path): \(errObj)\n", stderr)
        return nil
    }

    // Check Optional tag (0 == .some, 1 == .none).
    let tag = SwiftValueWitnessLayout.getEnumTagSinglePayload(optEntryBuf, emptyCases: 1, payloadMetadata: entryMeta)
    if tag != 0 {
        fputs("VPM [WidgetArchiveRenderer] viewableEntry(for:0) returned nil for \(path)\n", stderr)
        return nil
    }
    defer { SwiftValueWitnessLayout.destroy(optEntryBuf, metadata: entryMeta) }

    // 4. Extract SwiftUI.AnyView from ViewableTimelineEntry.view
    guard let anyViewStorage = hm_wk_entry_get_view(optEntryBuf) else {
        fputs("VPM [WidgetArchiveRenderer] ViewableTimelineEntry.view returned nil for \(path)\n", stderr)
        return nil
    }
    let anyView: AnyView = unsafeBitCast(anyViewStorage, to: AnyView.self)

    // 5. Wrap in real SwiftUI UIHostingController with dark translucent card backdrop,
    //    exact CHSWidgetMetrics + widgetFamily + widgetContentMargins + showsWidgetBackground
    //    injected into the live SwiftUI environment, and continuous cornerRadius from CHSWidgetMetrics.
    var famOut: Int64 = 1
    var m4Out: [Double] = [16.0, 16.0, 16.0, 16.0]
    var crOut: Double = 22.0
    let wRaw = chsWidget.map { Unmanaged.passUnretained($0).toOpaque() }
    let mRaw = chsMetrics.map { Unmanaged.passUnretained($0).toOpaque() }
    m4Out.withUnsafeMutableBufferPointer { buf in
        HMExtractWidgetMetricsInfo(wRaw, mRaw, &famOut, buf.baseAddress!, &crOut)
    }
    let cornerRadius = CGFloat(crOut)
    let margins = swiftUIEnv.widgetContentMargins
    let showsBg = swiftUIEnv.showsWidgetContainerBackground
    let fam = swiftUIEnv.widgetFamily
    fputs("VPM [WidgetArchiveRenderer] env for \(url.lastPathComponent): fam=\(fam) showsBg=\(showsBg) margins=(t:\(margins.top),l:\(margins.leading),b:\(margins.bottom),r:\(margins.trailing)) extracted=(\(m4Out[0]),\(m4Out[1])) cr=\(cornerRadius)\n", stderr)
    let contentInsets = EdgeInsets(
        top: CGFloat(m4Out[0]),
        leading: CGFloat(m4Out[1]),
        bottom: CGFloat(m4Out[2]),
        trailing: CGFloat(m4Out[3])
    )
    let retainedMetrics = chsMetrics.map { Unmanaged.passRetained($0) }
    let root = ZStack {
        Color(white: 0.08, opacity: 0.62)
            .ignoresSafeArea()
        anyView
            .safeAreaPadding(contentInsets)
    }
    .transformEnvironment(\.self) { env in
        applyWidgetEnvironment(&env, chsWidget: chsWidget, chsMetrics: chsMetrics, isDark: isDark, scale: scale)
    }
    .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
    _ = retainedMetrics
    let hc = UIHostingController(rootView: root)
    if #available(iOS 16.4, *) {
        hc.safeAreaRegions = []
    }
    hc.view.backgroundColor = .clear
    hc.view.clipsToBounds = true
    fputs("VPM [WidgetArchiveRenderer] Unarchived real Apple SwiftUI widget from \(path) -> UIHostingController \(hc)\n", stderr)
    return Unmanaged.passRetained(hc).toOpaque()
}
