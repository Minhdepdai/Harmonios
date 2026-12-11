#import <UIKit/UIKit.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/runtime.h>
#import <objc/message.h>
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
// Minimal SpringBoardHome runtime hooks (no hand-drawn UI!)
// ============================================================================
@class HMHomeViewController;
static __weak HMHomeViewController *gHomeVC = nil;

@interface HMHomeViewController : UIViewController <UIGestureRecognizerDelegate>
@property (strong, nonatomic) CAGradientLayer *wallpaperGradient;
@property (strong, nonatomic) HMHomeAppDataSource *appDataSource;
@property (strong, nonatomic) SBHIconManager *iconManager;
@property (strong, nonatomic) SBHIconModel *iconModel;
@property (strong, nonatomic) UILongPressGestureRecognizer *dragLongPress;
@property (strong, nonatomic) id draggingIcon;
@property (weak, nonatomic) UIView *draggingOriginIconView;
@property (weak, nonatomic) UIView *draggingCurrentListView;
@property (strong, nonatomic) UIView *draggingFloatingPreview;
@property (nonatomic) CGPoint dragTouchOffset;
- (void)handleCloseBoxTappedForIconView:(UIView *)iconView;
@end

static IMP gOrigLaunchFromIconView = NULL;
static void HMLaunchFromIconView(id self, SEL _cmd, id iconView, id actions, long long flags) {
    if ([self respondsToSelector:@selector(isEditing)] && ((BOOL (*)(id, SEL))objc_msgSend)(self, @selector(isEditing))) {
        return;
    }
    id icon = [iconView respondsToSelector:@selector(icon)] ? [iconView performSelector:@selector(icon)] : nil;
    NSString *bid = [icon respondsToSelector:@selector(applicationBundleID)] ? [icon performSelector:@selector(applicationBundleID)] : nil;
    if (bid.length == 0 && [icon respondsToSelector:@selector(leafIdentifier)]) {
        bid = [icon performSelector:@selector(leafIdentifier)];
    }
    if (bid.length > 0 && ![icon respondsToSelector:@selector(folder)]) {
        WriteLaunchRequest(bid);
        return;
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

    // Minimal in-process long-press drag bridge (since cross-process druid XPC daemon is absent)
    self.dragLongPress = [[UILongPressGestureRecognizer alloc] initWithTarget:self action:@selector(handleLongPressDrag:)];
    self.dragLongPress.minimumPressDuration = 0.38;
    self.dragLongPress.allowableMovement = 20.0;
    self.dragLongPress.cancelsTouchesInView = NO;
    self.dragLongPress.delegate = self;
    [self.view addGestureRecognizer:self.dragLongPress];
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
        Class mgrCls = [SBHIconManager class];
        Method m;
        if ((m = class_getInstanceMethod(mgrCls, @selector(launchFromIconView:withActions:modifierFlags:))) && !gOrigLaunchFromIconView)
            gOrigLaunchFromIconView = method_setImplementation(m, (IMP)HMLaunchFromIconView);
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
        NSDictionary *state = [self buildInitialIconState];
        SBIconModelMemoryStore *store = [[SBIconModelMemoryStore alloc] initWithCurrentState:state desiredState:state];
        self.iconModel = [[SBHIconModel alloc] initWithStore:store applicationDataSource:self.appDataSource];

        unsigned long long screenType = SelectModernIPhoneScreenType();
        self.iconManager = [[SBHIconManager alloc] initWithScreenType:screenType] ?: [[SBHIconManager alloc] init];
        self.iconManager.listLayoutProvider = [[SBHDefaultIconListLayoutProvider alloc] initWithScreenType:screenType layoutOptions:0];
        self.iconManager.delegate = self;
        // Enable Apple's native Edit & Done buttons on SBRootFolderView
        self.iconManager.showsDoneButtonWhileEditing = YES;
        self.iconManager.showsEditMenuButtonWhileEditing = YES;

        SBHLegibilitySettings *legibility =
            [[SBHLegibilitySettings alloc] initWithStyle:1
                                            primaryColor:[UIColor whiteColor]
                                          secondaryColor:[UIColor colorWithWhite:1.0 alpha:0.75]
                                             shadowColor:[UIColor colorWithWhite:0.0 alpha:0.55]]
            ?: [SBHLegibilitySettings sharedInstanceForStyle:1];
        if (legibility) self.iconManager.legibilitySettings = legibility;
        self.view.tintColor = [UIColor whiteColor];

        self.iconManager.iconModel = self.iconModel;
        [self.iconModel layout];
        if ([self.iconManager respondsToSelector:@selector(_ensureRootFolderController)]) {
            [self.iconManager _ensureRootFolderController];
        }

        UIViewController *rootVC = self.iconManager.rootFolderController;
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
            [NSTimer scheduledTimerWithTimeInterval:0.8 repeats:YES block:^(NSTimer * _Nonnull t) {
                if (!self.draggingIcon) [self ensureAllPagesVisible];
            }];
        }
    } @catch (NSException *ex) {
        HMLog(@"EXCEPTION: %@: %@", ex.name, ex.reason);
    }
}

// Keep off-screen Page 1+ SBIconListViews marked visible so lazily created icons (Code/Filza) load cleanly
- (void)ensureAllPagesVisible {
    UIView *rfv = [self rootFolderView];
    if (rfv && [rfv respondsToSelector:@selector(iconListViews)]) {
        for (UIView *lv in [rfv performSelector:@selector(iconListViews)]) {
            if ([lv respondsToSelector:@selector(setContentVisibility:)]) {
                ((void (*)(id, SEL, unsigned long long))objc_msgSend)(lv, @selector(setContentVisibility:), 0ULL);
            }
            for (UIView *sub in lv.subviews) {
                if (![NSStringFromClass([sub class]) isEqualToString:@"SBIconView"]) continue;
                if ([sub respondsToSelector:@selector(labelView)]) {
                    UIView *lblV = ((id (*)(id, SEL))objc_msgSend)(sub, @selector(labelView));
                    if (lblV) lblV.tintColor = [UIColor whiteColor];
                }
                id icon = [sub respondsToSelector:@selector(icon)] ? [sub performSelector:@selector(icon)] : nil;
                UIView *iv = [sub respondsToSelector:@selector(iconImageView)] ? [sub performSelector:@selector(iconImageView)] : nil;
                if (!iv || iv.layer.contents != NULL || [NSStringFromClass([iv class]) isEqualToString:@"SBHClockApplicationIconImageView"]) continue;
                NSString *bid = [icon respondsToSelector:@selector(applicationBundleID)] ? [icon performSelector:@selector(applicationBundleID)] : nil;
                HMHomeAppEntry *entry = bid ? self.appDataSource.appsByBundleId[bid] : nil;
                if (entry && iv.bounds.size.width > 10.0) {
                    SBIconImageInfo info = { .size = iv.bounds.size, .scale = [UIScreen mainScreen].scale, .continuousCornerRadius = iv.bounds.size.width * 0.225 };
                    UIImage *img = [entry icon:icon imageWithInfo:info];
                    if (img.CGImage) {
                        iv.layer.contents = (__bridge id)img.CGImage;
                        iv.layer.contentsScale = img.scale;
                    }
                }
            }
        }
    }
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

// ============================================================================
// Minimal drag-reorder bridge mutating Apple's real SBIconListModel
// ============================================================================
- (BOOL)gestureRecognizer:(UIGestureRecognizer *)gr shouldRecognizeSimultaneouslyWithGestureRecognizer:(UIGestureRecognizer *)other {
    return (gr == self.dragLongPress) ? !self.draggingIcon : YES;
}

- (UIView *)findIconViewAtPoint:(CGPoint)pt outListView:(UIView * __autoreleasing *)outLV {
    for (id lvObj in @[[self dockListView] ?: [NSNull null], [self currentIconListView] ?: [NSNull null]]) {
        if (![lvObj isKindOfClass:[UIView class]]) continue;
        UIView *lv = (UIView *)lvObj;
        CGPoint p = [lv convertPoint:pt fromView:self.view];
        for (UIView *sub in lv.subviews) {
            if ([NSStringFromClass([sub class]) isEqualToString:@"SBIconView"] && !sub.hidden && sub.alpha > 0.05 &&
                CGRectContainsPoint(sub.frame, p)) {
                if (outLV) *outLV = lv;
                return sub;
            }
        }
    }
    return nil;
}

- (void)handleLongPressDrag:(UILongPressGestureRecognizer *)gr {
    CGPoint pt = [gr locationInView:self.view];
    if (gr.state == UIGestureRecognizerStateBegan) {
        UIView *lv = nil;
        UIView *iv = [self findIconViewAtPoint:pt outListView:&lv];
        if (!self.iconManager.isEditing) {
            self.iconManager.editing = YES;
            self.dragLongPress.minimumPressDuration = 0.14;
        }
        if (!iv) return;
        id icon = [iv respondsToSelector:@selector(icon)] ? [iv performSelector:@selector(icon)] : nil;
        if (!icon) return;
        self.draggingIcon = icon;
        self.draggingOriginIconView = iv;
        self.draggingCurrentListView = lv;
        UIView *rfv = [self rootFolderView];
        if (rfv && [rfv respondsToSelector:@selector(scrollView)]) {
            ((UIScrollView *(*)(id, SEL))objc_msgSend)(rfv, @selector(scrollView)).scrollEnabled = NO;
        }
        CGRect f = [iv convertRect:iv.bounds toView:self.view];
        UIView *preview = [iv snapshotViewAfterScreenUpdates:NO] ?: [[UIView alloc] initWithFrame:f];
        preview.frame = f;
        preview.userInteractionEnabled = NO;
        [self.view addSubview:preview];
        self.draggingFloatingPreview = preview;
        self.dragTouchOffset = CGPointMake(pt.x - preview.center.x, pt.y - preview.center.y);
        iv.alpha = 0.0;
        [UIView animateWithDuration:0.15 animations:^{ preview.transform = CGAffineTransformMakeScale(1.12, 1.12); }];
    } else if (gr.state == UIGestureRecognizerStateChanged && self.draggingIcon) {
        self.draggingFloatingPreview.center = CGPointMake(pt.x - self.dragTouchOffset.x * 0.3, pt.y - self.dragTouchOffset.y * 0.3);
        UIView *dockLV = [self dockListView];
        UIView *targetLV = [self currentIconListView];
        if (dockLV && CGRectContainsPoint(CGRectInset([dockLV convertRect:dockLV.bounds toView:self.view], -8, -12), pt)) {
            NSArray *dockIcons = [[dockLV performSelector:@selector(model)] performSelector:@selector(icons)];
            if ([dockIcons containsObject:self.draggingIcon] || dockIcons.count < 4) targetLV = dockLV;
        }
        if (!targetLV) return;
        id curModel = [self.draggingCurrentListView performSelector:@selector(model)];
        id targetModel = [targetLV performSelector:@selector(model)];
        unsigned long long targetIdx = NSNotFound;
        if ([targetLV respondsToSelector:@selector(iconAtPoint:includingNearest:index:)]) {
            ((id (*)(id, SEL, CGPoint, BOOL, unsigned long long *))objc_msgSend)(
                targetLV, @selector(iconAtPoint:includingNearest:index:), [targetLV convertPoint:pt fromView:self.view], YES, &targetIdx);
        }
        NSArray *curIcons = [curModel performSelector:@selector(icons)];
        NSUInteger curIdx = [curIcons indexOfObject:self.draggingIcon];
        if (curModel != targetModel || (curIdx != NSNotFound && targetIdx != NSNotFound && targetIdx != curIdx)) {
            [curModel performSelector:@selector(removeIcon:) withObject:self.draggingIcon];
            NSArray *after = [targetModel performSelector:@selector(icons)];
            unsigned long long clamped = MIN(targetIdx, (unsigned long long)after.count);
            ((id (*)(id, SEL, id, unsigned long long, unsigned long long))objc_msgSend)(
                targetModel, @selector(insertIcons:atIndex:options:), @[self.draggingIcon], clamped, 0ULL);
            ((void (*)(id, SEL, double))objc_msgSend)(self.draggingCurrentListView, @selector(layoutIconsIfNeeded:), 0.22);
            if (targetLV != self.draggingCurrentListView) {
                ((void (*)(id, SEL, double))objc_msgSend)(targetLV, @selector(layoutIconsIfNeeded:), 0.22);
            }
            self.draggingCurrentListView = targetLV;
            UIView *newIV = ((id (*)(id, SEL, id))objc_msgSend)(targetLV, @selector(displayedIconViewForIcon:), self.draggingIcon);
            if (self.draggingOriginIconView != newIV) self.draggingOriginIconView.alpha = 1.0;
            if (newIV) { newIV.alpha = 0.0; self.draggingOriginIconView = newIV; }
        }
    } else if (self.draggingIcon && (gr.state == UIGestureRecognizerStateEnded || gr.state == UIGestureRecognizerStateCancelled)) {
        UIView *rfv = [self rootFolderView];
        if (rfv && [rfv respondsToSelector:@selector(scrollView)]) {
            ((UIScrollView *(*)(id, SEL))objc_msgSend)(rfv, @selector(scrollView)).scrollEnabled = YES;
        }
        UIView *destIV = ((id (*)(id, SEL, id))objc_msgSend)(self.draggingCurrentListView, @selector(displayedIconViewForIcon:), self.draggingIcon) ?: self.draggingOriginIconView;
        UIView *preview = self.draggingFloatingPreview;
        CGRect destF = destIV ? [destIV convertRect:destIV.bounds toView:self.view] : preview.frame;
        self.draggingIcon = nil; self.draggingFloatingPreview = nil; self.draggingOriginIconView = nil; self.draggingCurrentListView = nil;
        [UIView animateWithDuration:0.18 animations:^{
            preview.transform = CGAffineTransformIdentity;
            preview.center = CGPointMake(CGRectGetMidX(destF), CGRectGetMidY(destF));
        } completion:^(BOOL done) { destIV.alpha = 1.0; [preview removeFromSuperview]; }];
    }
}

// SBHIconManagerDelegate
- (BOOL)isEditingAllowedForIconManager:(id)manager { return YES; }
- (BOOL)iconManager:(id)manager canSaveIconState:(id)state { return NO; }
- (BOOL)iconManagerCanUseSeparateWindowForRotation:(id)manager { return NO; }
- (UIInterfaceOrientation)iconManager:(id)manager interfaceOrientationForWindow:(id)window { return UIInterfaceOrientationPortrait; }
- (UIView *)iconManager:(id)manager backgroundViewForComponentsOfType:(long long)type {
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

int main(int argc, char *argv[]) {
    @autoreleasepool { return UIApplicationMain(argc, argv, nil, NSStringFromClass([HMAppDelegate class])); }
}
