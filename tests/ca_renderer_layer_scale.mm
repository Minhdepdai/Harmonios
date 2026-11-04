#import <Foundation/Foundation.h>
#import <QuartzCore/QuartzCore.h>
#include <cstdint>
#include <cstdio>
#include <vector>
#include "../native/graphics/ca_layer_renderer.h"
extern "C" int hm_ca_renderer_probe(char *, size_t);

int main()
{
    @autoreleasepool {
        char baseline[16384] {};
        if (hm_ca_renderer_probe(baseline, sizeof(baseline))) {
            std::fprintf(stderr, "renderer initialization failed: %s\n", baseline);
            return 3;
        }
        CALayer *root = [CALayer layer];
        root.bounds = CGRectMake(0, 0, 100, 80);
        root.position = CGPointMake(50, 40);
        CGColorRef blue = CGColorCreateGenericRGB(0, 0, 1, 1);
        root.backgroundColor = blue;
        CGColorRelease(blue);
        CALayer *child = [CALayer layer];
        child.frame = CGRectMake(10, 12, 20, 16);
        CGColorRef red = CGColorCreateGenericRGB(1, 0, 0, 1);
        child.backgroundColor = red;
        CGColorRelease(red);
        [root addSublayer:child];
        id context = [NSClassFromString(@"CAContext") performSelector:NSSelectorFromString(@"localContext")];
        [context performSelector:NSSelectorFromString(@"setLayer:") withObject:root];
        [CATransaction flush];
        struct SizeCase { double logicalWidth, logicalHeight, scale; };
        for (const SizeCase size : {SizeCase{100,80,1}, {100,80,3.5}, {140,100,2}, {80,120,3.5}}) {
            const double scale = size.scale;
            const unsigned width = unsigned(size.logicalWidth * scale), height = unsigned(size.logicalHeight * scale);
            root.bounds = CGRectMake(0, 0, size.logicalWidth, size.logicalHeight);
            root.position = CGPointMake(size.logicalWidth / 2, size.logicalHeight / 2);
            [CATransaction flush];
            std::vector<uint8_t> pixels(width * height * 4);
            char error[1024] {};
            int result = hm_ca_renderer_render_layer((__bridge void *)root, (__bridge void *)context,
                width, height, size.logicalWidth, size.logicalHeight, pixels.data(), pixels.size(), error, sizeof(error));
            size_t redPixels = 0, opaque = 0;
            for (size_t at = 0; at < pixels.size(); at += 4) {
                if (pixels[at + 3] == 255) ++opaque;
                if (pixels[at + 2] > 200 && pixels[at] < 100 && pixels[at + 1] < 100) ++redPixels;
            }
            std::printf("window=%.0fx%.0f pixels=%ux%u scale=%g result=%d red=%zu expected=%.0f opaque=%zu error=%s\n",
                size.logicalWidth, size.logicalHeight, width, height, scale, result, redPixels, 320 * scale * scale, opaque, error);
            if (result || redPixels != 320 * scale * scale || opaque != width * height) return 1;
            if (child.superlayer != root || !CGRectEqualToRect(child.frame, CGRectMake(10,12,20,16))) return 2;
            if (!CGRectEqualToRect(root.bounds, CGRectMake(0,0,size.logicalWidth,size.logicalHeight)) ||
                !CGPointEqualToPoint(root.position, CGPointMake(size.logicalWidth/2,size.logicalHeight/2))) return 2;
        }
    }
    return 0;
}
