// SPDX-License-Identifier: GPL-3.0-or-later
// Harmonios camera capture providers
// Implements ISPCaptureDeviceCreate for /usr/libexec/cameracaptured and streams NV12 frames
// from the host OHOS camera bridge via /dev/harmonios-camera-{,ultrawide-,front-}stream.
#include <Accelerate/Accelerate.h>
#include <CoreFoundation/CoreFoundation.h>
#include <CoreMedia/CMFormatDescription.h>
#include <CoreMedia/CMSync.h>
#include <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <objc/runtime.h>
#include <poll.h>
#include <pthread.h>
#include <stdio.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

#include "base.h"

extern const void *FigCaptureDeviceGetClassID(void),
    *FigCaptureStreamGetClassID(void);

struct StreamState {
  pthread_mutex_t lock;
  pthread_cond_t done;
  bool lockInit;
  NSMutableDictionary *properties;
  bool hasStillOutput;
  bool outputsChanged;
  int width, height;
  bool front;
  // Virtual device opened inside the guest:
  //   5 -> /dev/harmonios-camera-stream (Back Camera)
  //   6 -> /dev/harmonios-camera-ultrawide-stream (Back Ultra Wide Camera)
  //   7 -> /dev/harmonios-camera-front-stream (Front Camera)
  const char *device;
  CFStringRef port;
  CFStringRef unique;
  int control; // fd + 1 while active, zero-initialized by Core Media
  uint64_t session;
  bool pumping;
  pthread_t pumpThread;
  bool hasPumpThread;
};

extern void camDiagAppend(NSString *line);

static int stream_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a,
                       CFTypeRef *out) {
  (void)a;
  *out = NULL;
  struct StreamState *state = CMBaseObjectGetDerivedStorage(o);
  {
    static int sCopyLog = 0;
    if (sCopyLog++ < 40) {
      camDiagAppend([NSString stringWithFormat:@"sc key=%@ dev=%s",
                     k ? (NSString *)k : @"(null)",
                     state->device ? state->device : "(null)"]);
    }
  }
  enum { minFrameRate = 15, maxFrameRate = 30 };
  NSDictionary *empty = [NSDictionary dictionary];
  NSDictionary *configuration = @{
    @"Width" : @(state->width),
    @"Height" : @(state->height),
    @"PixelFormat" : @0x34323076
  };
  NSDictionary *values = @{
    @"VideoOutputsColorInfo" :
        @{@"PrimaryScaler" : empty, @"StillImage" : empty},
    @"MultipleOutputSupportEnabled" : @YES,
    @"VideoOutputConfigurations" :
        @{@"PrimaryScaler" : configuration, @"StillImage" : configuration},
    @"VideoOutputHandlers" : [NSDictionary dictionary],
    @"VideoOutputsEnabled" : [NSDictionary dictionary],
    @"MinimumFrameRate" : @(minFrameRate),
    @"MaximumFrameRate" : @(maxFrameRate),
    @"SupportedColorSpaces" : @[ @0 ],
    @"FormatIndex" : @0,
    @"PortType" : (NSString *)state->port,
    @"UniqueID" : (NSString *)state->unique,
    @"PixelSize" : @(1.4),
    @"FocalLength" : @(4.2),
    @"LensFNumber" : @(1.8),
    @"ModuleInfo" : empty
  };
  pthread_mutex_lock(&state->lock);
  id v = state->properties[(NSString *)k];
  if (v) {
    *out = CFRetain((CFTypeRef)v);
    pthread_mutex_unlock(&state->lock);
    return 0;
  }
  if (CFEqual(k, CFSTR("SupportedPropertiesDictionary"))) {
    NSMutableDictionary *props = [NSMutableDictionary dictionary];
    for (NSString *name in values)
      props[name] = [NSDictionary dictionary];
    for (NSString *name in @[ @"PixelSize", @"FocalLength", @"LensFNumber" ])
      if (state->properties[name]) props[name] = empty;
    pthread_mutex_unlock(&state->lock);
    props[@"StillImageCaptureNow"] = [NSDictionary dictionary];
    props[@"SupportedFormatsArray"] = [NSDictionary dictionary];
    *out = CFRetain((CFTypeRef)props);
    return 0;
  }
  pthread_mutex_unlock(&state->lock);
  v = values[(NSString *)k];
  if (v) {
    *out = CFRetain((CFTypeRef)v);
    return 0;
  }
  if (CFEqual(k, CFSTR("SupportedFormatsArray"))) {
    CMFormatDescriptionRef fmt = NULL;
    OSStatus ferr = CMVideoFormatDescriptionCreate(
        NULL, 0x34323076, state->width, state->height, NULL, &fmt);
    camDiagAppend([NSString stringWithFormat:@"sc SFA w=%d h=%d ferr=%d fmt=%p",
                   state->width, state->height, (int)ferr, fmt]);
    NSDictionary *output = @{
      @"NativeWidth" : @(state->width),
      @"NativeHeight" : @(state->height),
      @"SupportedPixelFormats" : @[ @0x34323076, @0x34323066 ]
    };
    if (fmt) {
      *out = CFRetain((CFTypeRef) @[ @{
        @"SupportedOutputs" :
            @{@"PrimaryScaler" : output, @"StillImage" : output},
        @"SensorWidth" : @(state->width),
        @"SensorHeight" : @(state->height),
        @"FormatDescription" : (id)fmt,
        @"VideoMaxFrameRate" : @(maxFrameRate),
        @"VideoMinFrameRate" : @(minFrameRate),
        @"VideoMaxIntegrationTime" : @((1000000 + minFrameRate - 1) / minFrameRate)
      } ]);
      CFRelease(fmt);
    }
  }
  if (!*out) {
    static int sMissLog = 0;
    if (sMissLog++ < 40) {
      camDiagAppend([NSString stringWithFormat:@"sc MISS %@",
                     k ? (NSString *)k : @"(null)"]);
    }
  }
  return *out ? 0 : -12784;
}

static int stream_set(CFTypeRef o, CFStringRef k, CFTypeRef v) {
  static int sSetLog = 0;
  if (sSetLog++ < 40) {
    camDiagAppend([NSString stringWithFormat:@"ss key=%@ vcls=%s",
                   k ? (NSString *)k : @"(null)",
                   v ? class_getName([(id)v class]) : "nil"]);
  }
  if (CFEqual(k, CFSTR("FormatIndex")))
    return [(NSNumber *)v intValue] == 0 ? 0 : -12784;
  struct StreamState *state = CMBaseObjectGetDerivedStorage(o);
  if (CFEqual(k, CFSTR("StillImageCaptureNow"))) {
    int err = -12780;
    pthread_mutex_lock(&state->lock);
    if (state->control && state->hasStillOutput) {
      const uint8_t shutter = 1;
      ssize_t n;
      do {
        n = send(state->control - 1, &shutter, 1, MSG_DONTWAIT);
      } while (n < 0 && errno == EINTR);
      if (n == 1) err = 0;
    }
    pthread_mutex_unlock(&state->lock);
    return err;
  }
  id old = nil;
  pthread_mutex_lock(&state->lock);
  if (!state->properties)
    state->properties = [[NSMutableDictionary alloc] init];
  if (CFEqual(k, CFSTR("VideoOutputsEnabled")) ||
      CFEqual(k, CFSTR("VideoOutputHandlers")) ||
      CFEqual(k, CFSTR("VideoOutputConfigurations"))) {
    state->outputsChanged = true;
    camDiagAppend([NSString stringWithFormat:@"ss %@=%@",
                   (NSString *)k,
                   v ? [[(id)v description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "] : @"nil"]);
  }
  id storeVal = (id)v;
  if (CFEqual(k, CFSTR("VideoOutputConfigurations")) &&
      [(id)v isKindOfClass:[NSDictionary class]]) {
    NSMutableDictionary *norm = [NSMutableDictionary dictionary];
    [(NSDictionary *)v enumerateKeysAndObjectsUsingBlock:^(id ok, id ov, BOOL *stop) {
      (void)stop;
      if ([ov isKindOfClass:[NSDictionary class]]) {
        NSMutableDictionary *entry = [ov mutableCopy];
        NSNumber *pf = entry[@"PixelFormat"];
        if (!pf || [pf unsignedIntValue] == 0) {
          entry[@"PixelFormat"] = @0x34323066; // '420f'
        }
        norm[ok] = entry;
        [entry release];
      } else {
        norm[ok] = ov;
      }
    }];
    storeVal = norm;
  }
  old = [state->properties[(NSString *)k] retain];
  if (storeVal)
    state->properties[(NSString *)k] = storeVal;
  else
    [state->properties removeObjectForKey:(NSString *)k];
  pthread_mutex_unlock(&state->lock);
  [old release];
  return 0;
}

typedef void (^FrameHandler)(CVPixelBufferRef, CMTime);

static int stop_stream(CFTypeRef stream) {
  struct StreamState *state = CMBaseObjectGetDerivedStorage(stream);
  if (!state->lockInit) return 0;
  pthread_mutex_lock(&state->lock);
  state->session++;
  int fd = state->control ? state->control - 1 : -1;
  state->control = 0;
  state->hasStillOutput = false;
  pthread_mutex_unlock(&state->lock);
  if (fd >= 0) {
    shutdown(fd, SHUT_RDWR);
    close(fd);
  }
  pthread_mutex_lock(&state->lock);
  while (state->pumping &&
         !(state->hasPumpThread &&
           pthread_equal(pthread_self(), state->pumpThread))) {
    pthread_cond_wait(&state->done, &state->lock);
  }
  pthread_mutex_unlock(&state->lock);
  return 0;
}

static bool fill_nv12(CVPixelBufferRef pixel, uint8_t *bytes, size_t width,
                      size_t height) {
  if (CVPixelBufferGetPlaneCount(pixel) != 2 ||
      CVPixelBufferLockBaseAddress(pixel, 0))
    return false;
  const size_t dstWidth = CVPixelBufferGetWidthOfPlane(pixel, 0);
  const size_t dstHeight = CVPixelBufferGetHeightOfPlane(pixel, 0);
  size_t cropWidth = width, cropHeight = height;
  if (width * dstHeight > height * dstWidth)
    cropWidth = (height * dstWidth / dstHeight) & ~(size_t)1;
  else if (width * dstHeight < height * dstWidth)
    cropHeight = (width * dstHeight / dstWidth) & ~(size_t)1;
  const size_t left = ((width - cropWidth) / 2) & ~(size_t)1;
  const size_t top = ((height - cropHeight) / 2) & ~(size_t)1;
  vImage_Error err = kvImageNoError;
  for (size_t p = 0; p < 2 && !err; ++p) {
    size_t subsample = p ? 2 : 1;
    uint8_t *plane = p ? bytes + width * height : bytes;
    uint8_t *start = plane + (top / subsample) * width + left;
    vImage_Buffer src = {start, cropHeight / subsample, cropWidth / subsample,
                         width};
    vImage_Buffer dst = {CVPixelBufferGetBaseAddressOfPlane(pixel, p),
                         CVPixelBufferGetHeightOfPlane(pixel, p),
                         CVPixelBufferGetWidthOfPlane(pixel, p),
                         CVPixelBufferGetBytesPerRowOfPlane(pixel, p)};
    if (src.width == dst.width && src.height == dst.height) {
      for (size_t y = 0; y < src.height; ++y)
        memcpy((uint8_t *)dst.data + y * dst.rowBytes, start + y * width,
               cropWidth);
    } else {
      err = p ? vImageScale_CbCr8(&src, &dst, NULL, kvImageNoFlags)
              : vImageScale_Planar8(&src, &dst, NULL, kvImageNoFlags);
    }
  }
  CVPixelBufferUnlockBaseAddress(pixel, 0);
  return err == kvImageNoError;
}

static bool read_all(int fd, void *out, size_t length) {
  uint8_t *p = out;
  while (length) {
    ssize_t n = read(fd, p, length);
    if (n < 0 && errno == EINTR) continue;
    if (n <= 0) return false;
    p += n;
    length -= n;
  }
  return true;
}

struct FrameSize {
  uint32_t width, height;
};

static bool supported_size(struct FrameSize size) {
  return size.width >= 2 && size.height >= 2 &&
         !((size.width | size.height) & 1) &&
         (uint64_t)size.width * size.height <= 4096 * 3072;
}

static NSArray *stream_outputs(NSDictionary *props, bool *hasStill,
                               bool starting) {
  *hasStill = false;
  if (![props isKindOfClass:[NSDictionary class]]) {
    fprintf(stderr, "camera-provider stream_outputs: props not dict\n");
    return [NSMutableArray array];
  }
  id enabledObj = props[@"VideoOutputsEnabled"];
  if (![enabledObj isKindOfClass:[NSDictionary class]]) {
    fprintf(stderr, "camera-provider stream_outputs: enabled=%s\n",
            enabledObj ? class_getName([enabledObj class]) : "nil");
    return [NSMutableArray array];
  }
  id handlersObj = props[@"VideoOutputHandlers"];
  id configsObj = props[@"VideoOutputConfigurations"];
  NSDictionary *enabled = enabledObj;
  NSDictionary *handlers =
      [handlersObj isKindOfClass:[NSDictionary class]] ? handlersObj : nil;
  NSDictionary *configs =
      [configsObj isKindOfClass:[NSDictionary class]] ? configsObj : nil;
  fprintf(stderr,
          "camera-provider stream_outputs start=%d en=%lu h=%s c=%s\n",
          (int)starting, (unsigned long)enabled.count,
          handlers ? "dict" : (handlersObj ? class_getName([handlersObj class]) : "nil"),
          configs ? "dict" : (configsObj ? class_getName([configsObj class]) : "nil"));
  camDiagAppend([NSString stringWithFormat:@"so start=%d en=%lu h=%s c=%s",
                 (int)starting, (unsigned long)enabled.count,
                 handlers ? "dict" : (handlersObj ? class_getName([handlersObj class]) : "nil"),
                 configs ? "dict" : (configsObj ? class_getName([configsObj class]) : "nil")]);
  NSMutableArray *outputs = [NSMutableArray array];
  for (NSString *name in enabled) {
    if (![name isKindOfClass:[NSString class]] ||
        ![enabled[name] respondsToSelector:@selector(boolValue)] ||
        ![enabled[name] boolValue])
      continue;
    BOOL still = [name isEqualToString:@"StillImage"];
    BOOL preview = [name isEqualToString:@"PrimaryScaler"];
    id handler = handlers ? handlers[name] : nil;
    id config = configs ? configs[name] : nil;
    fprintf(stderr, "camera-provider stream_outputs name=%s h=%p(%s) c=%p(%s)\n",
            [name UTF8String],
            handler, handler ? class_getName([handler class]) : "nil",
            config, config ? class_getName([config class]) : "nil");
    id block = [handler isKindOfClass:[NSDictionary class]]
                   ? handler[@"PixelBufferHandler"]
                   : nil;
    id pool = [config isKindOfClass:[NSDictionary class]]
                  ? config[@"BufferPool"]
                  : nil;
    if (!block || block == [NSNull null] || !pool || pool == [NSNull null]) {
      if (starting && (preview || still)) return nil;
      continue;
    }
    *hasStill |= still;
    NSDictionary *output = @{
      @"BufferPool" : pool,
      @"PixelBufferHandler" : block,
      @"StillImage" : @(still)
    };
    if (preview)
      [outputs insertObject:output atIndex:0];
    else
      [outputs addObject:output];
  }
  return outputs;
}

static void pump(CFTypeRef stream, int fd, uint64_t session, CFStringRef port) {
  NSArray *outputs = nil;
  struct StreamState *state = CMBaseObjectGetDerivedStorage(stream);
  uint8_t *buf = NULL;
  int count = 0;
  bool active;
  pthread_mutex_lock(&state->lock);
  state->pumpThread = pthread_self();
  state->hasPumpThread = true;
  active = (state->session == session && state->control != 0);
  pthread_mutex_unlock(&state->lock);

  struct FrameSize sizes[2];
  if (active && read_all(fd, sizes, sizeof(sizes)) &&
      supported_size(sizes[0]) && supported_size(sizes[1])) {
    size_t capacity = MAX((size_t)sizes[0].width * sizes[0].height,
                          (size_t)sizes[1].width * sizes[1].height);
    buf = malloc(8 + capacity * 3 / 2);
    int64_t first = 0;
    CMTime base = kCMTimeInvalid;
    NSDictionary *captureLimits =
        @{(id)kCVPixelBufferPoolAllocationThresholdKey : @6};
    while (buf && active) {
      uint8_t tag = 0;
      if (!read_all(fd, &tag, 1) || tag > 1) break;
      int frameWidth = sizes[tag].width, frameHeight = sizes[tag].height;
      if (!read_all(fd, buf, 8 + (size_t)frameWidth * frameHeight * 3 / 2))
        break;
      @autoreleasepool {
        NSArray *previous = nil;
        pthread_mutex_lock(&state->lock);
        active = (state->session == session && state->control != 0);
        if (active && (!outputs || state->outputsChanged)) {
          previous = outputs;
          outputs = [stream_outputs(state->properties, &state->hasStillOutput,
                                    false) retain];
          state->outputsChanged = false;
        }
        pthread_mutex_unlock(&state->lock);
        [previous release];
        if (!active) break;
        int64_t ts;
        memcpy(&ts, buf, sizeof(ts));
        if (!first) {
          first = ts;
          base = CMClockGetTime(CMClockGetHostTimeClock());
        }
        CMTime pts = CMTimeAdd(base, CMTimeMake(ts - first, 1000000000));
        for (NSDictionary *output in outputs) {
          BOOL still = [output[@"StillImage"] boolValue];
          if (still != (tag == 1)) continue;
          CVPixelBufferPoolRef pool = (CVPixelBufferPoolRef)output[@"BufferPool"];
          FrameHandler emit = output[@"PixelBufferHandler"];
          CVPixelBufferRef pixel = NULL;
          CVReturn poolErr = CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(
              NULL, pool, still ? NULL : (CFDictionaryRef)captureLimits,
              &pixel);
          if (poolErr) {
            static int pErrLog = 0;
            if (pErrLog++ < 5)
              camDiagAppend([NSString stringWithFormat:@"pump poolErr=%d still=%d", (int)poolErr, (int)still]);
            continue;
          }
          OSType format = CVPixelBufferGetPixelFormatType(pixel);
          bool filled = ((format == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange ||
                          format == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange) &&
                         fill_nv12(pixel, buf + 8, frameWidth, frameHeight));
          if (!filled) {
            static int fErrLog = 0;
            if (fErrLog++ < 5)
              camDiagAppend([NSString stringWithFormat:@"pump fillErr fmt=0x%x planes=%lu %dx%d",
                             (unsigned)format, (unsigned long)CVPixelBufferGetPlaneCount(pixel),
                             frameWidth, frameHeight]);
            CVPixelBufferRelease(pixel);
            continue;
          }
          CVBufferSetAttachment(pixel, kCVImageBufferYCbCrMatrixKey,
                                kCVImageBufferYCbCrMatrix_ITU_R_601_4,
                                kCVAttachmentMode_ShouldPropagate);
          CVBufferSetAttachment(pixel, CFSTR("MetadataDictionary"),
                                (CFTypeRef) @{@"PortType" : (NSString *)port},
                                kCVAttachmentMode_ShouldPropagate);
          static int emitLog = 0;
          int thisEmit = ++emitLog;
          if (thisEmit <= 3) {
            camDiagAppend([NSString stringWithFormat:@"pump EMIT #%d enter still=%d", thisEmit, (int)still]);
          }
          emit(pixel, pts);
          if (thisEmit <= 3) {
            camDiagAppend([NSString stringWithFormat:@"pump EMIT #%d exit", thisEmit]);
          }
          if (output == outputs.firstObject) count++;
          CVPixelBufferRelease(pixel);
          if (output != outputs.lastObject) {
            pthread_mutex_lock(&state->lock);
            active = state->session == session && state->control != 0;
            pthread_mutex_unlock(&state->lock);
            if (!active) break;
          }
        }
      }
    }
  }
  [outputs release];
  free(buf);
  close(fd);
  int staleControl = -1;
  pthread_mutex_lock(&state->lock);
  if (state->session == session) {
    if (state->control) {
      staleControl = state->control - 1;
      state->control = 0;
    }
    state->hasStillOutput = false;
  }
  state->hasPumpThread = false;
  state->pumping = false;
  pthread_cond_broadcast(&state->done);
  pthread_mutex_unlock(&state->lock);
  if (staleControl >= 0) close(staleControl);
  fprintf(stderr, "camera-provider stopped after %d frames\n", count);
  CFRelease(stream);
}

static int start_stream(CFTypeRef stream) {
  struct StreamState *state = CMBaseObjectGetDerivedStorage(stream);
  camDiagAppend([NSString stringWithFormat:@"start_stream dev=%s",
                 state->device ? state->device : "(null)"]);
  fprintf(stderr, "camera-provider start_stream dev=%s\n",
          state->device ? state->device : "(null)");
  pthread_mutex_lock(&state->lock);
  if (state->control) {
    pthread_mutex_unlock(&state->lock);
    return 0;
  }
  if (state->pumping && state->hasPumpThread &&
      pthread_equal(pthread_self(), state->pumpThread)) {
    fprintf(stderr, "camera-provider start_stream reentrant\n");
    pthread_mutex_unlock(&state->lock);
    return -12780;
  }
  while (state->pumping) pthread_cond_wait(&state->done, &state->lock);
  if (state->control) {
    pthread_mutex_unlock(&state->lock);
    return 0;
  }
  bool hasStillOutput;
  if (!stream_outputs(state->properties, &hasStillOutput, true).count) {
    fprintf(stderr, "camera-provider start_stream no enabled outputs\n");
    pthread_mutex_unlock(&state->lock);
    return -12780;
  }
  CFStringRef port = state->port;
  const char *device = state->device;
  uint64_t expectedSession = state->session;
  pthread_mutex_unlock(&state->lock);

  int fd = open(device, O_RDWR | O_CLOEXEC);
  if (fd < 0) {
    perror("camera-provider open");
    return -12780;
  }
  int control = fcntl(fd, F_DUPFD_CLOEXEC, 0);
  if (control < 0) {
    close(fd);
    return -12780;
  }

  pthread_mutex_lock(&state->lock);
  if (state->control || state->session != expectedSession) {
    int alreadyRunning = state->control != 0;
    pthread_mutex_unlock(&state->lock);
    close(control);
    close(fd);
    return alreadyRunning ? 0 : -12780;
  }
  while (state->pumping) pthread_cond_wait(&state->done, &state->lock);
  if (state->control || state->session != expectedSession) {
    int alreadyRunning = state->control != 0;
    pthread_mutex_unlock(&state->lock);
    close(control);
    close(fd);
    return alreadyRunning ? 0 : -12780;
  }
  uint64_t session = ++state->session;
  state->hasStillOutput = hasStillOutput;
  state->control = control + 1;
  state->pumping = true;
  state->hasPumpThread = false;
  CFRetain(stream);
  pthread_mutex_unlock(&state->lock);
  dispatch_async(dispatch_get_global_queue(DISPATCH_QUEUE_PRIORITY_DEFAULT, 0),
                 ^{
                   pump(stream, fd, session, port);
                 });
  return 0;
}

static void stream_dispose(CFTypeRef o) {
  fprintf(stderr, "camera-provider stream_dispose\n");
  stop_stream(o);
  struct StreamState *state = CMBaseObjectGetDerivedStorage(o);
  [state->properties release];
  state->properties = nil;
  if (state->port) CFRelease(state->port);
  if (state->unique) CFRelease(state->unique);
  state->port = state->unique = NULL;
  if (state->lockInit) {
    pthread_cond_destroy(&state->done);
    pthread_mutex_destroy(&state->lock);
    state->lockInit = false;
  }
}

static int device_stop(CFTypeRef o) {
  (void)o;
  NSArray *addrs = [NSThread callStackReturnAddresses];
  NSMutableString *s = [NSMutableString string];
  for (NSNumber *n in addrs) {
    void *p = (void *)(uintptr_t)[n unsignedLongLongValue];
    Dl_info info = {0};
    if (dladdr(p, &info) && info.dli_sname) {
      [s appendFormat:@"%s+0x%lx | ", info.dli_sname,
                      (unsigned long)((uintptr_t)p - (uintptr_t)info.dli_saddr)];
    } else if (dladdr(p, &info) && info.dli_fname) {
      const char *base = strrchr(info.dli_fname, '/');
      [s appendFormat:@"%s+0x%lx | ", base ? base + 1 : info.dli_fname,
                      (unsigned long)((uintptr_t)p - (uintptr_t)info.dli_fbase)];
    } else {
      [s appendFormat:@"%p | ", p];
    }
  }
  fprintf(stderr, "camera-provider device_stop sym=%s\n", [s UTF8String]);
  return 0;
}

struct StreamMethods {
  uintptr_t version;
  int (*start)(CFTypeRef);
  int (*stop)(CFTypeRef);
  void *reserved[21];
};

static const struct StreamMethods stream_methods = {
    1, start_stream, stop_stream, {0}};
static const uintptr_t device_methods[24] = {1};
static const struct Base stream_base = {.version = 1,
                                        .storage = sizeof(struct StreamState),
                                        .copy = stream_copy,
                                        .finalize = stream_dispose,
                                        .set = stream_set,
                                        .invalidate = stop_stream};
static const struct Table stream_table = {NULL, &stream_base, &stream_methods};

static int device_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a,
                       CFTypeRef *out) {
  (void)a;
  *out = NULL;
  {
    static int sDevLog = 0;
    if (sDevLog++ < 40) {
      fprintf(stderr, "camera-provider device_copy key=%s\n",
              k ? [(NSString *)k UTF8String] : "(null)");
    }
  }
  if (CFEqual(k, CFSTR("SupportedPropertiesDictionary")))
    *out = CFRetain((CFTypeRef) @{
      @"StreamArray" : [NSDictionary dictionary],
      @"Clock" : [NSDictionary dictionary]
    });
  else if (CFEqual(k, CFSTR("Clock")))
    *out = CFRetain(CMClockGetHostTimeClock());
  else if (CFEqual(k, CFSTR("StreamArray"))) {
    CFArrayRef arr = *(CFArrayRef *)CMBaseObjectGetDerivedStorage(o);
    *out = CFRetain(arr);
    fprintf(stderr, "camera-provider device_copy StreamArray count=%ld\n",
            arr ? (long)CFArrayGetCount(arr) : -1L);
  }
  if (!*out) {
    static int sDevMiss = 0;
    if (sDevMiss++ < 40) {
      camDiagAppend([NSString stringWithFormat:@"dc MISS %@",
                     k ? (NSString *)k : @"(null)"]);
    }
  }
  return *out ? 0 : -12784;
}

static void device_dispose(CFTypeRef dev) {
  fprintf(stderr, "camera-provider device_dispose\n");
  CFArrayRef arr = *(CFArrayRef *)CMBaseObjectGetDerivedStorage(dev);
  if (arr) CFRelease(arr);
}

static int device_set(CFTypeRef o, CFStringRef k, CFTypeRef v) {
  (void)o; (void)v;
  camDiagAppend([NSString stringWithFormat:@"ds key=%@ vcls=%s",
                 k ? (NSString *)k : @"(null)",
                 v ? class_getName([(id)v class]) : "nil"]);
  return -12784;
}

static const struct Base dev_base = {.version = 1,
                                     .storage = sizeof(CFArrayRef),
                                     .copy = device_copy,
                                     .set = device_set,
                                     .invalidate = device_stop,
                                     .finalize = device_dispose};
static const struct Table dev_table = {NULL, &dev_base, device_methods};

static NSDictionary *loadCaptureProfile(void) {
  NSString *base = @"/System/Library/PrivateFrameworks/CMCapture.framework";
  NSFileManager *fm = [NSFileManager defaultManager];
  for (NSString *board in @[ @"D28", @"D27", @"J310" ]) {
    NSString *path = [[base stringByAppendingPathComponent:board]
        stringByAppendingPathComponent:@"AVCaptureSession.plist"];
    if ([fm fileExistsAtPath:path]) {
      NSDictionary *dict = [NSDictionary dictionaryWithContentsOfFile:path];
      if (dict) return dict;
    }
  }
  NSArray *entries = [fm contentsOfDirectoryAtPath:base error:nil];
  for (NSString *entry in entries) {
    NSString *path = [[base stringByAppendingPathComponent:entry]
        stringByAppendingPathComponent:@"AVCaptureSession.plist"];
    if ([fm fileExistsAtPath:path]) {
      NSDictionary *dict = [NSDictionary dictionaryWithContentsOfFile:path];
      if (dict) return dict;
    }
  }
  return nil;
}

int ISPCaptureDeviceCreate(CFAllocatorRef alloc, CFTypeRef deviceID,
                           CFTypeRef *out) {
  (void)deviceID;
  NSDictionary *profile = loadCaptureProfile();
  NSMutableArray *streams = [NSMutableArray array];
  NSArray *devices = profile[@"AVCaptureDevices"];
  for (NSDictionary *device in devices) {
    NSString *name = device[@"uniqueName"];
    if (![name isKindOfClass:[NSString class]]) continue;
    int kind = [device[@"HarmoniosStream"] intValue];
    if (!kind && [name isEqualToString:@"Front Camera"]) kind = 7;
    if (!kind && [name isEqualToString:@"Back Camera"]) kind = 5;
    if (!kind && [name isEqualToString:@"Back Ultra Wide Camera"]) kind = 6;
    const char *path = kind == 5   ? "/dev/harmonios-camera-stream"
                       : kind == 6 ? "/dev/harmonios-camera-ultrawide-stream"
                       : kind == 7 ? "/dev/harmonios-camera-front-stream"
                                   : NULL;
    if (!path) continue;
    BOOL front = kind == 7;
    NSString *port = device[@"HarmoniosPortType"];
    if (![port isKindOfClass:[NSString class]])
      port = front ? @"PortTypeFront"
                   : (kind == 6 ? @"PortTypeBackSuperWide" : @"PortTypeBack");
    NSDictionary *formats = device[@"MultiStream"][@"FigCaptureStreamFormats"];
    NSDictionary *format =
        formats.count == 1 ? [formats allValues].firstObject : nil;
    if (!format) continue;
    CFTypeRef stream = NULL;
    int err = CMDerivedObjectCreate(alloc, &stream_table,
                                    FigCaptureStreamGetClassID(), &stream);
    if (err) return err;
    struct StreamState *state = CMBaseObjectGetDerivedStorage(stream);
    pthread_mutex_init(&state->lock, NULL);
    pthread_cond_init(&state->done, NULL);
    state->lockInit = true;
    state->width = [format[@"SensorWidth"] intValue];
    state->height = [format[@"SensorHeight"] intValue];
    state->front = front;
    state->device = path;
    state->port = CFRetain((CFStringRef)port);
    state->unique = CFRetain((CFStringRef)name);
    state->properties = [device[@"HarmoniosLensProperties"] mutableCopy];
    [streams addObject:(id)stream];
    CFRelease(stream);
  }
  if (!streams.count) return -12780;
  int err = CMDerivedObjectCreate(alloc, &dev_table,
                                  FigCaptureDeviceGetClassID(), out);
  if (!err)
    *(CFArrayRef *)CMBaseObjectGetDerivedStorage(*out) =
        CFArrayCreateCopy(alloc, (CFArrayRef)streams);
  fprintf(stderr, "camera-provider create %d streams=%lu\n", err,
          (unsigned long)streams.count);
  return err;
}
