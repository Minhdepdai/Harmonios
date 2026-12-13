#import <UIKit/UIKit.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/runtime.h>
#import <objc/message.h>
#import <dlfcn.h>
#import <stdio.h>
#import <stdlib.h>

// Real Apple SpringBoardHome.framework declarations (iOS 27.0 24A437)
typedef struct SBIconImageInfo {
    CGSize size;
    double scale;
    double continuousCornerRadius;
} SBIconImageInfo;

@interface SBHIconManager : NSObject
@property (weak, nonatomic) id delegate;
@property (retain, nonatomic) id iconModel;
@property (retain, nonatomic) id listLayoutProvider;
@property (retain, nonatomic) id legibilitySettings;
@property (retain, nonatomic) UIViewController *rootFolderController;
@property (nonatomic, getter=isEditing) BOOL editing;
@property (nonatomic) BOOL showsDoneButtonWhileEditing;
@property (nonatomic) BOOL showsEditMenuButtonWhileEditing;
- (instancetype)init;
- (instancetype)initWithScreenType:(unsigned long long)type;
- (void)_ensureRootFolderController;
- (void)launchFromIconView:(id)view withActions:(id)actions modifierFlags:(long long)flags;
- (id)iconView:(id)view labelImageWithParameters:(id)parameters;
- (id)iconView:(id)view labelContentWithParameters:(id)parameters;
- (Class)iconModel:(id)model iconClassForApplicationWithBundleIdentifier:(id)identifier proposedClass:(Class)_class;
@end

@interface SBHIconModel : NSObject
@property (weak, nonatomic) id delegate;
@property (retain, nonatomic) id store;
@property (readonly, nonatomic) id rootFolder;
- (instancetype)initWithStore:(id)store applicationDataSource:(id)source;
- (void)layout;
@end

@interface SBIconModelMemoryStore : NSObject
- (instancetype)initWithCurrentState:(NSDictionary *)current desiredState:(NSDictionary *)desired;
@end

@interface SBHDefaultIconListLayoutProvider : NSObject
- (instancetype)initWithScreenType:(unsigned long long)type layoutOptions:(unsigned long long)options;
@end

@interface SBHLegibilitySettings : NSObject
+ (instancetype)sharedInstanceForStyle:(unsigned long long)style;
- (instancetype)initWithStyle:(unsigned long long)style
                 primaryColor:(UIColor *)primary
               secondaryColor:(UIColor *)secondary
                  shadowColor:(UIColor *)shadow;
@end

static void HMLog(NSString *fmt, ...) {
    va_list args;
    va_start(args, fmt);
    NSString *msg = [[NSString alloc] initWithFormat:fmt arguments:args];
    va_end(args);
    fprintf(stderr, "[HarmoniosHome] %s\n", msg.UTF8String);
    fflush(stderr);
}

static NSString *const kAppsCatalogPath = @"/var/mobile/Library/SpringBoard/apps.json";
static NSString *const kIconsDirPath = @"/var/mobile/Library/SpringBoard/icons";
static NSString *const kLaunchRequestPath = @"/var/mobile/Library/SpringBoard/launch_request.json";
static NSString *const kUninstallRequestPath = @"/var/mobile/Library/SpringBoard/uninstall_request.json";
static NSString *const kHiddenAppsPath = @"/var/mobile/Library/SpringBoard/hidden_apps.json";
static NSString *const kIconStatePath = @"/var/mobile/Library/SpringBoard/IconState.plist";
static NSString *const kDesiredIconStatePath = @"/var/mobile/Library/SpringBoard/DesiredIconState.plist";

static void WriteJSONFile(NSString *path, id object) {
    NSFileManager *fm = [NSFileManager defaultManager];
    [fm createDirectoryAtPath:[path stringByDeletingLastPathComponent]
  withIntermediateDirectories:YES attributes:nil error:nil];
    NSData *data = [NSJSONSerialization dataWithJSONObject:object options:0 error:nil];
    if (!data) return;
    NSString *tmpPath = [path stringByAppendingString:@".tmp"];
    if ([data writeToFile:tmpPath atomically:NO]) {
        [fm removeItemAtPath:path error:nil];
        [fm moveItemAtPath:tmpPath toPath:path error:nil];
    } else {
        [data writeToFile:path atomically:NO];
    }
}

static void WriteLaunchRequest(NSString *bundleId) {
    if (bundleId.length == 0) return;
    HMLog(@"Launching app from real SpringBoardHome: %@", bundleId);
    WriteJSONFile(kLaunchRequestPath, @{
        @"bundleId": bundleId,
        @"ts": @((long long)([[NSDate date] timeIntervalSince1970] * 1000.0))
    });
    Class lsCls = NSClassFromString(@"LSApplicationWorkspace");
    if (lsCls && [lsCls respondsToSelector:@selector(defaultWorkspace)]) {
        id ws = [lsCls performSelector:@selector(defaultWorkspace)];
        if (ws && [ws respondsToSelector:@selector(openApplicationWithBundleID:)]) {
            ((BOOL (*)(id, SEL, id))objc_msgSend)(ws, @selector(openApplicationWithBundleID:), bundleId);
        }
    }
}

static void WriteUninstallRequest(NSString *bundleId, NSString *name) {
    if (bundleId.length == 0) return;
    HMLog(@"Uninstall requested from real SpringBoardHome: %@ (%@)", bundleId, name ?: @"");
    WriteJSONFile(kUninstallRequestPath, @{
        @"bundleId": bundleId,
        @"name": name ?: bundleId,
        @"ts": @((long long)([[NSDate date] timeIntervalSince1970] * 1000.0))
    });
    NSMutableSet<NSString *> *hidden = [NSMutableSet set];
    NSData *existing = [NSData dataWithContentsOfFile:kHiddenAppsPath];
    if (existing) {
        id parsed = [NSJSONSerialization JSONObjectWithData:existing options:0 error:nil];
        if ([parsed isKindOfClass:[NSArray class]]) [hidden addObjectsFromArray:(NSArray *)parsed];
    }
    [hidden addObject:bundleId];
    WriteJSONFile(kHiddenAppsPath, [hidden allObjects]);
}

static NSSet<NSString *> *LoadHiddenBundleIds(void) {
    NSData *existing = [NSData dataWithContentsOfFile:kHiddenAppsPath];
    if (!existing) return [NSSet set];
    id parsed = [NSJSONSerialization JSONObjectWithData:existing options:0 error:nil];
    return [parsed isKindOfClass:[NSArray class]] ? [NSSet setWithArray:(NSArray *)parsed] : [NSSet set];
}

// Flip vertical row order for SBIconImageView's direct CALayer.contents upload so icons render upright
static UIImage *RenderUprightIcon(UIImage *source, SBIconImageInfo info, BOOL applyMask) {
    if (!source.CGImage) return source;
    CGSize size = (info.size.width > 0 && info.size.height > 0) ? info.size : CGSizeMake(60, 60);
    CGFloat scale = (info.scale >= 1.0) ? info.scale : MAX([UIScreen mainScreen].scale, 2.0);
    size_t pxW = MAX((size_t)llround(size.width * scale), (size_t)60);
    size_t pxH = MAX((size_t)llround(size.height * scale), (size_t)60);
    size_t stride = pxW * 4;
    uint8_t *buf = (uint8_t *)calloc(pxH, stride);
    if (!buf) return source;

    CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
    CGContextRef cg = CGBitmapContextCreate(buf, pxW, pxH, 8, stride, cs,
                                            kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst);
    if (!cg) {
        CGColorSpaceRelease(cs);
        free(buf);
        return source;
    }
    CGRect pxRect = CGRectMake(0, 0, (CGFloat)pxW, (CGFloat)pxH);
    if (applyMask) {
        CGFloat r = (info.continuousCornerRadius > 0 ? info.continuousCornerRadius : size.width * 0.225) * scale;
        CGPathRef path = CGPathCreateWithRoundedRect(pxRect, r, r, NULL);
        CGContextAddPath(cg, path);
        CGContextClip(cg);
        CGPathRelease(path);
    }
    CGContextTranslateCTM(cg, 0.0, (CGFloat)pxH);
    CGContextScaleCTM(cg, 1.0, -1.0);
    CGContextDrawImage(cg, pxRect, source.CGImage);
    CGContextFlush(cg);

    CGImageRef outCG = CGBitmapContextCreateImage(cg);
    CGContextRelease(cg);
    CGColorSpaceRelease(cs);
    free(buf);
    if (!outCG) return source;
    UIImage *res = [UIImage imageWithCGImage:outCG scale:scale orientation:UIImageOrientationUp];
    CGImageRelease(outCG);
    return res;
}

static UIImage *RenderUprightImageForUIKit(UIImage *source, CGSize size, CGFloat cornerRadius) {
    if (!source.CGImage) return source;
    CGFloat scale = MAX([UIScreen mainScreen].scale, 2.0);
    UIGraphicsImageRendererFormat *fmt = [UIGraphicsImageRendererFormat defaultFormat];
    fmt.scale = scale;
    fmt.opaque = NO;
    UIGraphicsImageRenderer *renderer = [[UIGraphicsImageRenderer alloc] initWithSize:size format:fmt];
    return [renderer imageWithActions:^(UIGraphicsImageRendererContext *ctx) {
        CGRect r = CGRectMake(0, 0, size.width, size.height);
        if (cornerRadius > 0) {
            [[UIBezierPath bezierPathWithRoundedRect:r cornerRadius:cornerRadius] addClip];
        }
        [source drawInRect:r];
    }];
}

// ============================================================================
// SBHApplication & SBLeafIconDataSource backed by installed HarmonyOS guest apps
// ============================================================================
@interface HMHomeAppEntry : NSObject
@property (copy, nonatomic) NSString *bundleIdentifier;
@property (copy, nonatomic) NSString *displayName;
@property (strong, nonatomic) NSURL *bundleURL;
@property (copy, nonatomic) NSString *iconPath;
@property (strong, nonatomic) UIImage *rawImage;
@end

@implementation HMHomeAppEntry
- (NSString *)uniqueIdentifier { return self.bundleIdentifier; }
- (NSString *)iconIdentifier { return self.bundleIdentifier; }
- (NSString *)applicationBundleIdentifier { return self.bundleIdentifier; }
- (NSString *)applicationDisplayName { return self.displayName; }
- (NSArray *)tags { return @[]; }
- (BOOL)hasHiddenTag { return NO; }
- (BOOL)isSystemApplication { return [self.bundleIdentifier hasPrefix:@"com.apple."]; }
- (BOOL)isAppleApplication { return [self.bundleIdentifier hasPrefix:@"com.apple."]; }
- (BOOL)isInternalApplication { return NO; }
- (BOOL)isAppClip { return NO; }
- (BOOL)isPlaceholder { return NO; }
- (id)badgeValue { return nil; }
- (NSString *)icon:(id)icon displayNameForLocation:(id)location { return self.displayName; }
- (unsigned long long)priorityForIcon:(id)icon { return 1000; }
- (BOOL)iconAllowsLaunch:(id)icon { return YES; }
- (BOOL)iconDisallowsLaunchForObscuredReason:(id)icon { return NO; }
- (BOOL)iconSupportsUninstall:(id)icon { return YES; }
- (BOOL)iconShouldBeDimmed:(id)icon { return NO; }
- (BOOL)iconCanTruncateLabel:(id)icon { return YES; }
- (BOOL)iconCanTightenLabel:(id)icon { return YES; }
- (BOOL)canGenerateIconsInBackgroundForIcon:(id)icon { return NO; }
- (BOOL)iconSupportsRasterization:(id)icon { return YES; }
- (long long)progressStateForIcon:(id)icon { return 0; }
- (double)progressPercentForIcon:(id)icon { return 0.0; }
- (BOOL)isProgressPausedForIcon:(id)icon { return NO; }
- (id)badgeNumberOrStringForIcon:(id)icon { return nil; }
- (long long)accessoryTypeForIcon:(id)icon { return 0; }
- (long long)labelAccessoryTypeForIcon:(id)icon { return 0; }

static IMP gOrigCalDayNumberFont = NULL;
static UIFont *HMCalDayNumberFont(id self, SEL _cmd) {
    UIFont *orig = gOrigCalDayNumberFont ? ((UIFont *(*)(id, SEL))gOrigCalDayNumberFont)(self, _cmd) : nil;
    CGFloat ptSize = (orig && orig.pointSize > 6.0) ? orig.pointSize : 38.0;
    return [UIFont systemFontOfSize:ptSize weight:UIFontWeightLight];
}

static UIImage *RenderAppleCalendarIcon(CGSize size, CGFloat scale) {
    static NSInteger sCachedDayKey = -1;
    static UIImage *sCachedCalImg = nil;
    NSCalendar *cal = [NSCalendar currentCalendar];
    NSDateComponents *comps = [cal components:(NSCalendarUnitYear | NSCalendarUnitMonth | NSCalendarUnitDay | NSCalendarUnitWeekday)
                                     fromDate:[NSDate date]];
    NSInteger dayKey = comps.year * 10000 + comps.month * 100 + comps.day;
    if (sCachedCalImg && sCachedDayKey == dayKey) {
        return sCachedCalImg;
    }
    static BOOL sLoadedCalUI = NO;
    if (!sLoadedCalUI) {
        sLoadedCalUI = YES;
        dlopen("/System/Library/PrivateFrameworks/CalendarUIKit.framework/CalendarUIKit", RTLD_LAZY);
        Class genCls0 = NSClassFromString(@"CUIKDefaultIconGenerator");
        if (genCls0) {
            Method m = class_getInstanceMethod(genCls0, @selector(_dayNumberFont));
            if (m) {
                gOrigCalDayNumberFont = method_setImplementation(m, (IMP)HMCalDayNumberFont);
            }
        }
    }
    Class genCls = NSClassFromString(@"CUIKDefaultIconGenerator");
    if (genCls) {
        id gen = [genCls alloc];
        if ([gen respondsToSelector:@selector(initWithForceNoTextEffects:)]) {
            gen = ((id (*)(id, SEL, BOOL))objc_msgSend)(gen, @selector(initWithForceNoTextEffects:), NO);
        } else {
            gen = [gen init];
        }
        SEL sel = @selector(iconImageWithDateComponents:calendar:format:size:scale:appearance:layers:);
        if (gen && [gen respondsToSelector:sel]) {
            CGSize targetSz = (size.width > 8 && size.height > 8) ? size : CGSizeMake(60, 60);
            CGFloat sc = (scale >= 1.0) ? scale : MAX([UIScreen mainScreen].scale, 2.0);
            @try {
                CGImageRef cg = ((CGImageRef (*)(id, SEL, id, id, long long, CGSize, double, long long, unsigned long long))objc_msgSend)(
                    gen, sel, comps, cal, 0LL, targetSz, (double)sc, 0LL, 0xFFFFFFFFULL);
                if (cg) {
                    fprintf(stderr, "VPM [Icons] Calendar CUIKDefaultIconGenerator OK: %zux%zu day=%ld\n",
                            CGImageGetWidth(cg), CGImageGetHeight(cg), (long)comps.day);
                    fflush(stderr);
                    UIImage *img = [UIImage imageWithCGImage:cg scale:sc orientation:UIImageOrientationUp];
                    sCachedCalImg = img;
                    sCachedDayKey = dayKey;
                    return img;
                }
            } @catch (NSException *ex) {
                fprintf(stderr, "VPM [Icons] Calendar CUIKDefaultIconGenerator exc: %s: %s\n",
                        ex.name.UTF8String, ex.reason.UTF8String);
                fflush(stderr);
            }
        }
    }
    return nil;
}

static UIImage *RenderAppleClockDialImage(CGSize size, CGFloat scale, BOOL darkDial) {
    static UIImage *sCachedLightDial = nil;
    static UIImage *sCachedDarkDial = nil;
    if (darkDial && sCachedDarkDial) return sCachedDarkDial;
    if (!darkDial && sCachedLightDial) return sCachedLightDial;

    CGSize sz = (size.width > 8 && size.height > 8) ? size : CGSizeMake(60, 60);
    CGFloat sc = (scale >= 1.0) ? scale : MAX([UIScreen mainScreen].scale, 2.0);
    NSBundle *sbhBundle = [NSBundle bundleWithPath:@"/System/Library/PrivateFrameworks/SpringBoardHome.framework"];
    UIImage *numbersImg = nil;
    if (sbhBundle) {
        numbersImg = [UIImage imageNamed:@"ClockIconNumbers60" inBundle:sbhBundle compatibleWithTraitCollection:nil];
        if (!numbersImg) {
            numbersImg = [UIImage imageNamed:@"ClockIconNumbers1024" inBundle:sbhBundle compatibleWithTraitCollection:nil];
        }
    }
    fprintf(stderr, "VPM [Icons] Clock SpringBoardHome ClockIconNumbers60=%p (%.0fx%.0f) darkDial=%d\n",
            numbersImg, numbersImg.size.width, numbersImg.size.height, darkDial ? 1 : 0);
    fflush(stderr);

    UIGraphicsImageRendererFormat *fmt = [UIGraphicsImageRendererFormat defaultFormat];
    fmt.scale = sc;
    fmt.opaque = YES;
    UIGraphicsImageRenderer *renderer = [[UIGraphicsImageRenderer alloc] initWithSize:sz format:fmt];
    UIImage *dial = [renderer imageWithActions:^(UIGraphicsImageRendererContext *ctx) {
        CGRect bounds = CGRectMake(0, 0, sz.width, sz.height);
        UIColor *bgColor = darkDial
            ? [UIColor colorWithRed:0.08 green:0.08 blue:0.09 alpha:1.0]
            : [UIColor colorWithRed:0.11 green:0.11 blue:0.12 alpha:1.0];
        [bgColor setFill];
        UIRectFill(bounds);

        CGFloat inset = sz.width * 0.055;
        CGRect faceRect = CGRectInset(bounds, inset, inset);
        UIBezierPath *circle = [UIBezierPath bezierPathWithOvalInRect:faceRect];
        UIColor *faceColor = darkDial
            ? [UIColor colorWithRed:0.17 green:0.17 blue:0.19 alpha:1.0]
            : [UIColor whiteColor];
        [faceColor setFill];
        [circle fill];

        if (numbersImg) {
            UIColor *numColor = darkDial ? [UIColor colorWithWhite:0.96 alpha:1.0] : [UIColor blackColor];
            UIImage *tinted = [numbersImg imageWithRenderingMode:UIImageRenderingModeAlwaysTemplate];
            [numColor setFill];
            CGContextRef cg = ctx.CGContext;
            CGContextSaveGState(cg);
            // ClockIconNumbers60 is sized to match the full 60x60 icon coordinate frame
            [tinted drawInRect:bounds];
            CGContextRestoreGState(cg);
        }
    }];
    if (darkDial) sCachedDarkDial = dial;
    else sCachedLightDial = dial;
    return dial;
}

static BOOL IsClockImageViewUsingLightHands(UIView *iv) {
    Class clkCls = [iv class];
    if ([clkCls respondsToSelector:@selector(hoursMinutesHandColorWithImageAppearance:)] &&
        [iv respondsToSelector:@selector(displayedHandsAppearance)]) {
        id app = [iv performSelector:@selector(displayedHandsAppearance)];
        UIColor *c = ((id (*)(id, SEL, id))objc_msgSend)(clkCls, @selector(hoursMinutesHandColorWithImageAppearance:), app);
        if ([c isKindOfClass:[UIColor class]]) {
            CGFloat r = 0, g = 0, b = 0, a = 1;
            if ([c getRed:&r green:&g blue:&b alpha:&a]) {
                return (0.299 * r + 0.587 * g + 0.114 * b) > 0.5;
            }
            CGFloat w = 0;
            if ([c getWhite:&w alpha:&a]) {
                return w > 0.5;
            }
        }
    }
    return YES;
}

- (UIImage *)loadSourceImage {
    if ([self.bundleIdentifier isEqualToString:@"com.apple.mobilecal"]) {
        UIImage *calImg = RenderAppleCalendarIcon(CGSizeMake(60, 60), [UIScreen mainScreen].scale);
        if (calImg) {
            self.rawImage = calImg;
            return calImg;
        }
    } else if ([self.bundleIdentifier isEqualToString:@"com.apple.mobiletimer"]) {
        UIImage *clkImg = RenderAppleClockDialImage(CGSizeMake(60, 60), [UIScreen mainScreen].scale, YES);
        if (clkImg) {
            self.rawImage = clkImg;
            return clkImg;
        }
    }
    if (!self.rawImage && self.iconPath.length > 0) {
        self.rawImage = [UIImage imageWithContentsOfFile:self.iconPath];
    }
    return self.rawImage;
}

- (UIImage *)icon:(id)icon imageWithInfo:(SBIconImageInfo)info {
    return RenderUprightIcon([self loadSourceImage], info, YES);
}
- (UIImage *)icon:(id)icon imageWithInfo:(SBIconImageInfo)info traitCollection:(UITraitCollection *)tc options:(unsigned long long)options {
    return [self icon:icon imageWithInfo:info];
}
- (UIImage *)icon:(id)icon unmaskedImageWithInfo:(SBIconImageInfo)info {
    return RenderUprightIcon([self loadSourceImage], info, NO);
}
- (UIImage *)icon:(id)icon defaultImageWithInfo:(SBIconImageInfo)info {
    return [self icon:icon imageWithInfo:info];
}
- (BOOL)icon:(id)icon launchFromLocation:(id)location context:(id)context {
    WriteLaunchRequest(self.bundleIdentifier);
    return YES;
}
@end

// ============================================================================
// SBHIconModelApplicationDataSource
// ============================================================================
@interface HMHomeAppDataSource : NSObject
@property (strong, nonatomic) NSArray<HMHomeAppEntry *> *apps;
@property (strong, nonatomic) NSDictionary<NSString *, HMHomeAppEntry *> *appsByBundleId;
@end

@implementation HMHomeAppDataSource

- (instancetype)init {
    if ((self = [super init])) {
        [self loadApps];
    }
    return self;
}

- (void)loadApps {
    NSMutableArray<HMHomeAppEntry *> *list = [NSMutableArray array];
    NSMutableDictionary<NSString *, HMHomeAppEntry *> *byId = [NSMutableDictionary dictionary];
    NSSet<NSString *> *hiddenIds = LoadHiddenBundleIds();
    NSData *jsonData = [NSData dataWithContentsOfFile:kAppsCatalogPath];
    if (jsonData) {
        id parsed = [NSJSONSerialization JSONObjectWithData:jsonData options:0 error:nil];
        if ([parsed isKindOfClass:[NSArray class]]) {
            for (NSDictionary *item in (NSArray *)parsed) {
                if (![item isKindOfClass:[NSDictionary class]]) continue;
                NSString *bid = item[@"bundleId"];
                NSString *name = item[@"name"];
                if (![bid isKindOfClass:[NSString class]] || bid.length == 0) continue;
                if ([bid isEqualToString:@"fun.oboard.harmonios.home"] || [hiddenIds containsObject:bid]) continue;
                HMHomeAppEntry *entry = [[HMHomeAppEntry alloc] init];
                entry.bundleIdentifier = bid;
                entry.displayName = ([name isKindOfClass:[NSString class]] && name.length > 0) ? name : bid;
                entry.bundleURL = [NSURL fileURLWithPath:@"/Applications"];
                NSString *iconFile = item[@"iconFile"];
                if ([iconFile isKindOfClass:[NSString class]] && iconFile.length > 0) {
                    entry.iconPath = [kIconsDirPath stringByAppendingPathComponent:iconFile];
                }
                [list addObject:entry];
                byId[bid] = entry;
            }
        }
    }
    self.apps = list;
    self.appsByBundleId = byId;
    HMLog(@"Loaded %lu apps into real SpringBoardHome", (unsigned long)list.count);
}

- (NSArray *)allApplicationsForIconModel:(id)model { return self.apps; }
- (NSArray *)allApplicationPlaceholdersForIconModel:(id)model { return @[]; }
- (id)iconModel:(id)model applicationWithBundleIdentifier:(NSString *)identifier { return self.appsByBundleId[identifier]; }
- (NSArray *)webClips { return @[]; }
- (void)addIconModelApplicationDataSourceObserver:(id)observer {}
- (void)removeIconModelApplicationDataSourceObserver:(id)observer {}
@end

// ============================================================================
// SBHLibraryCategoryMapProviderSource backed by installed HarmonyOS guest apps
// ============================================================================
@interface HMAppLibraryCategoryMapSource : NSObject
@property (weak, nonatomic) id delegate;
@property (weak, nonatomic) HMHomeAppDataSource *appDataSource;
@end

@implementation HMAppLibraryCategoryMapSource

- (NSString *)sourceName {
    return @"HarmoniosAppLibrarySource";
}

- (NSString *)categoryNameForBundleId:(NSString *)bid {
    NSString *lower = bid.lowercaseString;
    if ([lower isEqualToString:@"com.apple.preferences"] || [lower isEqualToString:@"com.apple.calculator"] ||
        [lower isEqualToString:@"com.apple.mobiletimer"] || [lower isEqualToString:@"com.apple.compass"] ||
        [lower isEqualToString:@"com.apple.measure"] || [lower isEqualToString:@"com.apple.magnifier"] ||
        [lower isEqualToString:@"com.apple.passwords"] || [lower isEqualToString:@"com.apple.shortcuts"] ||
        [lower isEqualToString:@"com.apple.voicememos"] || [lower isEqualToString:@"com.apple.translate"] ||
        [lower isEqualToString:@"com.apple.tips"] || [lower isEqualToString:@"com.apple.preview"]) {
        return @"Utilities";
    }
    if ([lower isEqualToString:@"com.apple.mobilenotes"] || [lower isEqualToString:@"com.apple.reminders"] ||
        [lower isEqualToString:@"com.apple.mobilecal"] || [lower isEqualToString:@"com.apple.documentsapp"] ||
        [lower isEqualToString:@"com.apple.stocks"] || [lower isEqualToString:@"com.apple.passbook"] ||
        [lower isEqualToString:@"com.apple.mobileaddressbook"] || [lower containsString:@"code"] ||
        [lower containsString:@"filza"]) {
        return @"Productivity & Finance";
    }
    if ([lower isEqualToString:@"com.apple.camera"] || [lower isEqualToString:@"com.apple.mobileslideshow"] ||
        [lower isEqualToString:@"com.apple.journal"]) {
        return @"Creativity";
    }
    if ([lower isEqualToString:@"com.apple.weather"] || [lower isEqualToString:@"com.apple.ibooks"]) {
        return @"Information & Reading";
    }
    if ([lower containsString:@"minecraft"] || [lower containsString:@"piggies"] || [lower containsString:@"candy"] ||
        [lower containsString:@"fishing"] || [lower containsString:@"game"] || [lower containsString:@"rovio"] ||
        [lower containsString:@"king."] || [lower containsString:@"mojang"]) {
        return @"Games";
    }
    return @"Other";
}

- (void)requestLibraryCategoryMapWithOptions:(unsigned long long)options
                  existingLibraryCategoryMap:(id)existingMap
             forbiddenApplicationIdentifiers:(NSSet *)forbidden
                                   sessionId:(unsigned long long)sessionId
                                       queue:(dispatch_queue_t)queue
                                  completion:(void (^)(id map, NSError *error))completion {
    (void)options; (void)existingMap; (void)sessionId;
    Class mutMapCls = NSClassFromString(@"SBHLibraryMutableCategoryMap");
    Class catIdCls = NSClassFromString(@"SBHLibraryCategoryIdentifier");
    if (!mutMapCls || !catIdCls || !completion) {
        if (completion) {
            dispatch_async(queue ?: dispatch_get_main_queue(), ^{ completion(nil, nil); });
        }
        return;
    }
    id mutMap = [[mutMapCls alloc] init];
    if ([mutMap respondsToSelector:@selector(setGeneratedDate:)]) {
        ((void (*)(id, SEL, id))objc_msgSend)(mutMap, @selector(setGeneratedDate:), [NSDate date]);
    }

    NSArray<HMHomeAppEntry *> *allApps = self.appDataSource.apps ?: @[];
    NSMutableArray<NSString *> *suggestions = [NSMutableArray array];
    NSMutableDictionary<NSString *, NSMutableArray<NSString *> *> *buckets = [NSMutableDictionary dictionary];
    NSArray<NSString *> *orderedNames = @[
        @"Suggestions", @"Utilities", @"Productivity & Finance", @"Creativity",
        @"Information & Reading", @"Games", @"Other"
    ];
    for (NSString *catName in orderedNames) {
        buckets[catName] = [NSMutableArray array];
    }

    for (HMHomeAppEntry *app in allApps) {
        NSString *bid = app.bundleIdentifier;
        if (bid.length == 0 || [forbidden containsObject:bid]) continue;
        if (suggestions.count < 4) [suggestions addObject:bid];
        NSString *cat = [self categoryNameForBundleId:bid];
        [buckets[cat] addObject:bid];
    }
    buckets[@"Suggestions"] = suggestions;

    // Prediction category IDs: 3=Suggestions, 6002=Utilities, 6007=Productivity, 6008=Creativity,
    // 6009=Info & Reading, 6014=Games, 6000=Other
    NSDictionary<NSString *, NSNumber *> *catIds = @{
        @"Suggestions": @(3ULL),
        @"Utilities": @(6002ULL),
        @"Productivity & Finance": @(6007ULL),
        @"Creativity": @(6008ULL),
        @"Information & Reading": @(6009ULL),
        @"Games": @(6014ULL),
        @"Other": @(6000ULL),
    };

    NSInteger idx = 0;
    for (NSString *catName in orderedNames) {
        NSArray<NSString *> *appIds = buckets[catName];
        if (appIds.count == 0) continue;
        unsigned long long cid = [catIds[catName] unsignedLongLongValue];
        id catIdent = nil;
        if ([catIdCls respondsToSelector:@selector(categoryWithLocalizedDisplayName:categoryID:categoryIndex:)]) {
            catIdent = ((id (*)(id, SEL, id, unsigned long long, long long))objc_msgSend)(
                catIdCls, @selector(categoryWithLocalizedDisplayName:categoryID:categoryIndex:),
                catName, cid, (long long)idx);
        } else if ([catIdCls instancesRespondToSelector:@selector(initWithPredictionCategoryID:categoryIndex:localizedDisplayName:localizedDisplayNameKey:)]) {
            catIdent = ((id (*)(id, SEL, unsigned long long, unsigned long long, id, id))objc_msgSend)(
                [catIdCls alloc],
                @selector(initWithPredictionCategoryID:categoryIndex:localizedDisplayName:localizedDisplayNameKey:),
                cid, (unsigned long long)idx, catName, catName);
        }
        if (!catIdent) continue;
        if ([mutMap respondsToSelector:@selector(addCategoryIdentifier:)]) {
            ((void (*)(id, SEL, id))objc_msgSend)(mutMap, @selector(addCategoryIdentifier:), catIdent);
        }
        if ([mutMap respondsToSelector:@selector(setLocalizedCategoryName:forCategoryIdentifier:)]) {
            ((void (*)(id, SEL, id, id))objc_msgSend)(mutMap, @selector(setLocalizedCategoryName:forCategoryIdentifier:), catName, catIdent);
        }
        if ([mutMap respondsToSelector:@selector(setSortedApplicationIdentifiers:forCategoryIdentifier:)]) {
            ((void (*)(id, SEL, id, id))objc_msgSend)(mutMap, @selector(setSortedApplicationIdentifiers:forCategoryIdentifier:), appIds, catIdent);
        } else if ([mutMap respondsToSelector:@selector(addApplicationIdentifier:forCategoryIdentifier:)]) {
            for (NSString *bid in appIds) {
                ((void (*)(id, SEL, id, id))objc_msgSend)(mutMap, @selector(addApplicationIdentifier:forCategoryIdentifier:), bid, catIdent);
            }
        }
        idx++;
    }

    fprintf(stderr, "VPM [AppLibrary] Built SBHLibraryCategoryMap categories=%ld apps=%lu\n",
            (long)idx, (unsigned long)allApps.count);
    fflush(stderr);

    id finalMap = [mutMap copy] ?: mutMap;
    dispatch_async(queue ?: dispatch_get_main_queue(), ^{
        completion(finalMap, nil);
    });
}
@end

// ============================================================================
// Minimal SpringBoardHome runtime hooks (no hand-drawn UI!)
// ============================================================================
@class HMHomeViewController;
static __weak HMHomeViewController *gHomeVC = nil;

@interface HMHomeViewController : UIViewController <UIGestureRecognizerDelegate>
@property (strong, nonatomic) CAGradientLayer *wallpaperGradient;
@property (strong, nonatomic) HMHomeAppDataSource *appDataSource;
@property (strong, nonatomic) HMAppLibraryCategoryMapSource *libraryMapSource;
@property (strong, nonatomic) id libraryMapProvider;
@property (strong, nonatomic) SBHIconManager *iconManager;
@property (strong, nonatomic) SBHIconModel *iconModel;
@property (strong, nonatomic) UIViewController *todayVC;
@property (strong, nonatomic) UIViewController *libraryVC;
@property (strong, nonatomic) UIWindow *dragPreviewWindow;
- (void)handleCloseBoxTappedForIconView:(UIView *)iconView;
@end

static NSString *BundleIdToLaunchForIcon(id icon) {
    if (!icon) return nil;
    Class widgetIconCls = NSClassFromString(@"SBWidgetIcon");
    if (widgetIconCls && [icon isKindOfClass:widgetIconCls]) {
        id activeW = [icon respondsToSelector:@selector(activeWidget)] ? [icon performSelector:@selector(activeWidget)] : nil;
        NSString *cbid = [activeW respondsToSelector:@selector(containerBundleIdentifier)]
            ? [activeW performSelector:@selector(containerBundleIdentifier)] : nil;
        if ([cbid isEqualToString:@"com.apple.springboard"] || [cbid isEqualToString:@"com.apple.AppPredictionUIWidget"]) {
            return nil; // App Suggestions icons launch individually
        }
        if ([cbid isEqualToString:@"com.apple.Batteries"]) {
            return @"com.apple.Preferences";
        }
        return cbid;
    }
    NSString *bid = [icon respondsToSelector:@selector(applicationBundleID)] ? [icon performSelector:@selector(applicationBundleID)] : nil;
    if (bid.length == 0 && [icon respondsToSelector:@selector(leafIdentifier)]) {
        bid = [icon performSelector:@selector(leafIdentifier)];
    }
    return bid;
}

static IMP gOrigIconTapped = NULL;
static IMP gOrigIconTappedFlags = NULL;
static void HMHandleIconTapCommon(id self, id iconView, void (^callOrig)(void)) {
    if ([self respondsToSelector:@selector(isEditing)] && ((BOOL (*)(id, SEL))objc_msgSend)(self, @selector(isEditing))) {
        if (callOrig) callOrig();
        return;
    }
    id icon = [iconView respondsToSelector:@selector(icon)] ? [iconView performSelector:@selector(icon)] : nil;
    Class folderIconCls = NSClassFromString(@"SBFolderIcon");
    BOOL isFolder = (folderIconCls && [icon isKindOfClass:folderIconCls]);
    if (!isFolder) {
        NSString *bid = BundleIdToLaunchForIcon(icon);
        if (bid.length > 0) {
            fprintf(stderr, "VPM [Launch] iconTapped bundleId=%s\n", bid.UTF8String);
            fflush(stderr);
            WriteLaunchRequest(bid);
            return;
        }
    }
    if (callOrig) callOrig();
}
static void HMIconTapped(id self, SEL _cmd, id iconView) {
    HMHandleIconTapCommon(self, iconView, ^{
        if (gOrigIconTapped) ((void (*)(id, SEL, id))gOrigIconTapped)(self, _cmd, iconView);
    });
}
static void HMIconTappedFlags(id self, SEL _cmd, id iconView, long long flags) {
    HMHandleIconTapCommon(self, iconView, ^{
        if (gOrigIconTappedFlags) ((void (*)(id, SEL, id, long long))gOrigIconTappedFlags)(self, _cmd, iconView, flags);
    });
}

static IMP gOrigLaunchFromIconView = NULL;
static void HMLaunchFromIconView(id self, SEL _cmd, id iconView, id actions, long long flags) {
    if ([self respondsToSelector:@selector(isEditing)] && ((BOOL (*)(id, SEL))objc_msgSend)(self, @selector(isEditing))) {
        return;
    }
    id icon = [iconView respondsToSelector:@selector(icon)] ? [iconView performSelector:@selector(icon)] : nil;
    Class folderIconCls = NSClassFromString(@"SBFolderIcon");
    BOOL isFolder = (folderIconCls && [icon isKindOfClass:folderIconCls]);
    if (!isFolder) {
        NSString *bid = BundleIdToLaunchForIcon(icon);
        if (bid.length > 0) {
            fprintf(stderr, "VPM [Launch] Launching app icon bundleId=%s\n", bid.UTF8String);
            fflush(stderr);
            WriteLaunchRequest(bid);
            return;
        }
    }
    if (gOrigLaunchFromIconView) {
        ((void (*)(id, SEL, id, id, long long))gOrigLaunchFromIconView)(self, _cmd, iconView, actions, flags);
    }
}

// ============================================================================
// Real Apple WidgetKit Host (ChronoServices + BatteryCenterUI + MobileTimerUI
// + AppPredictionUIWidget + UIKit UICalendarView + Weather.framework)
// Zero hand-drawn widget UI!
// ============================================================================
static NSString *const kExtBatteries = @"com.apple.Batteries.BatteriesAvocadoWidgetExtension";
static NSString *const kKindBatteries = @"BatteriesAvocadoWidget";
static NSString *const kExtClock = @"com.apple.mobiletimer.WorldClockWidget";
static NSString *const kKindClock = @"com.apple.mobiletimer.datetime";
static NSString *const kExtCalendar = @"com.apple.mobilecal.CalendarWidgetExtension";
static NSString *const kKindCalendar = @"com.apple.CalendarWidget.CalendarUpNextWidget";
static NSString *const kExtWeather = @"com.apple.weather.widget";
static NSString *const kKindWeather = @"com.apple.weather";
static NSString *const kExtAppSuggestions = @"com.apple.AppPredictionUIWidget";
static NSString *const kKindAppSuggestions = @"com.apple.AppPredictionUIWidget.AppSuggestions";

@interface HMDummyInvalidatable : NSObject
- (void)invalidate;
@end
@implementation HMDummyInvalidatable
- (void)invalidate {}
@end

@interface NSObject (HMWidgetKitSPI)
- (instancetype)initWithExtensionBundleIdentifier:(id)a containerBundleIdentifier:(id)b deviceIdentifier:(id)c;
- (instancetype)initWithExtensionIdentity:(id)a kind:(id)b supportedFamilies:(unsigned long long)c intentType:(id)d;
- (instancetype)initWithExtensionBundleIdentifier:(id)a containerBundleIdentifier:(id)b kind:(id)c supportedFamilies:(unsigned long long)d intentType:(id)e;
- (instancetype)initWithCHSWidgetFamilyMask:(unsigned long long)mask;
- (instancetype)initWithUniqueIdentifier:(id)u kind:(id)k extensionBundleIdentifier:(id)e containerBundleIdentifier:(id)c supportedGridSizeClasses:(id)s;
- (instancetype)initWithUniqueIdentifier:(id)u kind:(id)k extensionBundleIdentifier:(id)e containerBundleIdentifier:(id)c;
- (instancetype)initWithExtensionIdentity:(id)a kind:(id)b family:(long long)c intent:(id)d activityIdentifier:(id)e;
- (instancetype)initWithExtensionIdentity:(id)a kind:(id)b family:(long long)c intentReference:(id)d activityIdentifier:(id)e;
- (instancetype)initWithSize:(CGSize)size cornerRadius:(double)cornerRadius scaleFactor:(double)scaleFactor fontStyle:(long long)fontStyle;
- (instancetype)initWithSize:(CGSize)size cornerRadius:(double)cornerRadius;
- (instancetype)initWithMachServiceName:(NSString *)name options:(NSUInteger)options;
- (instancetype)initWithWidget:(id)w;
- (instancetype)initWithDelegate:(id)d;
@end

// Swift WidgetArchiveRenderer.swift + widgetkit_trampolines.S C-ABI entry points
extern id HMWidgetCreateTimelineRequest(id chsWidget, id chsMetrics, NSFileHandle *fileHandle, BOOL isDark, double scale) NS_RETURNS_RETAINED;
extern id HMWidgetCreatePlaceholderRequest(id extIdentity, const char *kind, id chsMetrics, NSFileHandle *fileHandle, BOOL isDark, double scale) NS_RETURNS_RETAINED;
extern NSArray *HMWidgetUnpackDescriptorFetchResult(id fetchResult) NS_RETURNS_RETAINED;
extern UIViewController *HMWidgetCreateHostingControllerFromArchive(const char *archivePath, id chsWidget, id chsMetrics, BOOL isDark, double scale) NS_RETURNS_RETAINED;

@protocol HMWidgetHostToExtensionXPC <NSObject>
- (void)getAllCurrentDescriptorsWithCompletion:(void (^)(id result))completion;
- (void)getCurrentDescriptorsWithCompletion:(void (^)(NSArray *descriptors))completion;
- (void)getPlaceholdersWithRequests:(NSArray *)requests completion:(void (^)(NSError *error))completion;
- (void)getTimelinesWithRequests:(NSArray *)requests isPreview:(BOOL)isPreview completion:(void (^)(NSError *error))completion;
- (void)invalidate;
@end

static id MakeRealCHSDescriptor(NSString *extBid, NSString *containerBid, NSString *kind,
                                NSString *displayName, NSString *descText, unsigned long long familyMask) {
    Class idCls = NSClassFromString(@"CHSExtensionIdentity");
    Class descCls = NSClassFromString(@"CHSMutableWidgetDescriptor");
    if (!idCls || !descCls) return nil;
    id extId = [[idCls alloc] initWithExtensionBundleIdentifier:extBid
                                      containerBundleIdentifier:containerBid
                                               deviceIdentifier:nil];
    if (!extId) return nil;
    id desc = nil;
    if ([descCls instancesRespondToSelector:@selector(initWithExtensionIdentity:kind:supportedFamilies:intentType:)]) {
        desc = [[descCls alloc] initWithExtensionIdentity:extId
                                                     kind:kind
                                        supportedFamilies:familyMask
                                               intentType:nil];
    } else if ([descCls instancesRespondToSelector:@selector(initWithExtensionBundleIdentifier:containerBundleIdentifier:kind:supportedFamilies:intentType:)]) {
        desc = [[descCls alloc] initWithExtensionBundleIdentifier:extBid
                                        containerBundleIdentifier:containerBid
                                                             kind:kind
                                                supportedFamilies:familyMask
                                                       intentType:nil];
    }
    if (!desc) return nil;
    if ([desc respondsToSelector:@selector(setDisplayName:)])
        ((void (*)(id, SEL, id))objc_msgSend)(desc, @selector(setDisplayName:), displayName);
    if ([desc respondsToSelector:@selector(setWidgetDescription:)])
        ((void (*)(id, SEL, id))objc_msgSend)(desc, @selector(setWidgetDescription:), descText);
    if ([desc respondsToSelector:@selector(setNativeContainerBundleIdentifier:)])
        ((void (*)(id, SEL, id))objc_msgSend)(desc, @selector(setNativeContainerBundleIdentifier:), containerBid);
    if ([desc respondsToSelector:@selector(setSdkVersion:)])
        ((void (*)(id, SEL, id))objc_msgSend)(desc, @selector(setSdkVersion:), @"27.0");
    if ([desc respondsToSelector:@selector(setPlatform:)])
        ((void (*)(id, SEL, unsigned long long))objc_msgSend)(desc, @selector(setPlatform:), 1ULL);
    if ([desc respondsToSelector:@selector(setWidgetVisibility:)])
        ((void (*)(id, SEL, long long))objc_msgSend)(desc, @selector(setWidgetVisibility:), 0LL);
    if ([desc respondsToSelector:@selector(setSupportsVibrantContent:)])
        ((void (*)(id, SEL, BOOL))objc_msgSend)(desc, @selector(setSupportsVibrantContent:), YES);
    if ([desc respondsToSelector:@selector(setPreferredBackgroundStyle:)])
        ((void (*)(id, SEL, long long))objc_msgSend)(desc, @selector(setPreferredBackgroundStyle:), 0LL);
    if ([desc respondsToSelector:@selector(setEnablement:)])
        ((void (*)(id, SEL, unsigned long long))objc_msgSend)(desc, @selector(setEnablement:), 0ULL);
    if ([desc respondsToSelector:@selector(isEnabled)] && !((BOOL (*)(id, SEL))objc_msgSend)(desc, @selector(isEnabled))) {
        if ([desc respondsToSelector:@selector(setEnablement:)])
            ((void (*)(id, SEL, unsigned long long))objc_msgSend)(desc, @selector(setEnablement:), 1ULL);
    }
    id immutable = [desc copy] ?: desc;
    static int descLogCount = 0;
    if (descLogCount < 6) {
        descLogCount++;
        BOOL en = [immutable respondsToSelector:@selector(isEnabled)] ? ((BOOL (*)(id, SEL))objc_msgSend)(immutable, @selector(isEnabled)) : YES;
        BOOL hid = [immutable respondsToSelector:@selector(isHidden)] ? ((BOOL (*)(id, SEL))objc_msgSend)(immutable, @selector(isHidden)) : NO;
        unsigned long long sc = [immutable respondsToSelector:@selector(sbh_supportedSizeClasses)]
            ? ((unsigned long long (*)(id, SEL))objc_msgSend)(immutable, @selector(sbh_supportedSizeClasses)) : 0ULL;
        fprintf(stderr, "VPM [WidgetKit] Built CHSWidgetDescriptor %s enabled=%d hidden=%d fam=0x%llx sbhSizes=0x%llx\n",
                extBid.UTF8String, en ? 1 : 0, hid ? 1 : 0, familyMask, sc);
        fflush(stderr);
    }
    return immutable;
}

static id MakeRealCHSExtension(NSString *extBid, NSString *containerBid, NSString *appName, NSArray *descriptors) {
    Class idCls = NSClassFromString(@"CHSExtensionIdentity");
    Class extCls = NSClassFromString(@"CHSMutableWidgetExtension");
    if (!idCls || !extCls || descriptors.count == 0) return nil;
    id extId = [[idCls alloc] initWithExtensionBundleIdentifier:extBid
                                      containerBundleIdentifier:containerBid
                                               deviceIdentifier:nil];
    id ext = [[extCls alloc] init];
    if (!ext || !extId) return nil;
    if ([ext respondsToSelector:@selector(setIdentity:)])
        ((void (*)(id, SEL, id))objc_msgSend)(ext, @selector(setIdentity:), extId);
    if ([ext respondsToSelector:@selector(setLocalizedDisplayName:)])
        ((void (*)(id, SEL, id))objc_msgSend)(ext, @selector(setLocalizedDisplayName:), appName);
    if ([ext respondsToSelector:@selector(setContainerBundleLocalizedDisplayName:)])
        ((void (*)(id, SEL, id))objc_msgSend)(ext, @selector(setContainerBundleLocalizedDisplayName:), appName);
    if ([ext respondsToSelector:@selector(setOrderedWidgetDescriptors:)])
        ((void (*)(id, SEL, id))objc_msgSend)(ext, @selector(setOrderedWidgetDescriptors:), descriptors);
    if ([ext respondsToSelector:@selector(setDataProtectionLevel:)])
        ((void (*)(id, SEL, long long))objc_msgSend)(ext, @selector(setDataProtectionLevel:), 0LL);
    return [ext copy] ?: ext;
}

static NSMutableDictionary<NSString *, id> *gLiveExtensionsByExtBid = nil;

static NSSet *BuildRealAppleWidgetExtensions(void) {
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        gLiveExtensionsByExtBid = [NSMutableDictionary dictionary];
        // CHSWidgetFamilyMask: Small = 1<<1 (0x2), Medium = 1<<2 (0x4), Large = 1<<3 (0x8)
        unsigned long long kSmall = (1ULL << 1);
        unsigned long long kMed   = (1ULL << 2);
        unsigned long long kLarge = (1ULL << 3);

        id dBat = MakeRealCHSDescriptor(kExtBatteries, @"com.apple.Batteries", kKindBatteries,
                                        @"Status", @"Check the battery status of your device and connected accessories.",
                                        kSmall | kMed | kLarge);
        id eBat = MakeRealCHSExtension(kExtBatteries, @"com.apple.Batteries", @"Batteries", dBat ? @[dBat] : @[]);
        if (eBat) gLiveExtensionsByExtBid[kExtBatteries] = eBat;

        id dClk = MakeRealCHSDescriptor(kExtClock, @"com.apple.mobiletimer", kKindClock,
                                        @"Clock", @"See the current time.",
                                        kSmall | kMed);
        id eClk = MakeRealCHSExtension(kExtClock, @"com.apple.mobiletimer", @"Clock", dClk ? @[dClk] : @[]);
        if (eClk) gLiveExtensionsByExtBid[kExtClock] = eClk;

        id dCal = MakeRealCHSDescriptor(kExtCalendar, @"com.apple.mobilecal", @"com.apple.CalendarWidget.CalendarMonthWidget",
                                        @"Calendar", @"View the current month and today's date at a glance.",
                                        kSmall | kMed | kLarge);
        id eCal = MakeRealCHSExtension(kExtCalendar, @"com.apple.mobilecal", @"Calendar", dCal ? @[dCal] : @[]);
        if (eCal) gLiveExtensionsByExtBid[kExtCalendar] = eCal;

        id dWx = MakeRealCHSDescriptor(kExtWeather, @"com.apple.weather", kKindWeather,
                                       @"Weather", @"See the current weather conditions and forecast for a location.",
                                       kSmall | kMed | kLarge);
        id eWx = MakeRealCHSExtension(kExtWeather, @"com.apple.weather", @"Weather", dWx ? @[dWx] : @[]);
        if (eWx) gLiveExtensionsByExtBid[kExtWeather] = eWx;

        fprintf(stderr, "VPM [WidgetKit] Registered %lu real CHSWidgetExtension(s)\n", (unsigned long)gLiveExtensionsByExtBid.count);
        fflush(stderr);
    });
    @synchronized (gLiveExtensionsByExtBid) {
        return [NSSet setWithArray:gLiveExtensionsByExtBid.allValues];
    }
}

static void UpdateLiveExtensionWithRealDescriptors(NSString *extBid, NSArray *realDescriptors) {
    if (extBid.length == 0 || realDescriptors.count == 0) return;
    // Filter to Home Screen / Today View supported widget families (Small/Medium/Large: 0x2|0x4|0x8 = 0xe).
    NSMutableArray *homeDescriptors = [NSMutableArray array];
    NSString *containerBid = nil;
    for (id d in realDescriptors) {
        unsigned long long fm = [d respondsToSelector:@selector(supportedFamilies)]
            ? ((unsigned long long (*)(id, SEL))objc_msgSend)(d, @selector(supportedFamilies)) : 0ULL;
        if ((fm & 0xeULL) != 0) {
            [homeDescriptors addObject:d];
            if (!containerBid && [d respondsToSelector:@selector(extensionIdentity)]) {
                id extId = [d performSelector:@selector(extensionIdentity)];
                if ([extId respondsToSelector:@selector(containerBundleIdentifier)]) {
                    containerBid = [extId performSelector:@selector(containerBundleIdentifier)];
                }
            }
        }
    }
    if (homeDescriptors.count == 0) return;
    NSString *appName = @"Widget";
    if ([extBid isEqualToString:kExtBatteries]) appName = @"Batteries";
    else if ([extBid isEqualToString:kExtClock]) appName = @"Clock";
    else if ([extBid isEqualToString:kExtCalendar]) appName = @"Calendar";
    else if ([extBid isEqualToString:kExtWeather]) appName = @"Weather";
    id updatedExt = MakeRealCHSExtension(extBid, containerBid ?: extBid, appName, homeDescriptors);
    if (!updatedExt) return;
    (void)BuildRealAppleWidgetExtensions();
    @synchronized (gLiveExtensionsByExtBid) {
        gLiveExtensionsByExtBid[extBid] = updatedExt;
    }
    fprintf(stderr, "VPM [WidgetKit] Updated AddWidgetSheet extension %s with %lu live .appex CHSWidgetDescriptor(s)\n",
            extBid.UTF8String, (unsigned long)homeDescriptors.count);
    fflush(stderr);
}

static void HMChronoNoOp0(id self, SEL _cmd) { (void)self; (void)_cmd; }
static void HMChronoNoOp1(id self, SEL _cmd, id a) { (void)self; (void)_cmd; (void)a; }
static id HMChronoReturnNil1(id self, SEL _cmd, BOOL a) { (void)self; (void)_cmd; (void)a; return nil; }
static id HMChronoCachedExtensions(id self, SEL _cmd, id opts) {
    (void)self; (void)_cmd; (void)opts;
    return BuildRealAppleWidgetExtensions();
}
static id HMChronoSubscribeExtensions(id self, SEL _cmd, id *errOut, id client, id opts, id *outExtensions) {
    (void)self; (void)_cmd; (void)client; (void)opts;
    if (errOut) *errOut = nil;
    if (outExtensions) *outExtensions = BuildRealAppleWidgetExtensions();
    return [[HMDummyInvalidatable alloc] init];
}
static void HMFetchGalleryContent(id self, SEL _cmd, unsigned long long gridSize, unsigned long long familyMask, void (^completion)(id, id)) {
    (void)self; (void)_cmd; (void)gridSize; (void)familyMask;
    if (completion) {
        dispatch_async(dispatch_get_main_queue(), ^{
            completion(@[], nil);
        });
    }
}

static IMP gOrigListViewIntrinsicSize = NULL;
static CGSize HMListViewIntrinsicContentSize(UIView *self, SEL _cmd) {
    CGSize sz = gOrigListViewIntrinsicSize
        ? ((CGSize (*)(id, SEL))gOrigListViewIntrinsicSize)(self, _cmd) : CGSizeZero;
    UIViewController *tvc = gHomeVC.todayVC;
    UIView *todayLV = (tvc && [tvc respondsToSelector:@selector(listView)])
        ? [tvc performSelector:@selector(listView)] : nil;
    if (self == todayLV && sz.width < 200.0) {
        CGFloat vw = tvc.view.bounds.size.width;
        if (vw < 200.0) vw = [UIScreen mainScreen].bounds.size.width;
        // Full screen width so SBIconListView's own symmetric layoutInsets (17pt left + 329pt cards + 17pt right) center perfectly!
        sz.width = vw;
    }
    return sz;
}

static BOOL HMReturnYES1(id self, SEL _cmd, id a);
static void InstallChronoServicesBridge(void) {
    static BOOL sInstalled = NO;
    if (sInstalled) return;
    sInstalled = YES;
    dlopen("/System/Library/PrivateFrameworks/ChronoServices.framework/ChronoServices", RTLD_NOW);
    dlopen("/System/Library/PrivateFrameworks/ChronoUIServices.framework/ChronoUIServices", RTLD_NOW);

    Class lvCls = NSClassFromString(@"SBIconListView");
    if (lvCls) {
        Method mSize = class_getInstanceMethod(lvCls, @selector(intrinsicContentSize));
        if (mSize && !gOrigListViewIntrinsicSize) {
            gOrigListViewIntrinsicSize = method_setImplementation(mSize, (IMP)HMListViewIntrinsicContentSize);
        }
    }

    Class connCls = NSClassFromString(@"CHSChronoServicesConnection");
    if (connCls) {
        Method m;
        if ((m = class_getInstanceMethod(connCls, NSSelectorFromString(@"_queue_createConnection"))))
            method_setImplementation(m, (IMP)HMChronoNoOp0);
        if ((m = class_getInstanceMethod(connCls, NSSelectorFromString(@"_queue_remoteTargetCreatingConnectionIfNecessary:"))))
            method_setImplementation(m, (IMP)HMChronoReturnNil1);
        if ((m = class_getInstanceMethod(connCls, NSSelectorFromString(@"subscribeToExtensions:fromClient:withOptions:outExtensions:"))))
            method_setImplementation(m, (IMP)HMChronoSubscribeExtensions);
        if ((m = class_getInstanceMethod(connCls, NSSelectorFromString(@"cachedExtensionsWithOptions:"))))
            method_setImplementation(m, (IMP)HMChronoCachedExtensions);
        if ((m = class_getInstanceMethod(connCls, NSSelectorFromString(@"addClient:"))))
            method_setImplementation(m, (IMP)HMChronoNoOp1);
        if ((m = class_getInstanceMethod(connCls, NSSelectorFromString(@"removeClient:"))))
            method_setImplementation(m, (IMP)HMChronoNoOp1);
        if ((m = class_getInstanceMethod(connCls, NSSelectorFromString(@"updateWidgetHostConfigurations:"))))
            method_setImplementation(m, (IMP)HMChronoNoOp1);
        if ((m = class_getInstanceMethod(connCls, NSSelectorFromString(@"updateWidgetHostActivationState:"))))
            method_setImplementation(m, (IMP)HMChronoNoOp1);
        if ((m = class_getInstanceMethod(connCls, NSSelectorFromString(@"removeWidgetHost:"))))
            method_setImplementation(m, (IMP)HMChronoNoOp1);
        if ((m = class_getInstanceMethod(connCls, NSSelectorFromString(@"performDescriptorDiscoveryForHost:"))))
            method_setImplementation(m, (IMP)HMChronoNoOp1);
        fprintf(stderr, "VPM [WidgetKit] Hooked CHSChronoServicesConnection=%p (no XPC trap)\n", connCls);
    }
    Class cfgCls = NSClassFromString(@"SBHAddWidgetSheetConfigurationManager");
    if (cfgCls) {
        Method m;
        if ((m = class_getInstanceMethod(cfgCls, NSSelectorFromString(@"_fetchGalleryContentForGridSize:withFamilyMask:completion:"))))
            method_setImplementation(m, (IMP)HMFetchGalleryContent);
        if ((m = class_getInstanceMethod(cfgCls, NSSelectorFromString(@"_isDescriptorAllowed:"))))
            method_setImplementation(m, (IMP)HMReturnYES1);
        if ((m = class_getInstanceMethod(cfgCls, NSSelectorFromString(@"_isDescriptorContainerUnprotected:"))))
            method_setImplementation(m, (IMP)HMReturnYES1);
        if ((m = class_getInstanceMethod(cfgCls, NSSelectorFromString(@"_isDescriptorSupported:"))))
            method_setImplementation(m, (IMP)HMReturnYES1);
        if ((m = class_getInstanceMethod(cfgCls, NSSelectorFromString(@"_isDescriptorUpdatedForSDKRequirements:"))))
            method_setImplementation(m, (IMP)HMReturnYES1);
        if ((m = class_getInstanceMethod(cfgCls, NSSelectorFromString(@"_isDescriptorVisibleByDefault:"))))
            method_setImplementation(m, (IMP)HMReturnYES1);
    }
    fflush(stderr);
}

// Real Apple WidgetKit XPC Client Manager: spawns and connects to unmodified
// Apple/3rd-party `.appex` virtual processes via VPM Mach bootstrap
// (`com.harmonios.widgetkit.<extBundleId>`), fetches real CHSWidgetDescriptors
// and real WidgetArchiver SwiftUI archives, and renders them via Apple's real
// WidgetKit.WidgetArchiver.unarchive + SwiftUI UIHostingController.
static void InstallWidgetArchiverRBSGuards(void) {
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        // WidgetKit.WidgetArchiver.unarchive acquires a short-lived RunningBoard
        // assertion via WidgetArchiverAssertionTracker on the current process pid.
        // Without runningboardd, RBSProcessHandle.currentProcess.pid can be 0,
        // causing +[RBSTarget targetWithPid:0] to throw "must specify a valid pid".
        Class rbsTargetCls = NSClassFromString(@"RBSTarget");
        if (rbsTargetCls) {
            SEL sel1 = @selector(targetWithPid:);
            Method m1 = class_getClassMethod(rbsTargetCls, sel1);
            if (m1) {
                IMP orig1 = method_getImplementation(m1);
                IMP repl1 = imp_implementationWithBlock(^id(id _self, int pid) {
                    int validPid = pid > 0 ? pid : (int)getpid();
                    return ((id (*)(id, SEL, int))orig1)(_self, sel1, validPid);
                });
                method_setImplementation(m1, repl1);
            }
            SEL sel2 = @selector(targetWithPid:environmentIdentifier:);
            Method m2 = class_getClassMethod(rbsTargetCls, sel2);
            if (m2) {
                IMP orig2 = method_getImplementation(m2);
                IMP repl2 = imp_implementationWithBlock(^id(id _self, int pid, id envId) {
                    int validPid = pid > 0 ? pid : (int)getpid();
                    return ((id (*)(id, SEL, int, id))orig2)(_self, sel2, validPid, envId);
                });
                method_setImplementation(m2, repl2);
            }
        }
        Class rbsPidCls = NSClassFromString(@"RBSProcessIdentifier");
        if (rbsPidCls) {
            SEL sel3 = @selector(identifierWithPid:);
            Method m3 = class_getClassMethod(rbsPidCls, sel3);
            if (m3) {
                IMP orig3 = method_getImplementation(m3);
                IMP repl3 = imp_implementationWithBlock(^id(id _self, int pid) {
                    int validPid = pid > 0 ? pid : (int)getpid();
                    return ((id (*)(id, SEL, int))orig3)(_self, sel3, validPid);
                });
                method_setImplementation(m3, repl3);
            }
            SEL sel4 = @selector(initWithPid:);
            Method m4 = class_getInstanceMethod(rbsPidCls, sel4);
            if (m4) {
                IMP orig4 = method_getImplementation(m4);
                IMP repl4 = imp_implementationWithBlock(^id(id _self, int pid) {
                    int validPid = pid > 0 ? pid : (int)getpid();
                    return ((id (*)(id, SEL, int))orig4)(_self, sel4, validPid);
                });
                method_setImplementation(m4, repl4);
            }
        }
        Class rbsAssertCls = NSClassFromString(@"RBSAssertion");
        if (rbsAssertCls) {
            SEL selA = @selector(acquireWithError:);
            Method mA = class_getInstanceMethod(rbsAssertCls, selA);
            if (mA) {
                IMP replA = imp_implementationWithBlock(^BOOL(id _self, NSError **outErr) {
                    if (outErr) *outErr = nil;
                    return YES;
                });
                method_setImplementation(mA, replA);
            }
            SEL selI = @selector(invalidateWithError:);
            Method mI = class_getInstanceMethod(rbsAssertCls, selI);
            if (mI) {
                IMP replI = imp_implementationWithBlock(^BOOL(id _self, NSError **outErr) {
                    if (outErr) *outErr = nil;
                    return YES;
                });
                method_setImplementation(mI, replI);
            }
        }
        fprintf(stderr, "VPM [WidgetKit] Installed RBS pid/assertion guards for WidgetArchiver\n");
        fflush(stderr);
    });
}

static NSArray *HMBuildHostBatteryDevices(void) {
    dlopen("/System/Library/PrivateFrameworks/BatteryCenter.framework/BatteryCenter", RTLD_NOW);
    Class devCls = NSClassFromString(@"BCBatteryDevice");
    if (!devCls) return @[];
    long long pct = -1;
    BOOL charging = NO;
    const char *envPct = getenv("HM_BATTERY_LEVEL");
    if (envPct && envPct[0]) {
        long parsed = strtol(envPct, NULL, 10);
        if (parsed >= 0 && parsed <= 100) pct = (long long)parsed;
    }
    const char *envChg = getenv("HM_BATTERY_CHARGING");
    if (envChg && (envChg[0] == '1' || envChg[0] == 't' || envChg[0] == 'T')) {
        charging = YES;
    }
    if (pct < 0) {
        UIDevice *u = [UIDevice currentDevice];
        u.batteryMonitoringEnabled = YES;
        float lvl = u.batteryLevel;
        if (lvl >= 0.0f && lvl <= 1.0f) {
            pct = (long long)llroundf(lvl * 100.0f);
            charging = (u.batteryState == UIDeviceBatteryStateCharging || u.batteryState == UIDeviceBatteryStateFull);
        }
    }
    if (pct < 0) pct = 80;
    SEL facSel = NSSelectorFromString(@"batteryDeviceWithIdentifier:vendor:productIdentifier:parts:matchIdentifier:");
    if (![devCls respondsToSelector:facSel]) return @[];
    id dev = ((id (*)(id, SEL, id, long long, long long, unsigned long long, id))objc_msgSend)(
        devCls, facSel, @"hm-internal-battery", 1LL, 0x0001LL, 0ULL, @"hm-internal-battery");
    if (!dev) return @[];
    if ([dev respondsToSelector:@selector(setInternal:)])
        ((void (*)(id, SEL, BOOL))objc_msgSend)(dev, @selector(setInternal:), YES);
    if ([dev respondsToSelector:@selector(setConnected:)])
        ((void (*)(id, SEL, BOOL))objc_msgSend)(dev, @selector(setConnected:), YES);
    if ([dev respondsToSelector:@selector(setPowerSource:)])
        ((void (*)(id, SEL, BOOL))objc_msgSend)(dev, @selector(setPowerSource:), YES);
    if ([dev respondsToSelector:@selector(setCharging:)])
        ((void (*)(id, SEL, BOOL))objc_msgSend)(dev, @selector(setCharging:), charging);
    if ([dev respondsToSelector:@selector(setPercentCharge:)])
        ((void (*)(id, SEL, long long))objc_msgSend)(dev, @selector(setPercentCharge:), pct);
    if ([dev respondsToSelector:@selector(setPowerSourceState:)])
        ((void (*)(id, SEL, long long))objc_msgSend)(dev, @selector(setPowerSourceState:), charging ? 1LL : 2LL);
    if ([dev respondsToSelector:@selector(setTransportType:)])
        ((void (*)(id, SEL, long long))objc_msgSend)(dev, @selector(setTransportType:), 1LL);
    if ([dev respondsToSelector:@selector(setName:)])
        ((void (*)(id, SEL, id))objc_msgSend)(dev, @selector(setName:), @"iPhone");
    if ([dev respondsToSelector:@selector(setLowBattery:)])
        ((void (*)(id, SEL, BOOL))objc_msgSend)(dev, @selector(setLowBattery:), pct <= 20);
    return @[dev];
}

static void InstallBatteryCenterBridge(void) {
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        dlopen("/System/Library/PrivateFrameworks/BatteryCenter.framework/BatteryCenter", RTLD_NOW);
        Class ctrlCls = NSClassFromString(@"BCBatteryDeviceController");
        if (!ctrlCls) return;
        SEL selDevs = NSSelectorFromString(@"connectedDevices");
        Method mDevs = class_getInstanceMethod(ctrlCls, selDevs);
        if (mDevs) {
            IMP orig = method_getImplementation(mDevs);
            IMP repl = imp_implementationWithBlock(^NSArray *(id _self) {
                NSArray *real = ((NSArray *(*)(id, SEL))orig)(_self, selDevs);
                if (real.count > 0) return real;
                return HMBuildHostBatteryDevices();
            });
            method_setImplementation(mDevs, repl);
        }
        SEL selObs = NSSelectorFromString(@"addBatteryDeviceObserver:queue:");
        Method mObs = class_getInstanceMethod(ctrlCls, selObs);
        if (mObs) {
            IMP origObs = method_getImplementation(mObs);
            IMP replObs = imp_implementationWithBlock(^void(id _self, id observer, dispatch_queue_t q) {
                ((void (*)(id, SEL, id, dispatch_queue_t))origObs)(_self, selObs, observer, q);
                if (observer && [observer respondsToSelector:NSSelectorFromString(@"connectedDevicesDidChange:")]) {
                    NSArray *devs = HMBuildHostBatteryDevices();
                    dispatch_queue_t targetQ = q ?: dispatch_get_main_queue();
                    dispatch_async(targetQ, ^{
                        ((void (*)(id, SEL, id))objc_msgSend)(observer, NSSelectorFromString(@"connectedDevicesDidChange:"), devs);
                    });
                }
            });
            method_setImplementation(mObs, replObs);
        }
        fprintf(stderr, "VPM [WidgetKit] Installed BCBatteryDeviceController bridge for BatteryCenterUI\n");
        fflush(stderr);
    });
}

@interface HMRealWidgetKitManager : NSObject
@property (strong, nonatomic) dispatch_queue_t xpcQueue;
@property (strong, nonatomic) NSMutableDictionary<NSString *, NSXPCConnection *> *connections;
@property (strong, nonatomic) NSMutableDictionary<NSString *, NSArray *> *descriptorsByExt;
@property (strong, nonatomic) NSMutableDictionary<NSString *, NSMutableArray *> *pendingDescriptorCallbacks;
@property (strong, nonatomic) NSMutableDictionary<NSString *, NSString *> *archiveCache;
@property (strong, nonatomic) NSMutableDictionary<NSString *, NSMutableArray *> *pendingArchiveCallbacks;
+ (instancetype)shared;
- (NSXPCConnection *)connectionForExtension:(NSString *)extBid;
- (void)renderWidgetForExtension:(NSString *)extBid
               containerBundleId:(NSString *)containerBid
                            kind:(NSString *)kind
                          family:(long long)family
                            size:(CGSize)size
                          isDark:(BOOL)isDark
                      completion:(void (^)(NSString *archivePath, id chsWidget, id chsMetrics))completion;
@end

@implementation HMRealWidgetKitManager

+ (instancetype)shared {
    static HMRealWidgetKitManager *sShared = nil;
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        sShared = [[HMRealWidgetKitManager alloc] init];
    });
    return sShared;
}

- (instancetype)init {
    self = [super init];
    if (self) {
        _xpcQueue = dispatch_queue_create("fun.oboard.harmonios.widgetkit.xpc", DISPATCH_QUEUE_CONCURRENT);
        _connections = [NSMutableDictionary dictionary];
        _descriptorsByExt = [NSMutableDictionary dictionary];
        _pendingDescriptorCallbacks = [NSMutableDictionary dictionary];
        _archiveCache = [NSMutableDictionary dictionary];
        _pendingArchiveCallbacks = [NSMutableDictionary dictionary];
        InstallWidgetArchiverRBSGuards();
        InstallBatteryCenterBridge();
    }
    return self;
}

- (NSXPCInterface *)hostToExtensionInterface {
    static NSXPCInterface *sIface = nil;
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        Protocol *proto = objc_getProtocol("_TtP9WidgetKit26HostToExtensionXPCInterface_");
        if (!proto) proto = NSProtocolFromString(@"WidgetKit.HostToExtensionXPCInterface");
        if (!proto) proto = @protocol(HMWidgetHostToExtensionXPC);
        NSXPCInterface *iface = [NSXPCInterface interfaceWithProtocol:proto];

        NSMutableSet<Class> *allowed = [NSMutableSet setWithObjects:
            [NSArray class], [NSSet class], [NSDictionary class], [NSString class],
            [NSNumber class], [NSData class], [NSDate class], [NSURL class],
            [NSError class], [NSFileHandle class], nil];
        NSArray<NSString *> *wkClasses = @[
            @"_TtC9WidgetKit21DescriptorFetchResult",
            @"_TtC9WidgetKit15TimelineRequest",
            @"_TtC9WidgetKit18PlaceholderRequest",
            @"CHSWidgetDescriptor",
            @"CHSControlDescriptor",
            @"CHSLiveActivityDescriptor",
            @"CHSWidget",
            @"CHSWidgetMetrics",
            @"CHSExtensionIdentity",
            @"CHSIntentReference",
            @"CHSIntentRecommendationsContainer",
            @"CHSIntentRecommendation",
            @"INIntent",
            @"INAppIntent",
            @"LNAction",
        ];
        for (NSString *cn in wkClasses) {
            Class c = NSClassFromString(cn);
            if (c) [allowed addObject:c];
        }
        [iface setClasses:allowed forSelector:@selector(getAllCurrentDescriptorsWithCompletion:) argumentIndex:0 ofReply:YES];
        [iface setClasses:allowed forSelector:@selector(getCurrentDescriptorsWithCompletion:) argumentIndex:0 ofReply:YES];
        [iface setClasses:allowed forSelector:@selector(getTimelinesWithRequests:isPreview:completion:) argumentIndex:0 ofReply:NO];
        [iface setClasses:allowed forSelector:@selector(getTimelinesWithRequests:isPreview:completion:) argumentIndex:0 ofReply:YES];
        [iface setClasses:allowed forSelector:@selector(getPlaceholdersWithRequests:completion:) argumentIndex:0 ofReply:NO];
        [iface setClasses:allowed forSelector:@selector(getPlaceholdersWithRequests:completion:) argumentIndex:0 ofReply:YES];
        sIface = iface;
    });
    return sIface;
}

- (NSXPCConnection *)connectionForExtension:(NSString *)extBid {
    if (extBid.length == 0) return nil;
    @synchronized (self.connections) {
        NSXPCConnection *existing = self.connections[extBid];
        if (existing) return existing;
        NSString *svcName = [@"com.harmonios.widgetkit." stringByAppendingString:extBid];
        Class xpcConnCls = [NSXPCConnection class];
        // NSXPCConnectionPrivileged (1 << 12) routes through Mach bootstrap_look_up in VPM MachHub.
        NSXPCConnection *conn = [(id)[xpcConnCls alloc] initWithMachServiceName:svcName options:(1ULL << 12)];
        conn.remoteObjectInterface = [self hostToExtensionInterface];
        __weak typeof(self) weakSelf = self;
        conn.interruptionHandler = ^{
            fprintf(stderr, "VPM [WidgetKitXPC] Connection interrupted: %s\n", svcName.UTF8String);
            fflush(stderr);
        };
        conn.invalidationHandler = ^{
            fprintf(stderr, "VPM [WidgetKitXPC] Connection invalidated: %s\n", svcName.UTF8String);
            fflush(stderr);
            @synchronized (weakSelf.connections) {
                if (weakSelf.connections[extBid] == conn) {
                    [weakSelf.connections removeObjectForKey:extBid];
                }
            }
        };
        [conn resume];
        self.connections[extBid] = conn;
        fprintf(stderr, "VPM [WidgetKitXPC] Opened NSXPCConnection to %s (%p)\n", svcName.UTF8String, conn);
        fflush(stderr);
        return conn;
    }
}

typedef struct {
    double top;
    double leading;
    double bottom;
    double trailing;
} HMCHSEdgeInsets;

void HMExtractWidgetMetricsInfo(id chsWidget, id chsMetrics, long long *outFamily, double *outMargins4, double *outCornerRadius) {
    if (outFamily) {
        long long fam = 1;
        if (chsWidget && [chsWidget respondsToSelector:@selector(family)]) {
            fam = ((long long (*)(id, SEL))objc_msgSend)(chsWidget, @selector(family));
        }
        *outFamily = fam;
    }
    if (outMargins4) {
        HMCHSEdgeInsets ins = {16.0, 16.0, 16.0, 16.0};
        if (chsMetrics && [chsMetrics respondsToSelector:@selector(contentMargins)]) {
            ins = ((HMCHSEdgeInsets (*)(id, SEL))objc_msgSend)(chsMetrics, @selector(contentMargins));
        }
        outMargins4[0] = ins.top;
        outMargins4[1] = ins.leading;
        outMargins4[2] = ins.bottom;
        outMargins4[3] = ins.trailing;
    }
    if (outCornerRadius) {
        double cr = 22.0;
        if (chsMetrics && [chsMetrics respondsToSelector:@selector(cornerRadius)]) {
            double v = ((double (*)(id, SEL))objc_msgSend)(chsMetrics, @selector(cornerRadius));
            if (v > 1.0 && v < 60.0) cr = v;
        }
        *outCornerRadius = cr;
    }
}

- (id)buildCHSWidgetMetricsForSize:(CGSize)size family:(long long)family scale:(double)scale {
    (void)scale;
    // Prefer Apple's own SBHWidgetMetricsProvider when available so margins,
    // cornerRadius, and layoutInsets match SpringBoardHome's exact layout.
    id provider = (gHomeVC.iconManager && [gHomeVC.iconManager respondsToSelector:@selector(widgetMetricsProvider)])
        ? [gHomeVC.iconManager performSelector:@selector(widgetMetricsProvider)] : nil;
    id sysMetrics = nil;
    SEL sysSel = NSSelectorFromString(@"systemMetricsForFamily:");
    if (provider && [provider respondsToSelector:sysSel]) {
        sysMetrics = ((id (*)(id, SEL, long long))objc_msgSend)(provider, sysSel, family);
        static NSMutableSet *loggedFams = nil;
        if (!loggedFams) loggedFams = [NSMutableSet set];
        if (sysMetrics && ![loggedFams containsObject:@(family)]) {
            [loggedFams addObject:@(family)];
            fprintf(stderr, "VPM [WidgetMetrics] family=%lld card=%.1fx%.1f systemMetrics=%s\n",
                    family, size.width, size.height, [[sysMetrics description] UTF8String]);
            fflush(stderr);
        }
    }
    Class metricsCls = NSClassFromString(@"CHSWidgetMetrics");
    if (!metricsCls) return sysMetrics;
    // Use systemMetrics directly if its size fits our card; otherwise build with
    // exact card size + systemMetrics.margins (or 14pt fallback) and unit scaleFactor=1.0.
    if (sysMetrics && [sysMetrics respondsToSelector:@selector(size)]) {
        CGSize smSz = ((CGSize (*)(id, SEL))objc_msgSend)(sysMetrics, @selector(size));
        if (smSz.width > 20.0 && smSz.height > 20.0 &&
            fabs(smSz.width - size.width) <= 4.0 && fabs(smSz.height - size.height) <= 4.0) {
            return sysMetrics;
        }
    }
    id margins = (sysMetrics && [sysMetrics respondsToSelector:@selector(margins)])
        ? [sysMetrics performSelector:@selector(margins)] : nil;
    Class marginsCls = NSClassFromString(@"CHSWidgetMargins");
    SEL marginsInitSel = NSSelectorFromString(@"initWithSafeAreaInsets:layoutInsets:contentMargins:backgroundRemovedContentMargins:");
    SEL metricsMarginsSel = NSSelectorFromString(@"initWithSize:cornerRadius:scaleFactor:fontStyle:margins:supportsDynamicText:");
    if (!margins && marginsCls && [marginsCls instancesRespondToSelector:marginsInitSel]) {
        HMCHSEdgeInsets contentPad = { 14.0, 14.0, 14.0, 14.0 };
        HMCHSEdgeInsets zeroPad = { 0.0, 0.0, 0.0, 0.0 };
        margins = ((id (*)(id, SEL, HMCHSEdgeInsets, HMCHSEdgeInsets, HMCHSEdgeInsets, HMCHSEdgeInsets))objc_msgSend)(
            [marginsCls alloc], marginsInitSel, contentPad, zeroPad, contentPad, contentPad);
    }
    if (margins && [metricsCls instancesRespondToSelector:metricsMarginsSel]) {
        return ((id (*)(id, SEL, CGSize, double, double, long long, id, unsigned long long))objc_msgSend)(
            [metricsCls alloc], metricsMarginsSel, size, 22.0, 1.0, 0LL, margins, 1ULL);
    }
    if ([metricsCls instancesRespondToSelector:@selector(initWithSize:cornerRadius:scaleFactor:fontStyle:)]) {
        return [[metricsCls alloc] initWithSize:size cornerRadius:22.0 scaleFactor:1.0 fontStyle:0LL];
    }
    if ([metricsCls instancesRespondToSelector:@selector(initWithSize:cornerRadius:)]) {
        return [[metricsCls alloc] initWithSize:size cornerRadius:22.0];
    }
    return sysMetrics;
}

- (id)buildCHSWidgetForExt:(NSString *)extBid container:(NSString *)containerBid kind:(NSString *)kind family:(long long)family descriptor:(id)descriptor {
    Class idCls = NSClassFromString(@"CHSExtensionIdentity");
    Class wCls = NSClassFromString(@"CHSWidget");
    if (!idCls || !wCls) return nil;
    id extId = nil;
    if (descriptor && [descriptor respondsToSelector:@selector(extensionIdentity)]) {
        extId = [descriptor performSelector:@selector(extensionIdentity)];
    }
    if (!extId) {
        extId = [[idCls alloc] initWithExtensionBundleIdentifier:extBid
                                       containerBundleIdentifier:(containerBid.length ? containerBid : extBid)
                                                deviceIdentifier:nil];
    }
    if (!extId) return nil;
    id intentRef = (descriptor && [descriptor respondsToSelector:@selector(defaultIntentReference)])
        ? [descriptor performSelector:@selector(defaultIntentReference)] : nil;
    id defaultIntent = (!intentRef && descriptor && [descriptor respondsToSelector:@selector(defaultIntent)])
        ? [descriptor performSelector:@selector(defaultIntent)] : nil;
    if (!intentRef && !defaultIntent && descriptor && [descriptor respondsToSelector:@selector(intentType)]) {
        NSString *intentType = [descriptor performSelector:@selector(intentType)];
        if ([intentType isKindOfClass:[NSString class]] && intentType.length > 0) {
            dlopen("/System/Library/Frameworks/Intents.framework/Intents", RTLD_NOW);
            NSString *appIntentId = intentType;
            if ([appIntentId hasPrefix:@"appintent:"]) {
                appIntentId = [appIntentId substringFromIndex:[@"appintent:" length]];
            }
            Class appIntentCls = NSClassFromString(@"INAppIntent");
            SEL initSel = NSSelectorFromString(@"initWithAppBundleIdentifier:extensionBundleIdentifier:appIntentIdentifier:serializedParameters:");
            if (appIntentCls && [appIntentCls instancesRespondToSelector:initSel]) {
                NSString *appBid = containerBid.length > 0 ? containerBid : extBid;
                defaultIntent = ((id (*)(id, SEL, id, id, id, id))objc_msgSend)(
                    [appIntentCls alloc], initSel, appBid, extBid, appIntentId, @{});
                Class refCls = NSClassFromString(@"CHSIntentReference");
                if (defaultIntent && refCls && [refCls instancesRespondToSelector:@selector(initWithIntent:)]) {
                    intentRef = ((id (*)(id, SEL, id))objc_msgSend)([refCls alloc], @selector(initWithIntent:), defaultIntent);
                }
                fprintf(stderr, "VPM [WidgetKitXPC] Built default INAppIntent for %s kind=%s intentType=%s -> intent=%p ref=%p\n",
                        extBid.UTF8String, kind.UTF8String, intentType.UTF8String, defaultIntent, intentRef);
                fflush(stderr);
            }
        }
    }
    if (intentRef && [wCls instancesRespondToSelector:@selector(initWithExtensionIdentity:kind:family:intentReference:activityIdentifier:)]) {
        return [[wCls alloc] initWithExtensionIdentity:extId kind:kind family:family intentReference:intentRef activityIdentifier:nil];
    }
    if ([wCls instancesRespondToSelector:@selector(initWithExtensionIdentity:kind:family:intent:activityIdentifier:)]) {
        return [[wCls alloc] initWithExtensionIdentity:extId kind:kind family:family intent:defaultIntent activityIdentifier:nil];
    }
    return nil;
}

- (void)fetchDescriptorsForExtension:(NSString *)extBid attempt:(int)attempt resolveAll:(void (^)(NSArray *))resolveAll {
    NSXPCConnection *conn = [self connectionForExtension:extBid];
    if (!conn) {
        resolveAll(@[]);
        return;
    }
    __block BOOL finished = NO;
    id proxy = [conn remoteObjectProxyWithErrorHandler:^(NSError *err) {
        fprintf(stderr, "VPM [WidgetKitXPC] getAllCurrentDescriptors XPC error (attempt %d) for %s: %s\n",
                attempt, extBid.UTF8String, err.description.UTF8String);
        fflush(stderr);
        if (!finished) {
            finished = YES;
            if (attempt < 3) {
                dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(2.5 * NSEC_PER_SEC)), self.xpcQueue, ^{
                    [self fetchDescriptorsForExtension:extBid attempt:(attempt + 1) resolveAll:resolveAll];
                });
            } else {
                resolveAll(@[]);
            }
        }
    }];
    fprintf(stderr, "VPM [WidgetKitXPC] Calling getAllCurrentDescriptorsWithCompletion (attempt %d) on %s...\n",
            attempt, extBid.UTF8String);
    fflush(stderr);
    [proxy getAllCurrentDescriptorsWithCompletion:^(id result) {
        if (finished) return;
        finished = YES;
        NSArray *descs = result ? HMWidgetUnpackDescriptorFetchResult(result) : @[];
        fprintf(stderr, "VPM [WidgetKitXPC] %s returned %lu real CHSWidgetDescriptor(s) (raw=%s)\n",
                extBid.UTF8String, (unsigned long)descs.count, result ? [result description].UTF8String : "nil");
        for (id d in descs) {
            NSString *k = [d respondsToSelector:@selector(kind)] ? [d performSelector:@selector(kind)] : @"?";
            NSString *dn = [d respondsToSelector:@selector(displayName)] ? [d performSelector:@selector(displayName)] : @"?";
            NSString *it = [d respondsToSelector:@selector(intentType)] ? [d performSelector:@selector(intentType)] : nil;
            unsigned long long fm = [d respondsToSelector:@selector(supportedFamilies)]
                ? ((unsigned long long (*)(id, SEL))objc_msgSend)(d, @selector(supportedFamilies)) : 0ULL;
            fprintf(stderr, "  VPM [WidgetKitXPC]   descriptor kind=%s displayName=%s families=0x%llx intentType=%s\n",
                    k.UTF8String, dn.UTF8String, fm, it ? it.UTF8String : "nil");
        }
        fflush(stderr);
        if (descs.count > 0) {
            UpdateLiveExtensionWithRealDescriptors(extBid, descs);
        }
        resolveAll(descs ?: @[]);
    }];
}

- (void)ensureDescriptorsForExtension:(NSString *)extBid completion:(void (^)(NSArray *descriptors))completion {
    @synchronized (self.descriptorsByExt) {
        NSArray *cached = self.descriptorsByExt[extBid];
        if (cached) {
            if (completion) completion(cached);
            return;
        }
        NSMutableArray *waiters = self.pendingDescriptorCallbacks[extBid];
        if (waiters) {
            if (completion) [waiters addObject:[completion copy]];
            return;
        }
        waiters = [NSMutableArray array];
        if (completion) [waiters addObject:[completion copy]];
        self.pendingDescriptorCallbacks[extBid] = waiters;
    }
    void (^resolveAll)(NSArray *) = ^(NSArray *descs) {
        NSArray *callbacks = nil;
        @synchronized (self.descriptorsByExt) {
            if (descs.count > 0) self.descriptorsByExt[extBid] = descs;
            callbacks = [self.pendingDescriptorCallbacks[extBid] copy];
            [self.pendingDescriptorCallbacks removeObjectForKey:extBid];
        }
        for (void (^cb)(NSArray *) in callbacks) {
            cb(descs ?: @[]);
        }
    };
    [self fetchDescriptorsForExtension:extBid attempt:1 resolveAll:resolveAll];
}

- (void)renderWidgetForExtension:(NSString *)extBid
               containerBundleId:(NSString *)containerBid
                            kind:(NSString *)requestedKind
                          family:(long long)family
                            size:(CGSize)size
                          isDark:(BOOL)isDark
                      completion:(void (^)(NSString *archivePath, id chsWidget, id chsMetrics))completion {
    if (extBid.length == 0 || size.width < 20.0 || size.height < 20.0) {
        if (completion) completion(nil, nil, nil);
        return;
    }
    double scale = [UIScreen mainScreen].scale;
    if (scale < 1.0) scale = 3.0;

    dispatch_async(self.xpcQueue, ^{
        [self ensureDescriptorsForExtension:extBid completion:^(NSArray *descs) {
            // Resolve exact real widget kind & descriptor from the .appex's own CHSWidgetDescriptors!
            NSString *resolvedKind = requestedKind;
            NSString *resolvedContainer = containerBid;
            id matchedDescriptor = nil;
            for (id d in descs) {
                NSString *dk = [d respondsToSelector:@selector(kind)] ? [d performSelector:@selector(kind)] : nil;
                if (dk.length > 0 && [dk isEqualToString:requestedKind]) {
                    matchedDescriptor = d;
                    break;
                }
            }
            if (!matchedDescriptor && descs.count > 0) {
                // Pick first descriptor supporting the requested family, or simply first descriptor.
                unsigned long long famBit = (1ULL << family);
                id chosen = descs.firstObject;
                for (id d in descs) {
                    unsigned long long fm = [d respondsToSelector:@selector(supportedFamilies)]
                        ? ((unsigned long long (*)(id, SEL))objc_msgSend)(d, @selector(supportedFamilies)) : 0ULL;
                    if ((fm & famBit) != 0) {
                        chosen = d;
                        break;
                    }
                }
                matchedDescriptor = chosen;
                NSString *dk = [chosen respondsToSelector:@selector(kind)] ? [chosen performSelector:@selector(kind)] : nil;
                if (dk.length > 0) resolvedKind = dk;
                id extId = [chosen respondsToSelector:@selector(extensionIdentity)] ? [chosen performSelector:@selector(extensionIdentity)] : nil;
                NSString *cb = [extId respondsToSelector:@selector(containerBundleIdentifier)]
                    ? [extId performSelector:@selector(containerBundleIdentifier)] : nil;
                if (cb.length > 0) resolvedContainer = cb;
                fprintf(stderr, "VPM [WidgetKitXPC] Resolved kind for %s: %s -> %s (container=%s)\n",
                        extBid.UTF8String, requestedKind.UTF8String, resolvedKind.UTF8String,
                        resolvedContainer ? resolvedContainer.UTF8String : "nil");
                fflush(stderr);
            }

            id chsWidget = [self buildCHSWidgetForExt:extBid container:resolvedContainer kind:resolvedKind family:family descriptor:matchedDescriptor];
            id chsMetrics = [self buildCHSWidgetMetricsForSize:size family:family scale:scale];
            if (!chsWidget || !chsMetrics) {
                fprintf(stderr, "VPM [WidgetKitXPC] Failed to build CHSWidget/CHSWidgetMetrics for %s\n", extBid.UTF8String);
                fflush(stderr);
                if (completion) completion(nil, nil, nil);
                return;
            }

            NSString *safeExt = [extBid stringByReplacingOccurrencesOfString:@"." withString:@"_"];
            NSString *safeKind = [resolvedKind stringByReplacingOccurrencesOfString:@"." withString:@"_"];
            NSString *cacheKey = [NSString stringWithFormat:@"%@__%@__f%lld__%dx%d__d%d",
                                  safeExt, safeKind, family, (int)llround(size.width), (int)llround(size.height), isDark ? 1 : 0];
            @synchronized (self.archiveCache) {
                NSString *cachedPath = self.archiveCache[cacheKey];
                if (cachedPath.length > 0 && [[NSFileManager defaultManager] fileExistsAtPath:cachedPath]) {
                    if (completion) completion(cachedPath, chsWidget, chsMetrics);
                    return;
                }
                NSMutableArray *waiters = self.pendingArchiveCallbacks[cacheKey];
                if (waiters) {
                    if (completion) [waiters addObject:[completion copy]];
                    return;
                }
                waiters = [NSMutableArray array];
                if (completion) [waiters addObject:[completion copy]];
                self.pendingArchiveCallbacks[cacheKey] = waiters;
            }
            void (^finishArchive)(NSString *) = ^(NSString *path) {
                NSArray *callbacks = nil;
                @synchronized (self.archiveCache) {
                    if (path.length > 0) self.archiveCache[cacheKey] = path;
                    callbacks = [self.pendingArchiveCallbacks[cacheKey] copy];
                    [self.pendingArchiveCallbacks removeObjectForKey:cacheKey];
                }
                for (void (^cb)(NSString *, id, id) in callbacks) {
                    cb(path, chsWidget, chsMetrics);
                }
            };
            NSString *archivePath = [NSTemporaryDirectory() stringByAppendingPathComponent:
                                     [NSString stringWithFormat:@"wk_%@_%u.archive", cacheKey, arc4random()]];
            [[NSFileManager defaultManager] createFileAtPath:archivePath contents:[NSData data] attributes:nil];
            NSFileHandle *fh = [NSFileHandle fileHandleForWritingAtPath:archivePath];
            if (!fh) {
                fprintf(stderr, "VPM [WidgetKitXPC] Failed to open archive fileHandle at %s\n", archivePath.UTF8String);
                fflush(stderr);
                finishArchive(nil);
                return;
            }

            id timelineReq = HMWidgetCreateTimelineRequest(chsWidget, chsMetrics, fh, isDark, scale);
            if (!timelineReq) {
                [fh closeFile];
                fprintf(stderr, "VPM [WidgetKitXPC] HMWidgetCreateTimelineRequest returned nil for %s\n", extBid.UTF8String);
                fflush(stderr);
                finishArchive(nil);
                return;
            }

            NSXPCConnection *conn = [self connectionForExtension:extBid];
            id proxy = [conn remoteObjectProxyWithErrorHandler:^(NSError *err) {
                [fh closeFile];
                fprintf(stderr, "VPM [WidgetKitXPC] getTimelines XPC error for %s: %s\n",
                        extBid.UTF8String, err.description.UTF8String);
                fflush(stderr);
                finishArchive(nil);
            }];
            fprintf(stderr, "VPM [WidgetKitXPC] Requesting real timeline from %s kind=%s fam=%lld size=%.0fx%.0f -> %s\n",
                    extBid.UTF8String, resolvedKind.UTF8String, family, size.width, size.height, archivePath.UTF8String);
            fflush(stderr);
            [proxy getTimelinesWithRequests:@[timelineReq] isPreview:NO completion:^(NSError *err) {
                [fh closeFile];
                NSDictionary *attrs = [[NSFileManager defaultManager] attributesOfItemAtPath:archivePath error:nil];
                unsigned long long fileSize = [attrs[NSFileSize] unsignedLongLongValue];
                fprintf(stderr, "VPM [WidgetKitXPC] getTimelines reply for %s: err=%s bytes=%llu\n",
                        extBid.UTF8String, err ? err.description.UTF8String : "nil", fileSize);
                fflush(stderr);
                if (!err && fileSize > 0) {
                    finishArchive(archivePath);
                    return;
                }
                // Next try real .appex preview timeline (isPreview:YES) before redacted placeholder
                void (^tryPlaceholder)(void) = ^{
                    NSString *phPath = [NSTemporaryDirectory() stringByAppendingPathComponent:
                                        [NSString stringWithFormat:@"wk_ph_%@_%u.archive", cacheKey, arc4random()]];
                    [[NSFileManager defaultManager] createFileAtPath:phPath contents:[NSData data] attributes:nil];
                    NSFileHandle *phFh = [NSFileHandle fileHandleForWritingAtPath:phPath];
                    id extId = [chsWidget respondsToSelector:@selector(extensionIdentity)]
                        ? [chsWidget performSelector:@selector(extensionIdentity)] : nil;
                    id phReq = (phFh && extId)
                        ? HMWidgetCreatePlaceholderRequest(extId, resolvedKind.UTF8String, chsMetrics, phFh, isDark, scale)
                        : nil;
                    if (!phReq) {
                        [phFh closeFile];
                        finishArchive(nil);
                        return;
                    }
                    id phProxy = [conn remoteObjectProxyWithErrorHandler:^(NSError *phErr) {
                        [phFh closeFile];
                        fprintf(stderr, "VPM [WidgetKitXPC] getPlaceholders XPC error for %s: %s\n",
                                extBid.UTF8String, phErr.description.UTF8String);
                        fflush(stderr);
                        finishArchive(nil);
                    }];
                    [phProxy getPlaceholdersWithRequests:@[phReq] completion:^(NSError *phErr) {
                        [phFh closeFile];
                        NSDictionary *phAttrs = [[NSFileManager defaultManager] attributesOfItemAtPath:phPath error:nil];
                        unsigned long long phSize = [phAttrs[NSFileSize] unsignedLongLongValue];
                        fprintf(stderr, "VPM [WidgetKitXPC] getPlaceholders reply for %s: err=%s bytes=%llu\n",
                                extBid.UTF8String, phErr ? phErr.description.UTF8String : "nil", phSize);
                        fflush(stderr);
                        finishArchive((!phErr && phSize > 0) ? phPath : nil);
                    }];
                };

                NSString *pvPath = [NSTemporaryDirectory() stringByAppendingPathComponent:
                                    [NSString stringWithFormat:@"wk_pv_%@_%u.archive", cacheKey, arc4random()]];
                [[NSFileManager defaultManager] createFileAtPath:pvPath contents:[NSData data] attributes:nil];
                NSFileHandle *pvFh = [NSFileHandle fileHandleForWritingAtPath:pvPath];
                id pvReq = pvFh ? HMWidgetCreateTimelineRequest(chsWidget, chsMetrics, pvFh, isDark, scale) : nil;
                if (!pvReq) {
                    [pvFh closeFile];
                    tryPlaceholder();
                    return;
                }
                id pvProxy = [conn remoteObjectProxyWithErrorHandler:^(NSError *pvErr) {
                    [pvFh closeFile];
                    fprintf(stderr, "VPM [WidgetKitXPC] getTimelines(preview) XPC error for %s: %s\n",
                            extBid.UTF8String, pvErr.description.UTF8String);
                    fflush(stderr);
                    tryPlaceholder();
                }];
                [pvProxy getTimelinesWithRequests:@[pvReq] isPreview:YES completion:^(NSError *pvErr) {
                    [pvFh closeFile];
                    NSDictionary *pvAttrs = [[NSFileManager defaultManager] attributesOfItemAtPath:pvPath error:nil];
                    unsigned long long pvSize = [pvAttrs[NSFileSize] unsignedLongLongValue];
                    fprintf(stderr, "VPM [WidgetKitXPC] getTimelines(preview) reply for %s: err=%s bytes=%llu\n",
                            extBid.UTF8String, pvErr ? pvErr.description.UTF8String : "nil", pvSize);
                    fflush(stderr);
                    if (!pvErr && pvSize > 0) {
                        finishArchive(pvPath);
                    } else {
                        tryPlaceholder();
                    }
                }];
            }];
        }];
    });
}

@end

// Real Apple WidgetKit Archive Host VC: executes the unmodified `.appex` over
// VPM XPC, receives its real WidgetArchiver SwiftUI archive, and embeds Apple's
// real SwiftUI UIHostingController. ZERO hand-drawn or substitute widgets!
@interface HMRealAppleWidgetHostVC : UIViewController
@property (copy, nonatomic) NSString *extensionBundleId;
@property (copy, nonatomic) NSString *widgetKind;
@property (copy, nonatomic) NSString *containerBundleId;
@property (nonatomic) long long widgetFamily; // 1=Small, 2=Medium, 3=Large
@property (weak, nonatomic) id delegate;
@property (nonatomic) unsigned long long presentationMode;
@property (nonatomic) unsigned long long userVisibilityStatus;
@property (nonatomic) unsigned long long contentType;
@property (nonatomic) unsigned long long colorScheme;
@property (nonatomic, getter=isPaused) BOOL paused;
@property (nonatomic, getter=isInteractionDisabled) BOOL interactionDisabled;
@property (strong, nonatomic) UIViewController *embeddedSwiftUIVC;
@property (nonatomic) CGSize lastRequestedSize;
@property (nonatomic) BOOL requestInFlight;
@end

@implementation HMRealAppleWidgetHostVC

- (BOOL)isContentReady { return self.embeddedSwiftUIVC != nil; }
- (BOOL)wantsSystemMaterialBackground { return YES; }
- (BOOL)usesSystemBackgroundMaterial { return YES; }
- (BOOL)containsInteractiveControls { return NO; }
- (void)waitForContentReadyWithTimeout:(double)timeout completion:(void (^)(NSError *))completion {
    (void)timeout;
    if (completion) completion(nil);
}
- (void)invalidate {}

- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = [UIColor colorWithWhite:0.08 alpha:0.35];
    self.view.layer.cornerRadius = 22.0;
    self.view.layer.cornerCurve = kCACornerCurveContinuous;
    self.view.layer.masksToBounds = YES;
    self.view.clipsToBounds = YES;
    self.view.overrideUserInterfaceStyle = UIUserInterfaceStyleDark;
}

- (void)propagateCardCornerRadius:(CGFloat)radius inLayer:(CALayer *)layer cardSize:(CGSize)cardSize depth:(int)depth {
    if (!layer || depth > 8) return;
    CGRect b = layer.bounds;
    if (b.size.width >= cardSize.width - 4.0 && b.size.height >= cardSize.height - 4.0) {
        if (layer.cornerRadius < radius - 0.5) {
            layer.cornerRadius = radius;
            layer.cornerCurve = kCACornerCurveContinuous;
            layer.masksToBounds = YES;
        }
    }
    for (CALayer *sub in layer.sublayers) {
        [self propagateCardCornerRadius:radius inLayer:sub cardSize:cardSize depth:depth + 1];
    }
}

- (void)embedSwiftUIHostingController:(UIViewController *)child {
    if (!child) return;
    if (self.embeddedSwiftUIVC) {
        [self.embeddedSwiftUIVC willMoveToParentViewController:nil];
        [self.embeddedSwiftUIVC.view removeFromSuperview];
        [self.embeddedSwiftUIVC removeFromParentViewController];
    }
    self.embeddedSwiftUIVC = child;
    [self addChildViewController:child];
    child.view.frame = self.view.bounds;
    child.view.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    child.view.layer.cornerRadius = 22.0;
    child.view.layer.cornerCurve = kCACornerCurveContinuous;
    child.view.layer.masksToBounds = YES;
    child.view.clipsToBounds = YES;
    [self.view addSubview:child.view];
    [child didMoveToParentViewController:self];
    self.view.backgroundColor = [UIColor clearColor];
    [child.view setNeedsLayout];
    [child.view layoutIfNeeded];
    [self propagateCardCornerRadius:22.0 inLayer:child.view.layer cardSize:self.view.bounds.size depth:0];
    __weak typeof(self) weakSelf = self;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(0.15 * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
        HMRealAppleWidgetHostVC *s = weakSelf;
        if (s && s.embeddedSwiftUIVC) {
            [s propagateCardCornerRadius:22.0 inLayer:s.embeddedSwiftUIVC.view.layer cardSize:s.view.bounds.size depth:0];
        }
    });
}

- (void)requestRealWidgetArchiveIfNeeded {
    CGRect b = self.view.bounds;
    if (b.size.width < 20.0 || b.size.height < 20.0) return;
    if (self.requestInFlight) return;
    if (fabs(b.size.width - self.lastRequestedSize.width) < 1.0 &&
        fabs(b.size.height - self.lastRequestedSize.height) < 1.0) {
        return;
    }
    self.requestInFlight = YES;
    self.lastRequestedSize = b.size;
    BOOL isDark = (self.traitCollection.userInterfaceStyle != UIUserInterfaceStyleLight);
    double scale = [UIScreen mainScreen].scale;
    if (scale < 1.0) scale = 3.0;
    __weak typeof(self) weakSelf = self;
    [[HMRealWidgetKitManager shared] renderWidgetForExtension:self.extensionBundleId
                                            containerBundleId:self.containerBundleId
                                                         kind:self.widgetKind
                                                       family:self.widgetFamily
                                                         size:b.size
                                                       isDark:isDark
                                                   completion:^(NSString *archivePath, id chsWidget, id chsMetrics) {
        dispatch_async(dispatch_get_main_queue(), ^{
            HMRealAppleWidgetHostVC *strongSelf = weakSelf;
            if (!strongSelf) return;
            strongSelf.requestInFlight = NO;
            if (!archivePath.length) return;
            @try {
                UIViewController *hc = HMWidgetCreateHostingControllerFromArchive(
                    archivePath.UTF8String, chsWidget, chsMetrics, isDark, scale);
                if (hc) {
                    [strongSelf embedSwiftUIHostingController:hc];
                    fprintf(stderr, "VPM [WidgetKit] Mounted REAL .appex SwiftUI archive for %s (%s)\n",
                            strongSelf.extensionBundleId.UTF8String, strongSelf.widgetKind.UTF8String);
                    fflush(stderr);
                }
            } @catch (NSException *ex) {
                fprintf(stderr, "VPM [WidgetKit] Archive unarchive exc for %s: %s: %s\n",
                        strongSelf.extensionBundleId.UTF8String, ex.name.UTF8String, ex.reason.UTF8String);
                fflush(stderr);
            }
        });
    }];
}

- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    CGRect b = self.view.bounds;
    if (b.size.width < 20.0 || b.size.height < 20.0) return;
    if (self.embeddedSwiftUIVC) {
        self.embeddedSwiftUIVC.view.frame = b;
        [self propagateCardCornerRadius:22.0 inLayer:self.embeddedSwiftUIVC.view.layer cardSize:b.size depth:0];
    }
    [self requestRealWidgetArchiveIfNeeded];
}
@end

static long long WidgetFamilyFromGridSizeClass(NSString *gsc) {
    if (![gsc isKindOfClass:[NSString class]]) return 2LL;
    NSString *lower = gsc.lowercaseString;
    if ([lower containsString:@"small"]) return 1LL;
    if ([lower containsString:@"extralarge"] || [lower containsString:@"extra_large"]) return 4LL;
    if ([lower containsString:@"large"]) return 3LL;
    if ([lower containsString:@"medium"]) return 2LL;
    return 2LL;
}

static NSString *AppDisplayNameForWidgetDataSource(id dataSource) {
    NSString *extBid = [dataSource respondsToSelector:@selector(extensionBundleIdentifier)]
        ? [dataSource performSelector:@selector(extensionBundleIdentifier)] : nil;
    if ([extBid isEqualToString:kExtBatteries]) return @"Batteries";
    if ([extBid isEqualToString:kExtClock]) return @"Clock";
    if ([extBid isEqualToString:kExtCalendar]) return @"Calendar";
    if ([extBid isEqualToString:kExtWeather]) return @"Weather";
    if ([extBid isEqualToString:kExtAppSuggestions]) return @"Siri Suggestions";
    NSString *name = [dataSource respondsToSelector:@selector(displayName)]
        ? [dataSource performSelector:@selector(displayName)] : nil;
    return name.length > 0 ? name : @"Widget";
}

static IMP gOrigWidgetVCForDS = NULL;
static UIViewController *HMWidgetVCForDataSource(id self, SEL _cmd, id stackVC, id dataSource) {
    NSString *extBid = [dataSource respondsToSelector:@selector(extensionBundleIdentifier)]
        ? [dataSource performSelector:@selector(extensionBundleIdentifier)] : nil;
    NSString *kind = [dataSource respondsToSelector:@selector(kind)]
        ? [dataSource performSelector:@selector(kind)] : nil;
    NSString *cbid = [dataSource respondsToSelector:@selector(containerBundleIdentifier)]
        ? [dataSource performSelector:@selector(containerBundleIdentifier)] : nil;
    if (extBid.length == 0 && [NSStringFromClass([dataSource class]) isEqualToString:@"SBHAppPredictionsElement"]) {
        extBid = kExtAppSuggestions;
        kind = kKindAppSuggestions;
        cbid = @"com.apple.springboard";
    }
    if (extBid.length > 0) {
        id widgetIcon = [stackVC respondsToSelector:@selector(widgetIcon)] ? [stackVC performSelector:@selector(widgetIcon)] : nil;
        NSString *gsc = [widgetIcon respondsToSelector:@selector(gridSizeClass)]
            ? [widgetIcon performSelector:@selector(gridSizeClass)] : nil;
        HMRealAppleWidgetHostVC *vc = [[HMRealAppleWidgetHostVC alloc] init];
        vc.extensionBundleId = extBid;
        vc.widgetKind = kind ?: extBid;
        vc.containerBundleId = cbid ?: @"";
        vc.widgetFamily = WidgetFamilyFromGridSizeClass(gsc);
        fprintf(stderr, "VPM [WidgetKit] widgetStackViewController:viewControllerForDataSource: ext=%s kind=%s gsc=%s fam=%lld -> %p\n",
                extBid.UTF8String, vc.widgetKind.UTF8String, gsc ? gsc.UTF8String : "nil", vc.widgetFamily, vc);
        fflush(stderr);
        return vc;
    }
    return gOrigWidgetVCForDS
        ? ((UIViewController *(*)(id, SEL, id, id))gOrigWidgetVCForDS)(self, _cmd, stackVC, dataSource) : nil;
}

static IMP gOrigWidgetAppNameForDS = NULL;
static NSString *HMWidgetAppNameForDataSource(id self, SEL _cmd, id stackVC, id dataSource) {
    NSString *name = AppDisplayNameForWidgetDataSource(dataSource);
    if (name.length > 0) return name;
    return gOrigWidgetAppNameForDS
        ? ((NSString *(*)(id, SEL, id, id))gOrigWidgetAppNameForDS)(self, _cmd, stackVC, dataSource) : @"Widget";
}

static IMP gOrigWidgetContainerBidForDS = NULL;
static NSString *HMWidgetContainerBidForDataSource(id self, SEL _cmd, id stackVC, id dataSource) {
    NSString *cbid = [dataSource respondsToSelector:@selector(containerBundleIdentifier)]
        ? [dataSource performSelector:@selector(containerBundleIdentifier)] : nil;
    if (cbid.length > 0) return cbid;
    return gOrigWidgetContainerBidForDS
        ? ((NSString *(*)(id, SEL, id, id))gOrigWidgetContainerBidForDS)(self, _cmd, stackVC, dataSource) : @"";
}

static BOOL HMWidgetNotBlocked(id self, SEL _cmd, id stackVC, id dataSource) {
    (void)self; (void)_cmd; (void)stackVC; (void)dataSource;
    return NO;
}

// Use Apple's own SBHApplicationIcon for Calendar so it renders its real bundle PNG instead of a blank IconServices placeholder
static IMP gOrigIconClassForApp = NULL;
static Class HMIconClassForApp(id self, SEL _cmd, id model, NSString *bid, Class proposed) {
    if ([bid isEqualToString:@"com.apple.mobilecal"]) {
        Class appIconCls = NSClassFromString(@"SBHApplicationIcon");
        if (appIconCls) return appIconCls;
    }
    return gOrigIconClassForApp
        ? ((Class (*)(id, SEL, id, id, Class))gOrigIconClassForApp)(self, _cmd, model, bid, proposed) : proposed;
}

// Render Apple's own SBIconLabelImage synchronously (bypasses PLKCachedImageGenerator os_unfair_lock deadlock)
static id MakeAppleWhiteLabelImage(id params) {
    if (!params) return nil;
    id useParams = params;
    if ([params respondsToSelector:@selector(mutableCopy)]) {
        id mut = [params mutableCopy];
        if (mut && [mut respondsToSelector:@selector(setTextColor:)]) {
            ((void (*)(id, SEL, id))objc_msgSend)(mut, @selector(setTextColor:), [UIColor whiteColor]);
        }
        if (mut && [mut respondsToSelector:@selector(setLegibilityStyle:)]) {
            ((void (*)(id, SEL, unsigned long long))objc_msgSend)(mut, @selector(setLegibilityStyle:), 1ULL);
        }
        if (mut && [mut respondsToSelector:@selector(setColorspaceGrayscale:)]) {
            ((void (*)(id, SEL, BOOL))objc_msgSend)(mut, @selector(setColorspaceGrayscale:), NO);
        }
        useParams = mut ?: params;
    }
    Class labelImgCls = NSClassFromString(@"SBIconLabelImage");
    if (labelImgCls && [labelImgCls respondsToSelector:@selector(imageWithParameters:)]) {
        id img = ((id (*)(id, SEL, id))objc_msgSend)(labelImgCls, @selector(imageWithParameters:), useParams);
        static int lblLog = 0;
        if (lblLog < 2 && img) {
            lblLog++;
            HMLog(@"SBIconLabelImage cls=%@ mode=%ld", NSStringFromClass([img class]), (long)[(UIImage *)img renderingMode]);
        }
        return img;
    }
    return nil;
}

static id HMLabelImg(id self, SEL _cmd, id iv, id p) { (void)self; (void)_cmd; (void)iv; return MakeAppleWhiteLabelImage(p); }
static id HMCache1(id self, SEL _cmd, id p) { (void)self; (void)_cmd; return MakeAppleWhiteLabelImage(p); }
static id HMCache2(id self, SEL _cmd, id p, id l) { (void)self; (void)_cmd; (void)l; return MakeAppleWhiteLabelImage(p); }
static void HMCacheNoOp(id self, SEL _cmd, id a) { (void)self; (void)_cmd; (void)a; }
static BOOL HMUseSimpleLabelView(id self, SEL _cmd, id s, id p, id iv) { (void)self; (void)_cmd; (void)s; (void)p; (void)iv; return YES; }
static BOOL HMReturnYES(id self, SEL _cmd) { (void)self; (void)_cmd; return YES; }
static BOOL HMReturnYES1(id self, SEL _cmd, id a) { (void)self; (void)_cmd; (void)a; return YES; }
static BOOL HMDisplaysCloseBox(id self, SEL _cmd, id iv) {
    (void)_cmd; (void)iv;
    return [self respondsToSelector:@selector(isEditing)] && ((BOOL (*)(id, SEL))objc_msgSend)(self, @selector(isEditing));
}
static long long HMCloseBoxType(id self, SEL _cmd, id iv) {
    (void)self; (void)_cmd; (void)iv;
    return 1LL; // SBMinusCloseBoxView (−)
}
static void HMCloseBoxTapped(id self, SEL _cmd, id iv) {
    (void)self; (void)_cmd;
    [gHomeVC handleCloseBoxTappedForIconView:iv];
}

static IMP gOrigIconItemsForBeginning = NULL;
static id HMIconItemsForBeginning(id self, SEL _cmd, id interaction, id session) {
    id res = gOrigIconItemsForBeginning
        ? ((id (*)(id, SEL, id, id))gOrigIconItemsForBeginning)(self, _cmd, interaction, session) : nil;
    HMLog(@"SBIconView dragInteraction:itemsForBeginningSession: view=%@ items=%lu",
          self, (unsigned long)([res isKindOfClass:[NSArray class]] ? [(NSArray *)res count] : 0));
    return res;
}
static IMP gOrigIconWillAnimateLift = NULL;
static void HMIconWillAnimateLift(id self, SEL _cmd, id interaction, id animator, id session) {
    HMLog(@"SBIconView dragInteraction:willAnimateLiftWithAnimator: view=%@ anim=%@ session=%@", self, animator, session);
    if (gOrigIconWillAnimateLift) {
        ((void (*)(id, SEL, id, id, id))gOrigIconWillAnimateLift)(self, _cmd, interaction, animator, session);
    }
}
static IMP gOrigIconSessionWillBegin = NULL;
static void HMIconSessionWillBegin(id self, SEL _cmd, id interaction, id session) {
    HMLog(@"SBIconView dragInteraction:sessionWillBegin: view=%@ session=%@", self, session);
    if (gOrigIconSessionWillBegin) {
        ((void (*)(id, SEL, id, id))gOrigIconSessionWillBegin)(self, _cmd, interaction, session);
    }
}
static IMP gOrigDropCanHandle = NULL;
static BOOL HMDropCanHandle(id self, SEL _cmd, id interaction, id session) {
    BOOL res = gOrigDropCanHandle
        ? ((BOOL (*)(id, SEL, id, id))gOrigDropCanHandle)(self, _cmd, interaction, session) : NO;
    id localSess = [session respondsToSelector:@selector(localDragSession)] ? [session performSelector:@selector(localDragSession)] : nil;
    NSArray *items = [session respondsToSelector:@selector(items)] ? [session performSelector:@selector(items)] : nil;
    fprintf(stderr, "VPM [DropProbe] canHandleSession=%d self=%p localDrag=%p items=%lu\n",
            res ? 1 : 0, self, localSess, (unsigned long)items.count);
    fflush(stderr);
    return res;
}
static IMP gOrigDropDidUpdate = NULL;
static id HMDropDidUpdate(id self, SEL _cmd, id interaction, id session) {
    id prop = gOrigDropDidUpdate
        ? ((id (*)(id, SEL, id, id))gOrigDropDidUpdate)(self, _cmd, interaction, session) : nil;
    static int updLogs = 0;
    if (updLogs < 8) {
        updLogs++;
        unsigned long long op = [prop respondsToSelector:@selector(operation)]
            ? ((unsigned long long (*)(id, SEL))objc_msgSend)(prop, @selector(operation)) : 0ULL;
        fprintf(stderr, "VPM [DropProbe] sessionDidUpdate op=%llu self=%p\n", op, self);
        fflush(stderr);
    }
    return prop;
}

static unsigned long long SelectModernIPhoneScreenType(void) {
    CGSize bounds = [UIScreen mainScreen].bounds.size;
    NSArray<NSString *> *targets = (bounds.width < 385.0)
        ? @[@"iPhone 13 mini (D16)", @"iPhone 12 mini (D52)"]
        : @[@"iPhone 14 Pro (D73)", @"iPhone 13 and iPhone 13 Pro (D17 and D63)"];
    for (NSString *target in targets) {
        for (unsigned long long st = 0; st <= 30; st++) {
            SBHDefaultIconListLayoutProvider *p =
                [[SBHDefaultIconListLayoutProvider alloc] initWithScreenType:st layoutOptions:0];
            if ([[p description] containsString:target]) return st;
        }
    }
    return 15;
}

@implementation HMHomeViewController

- (UIStatusBarStyle)preferredStatusBarStyle { return UIStatusBarStyleLightContent; }
- (BOOL)prefersStatusBarHidden { return self.iconManager.isEditing; }

- (void)viewDidLoad {
    [super viewDidLoad];
    gHomeVC = self;
    self.view.backgroundColor = [UIColor colorWithRed:0.04 green:0.08 blue:0.18 alpha:1.0];

    CAGradientLayer *grad = [CAGradientLayer layer];
    grad.colors = @[
        (id)[UIColor colorWithRed:0.03 green:0.08 blue:0.20 alpha:1.0].CGColor,
        (id)[UIColor colorWithRed:0.08 green:0.19 blue:0.42 alpha:1.0].CGColor,
        (id)[UIColor colorWithRed:0.12 green:0.31 blue:0.56 alpha:1.0].CGColor,
        (id)[UIColor colorWithRed:0.05 green:0.13 blue:0.29 alpha:1.0].CGColor
    ];
    grad.startPoint = CGPointMake(0.1, 0.0);
    grad.endPoint = CGPointMake(0.9, 1.0);
    grad.frame = self.view.bounds;
    [self.view.layer insertSublayer:grad atIndex:0];
    self.wallpaperGradient = grad;

    [self setupRealSpringBoardHome];

    // Native iOS wallpaper long-press -> enter SpringBoardHome editing (jiggle) mode;
    // tapping empty wallpaper while editing exits jiggle mode.
    UILongPressGestureRecognizer *wallLongPress =
        [[UILongPressGestureRecognizer alloc] initWithTarget:self action:@selector(handleWallpaperLongPress:)];
    wallLongPress.minimumPressDuration = 0.65;
    wallLongPress.cancelsTouchesInView = NO;
    wallLongPress.delegate = self;
    [self.view addGestureRecognizer:wallLongPress];

    UITapGestureRecognizer *wallTap =
        [[UITapGestureRecognizer alloc] initWithTarget:self action:@selector(handleWallpaperTapToEndEditing:)];
    wallTap.cancelsTouchesInView = NO;
    wallTap.delegate = self;
    [wallTap requireGestureRecognizerToFail:wallLongPress];
    [self.view addGestureRecognizer:wallTap];

    // Pull-down Spotlight gesture on Home Screen pages (when not editing)
    UISwipeGestureRecognizer *pullDownSpotlight =
        [[UISwipeGestureRecognizer alloc] initWithTarget:self action:@selector(handlePullDownSpotlight:)];
    pullDownSpotlight.direction = UISwipeGestureRecognizerDirectionDown;
    pullDownSpotlight.cancelsTouchesInView = NO;
    pullDownSpotlight.delegate = self;
    [self.view addGestureRecognizer:pullDownSpotlight];
}

- (void)handlePullDownSpotlight:(UISwipeGestureRecognizer *)gr {
    if (gr.state != UIGestureRecognizerStateEnded || self.iconManager.isEditing) return;
    // Use Apple's native SpringBoardHome App Library search controller (SBHLibrarySearchController)
    UIViewController *rootVC = self.iconManager.rootFolderController;
    UIViewController *lib = self.libraryVC;
    if (rootVC && [rootVC respondsToSelector:@selector(trailingCustomViewPageIndex)] &&
        [rootVC respondsToSelector:@selector(setCurrentPageIndex:animated:)]) {
        long long libIdx = ((long long (*)(id, SEL))objc_msgSend)(rootVC, @selector(trailingCustomViewPageIndex));
        ((BOOL (*)(id, SEL, long long, BOOL))objc_msgSend)(rootVC, @selector(setCurrentPageIndex:animated:), libIdx, YES);
    }
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(0.35 * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
        if (lib && [lib respondsToSelector:@selector(containerViewController)]) {
            id searchCtrl = [lib performSelector:@selector(containerViewController)];
            if (searchCtrl && [searchCtrl respondsToSelector:@selector(setActive:)]) {
                ((void (*)(id, SEL, BOOL))objc_msgSend)(searchCtrl, @selector(setActive:), YES);
            }
            if (searchCtrl && [searchCtrl respondsToSelector:@selector(beginEditingForSearchField)]) {
                [searchCtrl performSelector:@selector(beginEditingForSearchField)];
            }
            fprintf(stderr, "VPM [Search] Activated real Apple SBHLibrarySearchController=%p\n", searchCtrl);
            fflush(stderr);
        }
    });
}

- (BOOL)viewIsInsideIconOrControl:(UIView *)view {
    if (!view || view.window != self.view.window) return YES;
    for (UIView *cur = view; cur && cur != self.view; cur = cur.superview) {
        if ([cur isKindOfClass:[UIControl class]]) return YES;
        NSString *cls = NSStringFromClass([cur class]);
        if ([cls containsString:@"SBIconView"] || [cls containsString:@"PageControl"] ||
            [cls containsString:@"Button"] || [cls containsString:@"Menu"] ||
            [cls containsString:@"Platter"] || [cls containsString:@"Popover"] ||
            [cls containsString:@"Sheet"] || [cls containsString:@"Action"] ||
            [cls containsString:@"CollectionView"]) {
            return YES;
        }
    }
    return NO;
}

- (BOOL)gestureRecognizer:(UIGestureRecognizer *)gr shouldReceiveTouch:(UITouch *)touch {
    if ([gr isKindOfClass:[UISwipeGestureRecognizer class]]) {
        return !self.iconManager.isEditing;
    }
    if ([self viewIsInsideIconOrControl:touch.view]) return NO;
    if ([gr isKindOfClass:[UITapGestureRecognizer class]]) {
        return self.iconManager.isEditing;
    }
    return !self.iconManager.isEditing;
}

- (BOOL)gestureRecognizer:(UIGestureRecognizer *)gr shouldRecognizeSimultaneouslyWithGestureRecognizer:(UIGestureRecognizer *)other {
    return YES;
}

- (void)handleWallpaperLongPress:(UILongPressGestureRecognizer *)gr {
    if (gr.state == UIGestureRecognizerStateBegan && !self.iconManager.isEditing) {
        fprintf(stderr, "VPM [Home] Wallpaper long-press -> entering native SpringBoardHome editing (jiggle) mode\n");
        fflush(stderr);
        @try {
            self.iconManager.editing = YES;
        } @catch (NSException *ex) {
            fprintf(stderr, "VPM [EditExc] %s: %s\n%s\n",
                    ex.name.UTF8String, ex.reason.UTF8String,
                    [[ex callStackSymbols] description].UTF8String);
            fflush(stderr);
        }
    }
}

- (void)handleWallpaperTapToEndEditing:(UITapGestureRecognizer *)gr {
    if (gr.state == UIGestureRecognizerStateEnded && self.iconManager.isEditing) {
        HMLog(@"Wallpaper tap -> exiting native SpringBoardHome editing mode");
        self.iconManager.editing = NO;
    }
}

- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    self.wallpaperGradient.frame = self.view.bounds;
    UIViewController *rootVC = self.iconManager.rootFolderController;
    if (rootVC && rootVC.view.superview == self.view) {
        rootVC.view.frame = self.view.bounds;
    }
}

- (UIView *)rootFolderView {
    UIViewController *rootVC = self.iconManager.rootFolderController;
    return (rootVC && [rootVC respondsToSelector:@selector(rootFolderView)])
        ? ((id (*)(id, SEL))objc_msgSend)(rootVC, @selector(rootFolderView)) : nil;
}

- (UIView *)currentIconListView {
    UIView *rfv = [self rootFolderView];
    return (rfv && [rfv respondsToSelector:@selector(currentIconListView)])
        ? ((id (*)(id, SEL))objc_msgSend)(rfv, @selector(currentIconListView)) : nil;
}

- (UIView *)dockListView {
    UIView *rfv = [self rootFolderView];
    return (rfv && [rfv respondsToSelector:@selector(dockListView)])
        ? ((id (*)(id, SEL))objc_msgSend)(rfv, @selector(dockListView)) : nil;
}

- (NSDictionary *)buildInitialIconState {
    NSArray<NSString *> *dockPreferred = @[
        @"com.apple.Preferences", @"com.apple.weather", @"com.apple.mobileslideshow", @"com.apple.mobilenotes"
    ];
    NSArray<NSString *> *gridPreferred = @[
        @"com.apple.mobilecal", @"com.apple.mobiletimer", @"com.apple.camera", @"com.apple.calculator",
        @"com.apple.reminders", @"com.apple.DocumentsApp", @"com.apple.stocks", @"com.apple.Passbook",
        @"com.apple.MobileAddressBook", @"com.apple.journal", @"com.apple.iBooks", @"com.apple.VoiceMemos",
        @"com.apple.shortcuts", @"com.apple.Passwords", @"com.apple.measure", @"com.apple.Magnifier",
        @"com.apple.tips", @"com.apple.Preview", @"com.apple.compass", @"com.apple.Translate"
    ];
    NSMutableArray<NSString *> *dock = [NSMutableArray array];
    NSMutableSet<NSString *> *used = [NSMutableSet set];
    for (NSString *bid in dockPreferred) {
        if (dock.count < 4 && self.appDataSource.appsByBundleId[bid]) { [dock addObject:bid]; [used addObject:bid]; }
    }
    for (HMHomeAppEntry *app in self.appDataSource.apps) {
        if (dock.count < 4 && ![used containsObject:app.bundleIdentifier]) { [dock addObject:app.bundleIdentifier]; [used addObject:app.bundleIdentifier]; }
    }
    NSMutableArray<NSString *> *grid = [NSMutableArray array];
    for (NSString *bid in gridPreferred) {
        if (self.appDataSource.appsByBundleId[bid] && ![used containsObject:bid]) { [grid addObject:bid]; [used addObject:bid]; }
    }
    for (HMHomeAppEntry *app in self.appDataSource.apps) {
        if (![used containsObject:app.bundleIdentifier]) { [grid addObject:app.bundleIdentifier]; [used addObject:app.bundleIdentifier]; }
    }
    NSMutableArray *pages = [NSMutableArray array];
    for (NSUInteger i = 0; i < grid.count; i += 24) {
        [pages addObject:[grid subarrayWithRange:NSMakeRange(i, MIN(24, grid.count - i))]];
    }
    if (pages.count == 0) [pages addObject:@[]];
    return @{ @"buttonBar": dock, @"iconLists": pages };
}

- (void)setupRealSpringBoardHome {
    HMLog(@"Bootstrapping pure Apple SpringBoardHome.framework...");
    [[NSFileManager defaultManager] removeItemAtPath:@"/var/mobile/Library/Caches" error:nil];
    @try {
        InstallChronoServicesBridge();

        // SpringBoardHome.framework's native Edit/Brush button & editMenu require
        // UIApplication's +_isUIKitSystemProcess check (do NOT override -_isSpringBoard,
        // which causes UIKit's status-bar window recursion outside real SpringBoard).
        Class appCls = [UIApplication class];
        Method mSys;
        if ((mSys = class_getClassMethod(appCls, NSSelectorFromString(@"_isUIKitSystemProcess"))))
            method_setImplementation(mSys, (IMP)HMReturnYES);
        Class mgrCls = [SBHIconManager class];
        Method m;
        if ((m = class_getInstanceMethod(mgrCls, @selector(launchFromIconView:withActions:modifierFlags:))) && !gOrigLaunchFromIconView)
            gOrigLaunchFromIconView = method_setImplementation(m, (IMP)HMLaunchFromIconView);
        if ((m = class_getInstanceMethod(mgrCls, @selector(iconTapped:))) && !gOrigIconTapped)
            gOrigIconTapped = method_setImplementation(m, (IMP)HMIconTapped);
        if ((m = class_getInstanceMethod(mgrCls, @selector(iconTapped:modifierFlags:))) && !gOrigIconTappedFlags)
            gOrigIconTappedFlags = method_setImplementation(m, (IMP)HMIconTappedFlags);
        if ((m = class_getInstanceMethod(mgrCls, @selector(iconModel:iconClassForApplicationWithBundleIdentifier:proposedClass:))) && !gOrigIconClassForApp)
            gOrigIconClassForApp = method_setImplementation(m, (IMP)HMIconClassForApp);
        if ((m = class_getInstanceMethod(mgrCls, NSSelectorFromString(@"widgetStackViewController:viewControllerForDataSource:"))) && !gOrigWidgetVCForDS)
            gOrigWidgetVCForDS = method_setImplementation(m, (IMP)HMWidgetVCForDataSource);
        if ((m = class_getInstanceMethod(mgrCls, NSSelectorFromString(@"widgetStackViewController:containerApplicationNameForDataSource:"))) && !gOrigWidgetAppNameForDS)
            gOrigWidgetAppNameForDS = method_setImplementation(m, (IMP)HMWidgetAppNameForDataSource);
        if ((m = class_getInstanceMethod(mgrCls, NSSelectorFromString(@"widgetStackViewController:containerBundleIdentifierForDataSource:"))) && !gOrigWidgetContainerBidForDS)
            gOrigWidgetContainerBidForDS = method_setImplementation(m, (IMP)HMWidgetContainerBidForDataSource);
        if ((m = class_getInstanceMethod(mgrCls, NSSelectorFromString(@"widgetStackViewController:isDataSourceBlockedForScreenTimeExpiration:"))))
            method_setImplementation(m, (IMP)HMWidgetNotBlocked);
        if ((m = class_getInstanceMethod(mgrCls, @selector(iconView:labelImageWithParameters:))))
            method_setImplementation(m, (IMP)HMLabelImg);
        if ((m = class_getInstanceMethod(mgrCls, @selector(iconView:labelContentWithParameters:))))
            method_setImplementation(m, (IMP)HMLabelImg);
        if ((m = class_getInstanceMethod(mgrCls, @selector(iconsShouldAllowCloseBoxes))))
            method_setImplementation(m, (IMP)HMReturnYES);
        if ((m = class_getInstanceMethod(mgrCls, @selector(iconViewDisplaysCloseBox:))))
            method_setImplementation(m, (IMP)HMDisplaysCloseBox);
        if ((m = class_getInstanceMethod(mgrCls, NSSelectorFromString(@"closeBoxTypeForIconView:"))))
            method_setImplementation(m, (IMP)HMCloseBoxType);
        if ((m = class_getInstanceMethod(mgrCls, @selector(iconShouldAllowCloseBoxTap:))))
            method_setImplementation(m, (IMP)HMReturnYES1);
        if ((m = class_getInstanceMethod(mgrCls, @selector(iconCloseBoxTapped:))))
            method_setImplementation(m, (IMP)HMCloseBoxTapped);

        Class iconViewCls = NSClassFromString(@"SBIconView");
        if (iconViewCls) {
            if ((m = class_getInstanceMethod(iconViewCls, @selector(dragInteraction:itemsForBeginningSession:))) && !gOrigIconItemsForBeginning)
                gOrigIconItemsForBeginning = method_setImplementation(m, (IMP)HMIconItemsForBeginning);
            if ((m = class_getInstanceMethod(iconViewCls, @selector(dragInteraction:willAnimateLiftWithAnimator:session:))) && !gOrigIconWillAnimateLift)
                gOrigIconWillAnimateLift = method_setImplementation(m, (IMP)HMIconWillAnimateLift);
            if ((m = class_getInstanceMethod(iconViewCls, @selector(dragInteraction:sessionWillBegin:))) && !gOrigIconSessionWillBegin)
                gOrigIconSessionWillBegin = method_setImplementation(m, (IMP)HMIconSessionWillBegin);
        }
        Class dropDelCls = NSClassFromString(@"SBIconListViewDraggingDestinationDelegate");
        if (dropDelCls) {
            if ((m = class_getInstanceMethod(dropDelCls, @selector(dropInteraction:canHandleSession:))) && !gOrigDropCanHandle)
                gOrigDropCanHandle = method_setImplementation(m, (IMP)HMDropCanHandle);
            if ((m = class_getInstanceMethod(dropDelCls, @selector(dropInteraction:sessionDidUpdate:))) && !gOrigDropDidUpdate)
                gOrigDropDidUpdate = method_setImplementation(m, (IMP)HMDropDidUpdate);
        }

        // Use Apple's own SBIconSimpleLabelView (instead of blank _UILegibilityView)
        Class defFactory = NSClassFromString(@"SBIconLabelViewDefaultFactory");
        if (defFactory && (m = class_getInstanceMethod(defFactory, @selector(canUseIconSimpleLabelViewToDisplayLabelWithSettings:imageParameters:forIconView:)))) {
            method_setImplementation(m, (IMP)HMUseSimpleLabelView);
        }
        // Bypass PLKCachedImageGenerator / BSUIMappedImageCache worker crash & deadlock inside SBIconLabelImageCache
        Class labelCacheCls = NSClassFromString(@"SBIconLabelImageCache");
        if (labelCacheCls) {
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(labelContentWithParameters:)))) method_setImplementation(m, (IMP)HMCache1);
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(labelContentWithParameters:legibilitySettings:)))) method_setImplementation(m, (IMP)HMCache2);
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(labelImageWithParameters:)))) method_setImplementation(m, (IMP)HMCache1);
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(cachedLabelContentForParameters:)))) method_setImplementation(m, (IMP)HMCache1);
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(cacheLabelContentForParameters:)))) method_setImplementation(m, (IMP)HMCacheNoOp);
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(ensureLabelImagesAreCached:)))) method_setImplementation(m, (IMP)HMCacheNoOp);
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(prewarmLabelImages:)))) method_setImplementation(m, (IMP)HMCacheNoOp);
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(removeLabelContentForParameters:)))) method_setImplementation(m, (IMP)HMCacheNoOp);
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(removeLabelContentForText:)))) method_setImplementation(m, (IMP)HMCacheNoOp);
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(removeAllObjects)))) method_setImplementation(m, (IMP)HMChronoNoOp0);
        }

        self.appDataSource = [[HMHomeAppDataSource alloc] init];
        NSDictionary *initialState = [self buildInitialIconState];
        id store = nil;
        Class plistStoreCls = NSClassFromString(@"SBIconModelPropertyListFileStore");
        if (plistStoreCls && [plistStoreCls instancesRespondToSelector:@selector(initWithIconStateURL:desiredIconStateURL:)]) {
            NSFileManager *fm = [NSFileManager defaultManager];
            [fm createDirectoryAtPath:[kIconStatePath stringByDeletingLastPathComponent]
          withIntermediateDirectories:YES attributes:nil error:nil];
            if (![fm fileExistsAtPath:kIconStatePath]) {
                [initialState writeToFile:kIconStatePath atomically:YES];
            }
            if (![fm fileExistsAtPath:kDesiredIconStatePath]) {
                [initialState writeToFile:kDesiredIconStatePath atomically:YES];
            }
            NSURL *curURL = [NSURL fileURLWithPath:kIconStatePath];
            NSURL *desURL = [NSURL fileURLWithPath:kDesiredIconStatePath];
            store = ((id (*)(id, SEL, id, id))objc_msgSend)(
                [plistStoreCls alloc], @selector(initWithIconStateURL:desiredIconStateURL:), curURL, desURL);
            fprintf(stderr, "VPM [Boot] Using persistent SBIconModelPropertyListFileStore=%p\n", store);
        }
        if (!store) {
            store = [[SBIconModelMemoryStore alloc] initWithCurrentState:initialState desiredState:initialState];
        }
        self.iconModel = [[SBHIconModel alloc] initWithStore:store applicationDataSource:self.appDataSource];

        unsigned long long screenType = SelectModernIPhoneScreenType();
        self.iconManager = [[SBHIconManager alloc] initWithScreenType:screenType] ?: [[SBHIconManager alloc] init];
        self.iconManager.listLayoutProvider = [[SBHDefaultIconListLayoutProvider alloc] initWithScreenType:screenType layoutOptions:0];
        self.iconManager.delegate = self;
        // Enable Apple's native Edit & Done buttons on SBRootFolderView
        self.iconManager.showsDoneButtonWhileEditing = YES;
        if ([self.iconManager respondsToSelector:@selector(setShowsAddWidgetButtonWhileEditing:)]) {
            ((void (*)(id, SEL, BOOL))objc_msgSend)(self.iconManager, @selector(setShowsAddWidgetButtonWhileEditing:), YES);
        }
        if ([self.iconManager respondsToSelector:@selector(setShowsEditMenuButtonWhileEditing:)]) {
            self.iconManager.showsEditMenuButtonWhileEditing = YES;
        }

        SBHLegibilitySettings *legibility =
            [[SBHLegibilitySettings alloc] initWithStyle:1
                                            primaryColor:[UIColor whiteColor]
                                          secondaryColor:[UIColor colorWithWhite:1.0 alpha:0.75]
                                             shadowColor:[UIColor colorWithWhite:0.0 alpha:0.55]]
            ?: [SBHLegibilitySettings sharedInstanceForStyle:1];
        if (legibility) self.iconManager.legibilitySettings = legibility;
        self.view.tintColor = [UIColor whiteColor];

        // Wire Apple's native Today View (负一屏: SBHTodayViewController) and
        // native App Library (App 资源库: SBHLibraryViewController) BEFORE setting
        // iconManager.iconModel so SBRootFolderControllerConfiguration receives both!
        @try {
            Class todayCls = NSClassFromString(@"SBHTodayViewController");
            if (todayCls && [todayCls instancesRespondToSelector:@selector(initWithListLayoutProvider:iconViewProvider:location:)]) {
                UIViewController *tvc = ((id (*)(id, SEL, id, id, long long))objc_msgSend)(
                    [todayCls alloc],
                    @selector(initWithListLayoutProvider:iconViewProvider:location:),
                    self.iconManager.listLayoutProvider,
                    self.iconManager,
                    1LL);
                if (tvc) {
                    if ([tvc respondsToSelector:@selector(setIconManager:)])
                        ((void (*)(id, SEL, id))objc_msgSend)(tvc, @selector(setIconManager:), self.iconManager);
                    if ([tvc respondsToSelector:@selector(setRootFolder:)])
                        ((void (*)(id, SEL, id))objc_msgSend)(tvc, @selector(setRootFolder:), self.iconModel.rootFolder);
                    if (legibility && [tvc respondsToSelector:@selector(setLegibilitySettings:)])
                        ((void (*)(id, SEL, id))objc_msgSend)(tvc, @selector(setLegibilitySettings:), legibility);
                    if ([tvc respondsToSelector:@selector(setContentVisibility:)])
                        ((void (*)(id, SEL, unsigned long long))objc_msgSend)(tvc, @selector(setContentVisibility:), 0ULL);
                    self.todayVC = tvc;
                    if ([self.iconManager respondsToSelector:@selector(setLeadingCustomViewControllers:)]) {
                        ((void (*)(id, SEL, id))objc_msgSend)(self.iconManager, @selector(setLeadingCustomViewControllers:), @[tvc]);
                    }
                    fprintf(stderr, "VPM [Boot] Wired SBHTodayViewController=%p\n", tvc);
                }
            }
        } @catch (NSException *ex) {
            fprintf(stderr, "VPM [Boot] SBHTodayViewController exc: %s: %s\n", ex.name.UTF8String, ex.reason.UTF8String);
        }

        @try {
            Class provCls = NSClassFromString(@"SBHLibraryCategoryMapProvider");
            Class libCls = NSClassFromString(@"SBHLibraryViewController");
            if (provCls && libCls) {
                HMAppLibraryCategoryMapSource *catSource = [[HMAppLibraryCategoryMapSource alloc] init];
                catSource.appDataSource = self.appDataSource;
                self.libraryMapSource = catSource;
                id catProvider = ((id (*)(id, SEL, id))objc_msgSend)([provCls alloc], @selector(initWithSource:), catSource);
                self.libraryMapProvider = catProvider;
                UIViewController *lvc = catProvider ? ((id (*)(id, SEL, id))objc_msgSend)([libCls alloc], @selector(initWithCategoryMapProvider:), catProvider) : nil;
                fprintf(stderr, "VPM [Boot] Library objs src=%p prov=%p lvc=%p\n", catSource, catProvider, lvc);
                if (lvc) {
                    if ([lvc respondsToSelector:@selector(setIconModel:)])
                        ((void (*)(id, SEL, id))objc_msgSend)(lvc, @selector(setIconModel:), self.iconModel);
                    if ([lvc respondsToSelector:@selector(setListLayoutProvider:)])
                        ((void (*)(id, SEL, id))objc_msgSend)(lvc, @selector(setListLayoutProvider:), self.iconManager.listLayoutProvider);
                    if ([lvc respondsToSelector:@selector(setIconViewProvider:)])
                        ((void (*)(id, SEL, id))objc_msgSend)(lvc, @selector(setIconViewProvider:), self.iconManager);
                    if ([lvc respondsToSelector:@selector(setIconViewDelegate:)])
                        ((void (*)(id, SEL, id))objc_msgSend)(lvc, @selector(setIconViewDelegate:), self.iconManager);
                    if ([lvc respondsToSelector:@selector(setPresenter:)])
                        ((void (*)(id, SEL, id))objc_msgSend)(lvc, @selector(setPresenter:), self.iconManager);
                    if ([self.iconManager respondsToSelector:@selector(iconImageCache)] && [lvc respondsToSelector:@selector(setIconImageCache:)]) {
                        id ic = [self.iconManager performSelector:@selector(iconImageCache)];
                        if (ic) ((void (*)(id, SEL, id))objc_msgSend)(lvc, @selector(setIconImageCache:), ic);
                    }
                    if (legibility && [lvc respondsToSelector:@selector(setLegibilitySettings:)])
                        ((void (*)(id, SEL, id))objc_msgSend)(lvc, @selector(setLegibilitySettings:), legibility);
                    if ([lvc respondsToSelector:@selector(setContentVisibility:)])
                        ((void (*)(id, SEL, unsigned long long))objc_msgSend)(lvc, @selector(setContentVisibility:), 0ULL);
                    self.libraryVC = lvc;
                    if ([self.iconManager respondsToSelector:@selector(setTrailingCustomViewControllers:)]) {
                        ((void (*)(id, SEL, id))objc_msgSend)(self.iconManager, @selector(setTrailingCustomViewControllers:), @[lvc]);
                    }
                    fprintf(stderr, "VPM [Boot] Wired SBHLibraryViewController=%p\n", lvc);
                }
            }
        } @catch (NSException *ex) {
            fprintf(stderr, "VPM [Boot] SBHLibraryViewController exc: %s: %s\n", ex.name.UTF8String, ex.reason.UTF8String);
        }
        fflush(stderr);

        self.iconManager.iconModel = self.iconModel;
        [self.iconModel layout];
        [self populateDefaultTodayWidgets];
        if (self.libraryMapProvider && [self.libraryMapProvider respondsToSelector:@selector(requestLibraryCategoryMapRefreshWithOptions:reason:)]) {
            ((id (*)(id, SEL, unsigned long long, id))objc_msgSend)(
                self.libraryMapProvider,
                @selector(requestLibraryCategoryMapRefreshWithOptions:reason:),
                1ULL, @"HarmoniosInitialPopulation");
        }
        if ([self.iconManager respondsToSelector:@selector(_ensureRootFolderController)]) {
            [self.iconManager _ensureRootFolderController];
        }

        UIViewController *rootVC = self.iconManager.rootFolderController;
        fprintf(stderr, "VPM [Boot] rootVC=%p view=%p\n", rootVC, rootVC.view);
        fflush(stderr);
        if (rootVC) {
            if (legibility && [rootVC respondsToSelector:@selector(setLegibilitySettings:)]) {
                ((void (*)(id, SEL, id))objc_msgSend)(rootVC, @selector(setLegibilitySettings:), legibility);
            }
            if ([rootVC respondsToSelector:@selector(setContentVisibility:)]) {
                ((void (*)(id, SEL, unsigned long long))objc_msgSend)(rootVC, @selector(setContentVisibility:), 0ULL);
            }
            UIView *rfv = [self rootFolderView];
            if (rfv && [rfv respondsToSelector:@selector(setContentVisibility:)]) {
                ((void (*)(id, SEL, unsigned long long))objc_msgSend)(rfv, @selector(setContentVisibility:), 0ULL);
            }
            [self addChildViewController:rootVC];
            rootVC.view.frame = self.view.bounds;
            rootVC.view.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
            [self.view addSubview:rootVC.view];
            [rootVC didMoveToParentViewController:self];

            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(0.4 * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
                [self ensureAllPagesVisible];
            });
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(1.6 * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
                [self ensureAllPagesVisible];
            });
        }
    } @catch (NSException *ex) {
        fprintf(stderr, "VPM [BootExc] %s: %s\n", ex.name.UTF8String, ex.reason.UTF8String);
        fflush(stderr);
        HMLog(@"EXCEPTION: %@: %@", ex.name, ex.reason);
    }
}

// Keep off-screen Page 1+ SBIconListViews and App Library pods rendered cleanly
- (void)fixIconsInViewHierarchy:(UIView *)root isLibrary:(BOOL)isLib {
    if (!root) return;
    static Class sIconViewCls = Nil;
    static Class sFolderImgCls = Nil;
    if (!sIconViewCls) sIconViewCls = NSClassFromString(@"SBIconView");
    if (!sFolderImgCls) sFolderImgCls = NSClassFromString(@"SBFolderIconImageView");
    NSString *clsName = NSStringFromClass([root class]);
    if (isLib && ([clsName isEqualToString:@"SBHLibraryCategoryPodBackgroundView"] ||
                  [clsName isEqualToString:@"SBFolderBackgroundView"])) {
        root.backgroundColor = [UIColor colorWithWhite:1.0 alpha:0.16];
        root.layer.backgroundColor = [UIColor colorWithWhite:1.0 alpha:0.16].CGColor;
        root.layer.cornerRadius = 24.0;
        root.layer.masksToBounds = YES;
        root.layer.borderWidth = 0.75;
        root.layer.borderColor = [UIColor colorWithWhite:1.0 alpha:0.22].CGColor;
        root.clipsToBounds = YES;
    }
    if ([clsName isEqualToString:@"SBHEditButton"] || [clsName isEqualToString:@"SBHEditingDoneButton"]) {
        root.layer.backgroundColor = [UIColor colorWithWhite:1.0 alpha:0.20].CGColor;
        root.layer.cornerRadius = root.bounds.size.height > 4.0 ? root.bounds.size.height * 0.5 : 15.0;
        root.layer.masksToBounds = YES;
        root.layer.borderWidth = 0.75;
        root.layer.borderColor = [UIColor colorWithWhite:1.0 alpha:0.26].CGColor;
    }
    if (sIconViewCls && [root isKindOfClass:sIconViewCls]) {
        if ([root respondsToSelector:@selector(labelView)]) {
            UIView *lblV = ((id (*)(id, SEL))objc_msgSend)(root, @selector(labelView));
            if (lblV) lblV.tintColor = [UIColor whiteColor];
        }
        id icon = [root respondsToSelector:@selector(icon)] ? [root performSelector:@selector(icon)] : nil;
        UIView *iv = [root respondsToSelector:@selector(iconImageView)] ? [root performSelector:@selector(iconImageView)] : nil;
        if (iv && sFolderImgCls && [iv isKindOfClass:sFolderImgCls]) {
            // Render crisp 2x2 mini-icons for App Library additional-items folder pod
            if ([iv respondsToSelector:@selector(setPageGridHidden:)]) {
                ((void (*)(id, SEL, BOOL))objc_msgSend)(iv, @selector(setPageGridHidden:), YES);
            }
            for (UIView *sub in iv.subviews) {
                sub.hidden = YES;
            }
            id folder = [icon respondsToSelector:@selector(folder)] ? [icon performSelector:@selector(folder)] : nil;
            NSArray *folderIcons = nil;
            if (folder && [folder respondsToSelector:@selector(lists)]) {
                NSArray *lists = [folder performSelector:@selector(lists)];
                id firstList = ([lists isKindOfClass:[NSArray class]] && lists.count > 0) ? lists.firstObject : nil;
                if (firstList && [firstList respondsToSelector:@selector(icons)]) {
                    id listIcons = [firstList performSelector:@selector(icons)];
                    if ([listIcons isKindOfClass:[NSArray class]]) folderIcons = (NSArray *)listIcons;
                }
            }
            if ((!folderIcons || folderIcons.count == 0) && folder && [folder respondsToSelector:@selector(icons)]) {
                id rawIcons = [folder performSelector:@selector(icons)];
                if ([rawIcons isKindOfClass:[NSArray class]]) folderIcons = (NSArray *)rawIcons;
                else if ([rawIcons isKindOfClass:[NSSet class]]) folderIcons = [(NSSet *)rawIcons allObjects];
            }
            if ((!folderIcons || folderIcons.count == 0) && folder && [folder respondsToSelector:@selector(allIcons)]) {
                id rawIcons = [folder performSelector:@selector(allIcons)];
                if ([rawIcons isKindOfClass:[NSArray class]]) folderIcons = (NSArray *)rawIcons;
                else if ([rawIcons isKindOfClass:[NSSet class]]) folderIcons = [(NSSet *)rawIcons allObjects];
            }
            CGSize sz = iv.bounds.size;
            if (sz.width > 12.0 && sz.height > 12.0 && folderIcons.count > 0) {
                CGFloat scale = [UIScreen mainScreen].scale;
                UIGraphicsImageRendererFormat *fmt = [UIGraphicsImageRendererFormat defaultFormat];
                fmt.scale = scale;
                fmt.opaque = NO;
                UIGraphicsImageRenderer *renderer = [[UIGraphicsImageRenderer alloc] initWithSize:sz format:fmt];
                UIImage *gridImg = [renderer imageWithActions:^(UIGraphicsImageRendererContext *ctx) {
                    CGContextRef cg = ctx.CGContext;
                    CGContextTranslateCTM(cg, 0, sz.height);
                    CGContextScaleCTM(cg, 1.0, -1.0);
                    if (!isLib) {
                        CGRect bgRect = CGRectMake(0.5, 0.5, sz.width - 1.0, sz.height - 1.0);
                        UIBezierPath *bgPath = [UIBezierPath bezierPathWithRoundedRect:bgRect cornerRadius:sz.width * 0.235];
                        [[UIColor colorWithWhite:1.0 alpha:0.22] setFill];
                        [bgPath fill];
                        [[UIColor colorWithWhite:1.0 alpha:0.28] setStroke];
                        bgPath.lineWidth = 1.0;
                        [bgPath stroke];
                    }
                    CGFloat pad = isLib ? 3.0 : 8.0;
                    CGFloat gap = isLib ? 5.0 : 5.0;
                    CGFloat cell = (sz.width - pad * 2.0 - gap) * 0.5;
                    CGFloat r = cell * 0.24;
                    NSUInteger maxCount = MIN(folderIcons.count, (NSUInteger)4);
                    for (NSUInteger idx = 0; idx < maxCount; idx++) {
                        id subIcon = folderIcons[idx];
                        NSString *sbid = [subIcon respondsToSelector:@selector(applicationBundleID)]
                            ? [subIcon performSelector:@selector(applicationBundleID)] : nil;
                        HMHomeAppEntry *entry = sbid ? self.appDataSource.appsByBundleId[sbid] : nil;
                        UIImage *src = [entry loadSourceImage];
                        NSUInteger row = idx / 2;
                        NSUInteger col = idx % 2;
                        CGRect rect = CGRectMake(pad + col * (cell + gap), pad + row * (cell + gap), cell, cell);
                        CGContextSaveGState(cg);
                        UIBezierPath *clip = [UIBezierPath bezierPathWithRoundedRect:rect cornerRadius:r];
                        [clip addClip];
                        if (src) {
                            [src drawInRect:rect];
                        } else {
                            [[UIColor colorWithWhite:1.0 alpha:0.25] setFill];
                            UIRectFill(rect);
                        }
                        CGContextRestoreGState(cg);
                    }
                }];
                if (gridImg.CGImage) {
                    iv.layer.contents = (__bridge id)gridImg.CGImage;
                    iv.layer.contentsScale = gridImg.scale;
                    iv.layer.contentsRect = CGRectMake(0, 0, 1, 1);
                    iv.layer.contentsGravity = kCAGravityResizeAspectFill;
                }
            }
        } else if (iv && [NSStringFromClass([iv class]) isEqualToString:@"SBHClockApplicationIconImageView"]) {
            if (iv.bounds.size.width > 8.0 && iv.bounds.size.height > 8.0) {
                BOOL lightHands = IsClockImageViewUsingLightHands(iv);
                static const void *kClockDialAppliedKey = &kClockDialAppliedKey;
                NSNumber *prev = objc_getAssociatedObject(iv, kClockDialAppliedKey);
                NSInteger stateKey = (NSInteger)llround(iv.bounds.size.width) * 10 + (lightHands ? 1 : 0);
                if (!prev || prev.integerValue != stateKey || iv.layer.contents == NULL) {
                    SBIconImageInfo info = { .size = iv.bounds.size, .scale = [UIScreen mainScreen].scale, .continuousCornerRadius = iv.bounds.size.width * 0.225 };
                    UIImage *dialSrc = RenderAppleClockDialImage(iv.bounds.size, info.scale, lightHands);
                    UIImage *uprightDial = RenderUprightIcon(dialSrc, info, YES);
                    if (uprightDial.CGImage) {
                        iv.layer.contents = (__bridge id)uprightDial.CGImage;
                        iv.layer.contentsScale = uprightDial.scale;
                        iv.layer.contentsRect = CGRectMake(0, 0, 1, 1);
                        iv.layer.contentsGravity = kCAGravityResizeAspectFill;
                        objc_setAssociatedObject(iv, kClockDialAppliedKey, @(stateKey), OBJC_ASSOCIATION_RETAIN_NONATOMIC);
                    }
                }
            }
        } else if (iv) {
            NSString *bid = [icon respondsToSelector:@selector(applicationBundleID)] ? [icon performSelector:@selector(applicationBundleID)] : nil;
            static const void *kAppliedBidKey = &kAppliedBidKey;
            NSString *prevBid = objc_getAssociatedObject(iv, kAppliedBidKey);
            BOOL bidChanged = (bid.length > 0 && (!prevBid || ![prevBid isEqualToString:bid]));
            if (iv.layer.contents == NULL || isLib || bidChanged) {
                HMHomeAppEntry *entry = bid ? self.appDataSource.appsByBundleId[bid] : nil;
                if (entry && iv.bounds.size.width > 8.0 && iv.bounds.size.height > 8.0) {
                    SBIconImageInfo info = { .size = iv.bounds.size, .scale = [UIScreen mainScreen].scale, .continuousCornerRadius = iv.bounds.size.width * 0.225 };
                    UIImage *img = [entry icon:icon imageWithInfo:info];
                    if (img.CGImage) {
                        iv.layer.contents = (__bridge id)img.CGImage;
                        iv.layer.contentsScale = img.scale;
                        iv.layer.contentsRect = CGRectMake(0, 0, 1, 1);
                        iv.layer.contentsGravity = kCAGravityResizeAspectFill;
                        objc_setAssociatedObject(iv, kAppliedBidKey, bid, OBJC_ASSOCIATION_COPY_NONATOMIC);
                    }
                }
            }
        }
        // Keep recursing for nested pod icon views AND SBWidgetIcons (e.g. APUIAppIconGridView inside a widget!)
        Class widgetIconCls = NSClassFromString(@"SBWidgetIcon");
        BOOL isWidgetIcon = (widgetIconCls && [icon isKindOfClass:widgetIconCls]);
        if (!isLib && !isWidgetIcon) return;
    }
    if ([clsName isEqualToString:@"BCUIRingItemView"] || [clsName isEqualToString:@"BCUIChargeRing"]) {
        root.backgroundColor = [UIColor clearColor];
        root.tintColor = [UIColor whiteColor];
    }
    if ([clsName containsString:@"SBIconSimpleLabelView"] || [clsName containsString:@"SBIconLegibilityLabelView"]) {
        root.tintColor = [UIColor whiteColor];
        if ([root isKindOfClass:[UIImageView class]]) {
            UIImageView *lblIV = (UIImageView *)root;
            if (lblIV.image) {
                UIImage *whiteImg = [lblIV.image imageWithTintColor:[UIColor whiteColor] renderingMode:UIImageRenderingModeAlwaysOriginal];
                if (whiteImg) lblIV.image = whiteImg;
            }
        }
    }
    if ([root isKindOfClass:[UILabel class]] && [NSStringFromClass([root.superview class]) containsString:@"SBIcon"]) {
        ((UILabel *)root).textColor = [UIColor whiteColor];
    }
    for (UIView *sub in root.subviews) {
        [self fixIconsInViewHierarchy:sub isLibrary:isLib];
    }
}

- (void)ensureAllPagesVisible {
    UIView *rfv = [self rootFolderView];
    if (rfv) {
        [self fixIconsInViewHierarchy:rfv isLibrary:NO];
    }
    if (rfv && [rfv respondsToSelector:@selector(iconListViews)]) {
        for (UIView *lv in [rfv performSelector:@selector(iconListViews)]) {
            if ([lv respondsToSelector:@selector(setContentVisibility:)]) {
                ((void (*)(id, SEL, unsigned long long))objc_msgSend)(lv, @selector(setContentVisibility:), 0ULL);
            }
            [self fixIconsInViewHierarchy:lv isLibrary:NO];
        }
    }
    if (self.libraryVC && self.libraryVC.isViewLoaded) {
        [self fixIconsInViewHierarchy:self.libraryVC.view isLibrary:YES];
    }
    if (self.todayVC && self.todayVC.isViewLoaded) {
        [self fixIconsInViewHierarchy:self.todayVC.view isLibrary:NO];
    }
}

static NSString *ResolveGridSizeClassConstant(NSString *symbolName, NSString *fallback) {
    void *sym = dlsym(RTLD_DEFAULT, symbolName.UTF8String);
    if (sym) {
        NSString *val = *(__unsafe_unretained NSString **)sym;
        if ([val isKindOfClass:[NSString class]] && val.length > 0) return val;
    }
    return fallback;
}

static id MakeRealWidgetIcon(NSString *uniqueId, NSString *extBid, NSString *containerBid,
                             NSString *kind, unsigned long long familyMask, NSString *gridSizeClass) {
    Class wCls = NSClassFromString(@"SBHWidget");
    Class wiCls = NSClassFromString(@"SBWidgetIcon");
    Class setCls = NSClassFromString(@"SBHIconGridSizeClassSet");
    if (!wCls || !wiCls) return nil;
    id sizeSet = (setCls && [setCls instancesRespondToSelector:@selector(initWithCHSWidgetFamilyMask:)])
        ? [[setCls alloc] initWithCHSWidgetFamilyMask:familyMask]
        : nil;
    id widget = nil;
    if (sizeSet && [wCls instancesRespondToSelector:@selector(initWithUniqueIdentifier:kind:extensionBundleIdentifier:containerBundleIdentifier:supportedGridSizeClasses:)]) {
        widget = [[wCls alloc] initWithUniqueIdentifier:uniqueId
                                                   kind:kind
                              extensionBundleIdentifier:extBid
                              containerBundleIdentifier:containerBid
                               supportedGridSizeClasses:sizeSet];
    } else if ([wCls instancesRespondToSelector:@selector(initWithUniqueIdentifier:kind:extensionBundleIdentifier:containerBundleIdentifier:)]) {
        widget = [[wCls alloc] initWithUniqueIdentifier:uniqueId
                                                   kind:kind
                              extensionBundleIdentifier:extBid
                              containerBundleIdentifier:containerBid];
    }
    if (!widget) return nil;
    id icon = [[wiCls alloc] initWithWidget:widget];
    if (icon && gridSizeClass.length > 0 && [icon respondsToSelector:@selector(setGridSizeClass:)]) {
        ((void (*)(id, SEL, id))objc_msgSend)(icon, @selector(setGridSizeClass:), gridSizeClass);
    }
    return icon;
}

- (void)populateDefaultTodayWidgets {
    // Pure real Apple SBHTodayViewController bound to rootFolder.todayList with real SBWidgetIcons.
    @try {
        id rootFolder = self.iconModel.rootFolder;
        if (!rootFolder) return;
        id todayList = [rootFolder respondsToSelector:@selector(todayList)]
            ? [rootFolder performSelector:@selector(todayList)] : nil;
        NSArray *existingIcons = (todayList && [todayList respondsToSelector:@selector(icons)])
            ? [todayList performSelector:@selector(icons)] : nil;
        id allowed = (todayList && [todayList respondsToSelector:@selector(allowedGridSizeClasses)])
            ? [todayList performSelector:@selector(allowedGridSizeClasses)] : nil;
        fprintf(stderr, "VPM [TodayView] rootFolder=%p todayList=%p existingIcons=%lu allowed=%s\n",
                rootFolder, todayList, (unsigned long)existingIcons.count,
                allowed ? [allowed description].UTF8String : "nil");
        fflush(stderr);
        // Migrate legacy pre-WidgetArchiver Today View layouts once to the clean real .appex set.
        BOOL hasV5Layout = NO;
        if (todayList && existingIcons.count > 0) {
            for (id ic in existingIcons) {
                id aw = [ic respondsToSelector:@selector(activeWidget)] ? [ic performSelector:@selector(activeWidget)] : nil;
                NSString *uid = [aw respondsToSelector:@selector(uniqueIdentifier)] ? [aw performSelector:@selector(uniqueIdentifier)] : nil;
                if ([uid isKindOfClass:[NSString class]] && [uid hasPrefix:@"hm-today-v5-"]) {
                    hasV5Layout = YES;
                    break;
                }
            }
            if (!hasV5Layout) {
                for (id ic in [existingIcons copy]) {
                    if ([todayList respondsToSelector:@selector(removeIcon:)]) {
                        ((void (*)(id, SEL, id))objc_msgSend)(todayList, @selector(removeIcon:), ic);
                    }
                }
                existingIcons = @[];
            }
        }
        if (todayList && existingIcons.count == 0) {
            NSString *gscSmall = ResolveGridSizeClassConstant(@"SBHIconGridSizeClassSmall", @"SBHIconGridSizeClassSmall");
            NSString *gscMed   = ResolveGridSizeClassConstant(@"SBHIconGridSizeClassMedium", @"SBHIconGridSizeClassMedium");
            NSString *gscLarge = ResolveGridSizeClassConstant(@"SBHIconGridSizeClassLarge", @"SBHIconGridSizeClassLarge");
            if (allowed && [allowed respondsToSelector:@selector(allGridSizeClasses)]) {
                NSSet *allClasses = [allowed performSelector:@selector(allGridSizeClasses)];
                for (NSString *c in allClasses) {
                    NSString *lc = c.lowercaseString;
                    if ([lc containsString:@"small"] && ![lc containsString:@"extra"]) gscSmall = c;
                    else if ([lc containsString:@"medium"]) gscMed = c;
                    else if ([lc containsString:@"large"] && ![lc containsString:@"extra"]) gscLarge = c;
                }
            }
            unsigned long long kSmall = (1ULL << 1);
            unsigned long long kMed   = (1ULL << 2);
            unsigned long long kLarge = (1ULL << 3);

            // 100% REAL Apple .appex WidgetKit extensions executed via VPM XPC + WidgetArchiver:
            NSArray *defaultWidgets = @[
                MakeRealWidgetIcon(@"hm-today-v5-batteries-sm", kExtBatteries, @"com.apple.Batteries", kKindBatteries, kSmall | kMed | kLarge, gscSmall) ?: [NSNull null],
                MakeRealWidgetIcon(@"hm-today-v5-clock-sm", kExtClock, @"com.apple.mobiletimer", kKindClock, kSmall | kMed, gscSmall) ?: [NSNull null],
                MakeRealWidgetIcon(@"hm-today-v5-cal-month-sm", kExtCalendar, @"com.apple.mobilecal", @"com.apple.CalendarWidget.CalendarMonthWidget", kSmall, gscSmall) ?: [NSNull null],
                MakeRealWidgetIcon(@"hm-today-v5-clock-dig-sm", kExtClock, @"com.apple.mobiletimer", @"com.apple.mobiletimer.clock.digital", kSmall, gscSmall) ?: [NSNull null],
                MakeRealWidgetIcon(@"hm-today-v5-weather-med", kExtWeather, @"com.apple.weather", kKindWeather, kSmall | kMed | kLarge, gscMed) ?: [NSNull null],
            ];
            NSUInteger added = 0;
            for (id wIcon in defaultWidgets) {
                if (wIcon == [NSNull null]) continue;
                @try {
                    if ([todayList respondsToSelector:@selector(addIcon:)]) {
                        ((id (*)(id, SEL, id))objc_msgSend)(todayList, @selector(addIcon:), wIcon);
                        added++;
                    }
                } @catch (NSException *addEx) {
                    fprintf(stderr, "VPM [TodayExc] addIcon exc: %s: %s\n",
                            addEx.name.UTF8String, addEx.reason.UTF8String);
                    fflush(stderr);
                }
            }
            fprintf(stderr, "VPM [TodayView] Populated todayList with %lu real SBWidgetIcon(s) (small=%s med=%s large=%s)\n",
                    (unsigned long)added, gscSmall.UTF8String, gscMed.UTF8String, gscLarge.UTF8String);
        }
        if (self.todayVC && [self.todayVC respondsToSelector:@selector(setRootFolder:)]) {
            ((void (*)(id, SEL, id))objc_msgSend)(self.todayVC, @selector(setRootFolder:), rootFolder);
        }
        if (self.todayVC && [self.todayVC respondsToSelector:@selector(setContentVisibility:)]) {
            ((void (*)(id, SEL, unsigned long long))objc_msgSend)(self.todayVC, @selector(setContentVisibility:), 0ULL);
        }
        fprintf(stderr, "VPM [TodayView] Bound native SBHTodayViewController=%p to rootFolder=%p\n",
                self.todayVC, rootFolder);
        fflush(stderr);
    } @catch (NSException *ex) {
        fprintf(stderr, "VPM [TodayExc] populateDefaultTodayWidgets exc: %s: %s\n",
                ex.name.UTF8String, ex.reason.UTF8String);
        fflush(stderr);
    }
}

- (UIViewController *)iconManager:(id)manager viewControllerForCustomIcon:(id)icon element:(id)element {
    (void)manager;
    if ([NSStringFromClass([element class]) isEqualToString:@"SBHAppPredictionsElement"]) {
        HMRealAppleWidgetHostVC *vc = [[HMRealAppleWidgetHostVC alloc] init];
        vc.extensionBundleId = kExtAppSuggestions;
        vc.widgetKind = kKindAppSuggestions;
        vc.containerBundleId = @"com.apple.springboard";
        NSString *gsc = [icon respondsToSelector:@selector(gridSizeClass)] ? [icon performSelector:@selector(gridSizeClass)] : nil;
        vc.widgetFamily = WidgetFamilyFromGridSizeClass(gsc);
        return vc;
    }
    return nil;
}
- (BOOL)iconManager:(id)manager isCustomElementValid:(id)element { (void)manager; (void)element; return YES; }
- (BOOL)iconManager:(id)manager isWidgetValid:(id)widget { (void)manager; (void)widget; return YES; }
- (void)iconManager:(id)manager widgetWantsLaunchForBundleIdentifier:(NSString *)bid withAction:(id)action {
    (void)manager; (void)action;
    WriteLaunchRequest(bid);
}
- (void)iconManagerWillPresentWidgetEditing:(id)manager {
    (void)manager;
    fprintf(stderr, "VPM [Widgets] iconManagerWillPresentWidgetEditing (real SBHAddWidgetSheetViewController)\n");
    fflush(stderr);
}
- (UIViewController *)addWidgetSheetViewControllerForIconManager:(id)manager {
    if ([manager respondsToSelector:@selector(addWidgetSheetConfigurationManagerCreatingIfNecessary:)] &&
        [manager respondsToSelector:@selector(addWidgetSheetViewControllerForAddWidgetSheetConfigurationManager:)]) {
        id cfgMgr = ((id (*)(id, SEL, BOOL))objc_msgSend)(
            manager, @selector(addWidgetSheetConfigurationManagerCreatingIfNecessary:), YES);
        if (cfgMgr) {
            UIViewController *sheet = ((id (*)(id, SEL, id))objc_msgSend)(
                manager, @selector(addWidgetSheetViewControllerForAddWidgetSheetConfigurationManager:), cfgMgr);
            fprintf(stderr, "VPM [Widgets] Created real Apple SBHAddWidgetSheetViewController=%p (cfgMgr=%p)\n", sheet, cfgMgr);
            fflush(stderr);
            return sheet;
        }
    }
    return nil;
}

- (void)handleCloseBoxTappedForIconView:(UIView *)iconView {
    id icon = [iconView respondsToSelector:@selector(icon)] ? [iconView performSelector:@selector(icon)] : nil;
    if (!icon) return;
    Class widgetIconCls = NSClassFromString(@"SBWidgetIcon");
    BOOL isWidget = (widgetIconCls && [icon isKindOfClass:widgetIconCls]);
    NSString *name = [icon respondsToSelector:@selector(displayNameForLocation:)]
        ? ((id (*)(id, SEL, id))objc_msgSend)(icon, @selector(displayNameForLocation:), @"SBIconLocationRoot")
        : (isWidget ? @"Widget" : @"App");
    if (isWidget) {
        UIAlertController *alert = [UIAlertController alertControllerWithTitle:[NSString stringWithFormat:@"Remove “%@”?", name]
                                                                       message:@"Removing this widget does not delete the app."
                                                                preferredStyle:UIAlertControllerStyleAlert];
        [alert addAction:[UIAlertAction actionWithTitle:@"Remove" style:UIAlertActionStyleDestructive handler:^(UIAlertAction *a) {
            id rootFolder = self.iconModel.rootFolder;
            if (rootFolder && [rootFolder respondsToSelector:@selector(removeIcon:options:)]) {
                ((void (*)(id, SEL, id, unsigned long long))objc_msgSend)(rootFolder, @selector(removeIcon:options:), icon, 0ULL);
            }
            id todayList = [rootFolder respondsToSelector:@selector(todayList)] ? [rootFolder performSelector:@selector(todayList)] : nil;
            if (todayList && [todayList respondsToSelector:@selector(removeIcon:)]) {
                ((void (*)(id, SEL, id))objc_msgSend)(todayList, @selector(removeIcon:), icon);
            }
            if ([self.iconModel respondsToSelector:@selector(saveIconStateIfNeeded)]) {
                [self.iconModel performSelector:@selector(saveIconStateIfNeeded)];
            }
        }]];
        [alert addAction:[UIAlertAction actionWithTitle:@"Cancel" style:UIAlertActionStyleCancel handler:nil]];
        [self presentViewController:alert animated:YES completion:nil];
        return;
    }
    NSString *bid = [icon respondsToSelector:@selector(applicationBundleID)] ? [icon performSelector:@selector(applicationBundleID)] : nil;
    UIAlertController *alert = [UIAlertController alertControllerWithTitle:[NSString stringWithFormat:@"Remove “%@”?", name]
                                                                   message:@"Removing from Home Screen keeps the app in your App Library."
                                                            preferredStyle:UIAlertControllerStyleAlert];
    [alert addAction:[UIAlertAction actionWithTitle:@"Delete App" style:UIAlertActionStyleDestructive handler:^(UIAlertAction *a) {
        (void)a;
        id rootFolder = self.iconModel.rootFolder;
        if (rootFolder && [rootFolder respondsToSelector:@selector(removeIcon:options:)]) {
            ((void (*)(id, SEL, id, unsigned long long))objc_msgSend)(rootFolder, @selector(removeIcon:options:), icon, 0ULL);
        }
        WriteUninstallRequest(bid, name);
        UIView *curLV = [self currentIconListView];
        if (curLV && [curLV respondsToSelector:@selector(layoutIconsIfNeeded:)]) {
            ((void (*)(id, SEL, double))objc_msgSend)(curLV, @selector(layoutIconsIfNeeded:), 0.25);
        }
    }]];
    [alert addAction:[UIAlertAction actionWithTitle:@"Remove from Home Screen" style:UIAlertActionStyleDefault handler:^(UIAlertAction *a) {
        (void)a;
        id rootFolder = self.iconModel.rootFolder;
        if (rootFolder && [rootFolder respondsToSelector:@selector(removeIcon:options:)]) {
            ((void (*)(id, SEL, id, unsigned long long))objc_msgSend)(rootFolder, @selector(removeIcon:options:), icon, 0ULL);
        }
        if ([self.iconModel respondsToSelector:@selector(saveIconStateIfNeeded)]) {
            [self.iconModel performSelector:@selector(saveIconStateIfNeeded)];
        }
        UIView *curLV = [self currentIconListView];
        if (curLV && [curLV respondsToSelector:@selector(layoutIconsIfNeeded:)]) {
            ((void (*)(id, SEL, double))objc_msgSend)(curLV, @selector(layoutIconsIfNeeded:), 0.25);
        }
    }]];
    [alert addAction:[UIAlertAction actionWithTitle:@"Cancel" style:UIAlertActionStyleCancel handler:nil]];
    [self presentViewController:alert animated:YES completion:nil];
}

- (long long)iconManager:(id)manager closeBoxTypeForIconView:(id)iconView proposedType:(long long)proposedType {
    (void)manager; (void)iconView; (void)proposedType;
    return 1LL; // SBMinusCloseBoxView (−)
}

// SBHIconManagerDelegate (exact iOS 27 SpringBoardHome.framework protocol selectors)
- (void)iconManager:(id)manager launchIconForIconView:(id)iconView withActions:(id)actions modifierFlags:(long long)flags {
    (void)manager; (void)actions; (void)flags;
    if (self.iconManager.isEditing) return;
    id icon = [iconView respondsToSelector:@selector(icon)] ? [iconView performSelector:@selector(icon)] : nil;
    Class folderIconCls = NSClassFromString(@"SBFolderIcon");
    if (folderIconCls && [icon isKindOfClass:folderIconCls]) return;
    NSString *bid = BundleIdToLaunchForIcon(icon);
    if (bid.length > 0) {
        fprintf(stderr, "VPM [Launch] Delegate launchIconForIconView bundleId=%s\n", bid.UTF8String);
        fflush(stderr);
        WriteLaunchRequest(bid);
    }
}
- (void)iconManager:(id)manager launchIconForIconView:(id)iconView withActions:(id)actions {
    [self iconManager:manager launchIconForIconView:iconView withActions:actions modifierFlags:0];
}
- (void)iconManager:(id)manager launchIconForIconView:(id)iconView {
    [self iconManager:manager launchIconForIconView:iconView withActions:nil modifierFlags:0];
}
- (BOOL)isEditingAllowedForIconManager:(id)manager { return YES; }
- (BOOL)iconManager:(id)manager isEditingAllowedForIconView:(id)iconView { return YES; }
- (BOOL)iconManagerCanBeginIconDrags:(id)manager { return YES; }
- (BOOL)iconManager:(id)manager canBeginDragForIconView:(id)iconView { return YES; }
- (BOOL)iconManager:(id)manager dragsSupportSystemDragsForIconView:(id)iconView { return YES; }
- (BOOL)iconManager:(id)manager canAcceptDropInSession:(id)session inIconListView:(id)listView { return YES; }
- (BOOL)iconManager:(id)manager canAddDragItemsToSession:(id)session fromIconView:(id)iconView { return YES; }
- (BOOL)iconManagerCanSaveIconState:(id)manager { (void)manager; return YES; }
- (BOOL)iconManagerCanUseSeparateWindowForRotation:(id)manager { return NO; }
- (BOOL)isRootFolderContentVisibleForIconManager:(id)manager { return YES; }
- (UIInterfaceOrientation)interfaceOrientationForIconManager:(id)manager { return UIInterfaceOrientationPortrait; }
- (UIInterfaceOrientation)iconManager:(id)manager interfaceOrientationForWindow:(id)window { return UIInterfaceOrientationPortrait; }
- (UIWindowScene *)primaryWindowSceneForIconManager:(id)manager { return self.view.window.windowScene; }
- (UIViewController *)viewControllerForPresentingViewControllersForIconManager:(id)manager { return self; }
- (UIView *)iconManager:(id)manager containerViewForPresentingContextMenuForIconView:(id)iconView { return self.view; }
- (UIView *)iconManager:(id)manager containerViewForModalInteractionFromIconView:(id)iconView { return self.view; }
- (UIViewController *)iconManager:(id)manager containerViewControllerForModalInteractionFromIconView:(id)iconView { return self; }
- (UIView *)iconManager:(id)manager homeScreenContentViewForModalInteractionFromIconView:(id)iconView { return self.view; }
- (void)iconManager:(id)manager willUseRootFolderControllerConfiguration:(id)config {
    if (!config) return;
    if ([config respondsToSelector:@selector(setShowsDoneButtonWhileEditing:)])
        ((void (*)(id, SEL, BOOL))objc_msgSend)(config, @selector(setShowsDoneButtonWhileEditing:), YES);
    if ([config respondsToSelector:@selector(setShowsAddWidgetButtonWhileEditingAllowedOrientations:)])
        ((void (*)(id, SEL, unsigned long long))objc_msgSend)(config, @selector(setShowsAddWidgetButtonWhileEditingAllowedOrientations:), (unsigned long long)UIInterfaceOrientationMaskAll);
    if ([config respondsToSelector:@selector(setFolderPageManagementAllowedOrientations:)])
        ((void (*)(id, SEL, unsigned long long))objc_msgSend)(config, @selector(setFolderPageManagementAllowedOrientations:), (unsigned long long)UIInterfaceOrientationMaskAll);
    if ([config respondsToSelector:@selector(setShowsIconSizeToggleButtonWhileEditing:)])
        ((void (*)(id, SEL, BOOL))objc_msgSend)(config, @selector(setShowsIconSizeToggleButtonWhileEditing:), YES);
    if ([config respondsToSelector:@selector(setShowsIconTintButtonWhileEditing:)])
        ((void (*)(id, SEL, BOOL))objc_msgSend)(config, @selector(setShowsIconTintButtonWhileEditing:), YES);
    if (self.todayVC && [config respondsToSelector:@selector(setLeadingCustomViewControllers:)])
        ((void (*)(id, SEL, id))objc_msgSend)(config, @selector(setLeadingCustomViewControllers:), @[self.todayVC]);
    if (self.libraryVC && [config respondsToSelector:@selector(setTrailingCustomViewControllers:)])
        ((void (*)(id, SEL, id))objc_msgSend)(config, @selector(setTrailingCustomViewControllers:), @[self.libraryVC]);
    fprintf(stderr, "VPM [Home] Configured native SBRootFolderControllerConfiguration: done=1 editBrushOrient=all pageMgmt=all today=%p library=%p\n",
            self.todayVC, self.libraryVC);
    fflush(stderr);
}
- (NSArray *)libraryViewControllersForIconManager:(id)manager {
    return self.libraryVC ? @[self.libraryVC] : @[];
}
- (UIWindow *)windowForIconDragPreviewsForIconManager:(id)manager forWindowScene:(UIWindowScene *)scene {
    if (!self.dragPreviewWindow) {
        Class previewWinCls = NSClassFromString(@"SBDefaultIconDragPreviewWindow") ?: [UIWindow class];
        UIWindowScene *useScene = scene ?: self.view.window.windowScene;
        UIWindow *win = (useScene && [previewWinCls instancesRespondToSelector:@selector(initWithWindowScene:)])
            ? [[previewWinCls alloc] initWithWindowScene:useScene]
            : [[previewWinCls alloc] initWithFrame:[UIScreen mainScreen].bounds];
        win.frame = [UIScreen mainScreen].bounds;
        win.windowLevel = UIWindowLevelStatusBar + 10.0;
        win.backgroundColor = [UIColor clearColor];
        win.opaque = NO;
        win.userInteractionEnabled = NO;
        win.hidden = NO;
        self.dragPreviewWindow = win;
        HMLog(@"Created real Apple %@=%@ scene=%@", NSStringFromClass([win class]), win, useScene);
    }
    return self.dragPreviewWindow;
}
- (void)iconManagerEditingDidChange:(id)manager {
    BOOL editing = self.iconManager.isEditing;
    fprintf(stderr, "VPM [Home] SpringBoardHome editing changed -> isEditing=%d\n", editing ? 1 : 0);
    [self setNeedsStatusBarAppearanceUpdate];
    if (editing) {
        UIView *rfv = [self rootFolderView];
        [rfv layoutIfNeeded];
        UIView *doneBtn = (rfv && [rfv respondsToSelector:@selector(doneButton)]) ? [rfv performSelector:@selector(doneButton)] : nil;
        UIView *widgetBtn = (rfv && [rfv respondsToSelector:@selector(widgetButton)]) ? [rfv performSelector:@selector(widgetButton)] : nil;
        fprintf(stderr, "VPM [TopUI] doneBtn=%s(%.1f,%.1f %.1fx%.1f) widgetBtn=%s(%.1f,%.1f %.1fx%.1f)\n",
                doneBtn ? NSStringFromClass([doneBtn class]).UTF8String : "nil",
                doneBtn.frame.origin.x, doneBtn.frame.origin.y, doneBtn.frame.size.width, doneBtn.frame.size.height,
                widgetBtn ? NSStringFromClass([widgetBtn class]).UTF8String : "nil",
                widgetBtn.frame.origin.x, widgetBtn.frame.origin.y, widgetBtn.frame.size.width, widgetBtn.frame.size.height);
    }
    fflush(stderr);
}
- (void)iconManager:(id)manager willBeginIconDragWithUniqueIdentifier:(id)uid numberOfDraggedItems:(NSUInteger)count {
    HMLog(@"SpringBoardHome willBeginIconDrag uid=%@ count=%lu", uid, (unsigned long)count);
}
- (void)iconManager:(id)manager didEndIconDragWithUniqueIdentifier:(id)uid numberOfDraggedItems:(NSUInteger)count {
    HMLog(@"SpringBoardHome didEndIconDrag uid=%@ count=%lu", uid, (unsigned long)count);
}
- (void)iconManager:(id)manager wantsUninstallForIcon:(id)icon location:(id)location {
    NSString *bid = [icon respondsToSelector:@selector(applicationBundleID)] ? [icon performSelector:@selector(applicationBundleID)] : nil;
    NSString *name = [icon respondsToSelector:@selector(displayNameForLocation:)]
        ? ((id (*)(id, SEL, id))objc_msgSend)(icon, @selector(displayNameForLocation:), location ?: @"SBIconLocationRoot") : @"App";
    if (bid.length > 0) {
        id rootFolder = self.iconModel.rootFolder;
        if (rootFolder && [rootFolder respondsToSelector:@selector(removeIcon:options:)]) {
            ((void (*)(id, SEL, id, unsigned long long))objc_msgSend)(rootFolder, @selector(removeIcon:options:), icon, 0ULL);
        }
        WriteUninstallRequest(bid, name);
    }
}
- (UIView *)iconManager:(id)manager backgroundViewForComponentsOfType:(long long)type {
    fprintf(stderr, "VPM [TopUI] backgroundViewForComponentsOfType:%lld\n", type);
    fflush(stderr);
    return [[UIVisualEffectView alloc] initWithEffect:[UIBlurEffect effectWithStyle:UIBlurEffectStyleSystemUltraThinMaterialDark]];
}
@end

@interface HMAppDelegate : UIResponder <UIApplicationDelegate>
@property (strong, nonatomic) UIWindow *window;
@end
@implementation HMAppDelegate
- (BOOL)application:(UIApplication *)application didFinishLaunchingWithOptions:(NSDictionary *)launchOptions {
    self.window = [[UIWindow alloc] initWithFrame:[UIScreen mainScreen].bounds];
    self.window.rootViewController = [[HMHomeViewController alloc] init];
    [self.window makeKeyAndVisible];
    return YES;
}
@end

static NSString *(*gOrigBundleId)(id, SEL) = NULL;
static NSString *HMMainBundleIdentifier(id self, SEL _cmd) {
    NSString *bid = gOrigBundleId ? gOrigBundleId(self, _cmd) : nil;
    if (self == [NSBundle mainBundle] && [bid isEqualToString:@"fun.oboard.harmonios.home"]) {
        return @"com.apple.springboard";
    }
    return bid;
}

int main(int argc, char *argv[]) {
    @autoreleasepool {
        // UIKitCore gates SpringBoardHome editing controls on
        // [_UIMainBundleIdentifier() hasPrefix:@"com.apple."]. Present the main
        // bundle as com.apple.springboard before UIApplicationMain caches it.
        Method mBid = class_getInstanceMethod([NSBundle class], @selector(bundleIdentifier));
        if (mBid) {
            gOrigBundleId = (NSString *(*)(id, SEL))method_getImplementation(mBid);
            method_setImplementation(mBid, (IMP)HMMainBundleIdentifier);
        }
        return UIApplicationMain(argc, argv, nil, NSStringFromClass([HMAppDelegate class]));
    }
}
