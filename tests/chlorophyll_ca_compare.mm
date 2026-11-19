// SPDX-License-Identifier: MIT
// Harmonios adapter for Chlorophyll's unchanged CALayer scene definitions.
// CPU renderInContext is diagnostic, not a reference for private backdrop filters.
#include <unistd.h>
#define CHLOROPHYLL_SCENES_ONLY
#include "vendor/chlorophyll/bgmtl_carenderer_probe.m"
#include <vector>
#ifdef HM_CHLOROPHYLL_FACADE
#include "../native/graphics/ca_layer_renderer.h"
extern "C" int hm_ca_renderer_probe(char *, size_t);
#endif

int main(int argc, char **argv)
{
    @autoreleasepool {
        setvbuf(stdout, nullptr, _IONBF, 0);
        if (argc != 2 && argc != 3) {
            fprintf(stderr, "usage: chlorophyll-ca-compare OUTPUT_DIRECTORY [SCENE_0_TO_6]\n");
            return 64;
        }
        int only = -1;
        if (argc == 3) {
            if (strlen(argv[2]) != 1 || argv[2][0] < '0' || argv[2][0] > '6') return 64;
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
        char baseline[16384] {};
        if (hm_ca_renderer_probe(baseline, sizeof(baseline))) {
            fprintf(stderr, "facade initialization: %s\n", baseline);
            return 2;
        }
        NSString *backend = @"harmonios-metal2vulkan";
#else
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!device) { fprintf(stderr, "no native Metal device\n"); return 2; }
        NSString *backend = @"apple-metal";
#endif
        NSMutableArray *rows = [NSMutableArray array];
        int failed = 0;
        for (int n = 0; n < 7; ++n) {
            if (only >= 0 && n != only) continue;
            @autoreleasepool {
                // Missing optional effects are explicit skips, never blank-scene passes.
                if ((n >= 5 && !NSClassFromString(@"CAFilter")) ||
                    (n == 6 && !NSClassFromString(@"CABackdropLayer"))) {
                    [rows addObject:@{@"scene": @(n), @"status": @"unsupported-class"}];
                    continue;
                }
                CALayer *scene = make_scene(n);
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
                id context = [NSClassFromString(@"CAContext") performSelector:NSSelectorFromString(@"localContext")];
                [context performSelector:NSSelectorFromString(@"setLayer:") withObject:scene];
                [CATransaction flush];
                result = hm_ca_renderer_render_layer((__bridge void *)scene, (__bridge void *)context,
                    W, H, W, H, pixels.data(), pixels.size(), detail, sizeof(detail));
                [context performSelector:NSSelectorFromString(@"setLayer:") withObject:nil];
#else
                MTLTextureDescriptor *td = [MTLTextureDescriptor
                    texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:W height:H mipmapped:NO];
                td.storageMode = MTLStorageModeShared;
                td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
                id<MTLTexture> texture = [device newTextureWithDescriptor:td];
                id<MTLCommandQueue> queue = [device newCommandQueue];
                CARenderer *renderer = [CARenderer rendererWithMTLTexture:texture
                    options:@{kCARendererMetalCommandQueue: queue}];
                if (!renderer) return 2;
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
#endif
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
            @"fullGlassAcceptance": @NO, @"performanceAcceptance": @NO,
            @"note": @"Captured is not pixel correctness; compare the same scene on Apple Metal and the facade."};
        NSData *json = [NSJSONSerialization dataWithJSONObject:report options:NSJSONWritingPrettyPrinted error:&error];
        if (!json || ![json writeToFile:[outdir stringByAppendingPathComponent:@"report.json"]
            options:NSDataWritingAtomic error:&error]) return 2;
        return failed ? 1 : 0;
    }
}
