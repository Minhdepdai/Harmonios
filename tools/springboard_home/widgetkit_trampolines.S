// Exact ARM64 Swift ABI trampolines for iOS 27 WidgetKit.framework SPI.
// Every symbol below is verified present in iPhoneOS27.0.sdk WidgetKit.tbd.
//
// ARM64 Swift calling convention notes:
//   - x20: swiftself (instance / inout struct / metatype for static methods)
//   - x21: swifterror (in/out Swift Error pointer; must be 0 on entry)
//   - x8 : indirect return buffer for resilient structs / Optional<resilient>
//   - x0..x7: normal parameters (resilient structs passed by pointer; AnyView is 8-byte frozen in x0)

.text
.p2align 2

// void *hm_wk_env_metadata(void)
.globl _hm_wk_env_metadata
_hm_wk_env_metadata:
    mov x0, #0
    b _$s9WidgetKit0A11EnvironmentVMa

// void *hm_wk_viewable_entry_metadata(void)
.globl _hm_wk_viewable_entry_metadata
_hm_wk_viewable_entry_metadata:
    mov x0, #0
    b _$s9WidgetKit21ViewableTimelineEntryVMa

// void *hm_wk_validation_options_metadata(void)
.globl _hm_wk_validation_options_metadata
_hm_wk_validation_options_metadata:
    mov x0, #0
    b _$s9WidgetKit0A8ArchiverC17ValidationOptionsVMa

// void hm_wk_validation_options_none(void *outOptions)
.globl _hm_wk_validation_options_none
_hm_wk_validation_options_none:
    mov x8, x0
    b _$s9WidgetKit0A8ArchiverC17ValidationOptionsV4noneAEvgZ

// void hm_wk_env_set_widget_metrics(void *swiftUIEnvPtr, void *chsMetricsRetained)
.globl _hm_wk_env_set_widget_metrics
_hm_wk_env_set_widget_metrics:
    stp x20, x19, [sp, #-32]!
    stp x29, x30, [sp, #16]
    add x29, sp, #16
    mov x20, x0
    mov x0, x1
    bl _$s7SwiftUI17EnvironmentValuesV9WidgetKitE14_widgetMetricsSo09CHSWidgetH0Cvs
    ldp x29, x30, [sp, #16]
    ldp x20, x19, [sp], #32
    ret

// void hm_wk_env_set_widget(void *swiftUIEnvPtr, void *chsWidgetRetainedOrNull)
.globl _hm_wk_env_set_widget
_hm_wk_env_set_widget:
    stp x20, x19, [sp, #-32]!
    stp x29, x30, [sp, #16]
    add x29, sp, #16
    mov x20, x0
    mov x0, x1
    bl _$s7SwiftUI17EnvironmentValuesV9WidgetKitE6widgetSo9CHSWidgetCSgvs
    ldp x29, x30, [sp, #16]
    ldp x20, x19, [sp], #32
    ret

// void hm_wk_env_set_shows_background(void *swiftUIEnvPtr, uint8_t shows)
.globl _hm_wk_env_set_shows_background
_hm_wk_env_set_shows_background:
    stp x20, x19, [sp, #-32]!
    stp x29, x30, [sp, #16]
    add x29, sp, #16
    mov x20, x0
    and w0, w1, #1
    bl _$s7SwiftUI17EnvironmentValuesV9WidgetKitE05showsE10BackgroundSbvs
    ldp x29, x30, [sp, #16]
    ldp x20, x19, [sp], #32
    ret

// void hm_wk_env_set_internal_shows_background(void *swiftUIEnvPtr, uint8_t shows)
.globl _hm_wk_env_set_internal_shows_background
_hm_wk_env_set_internal_shows_background:
    stp x20, x19, [sp, #-32]!
    stp x29, x30, [sp, #16]
    add x29, sp, #16
    mov x20, x0
    and w0, w1, #1
    bl _$s7SwiftUI17EnvironmentValuesV9WidgetKitE06_showsE10BackgroundSbvs
    ldp x29, x30, [sp, #16]
    ldp x20, x19, [sp], #32
    ret

// void hm_wk_env_set_widget_family(void *swiftUIEnvPtr, int64_t chsFamily)
// Constructs resilient WidgetKit.InternalWidgetFamily via its exported enum case
// tag + ValueWitnessTable.destructiveInjectEnumTag (+104), matching swiftc ABI.
.globl _hm_wk_env_set_widget_family
_hm_wk_env_set_widget_family:
    sub sp, sp, #64
    stp x22, x21, [sp, #16]
    stp x20, x19, [sp, #32]
    stp x29, x30, [sp, #48]
    add x29, sp, #48
    mov x19, x0
    cmp x1, #2
    b.eq 2f
    cmp x1, #3
    b.eq 3f
    cmp x1, #4
    b.eq 4f
    adrp x0, _$s9WidgetKit08InternalA6FamilyO11systemSmallyA2CmFWC@GOTPAGE
    ldr x0, [x0, _$s9WidgetKit08InternalA6FamilyO11systemSmallyA2CmFWC@GOTPAGEOFF]
    b 5f
2:
    adrp x0, _$s9WidgetKit08InternalA6FamilyO12systemMediumyA2CmFWC@GOTPAGE
    ldr x0, [x0, _$s9WidgetKit08InternalA6FamilyO12systemMediumyA2CmFWC@GOTPAGEOFF]
    b 5f
3:
    adrp x0, _$s9WidgetKit08InternalA6FamilyO11systemLargeyA2CmFWC@GOTPAGE
    ldr x0, [x0, _$s9WidgetKit08InternalA6FamilyO11systemLargeyA2CmFWC@GOTPAGEOFF]
    b 5f
4:
    adrp x0, _$s9WidgetKit08InternalA6FamilyO16systemExtraLargeyA2CmFWC@GOTPAGE
    ldr x0, [x0, _$s9WidgetKit08InternalA6FamilyO16systemExtraLargeyA2CmFWC@GOTPAGEOFF]
5:
    ldr w21, [x0]
    stp xzr, xzr, [sp]
    mov x0, #0
    bl _$s9WidgetKit08InternalA6FamilyOMa
    mov x2, x0
    ldur x8, [x0, #-8]
    ldr x3, [x8, #104]
    mov x0, sp
    mov w1, w21
    blr x3
    mov x20, x19
    mov x0, sp
    bl _$s7SwiftUI17EnvironmentValuesV9WidgetKitE13_widgetFamilyAD08InternaleH0Ovs
    ldp x29, x30, [sp, #48]
    ldp x20, x19, [sp, #32]
    ldp x22, x21, [sp, #16]
    add sp, sp, #64
    ret

// void hm_wk_env_set_widget_content_margins(void *swiftUIEnvPtr, const void *edgeInsets32)
.globl _hm_wk_env_set_widget_content_margins
_hm_wk_env_set_widget_content_margins:
    stp x22, x21, [sp, #-48]!
    stp x20, x19, [sp, #16]
    stp x29, x30, [sp, #32]
    add x29, sp, #32
    mov x21, x0
    mov x22, x1
    mov x0, #0
    bl _$s7SwiftUI17EnvironmentValuesV9WidgetKitE0E17ContentMarginsKeyVMa
    mov x19, x0
    adrp x0, _$s7SwiftUI17EnvironmentValuesV9WidgetKitE0E17ContentMarginsKeyVAA0cI0ADMc@GOTPAGE
    ldr x0, [x0, _$s7SwiftUI17EnvironmentValuesV9WidgetKitE0E17ContentMarginsKeyVAA0cI0ADMc@GOTPAGEOFF]
    mov x1, x19
    mov x2, #0
    bl _swift_getWitnessTable
    mov x3, x0
    mov x20, x21
    mov x0, x22
    mov x1, x19
    mov x2, x19
    bl _$s7SwiftUI17EnvironmentValuesVy5ValueQzxmcAA0C3KeyRzluis
    ldp x29, x30, [sp, #32]
    ldp x20, x19, [sp, #16]
    ldp x22, x21, [sp], #48
    ret

// void hm_wk_collection_get_environment(void *outWidgetEnv, void *collection)
.globl _hm_wk_collection_get_environment
_hm_wk_collection_get_environment:
    stp x20, x19, [sp, #-32]!
    stp x29, x30, [sp, #16]
    add x29, sp, #16
    mov x8, x0
    mov x20, x1
    bl _$s9WidgetKit31_TimelineArchivedViewCollectionC11environmentAA0A11EnvironmentVvgTj
    ldp x29, x30, [sp, #16]
    ldp x20, x19, [sp], #32
    ret

// void hm_wk_widget_env_get_swiftui_at(void *outOptEnv, const void *widgetEnvPtr, int64_t index)
.globl _hm_wk_widget_env_get_swiftui_at
_hm_wk_widget_env_get_swiftui_at:
    stp x20, x19, [sp, #-32]!
    stp x29, x30, [sp, #16]
    add x29, sp, #16
    mov x8, x0
    mov x20, x1
    mov x0, x2
    bl _$s9WidgetKit0A11EnvironmentV17environmentValues2at7SwiftUI0cE0VSgSi_tF
    ldp x29, x30, [sp, #16]
    ldp x20, x19, [sp], #32
    ret

// void hm_wk_widget_env_pretty_desc(void *outStr16, const void *widgetEnvPtr)
.globl _hm_wk_widget_env_pretty_desc
_hm_wk_widget_env_pretty_desc:
    stp x20, x19, [sp, #-32]!
    stp x29, x30, [sp, #16]
    add x29, sp, #16
    mov x19, x0
    mov x20, x1
    bl _$s9WidgetKit0A11EnvironmentV24prettyPrintedDescriptionSSvg
    stp x0, x1, [x19]
    ldp x29, x30, [sp, #16]
    ldp x20, x19, [sp], #32
    ret

// void *hm_wk_env_get_content_layers(const void *swiftUIEnvPtr)
.globl _hm_wk_env_get_content_layers
_hm_wk_env_get_content_layers:
    stp x20, x19, [sp, #-32]!
    stp x29, x30, [sp, #16]
    add x29, sp, #16
    mov x20, x0
    bl _$s7SwiftUI17EnvironmentValuesV9WidgetKitE05showsE13ContentLayersSayAD0eH5LayerOGvg
    ldp x29, x30, [sp, #16]
    ldp x20, x19, [sp], #32
    ret

// void hm_wk_widget_env_init_from_swiftui(void *outWidgetEnv, const void *swiftUIEnvPtr)
.globl _hm_wk_widget_env_init_from_swiftui
_hm_wk_widget_env_init_from_swiftui:
    mov x8, x0
    mov x0, x1
    b _$s9WidgetKit0A11EnvironmentV4fromAC7SwiftUI0C6ValuesV_tcfC

// void *hm_wk_timeline_request_alloc_init(void *chsWidgetRetained, void *widgetEnvPtrConsumed, void *nsFileHandleRetained)
.globl _hm_wk_timeline_request_alloc_init
_hm_wk_timeline_request_alloc_init:
    stp x22, x21, [sp, #-48]!
    stp x20, x19, [sp, #16]
    stp x29, x30, [sp, #32]
    add x29, sp, #32
    mov x19, x0
    mov x21, x1
    mov x22, x2
    mov x0, #0
    bl _$s9WidgetKit15TimelineRequestCMa
    mov x20, x0
    mov x0, x19
    mov x1, x21
    mov x2, x22
    bl _$s9WidgetKit15TimelineRequestC6widget11environment10fileHandleACSo9CHSWidgetC_AA0A11EnvironmentVSo06NSFileH0CtcfC
    ldp x29, x30, [sp, #32]
    ldp x20, x19, [sp, #16]
    ldp x22, x21, [sp], #48
    ret

// void *hm_wk_placeholder_request_alloc_init(void *extIdentityRetained, uint64_t kindLo, uint64_t kindHi, void *widgetEnvPtrConsumed, void *nsFileHandleRetained)
.globl _hm_wk_placeholder_request_alloc_init
_hm_wk_placeholder_request_alloc_init:
    stp x24, x23, [sp, #-64]!
    stp x22, x21, [sp, #16]
    stp x20, x19, [sp, #32]
    stp x29, x30, [sp, #48]
    add x29, sp, #48
    mov x19, x0
    mov x21, x1
    mov x22, x2
    mov x23, x3
    mov x24, x4
    mov x0, #0
    bl _$s9WidgetKit18PlaceholderRequestCMa
    mov x20, x0
    mov x0, x19
    mov x1, x21
    mov x2, x22
    mov x3, x23
    mov x4, x24
    bl _$s9WidgetKit18PlaceholderRequestC17extensionIdentity4kind11environment10fileHandleACSo012CHSExtensionF0C_SSAA0A11EnvironmentVSo06NSFileJ0CtcfC
    ldp x29, x30, [sp, #48]
    ldp x20, x19, [sp, #32]
    ldp x22, x21, [sp, #16]
    ldp x24, x23, [sp], #64
    ret

// void *hm_wk_archiver_unarchive_url(const void *urlPtr, const void *validationOptionsPtr, void **outSwiftError)
.globl _hm_wk_archiver_unarchive_url
_hm_wk_archiver_unarchive_url:
    stp x24, x23, [sp, #-64]!
    stp x22, x21, [sp, #16]
    stp x20, x19, [sp, #32]
    stp x29, x30, [sp, #48]
    add x29, sp, #48
    mov x19, x0
    mov x22, x1
    mov x23, x2
    mov x0, #0
    bl _$s9WidgetKit0A8ArchiverCMa
    mov x20, x0
    mov x0, x19
    mov x1, x22
    mov x21, #0
    bl _$s9WidgetKit0A8ArchiverC9unarchive4from17validationOptionsAA31_TimelineArchivedViewCollectionC10Foundation3URLV_AC010ValidationG0VtKFZ
    cbz x23, 1f
    str x21, [x23]
1:
    ldp x29, x30, [sp, #48]
    ldp x20, x19, [sp, #32]
    ldp x22, x21, [sp, #16]
    ldp x24, x23, [sp], #64
    ret

// void hm_wk_collection_viewable_entry_at_index(
//     void *outOptEntry, void *collection, int64_t index,
//     const void *swiftUIEnvPtr, void *emptyKeysArray, void **outSwiftError)
.globl _hm_wk_collection_viewable_entry_at_index
_hm_wk_collection_viewable_entry_at_index:
    stp x22, x21, [sp, #-48]!
    stp x20, x19, [sp, #16]
    stp x29, x30, [sp, #32]
    add x29, sp, #32
    mov x8, x0
    mov x20, x1
    mov x0, x2
    mov x1, x3
    mov x2, x4
    mov x19, x5
    mov x21, #0
    bl _$s9WidgetKit31_TimelineArchivedViewCollectionC13viewableEntry3for2in23ignoringEnvironmentKeysAA08ViewablecH0VSgSi_7SwiftUI0L6ValuesVSays10AnyKeyPathCGtKFTj
    cbz x19, 1f
    str x21, [x19]
1:
    ldp x29, x30, [sp, #32]
    ldp x20, x19, [sp, #16]
    ldp x22, x21, [sp], #48
    ret

// void *hm_wk_entry_get_view(const void *entryPtr)
// Returns frozen 8-byte SwiftUI.AnyView storage pointer in x0.
.globl _hm_wk_entry_get_view
_hm_wk_entry_get_view:
    stp x20, x19, [sp, #-32]!
    stp x29, x30, [sp, #16]
    add x29, sp, #16
    mov x20, x0
    bl _$s9WidgetKit21ViewableTimelineEntryV4view7SwiftUI7AnyViewVvg
    ldp x29, x30, [sp, #16]
    ldp x20, x19, [sp], #32
    ret

// void *hm_wk_descriptor_fetch_result_widgets(void *fetchResult)
// Returns Swift [CHSWidgetDescriptor] storage pointer in x0.
.globl _hm_wk_descriptor_fetch_result_widgets
_hm_wk_descriptor_fetch_result_widgets:
    stp x20, x19, [sp, #-32]!
    stp x29, x30, [sp, #16]
    add x29, sp, #16
    mov x20, x0
    bl _$s9WidgetKit21DescriptorFetchResultC17widgetDescriptorsSaySo09CHSWidgetC0CGvg
    ldp x29, x30, [sp, #16]
    ldp x20, x19, [sp], #32
    ret

// void hm_wk_register_archivable_decoders(void)
// Registers all 8 Apple WidgetKit SwiftUI _ArchivableView / _ArchivableViewModifier
// decoders present in iOS 27 WidgetKit.tbd.
.globl _hm_wk_register_archivable_decoders
_hm_wk_register_archivable_decoders:
    stp x20, x19, [sp, #-32]!
    stp x29, x30, [sp, #16]
    add x29, sp, #16

    // 1. WidgetKit.WidgetContentLayerTag : SwiftUI._ArchivableViewModifier
    mov x0, #0
    bl _$s9WidgetKit0A15ContentLayerTagVMa
    mov x19, x0
    adrp x0, _$s9WidgetKit0A15ContentLayerTagV7SwiftUI23_ArchivableViewModifierAAMc@GOTPAGE
    ldr x0, [x0, _$s9WidgetKit0A15ContentLayerTagV7SwiftUI23_ArchivableViewModifierAAMc@GOTPAGEOFF]
    mov x1, x19
    mov x2, #0
    bl _swift_getWitnessTable
    mov x1, x0
    mov x0, x19
    mov x20, x19
    bl _$s7SwiftUI23_ArchivableViewModifierPAAE15registerDecoderyyFZ

    // 2. WidgetKit.WidgetURLModifier : SwiftUI._ArchivableViewModifier
    mov x0, #0
    bl _$s9WidgetKit0A11URLModifierVMa
    mov x19, x0
    adrp x0, _$s9WidgetKit0A11URLModifierV7SwiftUI23_ArchivableViewModifierAAMc@GOTPAGE
    ldr x0, [x0, _$s9WidgetKit0A11URLModifierV7SwiftUI23_ArchivableViewModifierAAMc@GOTPAGEOFF]
    mov x1, x19
    mov x2, #0
    bl _swift_getWitnessTable
    mov x1, x0
    mov x0, x19
    mov x20, x19
    bl _$s7SwiftUI23_ArchivableViewModifierPAAE15registerDecoderyyFZ

    // 3. WidgetKit._ClockHandRotationEffect : SwiftUI._ArchivableViewModifier
    mov x0, #0
    bl _$s9WidgetKit24_ClockHandRotationEffectVMa
    mov x19, x0
    adrp x0, _$s9WidgetKit24_ClockHandRotationEffectV7SwiftUI23_ArchivableViewModifierAAMc@GOTPAGE
    ldr x0, [x0, _$s9WidgetKit24_ClockHandRotationEffectV7SwiftUI23_ArchivableViewModifierAAMc@GOTPAGEOFF]
    mov x1, x19
    mov x2, #0
    bl _swift_getWitnessTable
    mov x1, x0
    mov x0, x19
    mov x20, x19
    bl _$s7SwiftUI23_ArchivableViewModifierPAAE15registerDecoderyyFZ

    // 4. WidgetKit._AccessoryWidgetBackground : SwiftUI._ArchivableView
    mov x0, #0
    bl _$s9WidgetKit010_AccessoryA10BackgroundVMa
    mov x19, x0
    adrp x0, _$s9WidgetKit010_AccessoryA10BackgroundV7SwiftUI15_ArchivableViewAAMc@GOTPAGE
    ldr x0, [x0, _$s9WidgetKit010_AccessoryA10BackgroundV7SwiftUI15_ArchivableViewAAMc@GOTPAGEOFF]
    mov x1, x19
    mov x2, #0
    bl _swift_getWitnessTable
    mov x1, x0
    mov x0, x19
    mov x20, x19
    bl _$s7SwiftUI15_ArchivableViewPAAE15registerDecoderyyFZ

    // 5. WidgetKit.HideViewInCarPlayModifier : SwiftUI._ArchivableViewModifier
    mov x0, #0
    bl _$s9WidgetKit25HideViewInCarPlayModifierVMa
    mov x19, x0
    adrp x0, _$s9WidgetKit25HideViewInCarPlayModifierV7SwiftUI011_ArchivabledH0AAMc@GOTPAGE
    ldr x0, [x0, _$s9WidgetKit25HideViewInCarPlayModifierV7SwiftUI011_ArchivabledH0AAMc@GOTPAGEOFF]
    mov x1, x19
    mov x2, #0
    bl _swift_getWitnessTable
    mov x1, x0
    mov x0, x19
    mov x20, x19
    bl _$s7SwiftUI23_ArchivableViewModifierPAAE15registerDecoderyyFZ

    // 6. WidgetKit.HideViewOnSnapshotModifier : SwiftUI._ArchivableViewModifier
    mov x0, #0
    bl _$s9WidgetKit26HideViewOnSnapshotModifierVMa
    mov x19, x0
    adrp x0, _$s9WidgetKit26HideViewOnSnapshotModifierV7SwiftUI011_ArchivabledG0AAMc@GOTPAGE
    ldr x0, [x0, _$s9WidgetKit26HideViewOnSnapshotModifierV7SwiftUI011_ArchivabledG0AAMc@GOTPAGEOFF]
    mov x1, x19
    mov x2, #0
    bl _swift_getWitnessTable
    mov x1, x0
    mov x0, x19
    mov x20, x19
    bl _$s7SwiftUI23_ArchivableViewModifierPAAE15registerDecoderyyFZ

    // 7. WidgetKit.AccentedDesaturatedViewModifier : SwiftUI._ArchivableViewModifier
    mov x0, #0
    bl _$s9WidgetKit0A31AccentedDesaturatedViewModifierVMa
    mov x19, x0
    adrp x0, _$s9WidgetKit0A31AccentedDesaturatedViewModifierV7SwiftUI011_ArchivableeF0AAMc@GOTPAGE
    ldr x0, [x0, _$s9WidgetKit0A31AccentedDesaturatedViewModifierV7SwiftUI011_ArchivableeF0AAMc@GOTPAGEOFF]
    mov x1, x19
    mov x2, #0
    bl _swift_getWitnessTable
    mov x1, x0
    mov x0, x19
    mov x20, x19
    bl _$s7SwiftUI23_ArchivableViewModifierPAAE15registerDecoderyyFZ

    // 8. WidgetKit.AnimatingWaveformView : SwiftUI._ArchivableView
    mov x0, #0
    bl _$s9WidgetKit21AnimatingWaveformViewVMa
    mov x19, x0
    adrp x0, _$s9WidgetKit21AnimatingWaveformViewV7SwiftUI011_ArchivableE0AAMc@GOTPAGE
    ldr x0, [x0, _$s9WidgetKit21AnimatingWaveformViewV7SwiftUI011_ArchivableE0AAMc@GOTPAGEOFF]
    mov x1, x19
    mov x2, #0
    bl _swift_getWitnessTable
    mov x1, x0
    mov x0, x19
    mov x20, x19
    bl _$s7SwiftUI15_ArchivableViewPAAE15registerDecoderyyFZ

    ldp x29, x30, [sp, #16]
    ldp x20, x19, [sp], #32
    ret

// void hm_wk_call_static_void(void *metadataAccessorFn, void *staticMethodFn)
// Calls a zero-arg Swift static method (e.g. WidgetRenderer.ViewDecoders.registerArchivableViewDecoders()).
.globl _hm_wk_call_static_void
_hm_wk_call_static_void:
    stp x22, x21, [sp, #-48]!
    stp x20, x19, [sp, #16]
    stp x29, x30, [sp, #32]
    add x29, sp, #32
    mov x21, x0
    mov x22, x1
    mov x0, #0
    blr x21
    mov x20, x0
    blr x22
    ldp x29, x30, [sp, #32]
    ldp x20, x19, [sp, #16]
    ldp x22, x21, [sp], #48
    ret

// void hm_wk_register_archivable_view_dynamic(void *metadataAccessorFn, void *conformanceDesc)
// Dynamically registers any SwiftUI._ArchivableView (e.g. BatteryCenterUI.BatteryAvocadoArchivableView)
// loaded via dlopen/dlsym without hard-linking private frameworks.
.globl _hm_wk_register_archivable_view_dynamic
_hm_wk_register_archivable_view_dynamic:
    stp x22, x21, [sp, #-48]!
    stp x20, x19, [sp, #16]
    stp x29, x30, [sp, #32]
    add x29, sp, #32
    mov x21, x0
    mov x22, x1
    mov x0, #0
    blr x21
    mov x19, x0
    mov x0, x22
    mov x1, x19
    mov x2, #0
    bl _swift_getWitnessTable
    mov x1, x0
    mov x0, x19
    mov x20, x19
    bl _$s7SwiftUI15_ArchivableViewPAAE15registerDecoderyyFZ
    ldp x29, x30, [sp, #32]
    ldp x20, x19, [sp, #16]
    ldp x22, x21, [sp], #48
    ret

// void hm_wk_register_archivable_modifier_dynamic(void *metadataAccessorFn, void *conformanceDesc)
// Dynamically registers any SwiftUI._ArchivableViewModifier loaded via dlopen/dlsym.
.globl _hm_wk_register_archivable_modifier_dynamic
_hm_wk_register_archivable_modifier_dynamic:
    stp x22, x21, [sp, #-48]!
    stp x20, x19, [sp, #16]
    stp x29, x30, [sp, #32]
    add x29, sp, #32
    mov x21, x0
    mov x22, x1
    mov x0, #0
    blr x21
    mov x19, x0
    mov x0, x22
    mov x1, x19
    mov x2, #0
    bl _swift_getWitnessTable
    mov x1, x0
    mov x0, x19
    mov x20, x19
    bl _$s7SwiftUI23_ArchivableViewModifierPAAE15registerDecoderyyFZ
    ldp x29, x30, [sp, #32]
    ldp x20, x19, [sp, #16]
    ldp x22, x21, [sp], #48
    ret
