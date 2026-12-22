// SPDX-License-Identifier: GPL-3.0-or-later
// Converts NV12 preview buffers to 32BGRA on CPU at BWImageQueueSinkNode so
// Camera and third-party preview layers render instead of drawing black.
#import <Accelerate/Accelerate.h>
#import <CoreMedia/CMSync.h>
#import <Foundation/Foundation.h>
#import <VideoToolbox/VideoToolbox.h>
#import <objc/message.h>
#import <objc/runtime.h>
#include <dlfcn.h>
#include <mach/mach.h>
#include <pthread.h>

extern OSStatus BWCMSampleBufferCreateCopyWithNewPixelBuffer(
    CMSampleBufferRef sample, CVPixelBufferRef image,
    CMVideoFormatDescriptionRef *format, CMSampleBufferRef *copy);

@interface HMPreviewConverter : NSObject {
  VTPixelTransferSessionRef _transfer;
  CVPixelBufferPoolRef _pool;
  CMVideoFormatDescriptionRef _format;
  size_t _width, _height;
  double _lastPreview;
}
- (BOOL)shouldSkipPreview:(CMSampleBufferRef)sample;
- (CMSampleBufferRef)copyPreview:(CMSampleBufferRef)sample
                           image:(CVPixelBufferRef)source;
@end

static bool convertPreview(CVPixelBufferRef source, CVPixelBufferRef image) {
  CFTypeRef matrix =
      CVBufferCopyAttachment(source, kCVImageBufferYCbCrMatrixKey, NULL);
  const vImage_YpCbCrToARGBMatrix *coefficients =
      kvImage_YpCbCrToARGBMatrix_ITU_R_601_4;
  if (matrix) {
    if (CFEqual(matrix, kCVImageBufferYCbCrMatrix_ITU_R_709_2))
      coefficients = kvImage_YpCbCrToARGBMatrix_ITU_R_709_2;
    else if (!CFEqual(matrix, kCVImageBufferYCbCrMatrix_ITU_R_601_4))
      coefficients = NULL;
    CFRelease(matrix);
  }
  if (!coefficients) return false;
  bool full = CVPixelBufferGetPixelFormatType(source) ==
              kCVPixelFormatType_420YpCbCr8BiPlanarFullRange;
  vImage_YpCbCrPixelRange range = {
      full ? 0 : 16, 128, full ? 255 : 235, full ? 255 : 240, 255, 0, 255, 0};
  vImage_YpCbCrToARGB info;
  if (vImageConvert_YpCbCrToARGB_GenerateConversion(
          coefficients, &range, &info, kvImage420Yp8_CbCr8, kvImageARGB8888, 0))
    return false;

  if (CVPixelBufferLockBaseAddress(source, kCVPixelBufferLock_ReadOnly))
    return false;
  if (CVPixelBufferLockBaseAddress(image, 0)) {
    CVPixelBufferUnlockBaseAddress(source, kCVPixelBufferLock_ReadOnly);
    return false;
  }
  vImage_Buffer planes[2];
  for (size_t i = 0; i < 2; i++)
    planes[i] = (vImage_Buffer){CVPixelBufferGetBaseAddressOfPlane(source, i),
                                CVPixelBufferGetHeightOfPlane(source, i),
                                CVPixelBufferGetWidthOfPlane(source, i),
                                CVPixelBufferGetBytesPerRowOfPlane(source, i)};
  vImage_Buffer output = {
      CVPixelBufferGetBaseAddress(image), CVPixelBufferGetHeight(image),
      CVPixelBufferGetWidth(image), CVPixelBufferGetBytesPerRow(image)};
  const uint8_t bgra[] = {3, 2, 1, 0};
  vImage_Error err = vImageConvert_420Yp8_CbCr8ToARGB8888(
      &planes[0], &planes[1], &output, &info, bgra, 255, kvImageDoNotTile);
  CVPixelBufferUnlockBaseAddress(image, 0);
  CVPixelBufferUnlockBaseAddress(source, kCVPixelBufferLock_ReadOnly);
  return err == kvImageNoError;
}

@implementation HMPreviewConverter
- (BOOL)shouldSkipPreview:(CMSampleBufferRef)sample {
  double now = CMTimeGetSeconds(CMClockGetTime(CMClockGetHostTimeClock()));
  double pts = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(sample));
  if (now - pts > 0.100 && now - _lastPreview < 0.060) return YES;
  _lastPreview = now;
  return NO;
}

- (CMSampleBufferRef)copyPreview:(CMSampleBufferRef)sample
                           image:(CVPixelBufferRef)source {
  size_t width = CVPixelBufferGetWidth(source);
  size_t height = CVPixelBufferGetHeight(source);
  if (!_pool || width != _width || height != _height) {
    NSDictionary *attributes = @{
      (id)kCVPixelBufferWidthKey : @(width),
      (id)kCVPixelBufferHeightKey : @(height),
      (id)kCVPixelBufferPixelFormatTypeKey : @(kCVPixelFormatType_32BGRA),
      (id)kCVPixelBufferIOSurfacePropertiesKey : [NSDictionary dictionary]
    };
    CVPixelBufferPoolRef pool = NULL;
    if (CVPixelBufferPoolCreate(NULL, NULL, (CFDictionaryRef)attributes, &pool))
      return NULL;
    if (_pool) CVPixelBufferPoolRelease(_pool);
    _pool = pool;
    _width = width;
    _height = height;
  }

  CVPixelBufferRef image = NULL;
  if (CVPixelBufferPoolCreatePixelBuffer(NULL, _pool, &image)) return NULL;
  CMSampleBufferRef copy = NULL;
  bool converted = convertPreview(source, image);
  if (!converted &&
      (_transfer || !VTPixelTransferSessionCreate(NULL, &_transfer)))
    converted = !VTPixelTransferSessionTransferImage(_transfer, source, image);
  if (converted)
    BWCMSampleBufferCreateCopyWithNewPixelBuffer(sample, image, &_format,
                                                 &copy);
  CVPixelBufferRelease(image);
  return copy;
}

- (void)dealloc {
  if (_format) CFRelease(_format);
  if (_pool) CVPixelBufferPoolRelease(_pool);
  if (_transfer) {
    VTPixelTransferSessionInvalidate(_transfer);
    CFRelease(_transfer);
  }
  [super dealloc];
}
@end

static void (*renderSample)(id, SEL, CMSampleBufferRef, id);
static char converterKey;
static uint32_t sLastWrittenCamSlot = 0;

static void writeActiveCamSlot(unsigned int slot) {
  if (!slot || slot == sLastWrittenCamSlot) return;
  FILE *sf = fopen("/tmp/hm_cam_slot.tmp", "w");
  if (sf) {
    fprintf(sf, "%u\n", slot);
    fclose(sf);
    if (rename("/tmp/hm_cam_slot.tmp", "/tmp/hm_cam_slot") == 0) {
      sLastWrittenCamSlot = slot;
    } else {
      unlink("/tmp/hm_cam_slot.tmp");
    }
  }
}

void camDiagAppend(NSString *line);

static void renderPreview(id sink, SEL selector, CMSampleBufferRef sample,
                          id input) {
  unsigned int activeSlot = 0;
  if ([sink respondsToSelector:@selector(imageQueueSlot)]) {
    activeSlot = ((unsigned int (*)(id, SEL))objc_msgSend)(sink, @selector(imageQueueSlot));
  }
  if (activeSlot && activeSlot != sLastWrittenCamSlot) {
    writeActiveCamSlot(activeSlot);
    camDiagAppend([NSString stringWithFormat:@"rP SYNC slot=%u sink=%p", activeSlot, sink]);
  }
  CMSampleBufferRef copy = NULL;
  if (sample) {
    CVPixelBufferRef source = CMSampleBufferGetImageBuffer(sample);
    OSType format = source ? CVPixelBufferGetPixelFormatType(source) : 0;
    if (format == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange ||
        format == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange) {
      HMPreviewConverter *converter =
          objc_getAssociatedObject(sink, &converterKey);
      if (!converter) {
        converter = [[HMPreviewConverter alloc] init];
        objc_setAssociatedObject(sink, &converterKey, converter,
                                 OBJC_ASSOCIATION_RETAIN);
        [converter release];
      }
      if ([converter shouldSkipPreview:sample]) return;
      copy = [converter copyPreview:sample image:source];
    }
  }
  static int rpLog = 0;
  rpLog++;
  if (rpLog <= 3 || (rpLog % 30) == 0) {
    unsigned int slot = 0;
    if ([sink respondsToSelector:@selector(imageQueueSlot)]) {
      slot = ((unsigned int (*)(id, SEL))objc_msgSend)(sink, @selector(imageQueueSlot));
    }
    camDiagAppend([NSString stringWithFormat:@"rP #%d sample=%p fmt=0x%x copy=%p slot=%u",
                   rpLog, sample,
                   sample && CMSampleBufferGetImageBuffer(sample)
                       ? (unsigned)CVPixelBufferGetPixelFormatType(CMSampleBufferGetImageBuffer(sample))
                       : 0,
                   copy, slot]);
  }
  renderSample(sink, selector, copy ?: sample, input);
  if (rpLog <= 3 || rpLog == 60 || rpLog == 120) {
    uint8_t *sb = (uint8_t *)sink;
    int cap = *(int *)(sb + 0xd0);
    int iw = *(int *)(sb + 0xd4);
    int ih = *(int *)(sb + 0xd8);
    int freeS = *(int *)(sb + 0xf0);
    long nfr = *(long *)(sb + 0x190);
    void *iq = *(void **)(sb + 0xe0);
    uint32_t sl = *(uint32_t *)(sb + 0xe8);
    unsigned sy = 0, db = 0, dg = 0, dr = 0, da = 0;
    CVPixelBufferRef srcPB = sample ? CMSampleBufferGetImageBuffer(sample) : NULL;
    if (srcPB && CVPixelBufferLockBaseAddress(srcPB, kCVPixelBufferLock_ReadOnly) == 0) {
      uint8_t *yp = (uint8_t *)CVPixelBufferGetBaseAddressOfPlane(srcPB, 0);
      size_t ybpr = CVPixelBufferGetBytesPerRowOfPlane(srcPB, 0);
      size_t sh = CVPixelBufferGetHeightOfPlane(srcPB, 0);
      size_t sw = CVPixelBufferGetWidthOfPlane(srcPB, 0);
      if (yp && sw && sh) sy = yp[(sh / 2) * ybpr + (sw / 2)];
      CVPixelBufferUnlockBaseAddress(srcPB, kCVPixelBufferLock_ReadOnly);
    }
    CVPixelBufferRef dstPB = copy ? CMSampleBufferGetImageBuffer(copy) : NULL;
    if (dstPB && CVPixelBufferLockBaseAddress(dstPB, kCVPixelBufferLock_ReadOnly) == 0) {
      uint8_t *dp = (uint8_t *)CVPixelBufferGetBaseAddress(dstPB);
      size_t dbpr = CVPixelBufferGetBytesPerRow(dstPB);
      size_t dh = CVPixelBufferGetHeight(dstPB);
      size_t dw = CVPixelBufferGetWidth(dstPB);
      if (dp && dw && dh) {
        uint8_t *p = dp + (dh / 2) * dbpr + (dw / 2) * 4;
        db = p[0]; dg = p[1]; dr = p[2]; da = p[3];
      }
      CVPixelBufferUnlockBaseAddress(dstPB, kCVPixelBufferLock_ReadOnly);
    }
    camDiagAppend([NSString stringWithFormat:@"rP #%d done iq=%p slot=%u cap=%d w=%d h=%d free=%d nfr=%ld srcY=%u dst=%u,%u,%u,%u",
                   rpLog, iq, sl, cap, iw, ih, freeS, nfr, sy, db, dg, dr, da]);
  }
  if (copy) CFRelease(copy);
}

static void (*origStreamStart)(id, SEL);
static void hookedStreamStart(id self, SEL _cmd) {
  fprintf(stderr, "camera-provider BWFigCaptureStream start self=%p\n", self);
  if (origStreamStart) origStreamStart(self, _cmd);
}

static void (*origDevInvalidate)(id, SEL);
static void hookedDevInvalidate(id self, SEL _cmd) {
  fprintf(stderr, "camera-provider BWFigCaptureDevice invalidate self=%p\n", self);
  if (origDevInvalidate) origDevInvalidate(self, _cmd);
}

static void (*origVendorInvalidate)(id, SEL, id, int);
static void hookedVendorInvalidate(id self, SEL _cmd, id dev, int pid) {
  fprintf(stderr, "camera-provider Vendor invalidateVideoDevice=%p forPID=%d\n", dev, pid);
  if (origVendorInvalidate) origVendorInvalidate(self, _cmd, dev, pid);
}

static void (*origFigSessionStart)(id, SEL);
static void hookedFigSessionStart(id self, SEL _cmd) {
  fprintf(stderr, "camera-provider FigCaptureSession start self=%p\n", self);
  if (origFigSessionStart) origFigSessionStart(self, _cmd);
}

static id (*origDevCopyProp)(id, SEL, id, int *);
static id hookedDevCopyProp(id self, SEL _cmd, id prop, int *err) {
  id r = origDevCopyProp ? origDevCopyProp(self, _cmd, prop, err) : nil;
  static int dc = 0;
  if ((err && *err != 0 && dc++ < 30) || dc < 8) {
    dc++;
    camDiagAppend([NSString stringWithFormat:@"dCP %@ err=%d r=%p",
                   prop ? [prop description] : @"(null)", err ? *err : 0, r]);
  }
  return r;
}

static id (*origStreamCopyProp)(id, SEL, id, int *);
static id hookedStreamCopyProp(id self, SEL _cmd, id prop, int *err) {
  id r = origStreamCopyProp ? origStreamCopyProp(self, _cmd, prop, err) : nil;
  static int sc = 0;
  if ([prop isEqual:@"SupportedFormatsArray"] && sc < 20) {
    sc++;
    camDiagAppend([NSString stringWithFormat:@"sCP SFA r=%@",
                   r ? [[r description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "] : @"nil"]);
  } else if ((err && *err != 0 && sc++ < 30) || sc < 12) {
    sc++;
    camDiagAppend([NSString stringWithFormat:@"sCP %@ err=%d r=%p",
                   prop ? [prop description] : @"(null)", err ? *err : 0, r]);
  }
  return r;
}

static id (*origCopyStreamPT)(id, SEL, id, int *);
static id hookedCopyStreamPT(id self, SEL _cmd, id pt, int *err) {
  id r = origCopyStreamPT ? origCopyStreamPT(self, _cmd, pt, err) : nil;
  fprintf(stderr, "camera-provider DevCopyStreamPT pt=%s err=%d -> %p\n",
          pt ? [[pt description] UTF8String] : "(null)", err ? *err : -999, r);
  return r;
}

static id (*origCopyStreams)(id, SEL, id, id, id, int, BOOL, id *);
static id hookedCopyStreams(id self, SEL _cmd, id dev, id positions, id types,
                            int prio, BOOL allowsLoss, id *err) {
  id r = origCopyStreams
             ? origCopyStreams(self, _cmd, dev, positions, types, prio, allowsLoss, err)
             : nil;
  fprintf(stderr, "camera-provider Vendor copyStreams pos=%s types=%s prio=%d err=%s -> %p\n",
          positions ? [[positions description] UTF8String] : "(null)",
          types ? [[types description] UTF8String] : "(null)", prio,
          (err && *err) ? [[*err description] UTF8String] : "nil", r);
  return r;
}

static id (*origCopyDevForPub)(id, SEL, id, int *);
static id hookedCopyDevForPub(id self, SEL _cmd, id devID, int *err) {
  id r = origCopyDevForPub ? origCopyDevForPub(self, _cmd, devID, err) : nil;
  NSMutableString *info = [NSMutableString string];
  if (r && [r respondsToSelector:@selector(streams)]) {
    id arr = [r performSelector:@selector(streams)];
    if ([arr isKindOfClass:[NSArray class]]) {
      for (id s in (NSArray *)arr) {
        id pt = [s respondsToSelector:@selector(portType)] ? [s performSelector:@selector(portType)] : nil;
        id uid = [s respondsToSelector:@selector(uniqueID)] ? [s performSelector:@selector(uniqueID)] : nil;
        [info appendFormat:@"[%s:%s]", pt ? [[pt description] UTF8String] : "?", uid ? [[uid description] UTF8String] : "?"];
      }
    }
  }
  fprintf(stderr, "camera-provider Vendor copyDevForPub id=%s err=%d -> %p %s\n",
          devID ? [[devID description] UTF8String] : "(null)", err ? *err : -999, r,
          [info UTF8String]);
  return r;
}

static id (*origCopyDeviceWithID)(id, SEL, id, id *);
static id hookedCopyDeviceWithID(id self, SEL _cmd, id devID, id *outErr) {
  id r = origCopyDeviceWithID ? origCopyDeviceWithID(self, _cmd, devID, outErr) : nil;
  fprintf(stderr, "camera-provider Vendor copyDevWithID id=%s -> %p\n",
          devID ? [[devID description] UTF8String] : "(null)", r);
  return r;
}

static id (*origCopyStreamNoCtrl)(id, SEL, id, int, int, id *);
static id hookedCopyStreamNoCtrl(id self, SEL _cmd, id dev, int pos, int dt, id *err) {
  id r = origCopyStreamNoCtrl ? origCopyStreamNoCtrl(self, _cmd, dev, pos, dt, err) : nil;
  fprintf(stderr, "camera-provider Vendor copyStreamNoCtrl pos=%d dt=%d -> %p\n", pos, dt, r);
  return r;
}

static id (*origVendorTakeBack)(id, SEL, int, id, int *);
static id hookedVendorTakeBack(id self, SEL _cmd, int pid, id clientAppID, int *err) {
  id r = origVendorTakeBack ? origVendorTakeBack(self, _cmd, pid, clientAppID, err) : nil;
  fprintf(stderr, "camera-provider Vendor takeControl pid=%d err=%d -> %p\n",
          pid, err ? *err : -999, r);
  return r;
}

static id (*origSharedBackings)(id, SEL);
static NSString *hmDiagCsu(id self, SEL _cmd) {
  (void)self; (void)_cmd;
  uintptr_t base = origSharedBackings ? ((uintptr_t)origSharedBackings - 0x43838) : 0;
  if (!base) return @"no origSharedBackings";
  typedef id (*ModelFn)(void);
  typedef id (*LoadPlistFn)(id model, id *outPath);
  typedef int (*CsuCreateFn)(id ids, id *outSources, id *outCommon);
  ModelFn modelFn = (ModelFn)(base + 0x12aac);
  LoadPlistFn loadFn = (LoadPlistFn)(base + 0x1a728c);
  CsuCreateFn csuFn = (CsuCreateFn)(base + 0x3abfe0);
  id model = modelFn();
  id plistPath = nil;
  id plist = loadFn(model, &plistPath);
  id sources = nil;
  id common = nil;
  int err = csuFn(@[ @"Default" ], &sources, &common);
  return [NSString stringWithFormat:@"model=%@ plistPath=%@ plist=%p keys=%@ err=%d src=%lu",
          model ?: @"(nil)",
          plistPath ?: @"(nil)",
          plist,
          [plist isKindOfClass:[NSDictionary class]] ? [plist allKeys] : @"(not-dict)",
          err,
          (unsigned long)([sources isKindOfClass:[NSArray class]] ? [sources count] : 0)];
}

static NSMutableArray<NSString *> *sCamDiagLog;
static pthread_mutex_t sCamDiagLock = PTHREAD_MUTEX_INITIALIZER;
void camDiagAppend(NSString *line) {
  pthread_mutex_lock(&sCamDiagLock);
  if (!sCamDiagLog) sCamDiagLog = [[NSMutableArray alloc] init];
  if (sCamDiagLog.count < 200) [sCamDiagLog addObject:line];
  pthread_mutex_unlock(&sCamDiagLock);
}
static NSString *hmDiagLog(id self, SEL _cmd) {
  (void)self; (void)_cmd;
  pthread_mutex_lock(&sCamDiagLock);
  NSString *out = sCamDiagLog.count ? [sCamDiagLog componentsJoinedByString:@"\n"] : @"(empty)";
  pthread_mutex_unlock(&sCamDiagLock);
  return out;
}

static int (*origActivateVideoSources)(id, SEL, id, id, id, id, id, id, BOOL, BOOL, BOOL, id *);
static int hookedActivateVideoSources(
    id self, SEL _cmd, id sources, id opts, id appID, id tccID, id mediaEnv,
    id devicesByID, BOOL stereo, BOOL multiCam, BOOL rebuilding, id *devicesOut) {
  static int sActLog = 0;
  if (sActLog++ < 2) {
    camDiagAppend([NSString stringWithFormat:@"act ENTER cls=%s opts=%s(%@) app=%@ tcc=%@ env=%@ st=%d mc=%d rb=%d devs=%@",
                   sources ? class_getName([sources class]) : "nil",
                   opts ? class_getName([opts class]) : "nil",
                   opts ? [[opts description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "] : @"nil",
                   appID, tccID, mediaEnv, (int)stereo, (int)multiCam, (int)rebuilding,
                   devicesByID ? [devicesByID allKeys] : @[]]);
  }
  id effectiveApp = appID ?: @"com.apple.camera";
  int err = origActivateVideoSources
      ? origActivateVideoSources(self, _cmd, sources, opts, effectiveApp, tccID, mediaEnv,
                                 devicesByID, stereo, multiCam, rebuilding, devicesOut)
      : -12780;
  camDiagAppend([NSString stringWithFormat:@"act EXIT err=%d app=%@ devsOut=%@",
                 err, effectiveApp,
                 (devicesOut && *devicesOut) ? [*devicesOut description] : @"(nil)"]);
  return err;
}

static BOOL (*origGraphStart)(id, SEL, id *);
static BOOL hookedGraphStart(id self, SEL _cmd, id *errOut) {
  if ([self respondsToSelector:@selector(_connections)]) {
    id conns = [self performSelector:@selector(_connections)];
    if ([conns isKindOfClass:[NSArray class]]) {
      for (id c in (NSArray *)conns) {
        id out = [c respondsToSelector:@selector(output)] ? [c performSelector:@selector(output)] : nil;
        id inp = [c respondsToSelector:@selector(input)] ? [c performSelector:@selector(input)] : nil;
        id onode = (out && [out respondsToSelector:@selector(node)]) ? [out performSelector:@selector(node)] : nil;
        id inode = (inp && [inp respondsToSelector:@selector(node)]) ? [inp performSelector:@selector(node)] : nil;
        id oname = (out && [out respondsToSelector:@selector(name)]) ? [out performSelector:@selector(name)] : nil;
        camDiagAppend([NSString stringWithFormat:@"CONN %s.%@ -> %s",
                       onode ? class_getName([onode class]) : "nil",
                       oname ?: @"",
                       inode ? class_getName([inode class]) : "nil"]);
      }
    }
  }
  camDiagAppend([NSString stringWithFormat:@"BWGraph start ENTER self=%p", self]);
  BOOL ok = origGraphStart ? origGraphStart(self, _cmd, errOut) : NO;
  camDiagAppend([NSString stringWithFormat:@"BWGraph start=%d err=%@",
                 ok ? 1 : 0, (errOut && *errOut) ? [*errOut description] : @"(nil)"]);
  return ok;
}

static void (*origSmStart)(id, SEL);
static void hookedSmStart(id self, SEL _cmd) {
  camDiagAppend(@"SM clientRequestedStartRunning");
  if (origSmStart) origSmStart(self, _cmd);
}
static void (*origSmWillStart)(id, SEL);
static void hookedSmWillStart(id self, SEL _cmd) {
  camDiagAppend(@"SM sessionWillStartRunning");
  if (origSmWillStart) origSmWillStart(self, _cmd);
}
static void (*origSmFail)(id, SEL, int);
static void hookedSmFail(id self, SEL _cmd, int err) {
  camDiagAppend([NSString stringWithFormat:@"SM graphFailed err=%d", err]);
  if (origSmFail) origSmFail(self, _cmd, err);
}
static void (*origSmCfg)(id, SEL, BOOL, BOOL, BOOL);
static void hookedSmCfg(id self, SEL _cmd, BOOL cam, BOOL mic, BOOL mt) {
  camDiagAppend([NSString stringWithFormat:@"SM setConfig cam=%d mic=%d mt=%d", cam, mic, mt]);
  if (origSmCfg) origSmCfg(self, _cmd, cam, mic, mt);
}
static void (*origSmInterr)(id, SEL, int);
static void hookedSmInterr(id self, SEL _cmd, int err) {
  camDiagAppend([NSString stringWithFormat:@"SM interrupted err=%d", err]);
  if (origSmInterr) origSmInterr(self, _cmd, err);
}

static id (*origParsedInit)(id, SEL, id, BOOL, id);
static id hookedParsedInit(id self, SEL _cmd, id scfg, BOOL uirt, id restr) {
  id r = origParsedInit ? origParsedInit(self, _cmd, scfg, uirt, restr) : nil;
  if (r) {
    id psc = [r respondsToSelector:@selector(parsedPreviewSinkConfigurations)]
                 ? [r performSelector:@selector(parsedPreviewSinkConfigurations)] : nil;
    id ssc = [r respondsToSelector:@selector(parsedStillImageSinkConfigurations)]
                 ? [r performSelector:@selector(parsedStillImageSinkConfigurations)] : nil;
    id vsc = [r respondsToSelector:@selector(parsedVideoDataSinkConfigurations)]
                 ? [r performSelector:@selector(parsedVideoDataSinkConfigurations)] : nil;
    id msc = [r respondsToSelector:@selector(parsedMetadataSinkConfigurations)]
                 ? [r performSelector:@selector(parsedMetadataSinkConfigurations)] : nil;
    camDiagAppend([NSString stringWithFormat:@"PARSED prev=%lu still=%lu vid=%lu meta=%lu",
                   (unsigned long)([psc respondsToSelector:@selector(count)] ? [psc count] : 0),
                   (unsigned long)([ssc respondsToSelector:@selector(count)] ? [ssc count] : 0),
                   (unsigned long)([vsc respondsToSelector:@selector(count)] ? [vsc count] : 0),
                   (unsigned long)([msc respondsToSelector:@selector(count)] ? [msc count] : 0)]);
  }
  return r;
}

typedef struct { unsigned int val[8]; } CamAuditToken;
static id (*origIQInit)(id, SEL, BOOL, BOOL, CamAuditToken, id, BOOL, BOOL);
static id hookedIQInit(
    id self, SEL _cmd, BOOL hfr, BOOL jitter,
    CamAuditToken token, id sinkID, BOOL frEnf, BOOL shares) {
  id r = origIQInit ? origIQInit(self, _cmd, hfr, jitter, token, sinkID, frEnf, shares) : nil;
  id iq = (r && [r respondsToSelector:@selector(imageQueue)]) ? [r performSelector:@selector(imageQueue)] : nil;
  unsigned int slot = 0;
  if (r && [r respondsToSelector:@selector(imageQueueSlot)]) {
    slot = ((unsigned int (*)(id, SEL))objc_msgSend)(r, @selector(imageQueueSlot));
  }
  camDiagAppend([NSString stringWithFormat:@"IQ init hfr=%d jit=%d sinkID=%@ fr=%d sh=%d -> r=%p iq=%p slot=%u",
                 (int)hfr, (int)jitter, sinkID, (int)frEnf, (int)shares, r, iq, slot]);
  return r;
}

static id (*origIQPayload)(id, SEL);
static id hookedIQPayload(id self, SEL _cmd) {
  id orig = origIQPayload ? origIQPayload(self, _cmd) : nil;
  if (orig) {
    camDiagAppend([NSString stringWithFormat:@"IQ_PAYLOAD orig=%@",
                   [[orig description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "]]);
    return orig;
  }
  id iqNode = [self respondsToSelector:@selector(imageQueueSinkNode)]
                  ? [self performSelector:@selector(imageQueueSinkNode)] : nil;
  if (!iqNode) return nil;
  unsigned int slot = 0;
  if ([iqNode respondsToSelector:@selector(imageQueueSlot)]) {
    slot = ((unsigned int (*)(id, SEL))objc_msgSend)(iqNode, @selector(imageQueueSlot));
  }
  id sinkID = [iqNode respondsToSelector:@selector(sinkID)]
                  ? [iqNode performSelector:@selector(sinkID)] : nil;
  if (!slot || !sinkID) return nil;
  writeActiveCamSlot(slot);
  NSDictionary *payload = @{
    @"SinkID" : sinkID,
    @"ImageQueueSlot" : @(slot),
    @"ImageQueueWidth" : @1280,
    @"ImageQueueHeight" : @720,
    @"RotationDegrees" : @90,
  };
  camDiagAppend([NSString stringWithFormat:@"IQ_PAYLOAD synth slot=%u sinkID=%@ wrote=%d", slot, sinkID, sLastWrittenCamSlot == slot ? 1 : 0]);
  return payload;
}

static id (*origPrevPipeInit)(id, SEL, id, id, id, id, id, id, id, id, id, id, id, id, id);
static id hookedPrevPipeInit(
    id self, SEL _cmd, id cfg, id srcPrev, id srcRaw, id srcHue,
    id imgQ, id graph, id name, id inf, id dev, id tap, id pip, id pp, id stillByPT) {
  uint8_t *cb = (uint8_t *)cfg;
  id vpConn = cfg ? *(id *)(cb + 0x10) : nil;
  int remPrev = cfg ? (int)cb[0x89] : -1;
  int fullRng = cfg ? (int)cb[0x64] : -1;
  int isCam = cfg ? (int)cb[0x66] : -1;
  id madeIQ = nil;
  if (!imgQ && cfg && vpConn) {
    id sinkID = *(id *)(cb + 0x8);
    Class iqCls = NSClassFromString(@"BWImageQueueSinkNode");
    SEL iqSel = NSSelectorFromString(@"initWithHFRSupport:ispJitterCompensationEnabled:clientAuditToken:sinkID:frameRateEnforcementEnabled:sharesBuffersWithPrimaryImageQueue:");
    if (iqCls && sinkID && [iqCls instancesRespondToSelector:iqSel]) {
      CamAuditToken tok;
      memset(&tok, 0, sizeof(tok));
      mach_msg_type_number_t cnt = 8;
      task_info(mach_task_self(), TASK_AUDIT_TOKEN, (task_info_t)&tok, &cnt);
      id obj = [iqCls alloc];
      madeIQ = ((id (*)(id, SEL, BOOL, BOOL, CamAuditToken, id, BOOL, BOOL))objc_msgSend)(
          obj, iqSel, NO, NO, tok, sinkID, NO, NO);
      camDiagAppend([NSString stringWithFormat:@"PPIPE created IQ=%p sinkID=%@", madeIQ, sinkID]);
      if (madeIQ) imgQ = madeIQ;
    }
  }
  id r = origPrevPipeInit
      ? origPrevPipeInit(self, _cmd, cfg, srcPrev, srcRaw, srcHue,
                         imgQ, graph, name, inf, dev, tap, pip, pp, stillByPT)
      : nil;
  uintptr_t cmBase = origSharedBackings ? ((uintptr_t)origSharedBackings - 0x43838) : 0;
  uintptr_t caller = (uintptr_t)__builtin_return_address(0);
  camDiagAppend([NSString stringWithFormat:@"PPIPE cfg vpConn=%p rem=%d full=%d isCam=%d caller=0x%lx",
                 vpConn, remPrev, fullRng, isCam,
                 (unsigned long)(cmBase ? (caller - cmBase) : 0)]);
  id payload = (r && [r respondsToSelector:@selector(imageQueueUpdatedPayloadToBeSentAfterCommitConfiguration)])
                   ? [r performSelector:@selector(imageQueueUpdatedPayloadToBeSentAfterCommitConfiguration)] : nil;
  camDiagAppend([NSString stringWithFormat:@"PPIPE init name=%@ srcPrev=%p imgQ_in=%p graph=%p dev=%p -> r=%p imgQ_out=%p scaler=%p payload=%@",
                 name, srcPrev, imgQ, graph, dev, r,
                 (r && [r respondsToSelector:@selector(imageQueueSinkNode)]) ? [r performSelector:@selector(imageQueueSinkNode)] : nil,
                 (r && [r respondsToSelector:@selector(scalerNode)]) ? [r performSelector:@selector(scalerNode)] : nil,
                 payload ? [[payload description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "] : @"nil"]);
  if (r && imgQ && srcPrev && graph) {
    id cons = [srcPrev respondsToSelector:@selector(consumer)] ? [srcPrev performSelector:@selector(consumer)] : nil;
    if (!cons) {
      NSError *gerr = nil;
      BOOL added = ((BOOL (*)(id, SEL, id, NSError **))objc_msgSend)(
          graph, NSSelectorFromString(@"addNode:error:"), imgQ, &gerr);
      id in0 = [imgQ respondsToSelector:@selector(input)] ? [imgQ performSelector:@selector(input)] : nil;
      BOOL connected = NO;
      if (added && in0) {
        connected = ((BOOL (*)(id, SEL, id, id, id))objc_msgSend)(
            graph, NSSelectorFromString(@"connectOutput:toInput:pipelineStage:"), srcPrev, in0, nil);
      }
      camDiagAppend([NSString stringWithFormat:@"PPIPE MANUAL_WIRE added=%d err=%@ in0=%p conn=%d cons_after=%p",
                     (int)added, gerr ? [gerr description] : @"nil", in0, (int)connected,
                     [srcPrev respondsToSelector:@selector(consumer)] ? [srcPrev performSelector:@selector(consumer)] : nil]);
    }
  }
  if (madeIQ) [madeIQ release];
  return r;
}

static void (*origSetPrevEnabled)(id, SEL, BOOL);
static void hookedSetPrevEnabled(id self, SEL _cmd, BOOL en) {
  camDiagAppend([NSString stringWithFormat:@"PREV setEnabled=%d self=%p", (int)en, self]);
  if (origSetPrevEnabled) origSetPrevEnabled(self, _cmd, en);
}

static void (*origSetIQSent)(id, SEL, BOOL);
static void hookedSetIQSent(id self, SEL _cmd, BOOL sent) {
  camDiagAppend([NSString stringWithFormat:@"PREV setIQSent=%d self=%p", (int)sent, self]);
  if (origSetIQSent) origSetIQSent(self, _cmd, sent);
}

static void (*origSetPrevRun)(id, SEL, BOOL);
static void hookedSetPrevRun(id self, SEL _cmd, BOOL run) {
  camDiagAppend([NSString stringWithFormat:@"PREV setRunning=%d self=%p", (int)run, self]);
  if (origSetPrevRun) origSetPrevRun(self, _cmd, run);
}

static BOOL (*origGraphConnect)(id, SEL, id, id, id);
static BOOL hookedGraphConnect(id self, SEL _cmd, id output, id input, id stage) {
  if (!output) {
    id inode = (input && [input respondsToSelector:@selector(node)]) ? [input performSelector:@selector(node)] : nil;
    camDiagAppend([NSString stringWithFormat:@"CONNECT NIL_OUTPUT input=%p(%s) stage=%@",
                   input, inode ? class_getName([inode class]) : "nil", stage]);
    return NO;
  }
  return origGraphConnect ? origGraphConnect(self, _cmd, output, input, stage) : NO;
}

static BOOL (*origGraphAddNode)(id, SEL, id, id *);
static BOOL hookedGraphAddNode(id self, SEL _cmd, id node, id *err) {
  BOOL ok = origGraphAddNode ? origGraphAddNode(self, _cmd, node, err) : NO;
  static int anLog = 0;
  if (anLog++ < 35) {
    camDiagAppend([NSString stringWithFormat:@"ADD %s ok=%d err=%@",
                   node ? class_getName([node class]) : "nil",
                   (int)ok, (err && *err) ? [*err description] : @"nil"]);
  }
  return ok;
}

static void (*origNodeEmit)(id, SEL, CMSampleBufferRef);
static NSMutableSet<NSString *> *sSeenEmit;
static void hookedNodeEmit(id self, SEL _cmd, CMSampleBufferRef sb) {
  static int neLog = 0;
  if (neLog < 25) {
    id node = [self respondsToSelector:@selector(node)] ? [self performSelector:@selector(node)] : nil;
    id cons = [self respondsToSelector:@selector(consumer)] ? [self performSelector:@selector(consumer)] : nil;
    id cnode = (cons && [cons respondsToSelector:@selector(node)]) ? [cons performSelector:@selector(node)] : nil;
    id name = [self respondsToSelector:@selector(name)] ? [self performSelector:@selector(name)] : nil;
    NSString *key = [NSString stringWithFormat:@"%s.%@->%s(%s)",
                     node ? class_getName([node class]) : "nil",
                     name ?: @"",
                     cons ? class_getName([cons class]) : "nil",
                     cnode ? class_getName([cnode class]) : "nil"];
    @synchronized([NSObject class]) {
      if (!sSeenEmit) sSeenEmit = [[NSMutableSet alloc] init];
      if (![sSeenEmit containsObject:key]) {
        [sSeenEmit addObject:key];
        neLog++;
        camDiagAppend([NSString stringWithFormat:@"EMIT %@ sb=%p", key, sb]);
      }
    }
  }
  if (origNodeEmit) origNodeEmit(self, _cmd, sb);
}

static void (*origSinkDrop)(id, SEL, id, id);
static void hookedSinkDrop(id self, SEL _cmd, id dropped, id input) {
  static int sdLog = 0;
  if (sdLog++ < 10) {
    camDiagAppend([NSString stringWithFormat:@"SINK DROP %s %@",
                   self ? class_getName([self class]) : "nil",
                   dropped ? [dropped description] : @"nil"]);
  }
  if (origSinkDrop) origSinkDrop(self, _cmd, dropped, input);
}

static void camUncaughtExceptionHandler(NSException *e) {
  fprintf(stderr, "camera-provider UNCAUGHT EXCEPTION name=%s reason=%s stack=%s\n",
          e.name ? [e.name UTF8String] : "(null)",
          e.reason ? [e.reason UTF8String] : "(null)",
          [[e.callStackSymbols description] UTF8String]);
}

static id (*origExInit)(id, SEL, id, id, id);
static id hookedExInit(id self, SEL _cmd, id name, id reason, id info) {
  id r = origExInit ? origExInit(self, _cmd, name, reason, info) : nil;
  uintptr_t cmBase = origSharedBackings ? ((uintptr_t)origSharedBackings - 0x43838) : 0;
  uintptr_t ra0 = (uintptr_t)__builtin_return_address(0);
  uintptr_t ra1 = (uintptr_t)__builtin_return_address(1);
  uintptr_t ra2 = (uintptr_t)__builtin_return_address(2);
  camDiagAppend([NSString stringWithFormat:@"EXC name=%@ reason=%@ ra0=%p(cm=0x%lx) ra1=%p ra2=%p",
                 name, reason, (void *)ra0, (unsigned long)(cmBase ? ra0 - cmBase : 0),
                 (void *)ra1, (void *)ra2]);
  return r;
}

__attribute__((constructor)) static void installPreviewConversion(void) {
  NSSetUncaughtExceptionHandler(camUncaughtExceptionHandler);
  Method mEx = class_getInstanceMethod([NSException class], @selector(initWithName:reason:userInfo:));
  if (mEx) origExInit = (void *)method_setImplementation(mEx, (IMP)hookedExInit);
  Class mgrCls = NSClassFromString(@"FigCaptureSourceManager");
  if (mgrCls)
    class_addMethod(object_getClass(mgrCls), NSSelectorFromString(@"hm_diagLog"), (IMP)hmDiagLog, "@@:");
  Class smCls = NSClassFromString(@"FigCaptureSessionStateManager");
  if (smCls) {
    Method m;
    if ((m = class_getInstanceMethod(smCls, NSSelectorFromString(@"clientRequestedStartRunning"))))
      origSmStart = (void *)method_setImplementation(m, (IMP)hookedSmStart);
    if ((m = class_getInstanceMethod(smCls, NSSelectorFromString(@"sessionWillStartRunning"))))
      origSmWillStart = (void *)method_setImplementation(m, (IMP)hookedSmWillStart);
    if ((m = class_getInstanceMethod(smCls, NSSelectorFromString(@"sessionGraphFailedToStartWithError:"))))
      origSmFail = (void *)method_setImplementation(m, (IMP)hookedSmFail);
    if ((m = class_getInstanceMethod(smCls, NSSelectorFromString(@"clientRequestedSetConfigurationWithUsesCamera:usesMic:multitaskingModeAllowed:"))))
      origSmCfg = (void *)method_setImplementation(m, (IMP)hookedSmCfg);
    if ((m = class_getInstanceMethod(smCls, NSSelectorFromString(@"sessionInterruptionTriggered:"))))
      origSmInterr = (void *)method_setImplementation(m, (IMP)hookedSmInterr);
  }
  Method mAct = class_getInstanceMethod(
      mgrCls,
      NSSelectorFromString(@"activateVideoSources:activationOptions:clientApplicationID:tccIdentity:mediaEnvironment:captureDevicesByID:stereoVideoCaptureEnabled:multiCamClientCompositingEnabled:rebuildingGraphForTrueVideoTransition:devicesOut:"));
  if (mAct)
    origActivateVideoSources = (void *)method_setImplementation(mAct, (IMP)hookedActivateVideoSources);
  Class graphCls = NSClassFromString(@"BWGraph");
  Method mGS = class_getInstanceMethod(graphCls, NSSelectorFromString(@"start:"));
  if (mGS)
    origGraphStart = (void *)method_setImplementation(mGS, (IMP)hookedGraphStart);
  Method mGA = class_getInstanceMethod(graphCls, NSSelectorFromString(@"addNode:error:"));
  if (mGA)
    origGraphAddNode = (void *)method_setImplementation(mGA, (IMP)hookedGraphAddNode);
  Method mGC = class_getInstanceMethod(graphCls, NSSelectorFromString(@"connectOutput:toInput:pipelineStage:"));
  if (mGC)
    origGraphConnect = (void *)method_setImplementation(mGC, (IMP)hookedGraphConnect);
  Class bspCls = NSClassFromString(@"FigCaptureSourceBackingsProvider");
  Method mSB = class_getClassMethod(bspCls, NSSelectorFromString(@"sharedCaptureSourceBackingsProvider"));
  if (mSB)
    origSharedBackings = (void *)method_getImplementation(mSB);
  if (bspCls)
    class_addMethod(object_getClass(bspCls), NSSelectorFromString(@"hm_diagCsu"), (IMP)hmDiagCsu, "@@:");
  Class sink = NSClassFromString(@"BWImageQueueSinkNode");
  Method mIQInit = class_getInstanceMethod(
      sink,
      NSSelectorFromString(@"initWithHFRSupport:ispJitterCompensationEnabled:clientAuditToken:sinkID:frameRateEnforcementEnabled:sharesBuffersWithPrimaryImageQueue:"));
  if (mIQInit)
    origIQInit = (void *)method_setImplementation(mIQInit, (IMP)hookedIQInit);
  Method render = class_getInstanceMethod(
      sink, NSSelectorFromString(@"renderSampleBuffer:forInput:"));
  if (render)
    renderSample = (void *)method_setImplementation(render, (IMP)renderPreview);
  Method mDrop = class_getInstanceMethod(
      sink, NSSelectorFromString(@"handleDroppedSample:forInput:"));
  if (mDrop)
    origSinkDrop = (void *)method_setImplementation(mDrop, (IMP)hookedSinkDrop);
  Class noCls = NSClassFromString(@"BWNodeOutput");
  Method mEmit = class_getInstanceMethod(noCls, NSSelectorFromString(@"emitSampleBuffer:"));
  if (mEmit)
    origNodeEmit = (void *)method_setImplementation(mEmit, (IMP)hookedNodeEmit);
  Class pcCls = NSClassFromString(@"FigCaptureSessionParsedConfiguration");
  Method mPI = class_getInstanceMethod(pcCls, NSSelectorFromString(@"initWithSessionConfiguration:clientSetsUserInitiatedCaptureRequestTime:restrictions:"));
  if (mPI)
    origParsedInit = (void *)method_setImplementation(mPI, (IMP)hookedParsedInit);
  Class pspCls = NSClassFromString(@"FigCaptureSessionPreviewSinkPipeline");
  Method mPE = class_getInstanceMethod(pspCls, NSSelectorFromString(@"setPreviewSinkEnabled:"));
  if (mPE)
    origSetPrevEnabled = (void *)method_setImplementation(mPE, (IMP)hookedSetPrevEnabled);
  Method mIQS = class_getInstanceMethod(pspCls, NSSelectorFromString(@"setImageQueueUpdatedNotificationSent:"));
  if (mIQS)
    origSetIQSent = (void *)method_setImplementation(mIQS, (IMP)hookedSetIQSent);
  Method mPR = class_getInstanceMethod(pspCls, NSSelectorFromString(@"setPreviewRunning:"));
  if (mPR)
    origSetPrevRun = (void *)method_setImplementation(mPR, (IMP)hookedSetPrevRun);
  Class ppCls = NSClassFromString(@"FigCapturePreviewSinkPipeline");
  Method mPPI = class_getInstanceMethod(ppCls, NSSelectorFromString(@"initWithConfiguration:sourcePreviewOutput:sourceSensorRawPreviewOutput:sourceHueMapPreviewOutput:imageQueueSinkNode:graph:name:inferenceScheduler:captureDevice:previewTapDelegate:zoomPIPOverlayDelegate:personalPhotographerCaptureDelegate:sourceStillImageOutputsByPortType:"));
  if (mPPI)
    origPrevPipeInit = (void *)method_setImplementation(mPPI, (IMP)hookedPrevPipeInit);
  Method mIQP = class_getInstanceMethod(ppCls, NSSelectorFromString(@"imageQueueUpdatedPayloadToBeSentAfterCommitConfiguration"));
  if (mIQP)
    origIQPayload = (void *)method_setImplementation(mIQP, (IMP)hookedIQPayload);
  fprintf(stderr, "camera-provider preview-ctor sink=%p render=%p bsp=%p mSB=%p origSB=%p\n",
          sink, render, bspCls, mSB, origSharedBackings);

  Class devCls = NSClassFromString(@"BWFigCaptureDevice");
  Class stCls = NSClassFromString(@"BWFigCaptureStream");
  Method mStart = class_getInstanceMethod(stCls, NSSelectorFromString(@"start"));
  if (mStart)
    origStreamStart = (void *)method_setImplementation(mStart, (IMP)hookedStreamStart);
  Method mInv = class_getInstanceMethod(devCls, NSSelectorFromString(@"invalidate"));
  if (mInv)
    origDevInvalidate = (void *)method_setImplementation(mInv, (IMP)hookedDevInvalidate);
  Method mDC = class_getInstanceMethod(devCls, NSSelectorFromString(@"copyProperty:error:"));
  if (mDC)
    origDevCopyProp = (void *)method_setImplementation(mDC, (IMP)hookedDevCopyProp);
  Method mSC = class_getInstanceMethod(stCls, NSSelectorFromString(@"copyProperty:error:"));
  if (mSC)
    origStreamCopyProp = (void *)method_setImplementation(mSC, (IMP)hookedStreamCopyProp);
  Method mCPT = class_getInstanceMethod(devCls, NSSelectorFromString(@"copyStreamWithPortType:error:"));
  if (mCPT)
    origCopyStreamPT = (void *)method_setImplementation(mCPT, (IMP)hookedCopyStreamPT);

  Method mVInv = class_getInstanceMethod(
      NSClassFromString(@"BWFigCaptureDeviceVendor"),
      NSSelectorFromString(@"invalidateVideoDevice:forPID:"));
  if (mVInv)
    origVendorInvalidate = (void *)method_setImplementation(mVInv, (IMP)hookedVendorInvalidate);

  (void)hookedCopyDeviceWithID;
  (void)hookedVendorTakeBack;
  (void)hookedFigSessionStart;
  (void)hookedCopyDevForPub;
  (void)hookedCopyStreamNoCtrl;
  (void)hookedCopyStreams;
}
