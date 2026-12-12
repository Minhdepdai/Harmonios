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

- (UIImage *)loadSourceImage {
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
        NSString *bid = [icon respondsToSelector:@selector(applicationBundleID)] ? [icon performSelector:@selector(applicationBundleID)] : nil;
        if (bid.length == 0 && [icon respondsToSelector:@selector(leafIdentifier)]) {
            bid = [icon performSelector:@selector(leafIdentifier)];
        }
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
        NSString *bid = [icon respondsToSelector:@selector(applicationBundleID)] ? [icon performSelector:@selector(applicationBundleID)] : nil;
        if (bid.length == 0 && [icon respondsToSelector:@selector(leafIdentifier)]) {
            bid = [icon performSelector:@selector(leafIdentifier)];
        }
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
    for (UIView *cur = view; cur && cur != self.view; cur = cur.superview) {
        if ([cur isKindOfClass:[UIControl class]]) return YES;
        NSString *cls = NSStringFromClass([cur class]);
        if ([cls containsString:@"SBIconView"] || [cls containsString:@"PageControl"] ||
            [cls containsString:@"Button"] || [cls containsString:@"ContextMenu"]) {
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
        if ((m = class_getInstanceMethod(mgrCls, @selector(iconView:labelImageWithParameters:))))
            method_setImplementation(m, (IMP)HMLabelImg);
        if ((m = class_getInstanceMethod(mgrCls, @selector(iconView:labelContentWithParameters:))))
            method_setImplementation(m, (IMP)HMLabelImg);
        if ((m = class_getInstanceMethod(mgrCls, @selector(iconsShouldAllowCloseBoxes))))
            method_setImplementation(m, (IMP)HMReturnYES);
        if ((m = class_getInstanceMethod(mgrCls, @selector(iconViewDisplaysCloseBox:))))
            method_setImplementation(m, (IMP)HMDisplaysCloseBox);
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
        // Bypass PLKCachedImageGenerator os_unfair_lock deadlock inside SBIconLabelImageCache
        Class labelCacheCls = NSClassFromString(@"SBIconLabelImageCache");
        if (labelCacheCls) {
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(labelContentWithParameters:)))) method_setImplementation(m, (IMP)HMCache1);
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(labelContentWithParameters:legibilitySettings:)))) method_setImplementation(m, (IMP)HMCache2);
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(labelImageWithParameters:)))) method_setImplementation(m, (IMP)HMCache1);
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(cacheLabelContentForParameters:)))) method_setImplementation(m, (IMP)HMCacheNoOp);
            if ((m = class_getInstanceMethod(labelCacheCls, @selector(ensureLabelImagesAreCached:)))) method_setImplementation(m, (IMP)HMCacheNoOp);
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
                id dragMgr = [self.iconManager respondsToSelector:@selector(iconDragManager)]
                    ? [self.iconManager performSelector:@selector(iconDragManager)] : nil;
                UIView *curLV = [self currentIconListView];
                UIView *sampleIV = nil;
                for (UIView *sub in curLV.subviews) {
                    if ([NSStringFromClass([sub class]) isEqualToString:@"SBIconView"]) { sampleIV = sub; break; }
                }
                HMLog(@"Native SpringBoardHome dragMgr=%@ sampleIconView=%@ interactions=%@",
                      dragMgr, sampleIV, sampleIV.interactions);
            });
            [NSTimer scheduledTimerWithTimeInterval:2.0 repeats:YES block:^(NSTimer * _Nonnull t) {
                [self ensureAllPagesVisible];
            }];
        }
    } @catch (NSException *ex) {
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
            if (folder && [folder respondsToSelector:@selector(icons)]) {
                id rawIcons = [folder performSelector:@selector(icons)];
                if ([rawIcons isKindOfClass:[NSSet class]]) folderIcons = [(NSSet *)rawIcons allObjects];
                else if ([rawIcons isKindOfClass:[NSArray class]]) folderIcons = (NSArray *)rawIcons;
            }
            if ((!folderIcons || folderIcons.count == 0) && folder && [folder respondsToSelector:@selector(allIcons)]) {
                id rawIcons = [folder performSelector:@selector(allIcons)];
                if ([rawIcons isKindOfClass:[NSSet class]]) folderIcons = [(NSSet *)rawIcons allObjects];
                else if ([rawIcons isKindOfClass:[NSArray class]]) folderIcons = (NSArray *)rawIcons;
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
        } else if (iv && ![NSStringFromClass([iv class]) isEqualToString:@"SBHClockApplicationIconImageView"]) {
            if (iv.layer.contents == NULL || isLib) {
                NSString *bid = [icon respondsToSelector:@selector(applicationBundleID)] ? [icon performSelector:@selector(applicationBundleID)] : nil;
                HMHomeAppEntry *entry = bid ? self.appDataSource.appsByBundleId[bid] : nil;
                if (entry && iv.bounds.size.width > 8.0 && iv.bounds.size.height > 8.0) {
                    SBIconImageInfo info = { .size = iv.bounds.size, .scale = [UIScreen mainScreen].scale, .continuousCornerRadius = iv.bounds.size.width * 0.225 };
                    UIImage *img = [entry icon:icon imageWithInfo:info];
                    if (img.CGImage) {
                        iv.layer.contents = (__bridge id)img.CGImage;
                        iv.layer.contentsScale = img.scale;
                        iv.layer.contentsRect = CGRectMake(0, 0, 1, 1);
                        iv.layer.contentsGravity = kCAGravityResizeAspectFill;
                    }
                }
            }
        }
        // Keep recursing for nested pod icon views (e.g. SBHLibraryCategoryPodIconView containing mini SBIconViews)
        if (!isLib) return;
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
}

static NSString *ResolveGridSizeClassConstant(NSString *symbolName, NSString *fallback) {
    void *sym = dlsym(RTLD_DEFAULT, symbolName.UTF8String);
    if (sym) {
        NSString *val = *(__unsafe_unretained NSString **)sym;
        if ([val isKindOfClass:[NSString class]] && val.length > 0) return val;
    }
    return fallback;
}

- (void)populateDefaultTodayWidgets {
    // Pure real Apple SBHTodayViewController bound to rootFolder (zero hand-drawn widget cards).
    id rootFolder = self.iconModel.rootFolder;
    if (!rootFolder) return;
    if (self.todayVC && [self.todayVC respondsToSelector:@selector(setRootFolder:)]) {
        ((void (*)(id, SEL, id))objc_msgSend)(self.todayVC, @selector(setRootFolder:), rootFolder);
    }
    if (self.todayVC && [self.todayVC respondsToSelector:@selector(setContentVisibility:)]) {
        ((void (*)(id, SEL, unsigned long long))objc_msgSend)(self.todayVC, @selector(setContentVisibility:), 0ULL);
    }
    fprintf(stderr, "VPM [TodayView] Bound native SBHTodayViewController=%p to rootFolder=%p\n",
            self.todayVC, rootFolder);
    fflush(stderr);
}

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
    NSString *name = [icon respondsToSelector:@selector(displayNameForLocation:)]
        ? ((id (*)(id, SEL, id))objc_msgSend)(icon, @selector(displayNameForLocation:), @"SBIconLocationRoot") : @"App";
    NSString *bid = [icon respondsToSelector:@selector(applicationBundleID)] ? [icon performSelector:@selector(applicationBundleID)] : nil;
    UIAlertController *alert = [UIAlertController alertControllerWithTitle:[NSString stringWithFormat:@"Remove “%@”?", name]
                                                                   message:@"Deleting this app removes it from your Home Screen."
                                                            preferredStyle:UIAlertControllerStyleAlert];
    [alert addAction:[UIAlertAction actionWithTitle:@"Delete App" style:UIAlertActionStyleDestructive handler:^(UIAlertAction *a) {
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
    [alert addAction:[UIAlertAction actionWithTitle:@"Cancel" style:UIAlertActionStyleCancel handler:nil]];
    [self presentViewController:alert animated:YES completion:nil];
}

// SBHIconManagerDelegate (exact iOS 27 SpringBoardHome.framework protocol selectors)
- (void)iconManager:(id)manager launchIconForIconView:(id)iconView withActions:(id)actions modifierFlags:(long long)flags {
    (void)manager; (void)actions; (void)flags;
    if (self.iconManager.isEditing) return;
    id icon = [iconView respondsToSelector:@selector(icon)] ? [iconView performSelector:@selector(icon)] : nil;
    Class folderIconCls = NSClassFromString(@"SBFolderIcon");
    if (folderIconCls && [icon isKindOfClass:folderIconCls]) return;
    NSString *bid = [icon respondsToSelector:@selector(applicationBundleID)] ? [icon performSelector:@selector(applicationBundleID)] : nil;
    if (bid.length == 0 && [icon respondsToSelector:@selector(leafIdentifier)]) {
        bid = [icon performSelector:@selector(leafIdentifier)];
    }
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
