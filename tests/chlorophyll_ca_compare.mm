// SPDX-License-Identifier: MIT
// Harmonios adapter for Chlorophyll's unchanged CALayer scene definitions.
// CPU renderInContext is diagnostic, not a reference for private backdrop filters.
#include <unistd.h>
#define CHLOROPHYLL_SCENES_ONLY
#include "vendor/chlorophyll/bgmtl_carenderer_probe.m"
#include <vector>
#include <algorithm>
#include <unordered_map>
#import <objc/message.h>
static void DumpFunctionAIR(id function, NSString *name)
{
    const char *directory = getenv("HM_CA_DUMP_SPECIALIZED_AIR");
    if (!directory || ![function respondsToSelector:NSSelectorFromString(@"bitcodeData")]) return;
    NSData *data = [function performSelector:NSSelectorFromString(@"bitcodeData")];
    static unsigned sequence;
    NSString *file = [NSString stringWithFormat:@"%03u-%@.air", ++sequence, name];
    NSString *path = [[NSString stringWithUTF8String:directory] stringByAppendingPathComponent:file];
    if (![data writeToFile:path atomically:YES]) fprintf(stderr, "failed to dump specialized AIR\n");
}
#ifdef HM_CHLOROPHYLL_FACADE
#include "../native/graphics/ca_layer_renderer.h"
#include "../native/graphics/ca_renderer_state.h"
#include "../native/platform/execution_probe/session_state.h"
extern "C" int hm_ca_renderer_probe(char *, size_t);
#ifdef HM_CA_APPLE_SPECIALIZATION_PROBE
extern "C" void hm_ca_probe_set_function_provider(void *(*)(void *));
extern "C" void *hm_ca_probe_import_function(const uint8_t *, size_t, const char *);
extern "C" int hm_ca_probe_blit_128(void *, uint8_t *);
extern "C" int hm_ca_probe_bind_target_copy(void *, void *);
static id<MTLLibrary> nativeFunctionLibrary;
static void *AppleFunctionProvider(void *rawDescriptor)
{
    MTLFunctionDescriptor *descriptor = (__bridge MTLFunctionDescriptor *)rawDescriptor;
    NSError *error = nil;
    id function = [nativeFunctionLibrary newFunctionWithDescriptor:descriptor error:&error];
    if (!function || ![function respondsToSelector:NSSelectorFromString(@"bitcodeData")]) {
        fprintf(stderr, "Apple function provider: %s\n", error.description.UTF8String);
        [function release];
        return nullptr;
    }
    id data = [function performSelector:NSSelectorFromString(@"bitcodeData")];
    fprintf(stdout, "APPLE_SPECIALIZATION function=%s bytes=%lu remainingConstants=%lu\n",
        descriptor.name.UTF8String, (unsigned long)[data length],
        (unsigned long)[[function functionConstantsDictionary] count]);
    DumpFunctionAIR(function, descriptor.name);
    if (const char *path = getenv("HM_CA_CORNER_BLEND_AIR")) {
        if ([[function name] isEqualToString:@"TbdsXc_Icir_Isrc"]) {
            data = [NSData dataWithContentsOfFile:[NSString stringWithUTF8String:path]];
            fprintf(stdout, "CORNER_BLEND patched bytes=%lu\n", (unsigned long)[data length]);
        }
    }
    void *imported = hm_ca_probe_import_function((const uint8_t *)[data bytes], [data length], descriptor.name.UTF8String);
    [function release];
    return imported;
}
#endif
#endif

// Optional descriptor tracing in this diagnostic process only. Delegate every
// call unchanged; do not alter render state or install these hooks on a phone.
static IMP originalPipeline;
static IMP originalEncoder;
static bool traceDraws;
static id<MTLTexture> intermediate;
static id snapshotPipeline;
static IMP originalSupportsFamily;
static IMP originalSupportsFeatureSet;
static long appleFamilyLimit;

static BOOL TraceSupportsFamily(id self, SEL selector, MTLGPUFamily family)
{
    BOOL result = ((BOOL (*)(id, SEL, MTLGPUFamily))originalSupportsFamily)(self, selector, family);
    if (appleFamilyLimit && family >= 1001 && family <= 1099 && (long)family > appleFamilyLimit)
        result = NO;
    fprintf(stdout, "TRACE supportsFamily=%ld result=%d\n", (long)family, result);
    return result;
}

static BOOL TraceSupportsFeatureSet(id self, SEL selector, MTLFeatureSet feature)
{
    BOOL result = ((BOOL (*)(id, SEL, MTLFeatureSet))originalSupportsFeatureSet)(self, selector, feature);
    fprintf(stdout, "TRACE supportsFeatureSet=%lu result=%d\n", (unsigned long)feature, result);
    return result;
}
#ifdef HM_CHLOROPHYLL_FACADE
static IMP originalSpecialized;
static IMP originalLibraryFunction;
static void TraceConstants(MTLFunctionDescriptor *descriptor)
{
    id values = descriptor.constantValues;
    for (NSString *arraySelector in @[@"newIndexedConstantArray", @"newNamedConstantArray"]) {
        NSArray *entries = [values performSelector:NSSelectorFromString(arraySelector)];
        for (id entry in entries) {
            NSUInteger type = ((NSUInteger (*)(id, SEL))objc_msgSend)(entry, NSSelectorFromString(@"dataType"));
            const uint8_t *bytes = ((const uint8_t *(*)(id, SEL))objc_msgSend)(entry, NSSelectorFromString(@"data"));
            if ([arraySelector isEqualToString:@"newIndexedConstantArray"])
                fprintf(stdout, "TRACE constant function=%s index=%lu type=%lu firstByte=%u\n",
                    descriptor.name.UTF8String,
                    (unsigned long)((NSUInteger (*)(id, SEL))objc_msgSend)(entry, NSSelectorFromString(@"index")),
                    (unsigned long)type, bytes ? bytes[0] : 0);
            else
                fprintf(stdout, "TRACE named constant function=%s name=%s type=%lu firstByte=%u\n",
                    descriptor.name.UTF8String,
                    [[entry performSelector:NSSelectorFromString(@"name")] UTF8String],
                    (unsigned long)type, bytes ? bytes[0] : 0);
        }
        [entries release];
    }
}
static id TraceSpecialized(id self, SEL selector, MTLFunctionDescriptor *descriptor,
    id archive, id cache, NSError **error)
{
    TraceConstants(descriptor);
    return ((id (*)(id, SEL, id, id, id, NSError **))originalSpecialized)(self, selector, descriptor, archive, cache, error);
}
static id TraceLibraryFunction(id self, SEL selector, MTLFunctionDescriptor *descriptor, id archive, NSError **error)
{
    TraceConstants(descriptor);
    return ((id (*)(id, SEL, id, id, NSError **))originalLibraryFunction)(self, selector, descriptor, archive, error);
}
#else
static IMP originalPipelineWithOptions;
#endif
static void TracePipelineDescriptor(MTLRenderPipelineDescriptor *descriptor)
{
#ifndef HM_CHLOROPHYLL_FACADE
    DumpFunctionAIR(descriptor.vertexFunction, descriptor.vertexFunction.name);
    DumpFunctionAIR(descriptor.fragmentFunction, descriptor.fragmentFunction.name);
#endif
    fprintf(stdout, "TRACE pipeline vertex=%s fragment=%s coverage=%d alphaOne=%d raster=%d samples=%lu colors=",
        descriptor.vertexFunction.name.UTF8String, descriptor.fragmentFunction.name.UTF8String,
        descriptor.alphaToCoverageEnabled, descriptor.alphaToOneEnabled, descriptor.rasterizationEnabled,
        (unsigned long)descriptor.rasterSampleCount);
    for (NSUInteger i = 0; i < 8; ++i)
        fprintf(stdout, "%lu:%lu,", (unsigned long)i,
            (unsigned long)descriptor.colorAttachments[i].pixelFormat);
    fprintf(stdout, " depth=%lu stencil=%lu\n",
        (unsigned long)descriptor.depthAttachmentPixelFormat,
        (unsigned long)descriptor.stencilAttachmentPixelFormat);
    auto color = descriptor.colorAttachments[0];
    fprintf(stdout, "TRACE color0 blend=%d rgb=%lu/%lu/%lu alpha=%lu/%lu/%lu mask=%lu\n",
        color.blendingEnabled, (NSUInteger)color.sourceRGBBlendFactor, (NSUInteger)color.destinationRGBBlendFactor,
        (NSUInteger)color.rgbBlendOperation, (NSUInteger)color.sourceAlphaBlendFactor,
        (NSUInteger)color.destinationAlphaBlendFactor, (NSUInteger)color.alphaBlendOperation, (NSUInteger)color.writeMask);
}
static id TracePipeline(id self, SEL selector, MTLRenderPipelineDescriptor *descriptor, NSError **error)
{
    const bool usesSnapshot = getenv("HM_CA_CORNER_BLEND_AIR") &&
        [descriptor.fragmentFunction.name isEqualToString:@"hm_ca_fetch_snapshot"];
#ifdef HM_CHLOROPHYLL_FACADE
    if (getenv("HM_CA_CORNER_BLEND_AIR") &&
            [descriptor.fragmentFunction.name isEqualToString:@"hm_ca_fetch_dual"]) {
        auto color = descriptor.colorAttachments[0];
        color.blendingEnabled = YES;
        color.sourceRGBBlendFactor = MTLBlendFactorOneMinusSource1Alpha;
        color.destinationRGBBlendFactor = MTLBlendFactorSource1Alpha;
        color.sourceAlphaBlendFactor = MTLBlendFactorOneMinusSource1Alpha;
        color.destinationAlphaBlendFactor = MTLBlendFactorSource1Alpha;
    } else if (getenv("HM_CA_CORNER_BLEND_AIR") && !getenv("HM_CA_SHOW_CORNER_WEIGHT") &&
            [descriptor.fragmentFunction.name isEqualToString:@"TbdsXc_Icir_Isrc"]) {
        auto color = descriptor.colorAttachments[0];
        color.blendingEnabled = YES;
        color.sourceRGBBlendFactor = MTLBlendFactorOne;
        color.destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        color.sourceAlphaBlendFactor = MTLBlendFactorZero;
        color.destinationAlphaBlendFactor = MTLBlendFactorOne;
    }
#endif
    TracePipelineDescriptor(descriptor);
    id result = ((id (*)(id, SEL, id, NSError **))originalPipeline)(self, selector, descriptor, error);
    if (usesSnapshot) {
        snapshotPipeline = result;
        fprintf(stdout, "DRAW snapshot pipeline=%p\n", result);
    }
    if (traceDraws) fprintf(stdout, "DRAW pipeline-created state=%p\n", result);
    return result;
}
static NSUInteger featureProfileOverride;
static NSUInteger OverrideFeatureProfile(id, SEL)
{
    return featureProfileOverride;
}

static bool ConfigureFeatureProfile(id<MTLDevice> device)
{
    SEL selector = NSSelectorFromString(@"featureProfile");
    Method profile = class_getInstanceMethod(object_getClass(device), selector);
    if (profile) {
        auto original = reinterpret_cast<NSUInteger (*)(id, SEL)>(method_getImplementation(profile));
        fprintf(stdout, "DEVICE featureProfile=%lu\n", (unsigned long)original(device, selector));
    }
    const char *override = getenv("HM_CA_DEVICE_FEATURE_PROFILE");
    if (!override) return true;
    featureProfileOverride = strtoul(override, nullptr, 10);
    if (!profile || !method_setImplementation(profile, (IMP)OverrideFeatureProfile)) return false;
    fprintf(stdout, "DEVICE featureProfile override=%lu\n", (unsigned long)featureProfileOverride);
    return true;
}

static BOOL NoProgrammableBlending(id, SEL) { return NO; }

static NSUInteger colorAttachmentLimit;
static NSUInteger OverrideColorAttachmentLimit(id, SEL) { return colorAttachmentLimit; }
static BOOL memorylessOverride;
static BOOL OverrideMemorylessTargets(id, SEL) { return memorylessOverride; }

static bool ConfigureAttachmentCapabilities(id<MTLDevice> device)
{
    Class cls = object_getClass(device);
    SEL limitSelector = NSSelectorFromString(@"maxColorAttachments");
    SEL memorylessSelector = NSSelectorFromString(@"supportsMemorylessRenderTargets");
    Method limit = class_getInstanceMethod(cls, limitSelector);
    Method memoryless = class_getInstanceMethod(cls, memorylessSelector);
    if (limit) {
        auto query = reinterpret_cast<NSUInteger (*)(id, SEL)>(method_getImplementation(limit));
        fprintf(stdout, "DEVICE maxColorAttachments=%lu\n", (unsigned long)query(device, limitSelector));
    }
    if (memoryless) {
        auto query = reinterpret_cast<BOOL (*)(id, SEL)>(method_getImplementation(memoryless));
        fprintf(stdout, "DEVICE memorylessRenderTargets=%d\n", query(device, memorylessSelector));
    }
    if (const char *value = getenv("HM_CA_COLOR_ATTACHMENT_LIMIT")) {
        colorAttachmentLimit = strtoul(value, nullptr, 10);
        if (!limit || !class_replaceMethod(cls, limitSelector, (IMP)OverrideColorAttachmentLimit,
                method_getTypeEncoding(limit))) {
            if (!limit || class_getMethodImplementation(cls, limitSelector) != (IMP)OverrideColorAttachmentLimit)
                return false;
        }
    }
    if (const char *value = getenv("HM_CA_MEMORYLESS_TARGETS")) {
        memorylessOverride = value[0] == '1';
        class_replaceMethod(cls, memorylessSelector, (IMP)OverrideMemorylessTargets,
            memoryless ? method_getTypeEncoding(memoryless) : "B@:");
        fprintf(stdout, "DEVICE memorylessRenderTargets override=%d\n", memorylessOverride);
    }
    return true;
}

static bool ConfigureProgrammableBlending(id<MTLDevice> device)
{
    SEL selector = NSSelectorFromString(@"supportsProgrammableBlending");
    Method method = class_getInstanceMethod(object_getClass(device), selector);
    if (method) {
        auto original = reinterpret_cast<BOOL (*)(id, SEL)>(method_getImplementation(method));
        fprintf(stdout, "DEVICE programmableBlending=%d\n", original(device, selector));
    }
    if (!getenv("HM_CA_NO_PROGRAMMABLE_BLEND")) return true;
    return method && method_setImplementation(method, (IMP)NoProgrammableBlending);
}

#ifndef HM_CHLOROPHYLL_FACADE
static BOOL NoRasterOrderGroups(id, SEL) { return NO; }

static id TracePipelineWithOptions(id self, SEL selector, MTLRenderPipelineDescriptor *descriptor,
    MTLPipelineOption options, MTLRenderPipelineReflection **reflection, NSError **error)
{
    TracePipelineDescriptor(descriptor);
    id result = ((id (*)(id, SEL, id, MTLPipelineOption, MTLRenderPipelineReflection **, NSError **))
        originalPipelineWithOptions)(self, selector, descriptor, options, reflection, error);
    if (traceDraws) fprintf(stdout, "DRAW pipeline-created state=%p\n", result);
    return result;
}
#endif

struct DrawBinding { id<MTLBuffer> buffer = nil; NSUInteger offset = 0; };
struct DrawState {
    unsigned pass;
    unsigned draw = 0;
    id pipeline = nil;
    id<MTLTexture> target = nil;
    DrawBinding vertex[31];
};
static std::unordered_map<void *, DrawState> drawStates;
static Class drawEncoderClass;
static unsigned nextPass;
static IMP drawPipeline, drawVertex, drawOffset, drawIndexed, drawIndexedFull, drawPlain, drawEnd;

static void DumpDrawBytes(const char *kind, NSUInteger slot, id<MTLBuffer> buffer,
    NSUInteger offset, NSUInteger limit)
{
    if (!buffer) return;
    const NSUInteger length = buffer.length;
    const bool readable = ![buffer respondsToSelector:@selector(storageMode)] ||
        buffer.storageMode != MTLStorageModePrivate;
    const auto *bytes = readable ? static_cast<const uint8_t *>(buffer.contents) : nullptr;
    const NSUInteger size = bytes && offset < length ? std::min(limit, length - offset) : 0;
    std::vector<char> hex(size * 2 + 1);
    for (NSUInteger i = 0; i < size; ++i) {
        constexpr char digits[] = "0123456789abcdef";
        hex[i * 2] = digits[bytes[offset + i] >> 4];
        hex[i * 2 + 1] = digits[bytes[offset + i] & 15];
    }
    fprintf(stdout, "DRAW %s slot=%lu length=%lu offset=%lu bytes=%s\n", kind, slot, length, offset, hex.data());
}

static void DrawPipeline(id self, SEL sel, id pipeline)
{
    if (auto it = drawStates.find(self); it != drawStates.end()) it->second.pipeline = pipeline;
    reinterpret_cast<void (*)(id, SEL, id)>(drawPipeline)(self, sel, pipeline);
}

static void DrawVertex(id self, SEL sel, id buffer, NSUInteger offset, NSUInteger slot)
{
    if (auto it = drawStates.find(self); it != drawStates.end() && slot < 31)
        it->second.vertex[slot] = {buffer, offset};
    reinterpret_cast<void (*)(id, SEL, id, NSUInteger, NSUInteger)>(drawVertex)(self, sel, buffer, offset, slot);
}

static void DrawOffset(id self, SEL sel, NSUInteger offset, NSUInteger slot)
{
    if (auto it = drawStates.find(self); it != drawStates.end() && slot < 31)
        it->second.vertex[slot].offset = offset;
    reinterpret_cast<void (*)(id, SEL, NSUInteger, NSUInteger)>(drawOffset)(self, sel, offset, slot);
}

static bool LogDraw(id self, MTLPrimitiveType primitive, NSUInteger count, NSUInteger start,
    NSUInteger instances, NSInteger baseVertex, NSUInteger baseInstance,
    id<MTLBuffer> index = nil, MTLIndexType type = MTLIndexTypeUInt16, NSUInteger offset = 0)
{
    auto it = drawStates.find(self);
    if (it == drawStates.end()) return false;
    auto &state = it->second;
    ++state.draw;
    fprintf(stdout, "DRAW pass=%u state=%p prim=%lu count=%lu start=%lu instances=%lu baseVertex=%ld baseInstance=%lu indexed=%d indexType=%lu\n",
        state.pass, state.pipeline, (NSUInteger)primitive, count, start, instances, baseVertex, baseInstance,
        index != nil, (NSUInteger)type);
    if (index) DumpDrawBytes("index", 0, index, offset,
        std::min(count, NSUInteger(128)) * (type == MTLIndexTypeUInt16 ? 2 : 4));
    for (NSUInteger slot = 0; slot < 31; ++slot)
        DumpDrawBytes("vertex", slot, state.vertex[slot].buffer, state.vertex[slot].offset, slot == 1 ? 768 : 128);
    const bool skip = state.pass == 3 && state.draw == 2 && index && count == 24 &&
        getenv("HM_CA_SKIP_CORNER_DRAW");
    if (skip) fprintf(stdout, "DRAW skipped pass=3 draw=2\n");
#if defined(HM_CHLOROPHYLL_FACADE) && defined(HM_CA_APPLE_SPECIALIZATION_PROBE)
    if (snapshotPipeline && state.pipeline == snapshotPipeline && !skip) {
        if (hm_ca_probe_bind_target_copy((__bridge void *)self, (__bridge void *)state.target)) abort();
        fprintf(stdout, "DRAW bound target copy pass=%u draw=%u\n", state.pass, state.draw);
    }
#endif
    return skip;
}

static void DrawIndexed(id self, SEL sel, MTLPrimitiveType primitive, NSUInteger count,
    MTLIndexType type, id index, NSUInteger offset)
{
    if (LogDraw(self, primitive, count, 0, 1, 0, 0, index, type, offset)) return;
    reinterpret_cast<void (*)(id, SEL, MTLPrimitiveType, NSUInteger, MTLIndexType, id, NSUInteger)>(drawIndexed)(
        self, sel, primitive, count, type, index, offset);
}

static void DrawIndexedFull(id self, SEL sel, MTLPrimitiveType primitive, NSUInteger count,
    MTLIndexType type, id index, NSUInteger offset, NSUInteger instances, NSInteger baseVertex, NSUInteger baseInstance)
{
    if (LogDraw(self, primitive, count, 0, instances, baseVertex, baseInstance, index, type, offset)) return;
    reinterpret_cast<void (*)(id, SEL, MTLPrimitiveType, NSUInteger, MTLIndexType, id, NSUInteger,
        NSUInteger, NSInteger, NSUInteger)>(drawIndexedFull)(
        self, sel, primitive, count, type, index, offset, instances, baseVertex, baseInstance);
}

static void DrawPlain(id self, SEL sel, MTLPrimitiveType primitive, NSUInteger start, NSUInteger count)
{
    LogDraw(self, primitive, count, start, 1, 0, 0);
    reinterpret_cast<void (*)(id, SEL, MTLPrimitiveType, NSUInteger, NSUInteger)>(drawPlain)(self, sel, primitive, start, count);
}

static void DrawEnd(id self, SEL sel)
{
    drawStates.erase(self);
    reinterpret_cast<void (*)(id, SEL)>(drawEnd)(self, sel);
}

static void BeginDrawTrace(id encoder)
{
    if (!encoder) return;
    Class cls = object_getClass(encoder);
    if (!drawEncoderClass) {
        drawEncoderClass = cls;
        auto hook = [cls](SEL selector, IMP replacement) -> IMP {
            Method method = class_getInstanceMethod(cls, selector);
            if (!method) return nullptr;
            IMP original = method_getImplementation(method);
            class_replaceMethod(cls, selector, replacement, method_getTypeEncoding(method));
            return original;
        };
        drawPipeline = hook(@selector(setRenderPipelineState:), (IMP)DrawPipeline);
        drawVertex = hook(@selector(setVertexBuffer:offset:atIndex:), (IMP)DrawVertex);
        drawOffset = hook(@selector(setVertexBufferOffset:atIndex:), (IMP)DrawOffset);
        drawIndexed = hook(@selector(drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:), (IMP)DrawIndexed);
        drawIndexedFull = hook(@selector(drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:), (IMP)DrawIndexedFull);
        drawPlain = hook(@selector(drawPrimitives:vertexStart:vertexCount:), (IMP)DrawPlain);
        drawEnd = hook(@selector(endEncoding), (IMP)DrawEnd);
    }
    if (cls != drawEncoderClass) {
        fprintf(stdout, "DRAW unsupported encoder class=%s\n", class_getName(cls));
        return;
    }
    drawStates[encoder] = DrawState{++nextPass};
    fprintf(stdout, "DRAW begin pass=%u encoder=%p\n", nextPass, encoder);
}

static id TraceEncoder(id self, SEL selector, MTLRenderPassDescriptor *descriptor)
{
    if (traceDraws && nextPass == 0 && getenv("HM_CA_PROBE_OPAQUE_CLEAR")) {
        descriptor.colorAttachments[0].loadAction = MTLLoadActionClear;
        descriptor.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 1);
    }
    for (NSUInteger i = 0; i < 8; ++i) {
        MTLRenderPassColorAttachmentDescriptor *attachment = descriptor.colorAttachments[i];
        if (!attachment.texture) continue;
        fprintf(stdout, "TRACE pass color=%lu texture=%p format=%lu size=%lux%lu load=%lu store=%lu\n",
            (unsigned long)i, attachment.texture, (unsigned long)attachment.texture.pixelFormat,
            (unsigned long)attachment.texture.width, (unsigned long)attachment.texture.height,
            (unsigned long)attachment.loadAction, (unsigned long)attachment.storeAction);
        // Only the opt-in scene 7 capture retains its single offscreen target.
        if (i == 0 && getenv("HM_CA_CAPTURE_INTERMEDIATE") && attachment.storeAction == MTLStoreActionStore &&
                attachment.texture.width == 128 && attachment.texture.height == 128 &&
                attachment.texture.pixelFormat == MTLPixelFormatBGRA8Unorm && !intermediate)
            intermediate = [attachment.texture retain];
    }
    fprintf(stdout, "TRACE pass depth=%p stencil=%p\n",
        descriptor.depthAttachment.texture, descriptor.stencilAttachment.texture);
    id encoder = ((id (*)(id, SEL, id))originalEncoder)(self, selector, descriptor);
    if (traceDraws) {
        BeginDrawTrace(encoder);
        if (auto it = drawStates.find(encoder); it != drawStates.end())
            it->second.target = descriptor.colorAttachments[0].texture;
    }
    return encoder;
}
static bool InstallDescriptorTrace(id<MTLDevice> device)
{
    traceDraws = getenv("HM_CA_TRACE_DRAWS") != nullptr;
    Method pipeline = class_getInstanceMethod(object_getClass(device),
        @selector(newRenderPipelineStateWithDescriptor:error:));
    id<MTLCommandQueue> queue = [device newCommandQueue];
    id<MTLCommandBuffer> buffer = [queue commandBuffer];
    Method encoder = class_getInstanceMethod(object_getClass(buffer),
        @selector(renderCommandEncoderWithDescriptor:));
    [queue release];
    if (!pipeline || !encoder) return false;
#ifdef HM_CHLOROPHYLL_FACADE
    Method specialized = class_getInstanceMethod(NSClassFromString(@"HarmoniosMetalFunction"),
        NSSelectorFromString(@"newSpecializedFunctionWithDescriptor:destinationArchive:functionCache:error:"));
    Method libraryFunction = class_getInstanceMethod(NSClassFromString(@"HarmoniosMetalLibrary"),
        NSSelectorFromString(@"newFunctionWithDescriptor:destinationArchive:error:"));
    if (!specialized || !libraryFunction) return false;
    originalSpecialized = method_setImplementation(specialized, (IMP)TraceSpecialized);
    originalLibraryFunction = method_setImplementation(libraryFunction, (IMP)TraceLibraryFunction);
    if (!originalSpecialized || !originalLibraryFunction) return false;
#else
    Method withOptions = class_getInstanceMethod(object_getClass(device),
        @selector(newRenderPipelineStateWithDescriptor:options:reflection:error:));
    if (withOptions)
        originalPipelineWithOptions = method_setImplementation(withOptions, (IMP)TracePipelineWithOptions);
#endif
    originalPipeline = method_setImplementation(pipeline, (IMP)TracePipeline);
    originalEncoder = method_setImplementation(encoder, (IMP)TraceEncoder);
    Method family = class_getInstanceMethod(object_getClass(device), @selector(supportsFamily:));
    if (family) originalSupportsFamily = method_setImplementation(family, (IMP)TraceSupportsFamily);
    Method feature = class_getInstanceMethod(object_getClass(device), @selector(supportsFeatureSet:));
    if (feature) originalSupportsFeatureSet = method_setImplementation(feature, (IMP)TraceSupportsFeatureSet);
    return originalPipeline && originalEncoder;
}

static bool SaveIntermediate(const char *directory, id<MTLDevice> device)
{
    if (!intermediate) return false;
    constexpr NSUInteger width = 128, height = 128, rowBytes = width * 4;
    std::vector<uint8_t> pixels(rowBytes * height, 0xa5);
    fprintf(stdout, "DRAW intermediate storage=%lu\n", (NSUInteger)intermediate.storageMode);
    bool copied = true;
#ifdef HM_CHLOROPHYLL_FACADE
    [intermediate getBytes:pixels.data() bytesPerRow:rowBytes
        fromRegion:MTLRegionMake2D(0, 0, width, height) mipmapLevel:0];
    NSString *cpuPath = [[NSString stringWithUTF8String:directory] stringByAppendingPathComponent:@"scene7-intermediate-cpu.bgra"];
    if (![[NSData dataWithBytes:pixels.data() length:pixels.size()] writeToFile:cpuPath atomically:YES])
        copied = false;
    std::fill(pixels.begin(), pixels.end(), 0xa5);
    copied = hm_ca_probe_blit_128((__bridge void *)intermediate, pixels.data()) == 0 && copied;
#else
    id<MTLCommandQueue> queue = [device newCommandQueue];
    id<MTLBuffer> staging = [device newBufferWithLength:pixels.size() options:MTLResourceStorageModeShared];
    id<MTLCommandBuffer> command = [queue commandBuffer];
    id<MTLBlitCommandEncoder> blit = [command blitCommandEncoder];
    if (blit && staging) {
        [blit copyFromTexture:intermediate sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0)
            sourceSize:MTLSizeMake(width, height, 1) toBuffer:staging destinationOffset:0
            destinationBytesPerRow:rowBytes destinationBytesPerImage:pixels.size()];
        [blit endEncoding];
        [command commit];
        [command waitUntilCompleted];
        copied = command.status == MTLCommandBufferStatusCompleted;
        if (copied)
            memcpy(pixels.data(), staging.contents, pixels.size());
    } else copied = false;
    [staging release];
    [queue release];
#endif
    [intermediate release];
    intermediate = nil;
    if (!copied || std::all_of(pixels.begin(), pixels.end(), [](uint8_t byte) { return byte == 0xa5; })) return false;
    NSString *path = [[NSString stringWithUTF8String:directory] stringByAppendingPathComponent:@"scene7-intermediate.bgra"];
    return [[NSData dataWithBytes:pixels.data() length:pixels.size()] writeToFile:path atomically:YES];
}

static void SaveWarmFrame(const char *directory, unsigned frame, const std::vector<uint8_t> &pixels)
{
    char path[4096];
    snprintf(path, sizeof(path), "%s/warm-frame-%u.ppm", directory, frame);
    write_ppm(path, pixels.data());
}

static CALayer *MakeRoundedClipScene(bool useShapeMask)
{
    CALayer *root = [CALayer layer];
    root.frame = CGRectMake(0, 0, W, H);
    const bool alphaProbe = getenv("HM_CA_TRANSPARENT_CLIP") != nullptr;
    CGColorRef black = CGColorCreateGenericRGB(0, 0, 0, alphaProbe ? 0.25 : 1);
    root.backgroundColor = black;
    CGColorRelease(black);
    CALayer *clip = [CALayer layer];
    clip.frame = CGRectMake(48, 96, 160, 64);
    if (useShapeMask) {
        CAShapeLayer *mask = [CAShapeLayer layer];
        mask.frame = clip.bounds;
        CGPathRef path = CGPathCreateWithRoundedRect(mask.bounds, 32, 32, nullptr);
        mask.path = path;
        CGPathRelease(path);
        clip.mask = mask;
    } else {
        clip.cornerRadius = 32;
        clip.masksToBounds = YES;
    }
    CALayer *fill = [CALayer layer];
    fill.frame = CGRectInset(clip.bounds, -16, -16);
    CGColorRef green = CGColorCreateGenericRGB(0, 1, 0, alphaProbe ? 0.5 : 1);
    fill.backgroundColor = green;
    CGColorRelease(green);
    [clip addSublayer:fill];
    [root addSublayer:clip];
    return root;
}

int main(int argc, char **argv)
{
    @autoreleasepool {
        setvbuf(stdout, nullptr, _IONBF, 0);
        if (argc != 2 && argc != 3) {
            fprintf(stderr, "usage: chlorophyll-ca-compare OUTPUT_DIRECTORY [SCENE_0_TO_8]\n");
            return 64;
        }
        int only = -1;
        if (argc == 3) {
            if (strlen(argv[2]) != 1 || argv[2][0] < '0' || argv[2][0] > '8') return 64;
            only = argv[2][0] - '0';
        }
        NSString *outdir = [NSString stringWithUTF8String:argv[1]];
        NSError *error = nil;
        if (![[NSFileManager defaultManager] createDirectoryAtPath:outdir
            withIntermediateDirectories:YES attributes:nil error:&error]) {
            fprintf(stderr, "output directory: %s\n", error.description.UTF8String);
            return 2;
        }
#ifdef HM_CHLOROPHYLL_FACADE
#ifdef HM_CA_APPLE_SPECIALIZATION_PROBE
        if (getenv("HM_CA_APPLE_SPECIALIZATION")) {
            id<MTLDevice> nativeDevice = MTLCreateSystemDefaultDevice();
            const char *libraryPath = getenv("HM_CA_SPECIALIZATION_LIBRARY");
            NSString *path = libraryPath ? [NSString stringWithUTF8String:libraryPath] :
                @"/System/Library/Frameworks/QuartzCore.framework/Resources/default.metallib";
            nativeFunctionLibrary = [nativeDevice newLibraryWithFile:path error:&error];
            [nativeDevice release];
            if (!nativeFunctionLibrary) {
                fprintf(stderr, "Apple specialization library: %s\n", error.description.UTF8String);
                return 2;
            }
            hm_ca_probe_set_function_provider(AppleFunctionProvider);
        }
#endif
        char baseline[16384] {};
        if (hm_ca_renderer_probe(baseline, sizeof(baseline))) {
            fprintf(stderr, "facade initialization: %s\n", baseline);
            return 2;
        }
        id<MTLDevice> device = (__bridge id)hm::probe::CurrentSession().renderer->defaultDevice;
        NSString *backend = @"harmonios-metal2vulkan";
#else
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!device) { fprintf(stderr, "no native Metal device\n"); return 2; }
        fprintf(stdout, "NATIVE rasterOrderGroups=%d\n", device.rasterOrderGroupsSupported);
        if (getenv("HM_CA_NATIVE_NO_RASTER_ORDER")) {
            Method groups = class_getInstanceMethod(object_getClass(device), @selector(areRasterOrderGroupsSupported));
            if (!groups || !method_setImplementation(groups, (IMP)NoRasterOrderGroups)) return 2;
            fprintf(stdout, "NATIVE rasterOrderGroups override=%d\n", device.rasterOrderGroupsSupported);
        }
        NSString *backend = @"apple-metal";
#endif
        if (!ConfigureFeatureProfile(device) || !ConfigureProgrammableBlending(device) ||
                !ConfigureAttachmentCapabilities(device)) return 2;
        if (const char *limit = getenv("HM_CA_APPLE_FAMILY_LIMIT")) appleFamilyLimit = strtol(limit, nullptr, 10);
        if (getenv("HM_CA_TRACE_DESCRIPTOR") && !InstallDescriptorTrace(device)) return 2;
        NSMutableArray *rows = [NSMutableArray array];
        int failed = 0;
        for (int n = 0; n <= 8; ++n) {
            if (only >= 0 && n != only) continue;
            @autoreleasepool {
                // Missing optional effects are explicit skips, never blank-scene passes.
                if (((n == 5 || n == 6) && !NSClassFromString(@"CAFilter")) ||
                    (n == 6 && !NSClassFromString(@"CABackdropLayer"))) {
                    [rows addObject:@{@"scene": @(n), @"status": @"unsupported-class"}];
                    continue;
                }
                CALayer *scene = n >= 7 ? MakeRoundedClipScene(n == 8) : make_scene(n);
                std::vector<uint8_t> reference(W * H * 4), pixels(W * H * 4);
                CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
                CGContextRef g = CGBitmapContextCreate(reference.data(), W, H, 8, W * 4, cs,
                    kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little);
                if (!g) return 2;
                CGContextTranslateCTM(g, 0, H);
                CGContextScaleCTM(g, 1, -1);
                [scene renderInContext:g];
                CGContextRelease(g);
                CGColorSpaceRelease(cs);
                int result = 0;
                char detail[1024] {};
#ifdef HM_CHLOROPHYLL_FACADE
                if (!getenv("HM_CA_DIRECT_RENDER")) {
                id context = [NSClassFromString(@"CAContext") performSelector:NSSelectorFromString(@"localContext")];
                [context performSelector:NSSelectorFromString(@"setLayer:") withObject:scene];
                [CATransaction flush];
                result = hm_ca_renderer_render_layer((__bridge void *)scene, (__bridge void *)context,
                    W, H, W, H, pixels.data(), pixels.size(), detail, sizeof(detail));
                if (getenv("HM_CA_WARM_RENDER")) {
                    if (!result) SaveWarmFrame(argv[1], 1, pixels);
                    for (unsigned i = 0; !result && i < 2; ++i) {
                        usleep(250000);
                        fprintf(stdout, "DRAW warm frame=%u\n", i + 2);
                        result = hm_ca_renderer_render_layer((__bridge void *)scene, (__bridge void *)context,
                            W, H, W, H, pixels.data(), pixels.size(), detail, sizeof(detail));
                        if (!result) SaveWarmFrame(argv[1], i + 2, pixels);
                    }
                }
                [context performSelector:NSSelectorFromString(@"setLayer:") withObject:nil];
                } else
#endif
                {
                MTLTextureDescriptor *td = [MTLTextureDescriptor
                    texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:W height:H mipmapped:NO];
                td.storageMode = MTLStorageModeShared;
                td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
                id<MTLTexture> texture = [device newTextureWithDescriptor:td];
                id<MTLCommandQueue> queue = [device newCommandQueue];
                CARenderer *renderer = [CARenderer rendererWithMTLTexture:texture
                    options:@{kCARendererMetalCommandQueue: queue}];
                if (!renderer) return 2;
                if (getenv("HM_CA_EXPLICIT_CONTEXT")) {
                    id context = [NSClassFromString(@"CAContext") performSelector:NSSelectorFromString(@"localContext")];
                    [context performSelector:NSSelectorFromString(@"setLayer:") withObject:scene];
                    [renderer performSelector:NSSelectorFromString(@"setContext:") withObject:context];
                }
                renderer.layer = scene;
                renderer.bounds = CGRectMake(0, 0, W, H);
                [CATransaction flush];
                [renderer beginFrameAtTime:CACurrentMediaTime() timeStamp:nullptr];
                [renderer addUpdateRect:renderer.bounds];
                [renderer render];
                [renderer endFrame];
                id<MTLCommandBuffer> fence = [queue commandBuffer];
                [fence commit];
                [fence waitUntilCompleted];
                // Preserve upstream's diagnostic readback delay; this is not a FPS test.
                usleep(200000);
                if (fence.status != MTLCommandBufferStatusCompleted || fence.error) result = 1;
                [texture getBytes:pixels.data() bytesPerRow:W * 4
                    fromRegion:MTLRegionMake2D(0, 0, W, H) mipmapLevel:0];
                renderer.layer = nil;
                [texture release];
                [queue release];
                }
                if (getenv("HM_CA_CAPTURE_INTERMEDIATE") && !SaveIntermediate(argv[1], device)) {
                    fprintf(stderr, "scene 7 intermediate texture was not captured\n");
                    return 2;
                }
                unsigned maximum = 0;
                size_t nonzero = 0;
                uint64_t sum = 0;
                for (size_t i = 0; i < pixels.size(); ++i) {
                    unsigned delta = abs(int(pixels[i]) - int(reference[i]));
                    maximum = std::max(maximum, delta);
                    sum += delta;
                    nonzero += pixels[i] != 0;
                }
                char path[4096];
                snprintf(path, sizeof(path), "%s/scene%d.ppm", argv[1], n);
                write_ppm(path, pixels.data());
                if (n == 7 && getenv("HM_CA_TRANSPARENT_CLIP")) {
                    NSString *raw = [outdir stringByAppendingPathComponent:@"scene7.bgra"];
                    if (![[NSData dataWithBytes:pixels.data() length:pixels.size()] writeToFile:raw atomically:YES])
                        return 2;
                }
                snprintf(path, sizeof(path), "%s/ref%d.ppm", argv[1], n);
                write_ppm(path, reference.data());
                [rows addObject:@{@"scene": @(n), @"renderResult": @(result),
                    @"status": result || !nonzero ? @"render-failed" : @"captured",
                    @"nonzeroBytes": @(nonzero), @"cpuMaxChannelDifference": @(maximum),
                    @"cpuMeanChannelDifference": @(double(sum) / pixels.size()),
                    @"error": [NSString stringWithUTF8String:detail]}];
                failed += result != 0 || nonzero == 0;
                fprintf(stdout, "scene %d: result=%d nonzero=%zu CPU max=%u mean=%.3f %s\n",
                    n, result, nonzero, maximum, double(sum) / pixels.size(), detail);
            }
        }
        NSDictionary *report = @{@"backend": backend, @"scenes": rows,
            @"directCARenderer": @(getenv("HM_CA_DIRECT_RENDER") != nullptr),
            @"explicitContext": @(getenv("HM_CA_EXPLICIT_CONTEXT") != nullptr),
            @"appleFunctionSpecialization": @(getenv("HM_CA_APPLE_SPECIALIZATION") != nullptr),
            @"fullGlassAcceptance": @NO, @"performanceAcceptance": @NO,
            @"note": @"Captured is not pixel correctness; compare the same scene on Apple Metal and the facade."};
        NSData *json = [NSJSONSerialization dataWithJSONObject:report options:NSJSONWritingPrettyPrinted error:&error];
        if (!json || ![json writeToFile:[outdir stringByAppendingPathComponent:@"report.json"]
            options:NSDataWritingAtomic error:&error]) return 2;
        return failed ? 1 : 0;
    }
}
