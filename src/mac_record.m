// Recording on macOS with the computer's own sound, which the system's
// `screencapture` leaves out: the picture and the sound from
// ScreenCaptureKit, the microphone from AVFoundation, and the movie they are
// written to. Called from Rust; see mac_record.rs, which puts the sounds
// together. All times are seconds of the host's clock.

#import <AVFoundation/AVFoundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreMedia/CoreMedia.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>

static const double RATE = 48000;
// Pictures a second, at most: only what changes is sent.
static const int PICTURES = 60;

static void set_error(char *err, int len, NSString *message) {
    if (err != NULL && len > 0) {
        strlcpy(err, message.UTF8String ?: "unknown error", (size_t)len);
    }
}

// The version of macOS: 13, 26 and so on.
int neo_macos(void) {
    return (int)NSProcessInfo.processInfo.operatingSystemVersion.majorVersion;
}

double neo_now(void) {
    return CMTimeGetSeconds(CMClockGetTime(CMClockGetHostTimeClock()));
}

// Called with each piece of sound: when it was heard, and its samples at
// 48000 a second, left and right by turns.
typedef void (*neo_heard_fn)(void *context, double at, const float *samples, int frames);

// Hands over a piece of sound as floats, left and right by turns, however
// many sides it has and however they lie. One side is given to both.
static void hand_over(CMSampleBufferRef piece, CMTime at, neo_heard_fn heard, void *context) {
    CMFormatDescriptionRef format = CMSampleBufferGetFormatDescription(piece);
    const AudioStreamBasicDescription *said = format ? CMAudioFormatDescriptionGetStreamBasicDescription(format) : NULL;
    CMItemCount frames = CMSampleBufferGetNumSamples(piece);
    if (said == NULL || frames <= 0 || !CMTIME_IS_NUMERIC(at) || !(said->mFormatFlags & kAudioFormatFlagIsFloat) || said->mBitsPerChannel != 32 || said->mSampleRate != RATE) {
        return;
    }
    size_t size = 0;
    if (CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(piece, &size, NULL, 0, NULL, NULL, 0, NULL) != noErr || size == 0) {
        return;
    }
    AudioBufferList *list = malloc(size);
    CMBlockBufferRef block = NULL;
    if (list != NULL && CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(piece, NULL, list, size, NULL, NULL, kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment, &block) == noErr && list->mNumberBuffers > 0) {
        BOOL apart = (said->mFormatFlags & kAudioFormatFlagIsNonInterleaved) != 0;
        // Where each side's samples begin, and how far it is from one to the next.
        const float *left = list->mBuffers[0].mData, *right = left;
        size_t step = 1;
        if (apart) {
            right = list->mNumberBuffers > 1 ? list->mBuffers[1].mData : left;
        } else {
            step = MAX(said->mChannelsPerFrame, 1u);
            right = step > 1 ? left + 1 : left;
        }
        size_t there = list->mBuffers[0].mDataByteSize / sizeof(float) / step;
        size_t count = MIN((size_t)frames, there);
        float *both = left != NULL && right != NULL ? malloc(count * 2 * sizeof(float)) : NULL;
        if (both != NULL) {
            for (size_t i = 0; i < count; i++) {
                both[i * 2] = left[i * step];
                both[i * 2 + 1] = right[i * step];
            }
            {   // Trial only: when each tone begins, by its times, and when that was heard of.
                static NSMutableDictionary *quiet; static dispatch_once_t once; dispatch_once(&once, ^{ quiet = [NSMutableDictionary dictionary]; });
                @synchronized(quiet) {
                    id key = @((uintptr_t)context); double t0 = CMTimeGetSeconds(at); double since = quiet[key] ? [quiet[key] doubleValue] : 0;
                    for (size_t i = 0; i < count; i++) { if (fabsf(both[i * 2]) > 0.1) { double t = t0 + i / RATE; if (t - since > 0.1) fprintf(stderr, "ONSET %s at %.3f raw %.3f heard %.3f frames %zu\n", said->mFormatFlags & kAudioFormatFlagIsNonInterleaved ? "computer" : "mic", t, CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(piece)), CMTimeGetSeconds(CMClockGetTime(CMClockGetHostTimeClock())), count); since = t; } }
                    quiet[key] = @(since);
                }
            }
            heard(context, CMTimeGetSeconds(at), both, (int)count);
            free(both);
        }
    }
    if (block != NULL) {
        CFRelease(block);
    }
    free(list);
}

static dispatch_time_t in_seconds(double seconds) {
    return dispatch_time(DISPATCH_TIME_NOW, (int64_t)(seconds * NSEC_PER_SEC));
}

API_AVAILABLE(macos(13.0))
static NSString *said_of(NSError *error) {
    if ([error.domain isEqual:SCStreamErrorDomain] && error.code == SCStreamErrorUserDeclined) {
        return @"macOS does not allow it";
    }
    return error.localizedDescription ?: @"macOS did not answer";
}

// What there is to record. NULL, and why in `err`, if it may not be known.
API_AVAILABLE(macos(13.0))
static SCShareableContent *shareable(double patience, char *err, int errlen) {
    __block SCShareableContent *found = nil;
    __block NSError *wrong = nil;
    dispatch_semaphore_t answered = dispatch_semaphore_create(0);
    [SCShareableContent getShareableContentExcludingDesktopWindows:NO
                                                onScreenWindowsOnly:NO
                                                  completionHandler:^(SCShareableContent *content, NSError *error) {
                                                    found = content;
                                                    wrong = error;
                                                    dispatch_semaphore_signal(answered);
                                                  }];
    if (dispatch_semaphore_wait(answered, in_seconds(patience)) != 0) {
        set_error(err, errlen, @"macOS did not answer");
        return nil;
    }
    if (found == nil || found.displays.count == 0) {
        set_error(err, errlen, found == nil ? said_of(wrong) : @"there is no display");
        return nil;
    }
    return found;
}

API_AVAILABLE(macos(13.0))
static BOOL begin(SCStream *stream, double patience, char *err, int errlen) {
    __block NSError *wrong = nil;
    dispatch_semaphore_t answered = dispatch_semaphore_create(0);
    [stream startCaptureWithCompletionHandler:^(NSError *error) {
      wrong = error;
      dispatch_semaphore_signal(answered);
    }];
    if (dispatch_semaphore_wait(answered, in_seconds(patience)) != 0) {
        [stream stopCaptureWithCompletionHandler:nil];
        set_error(err, errlen, @"macOS did not answer");
        return NO;
    }
    if (wrong != nil) {
        set_error(err, errlen, said_of(wrong));
        return NO;
    }
    return YES;
}

API_AVAILABLE(macos(13.0))
static void end(SCStream *stream) {
    dispatch_semaphore_t answered = dispatch_semaphore_create(0);
    [stream stopCaptureWithCompletionHandler:^(NSError *error) {
      // One that has stopped by itself says so here, which is as good.
      dispatch_semaphore_signal(answered);
    }];
    dispatch_semaphore_wait(answered, in_seconds(5));
}

// ---------------------------------------------------------------------------
// What the computer is playing

API_AVAILABLE(macos(13.0))
@interface NeoSound : NSObject <SCStreamOutput, SCStreamDelegate>
@end

@implementation NeoSound {
  @public
    SCStream *stream;
    dispatch_queue_t queue;
    neo_heard_fn heard;
    void *context;
    BOOL ended;
}

- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)piece ofType:(SCStreamOutputType)type {
    // Its picture, which there is no doing without, is a few dots nobody looks at.
    if (type == SCStreamOutputTypeAudio && heard != NULL && CMSampleBufferIsValid(piece)) {
        hand_over(piece, CMSampleBufferGetPresentationTimeStamp(piece), heard, context);
    }
}

- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    dispatch_async(queue, ^{
      self->ended = YES;
    });
}
@end

// Begins taking what the computer plays, all of it, NeoCap's own included.
// `heard` is called from another thread until neo_sound_close. NULL, and why
// in `err`, if it cannot be had. Waits until it has begun, `patience`
// seconds at most each time it asks the system, so not to be called on the
// main thread.
void *neo_sound_open(neo_heard_fn heard, void *context, double patience, char *err, int errlen) {
    @autoreleasepool {
        if (@available(macOS 13.0, *)) {
            SCShareableContent *there = shareable(patience, err, errlen);
            if (there == nil) {
                return NULL;
            }
            // All of a display: of a window alone, only its own app's sound would come.
            SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:there.displays[0] excludingWindows:@[]];
            SCStreamConfiguration *how = [SCStreamConfiguration new];
            how.capturesAudio = YES;
            how.excludesCurrentProcessAudio = NO;
            how.sampleRate = (NSInteger)RATE;
            how.channelCount = 2;
            how.width = 2;
            how.height = 2;
            how.showsCursor = NO;
            how.minimumFrameInterval = CMTimeMake(1, 1);
            NeoSound *sound = [NeoSound new];
            sound->heard = heard;
            sound->context = context;
            sound->queue = dispatch_queue_create("org.neo.recorder.sound", DISPATCH_QUEUE_SERIAL);
            sound->stream = [[SCStream alloc] initWithFilter:filter configuration:how delegate:sound];
            NSError *error = nil;
            if (![sound->stream addStreamOutput:sound type:SCStreamOutputTypeAudio sampleHandlerQueue:sound->queue error:&error] || ![sound->stream addStreamOutput:sound type:SCStreamOutputTypeScreen sampleHandlerQueue:sound->queue error:&error]) {
                set_error(err, errlen, said_of(error));
                return NULL;
            }
            if (!begin(sound->stream, patience, err, errlen)) {
                // Should it begin after all, there is nobody to hear it.
                dispatch_sync(sound->queue, ^{
                  sound->heard = NULL;
                });
                return NULL;
            }
            return (void *)CFBridgingRetain(sound);
        }
        set_error(err, errlen, @"it needs macOS 13 or newer");
        return NULL;
    }
}

// Whether it has stopped by itself, as when its display is unplugged.
int neo_sound_ended(void *handle) {
    if (@available(macOS 13.0, *)) {
        NeoSound *sound = (__bridge NeoSound *)handle;
        __block BOOL ended = NO;
        dispatch_sync(sound->queue, ^{
          ended = sound->ended;
        });
        return ended;
    }
    return 1;
}

// Once this has returned `heard` is not called again.
void neo_sound_close(void *handle) {
    @autoreleasepool {
        if (@available(macOS 13.0, *)) {
            NeoSound *sound = CFBridgingRelease(handle);
            dispatch_sync(sound->queue, ^{
              sound->heard = NULL;
            });
            end(sound->stream);
        }
    }
}

// ---------------------------------------------------------------------------
// The microphone

@interface NeoMicrophone : NSObject <AVCaptureAudioDataOutputSampleBufferDelegate>
@end

@implementation NeoMicrophone {
  @public
    AVCaptureSession *session;
    dispatch_queue_t queue;
    neo_heard_fn heard;
    void *context;
    // On its own thread, since beginning takes a while: whether it is still wanted.
    dispatch_queue_t starting;
    BOOL closed;
    // Why it is not heard, if the user was asked first and it came to nothing.
    NSString *wrong;
}

- (void)captureOutput:(AVCaptureOutput *)output didOutputSampleBuffer:(CMSampleBufferRef)piece fromConnection:(AVCaptureConnection *)connection {
    if (heard == NULL) {
        return;
    }
    // Its times are the device's own clock's.
    CMTime at = CMSampleBufferGetPresentationTimeStamp(piece);
    CMClockRef clock = session.masterClock;
    if (clock != NULL) {
        at = CMSyncConvertTime(at, clock, CMClockGetHostTimeClock());
    }
    // It cannot have been heard later than now, whatever the clocks make of it.
    at = CMTimeMinimum(at, CMTimeSubtract(CMClockGetTime(CMClockGetHostTimeClock()), CMSampleBufferGetDuration(piece)));
    hand_over(piece, at, heard, context);
}

// Begins, and says what is wrong if it cannot. On `starting`.
- (NSString *)begin {
    if (closed) {
        return nil;
    }
    AVCaptureDevice *device = [AVCaptureDevice defaultDeviceWithMediaType:AVMediaTypeAudio];
    if (device == nil) {
        return @"There is no microphone.";
    }
    NSError *error = nil;
    AVCaptureDeviceInput *input = [AVCaptureDeviceInput deviceInputWithDevice:device error:&error];
    AVCaptureAudioDataOutput *output = [AVCaptureAudioDataOutput new];
    output.audioSettings = @{AVFormatIDKey : @(kAudioFormatLinearPCM), AVSampleRateKey : @(RATE), AVLinearPCMBitDepthKey : @32, AVLinearPCMIsFloatKey : @YES, AVLinearPCMIsBigEndianKey : @NO, AVLinearPCMIsNonInterleaved : @NO};
    [output setSampleBufferDelegate:self queue:queue];
    session = [AVCaptureSession new];
    if (input == nil || ![session canAddInput:input] || ![session canAddOutput:output]) {
        return [NSString stringWithFormat:@"The microphone could not be recorded: %@.", error.localizedDescription ?: @"another app may be using it"];
    }
    [session addInput:input];
    [session addOutput:output];
    [session startRunning];
    return session.running ? nil : @"The microphone could not be recorded.";
}
@end

static NSString *const NOT_ALLOWED = @"NeoCap may not use the microphone. Allow it under System Settings › Privacy & Security › Microphone, or turn Record microphone off.";

// Begins taking the default microphone. If the user has not yet said whether
// NeoCap may, they are asked, and it is heard from when they say yes.
void *neo_microphone_open(neo_heard_fn heard, void *context, char *err, int errlen) {
    @autoreleasepool {
        AVAuthorizationStatus may = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
        if (may == AVAuthorizationStatusDenied || may == AVAuthorizationStatusRestricted) {
            set_error(err, errlen, NOT_ALLOWED);
            return NULL;
        }
        NeoMicrophone *microphone = [NeoMicrophone new];
        microphone->heard = heard;
        microphone->context = context;
        microphone->queue = dispatch_queue_create("org.neo.recorder.microphone", DISPATCH_QUEUE_SERIAL);
        microphone->starting = dispatch_queue_create("org.neo.recorder.microphone.start", DISPATCH_QUEUE_SERIAL);
        if (may == AVAuthorizationStatusAuthorized) {
            __block NSString *wrong = nil;
            dispatch_sync(microphone->starting, ^{
              wrong = [microphone begin];
            });
            if (wrong != nil) {
                set_error(err, errlen, wrong);
                return NULL;
            }
        } else {
            [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio
                                     completionHandler:^(BOOL granted) {
                                       dispatch_async(microphone->starting, ^{
                                         microphone->wrong = granted ? [microphone begin] : NOT_ALLOWED;
                                       });
                                     }];
        }
        return (void *)CFBridgingRetain(microphone);
    }
}

// Whether it is not heard after all, and if so why, in `err`.
int neo_microphone_wrong(void *handle, char *err, int errlen) {
    NeoMicrophone *microphone = (__bridge NeoMicrophone *)handle;
    __block NSString *wrong = nil;
    dispatch_sync(microphone->starting, ^{
      wrong = microphone->wrong;
    });
    if (wrong != nil) {
        set_error(err, errlen, wrong);
    }
    return wrong != nil;
}

// Once this has returned `heard` is not called again.
void neo_microphone_close(void *handle) {
    @autoreleasepool {
        NeoMicrophone *microphone = CFBridgingRelease(handle);
        dispatch_sync(microphone->queue, ^{
          microphone->heard = NULL;
        });
        dispatch_sync(microphone->starting, ^{
          microphone->closed = YES;
          [microphone->session stopRunning];
        });
    }
}

// ---------------------------------------------------------------------------
// The movie

// What to record: a window by its number, or if that is 0 the part of the
// screen given, in points from the first display's corner, or if that is
// empty all of the first display.
typedef struct {
    uint32_t window;
    double x, y, w, h;
    int clicks;
    // NeoCap's own windows are left out unless this is set.
    int with_us;
    int with_sound;
} neo_subject;

API_AVAILABLE(macos(13.0))
@interface NeoMovie : NSObject <SCStreamOutput, SCStreamDelegate>
@end

@implementation NeoMovie {
  @public
    SCStream *stream;
    dispatch_queue_t queue;
    AVAssetWriter *writer;
    AVAssetWriterInput *pictures, *sound;
    CMAudioFormatDescriptionRef format;
    dispatch_source_t beat;
    // The first picture's time and the latest's, and the latest itself.
    CMTime began, latest;
    CMSampleBufferRef shown;
    // The latest's dots in a place of their own: macOS 15 draws the next
    // picture over one that is still held, and written again later, it would
    // show what came after it.
    CVPixelBufferRef kept;
    // Whether the latest has still to be written.
    BOOL owed;
    NSError *stopped;
    BOOL closing;
}

- (instancetype)init {
    if ((self = [super init])) {
        began = latest = kCMTimeInvalid;
    }
    return self;
}

- (void)dealloc {
    if (shown != NULL) {
        CFRelease(shown);
    }
    CVPixelBufferRelease(kept);
    if (format != NULL) {
        CFRelease(format);
    }
}

- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)picture ofType:(SCStreamOutputType)type {
    if (type != SCStreamOutputTypeScreen || closing || !CMSampleBufferIsValid(picture) || CMSampleBufferGetImageBuffer(picture) == NULL) {
        return;
    }
    NSArray *about = (__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(picture, NO);
    NSNumber *status = [about.firstObject objectForKey:SCStreamFrameInfoStatus];
    if (status == nil || status.integerValue != SCFrameStatusComplete) {
        return;
    }
    CMTime at = CMSampleBufferGetPresentationTimeStamp(picture);
    if (!CMTIME_IS_NUMERIC(at)) {
        return;
    }
    if (!CMTIME_IS_NUMERIC(began)) {
        if (!pictures.readyForMoreMediaData) {
            return;
        }
        [writer startSessionAtSourceTime:at];
        if (![pictures appendSampleBuffer:picture]) {
            // The file has failed, which neo_movie_ended says.
            return;
        }
        began = latest = at;
    } else {
        // One the encoder has no room for, or that comes behind a copy of
        // the one before, is written by the next beat: there may be no other
        // for as long as nothing on the screen changes.
        owed = CMTIME_COMPARE_INLINE(at, <=, latest) || !pictures.readyForMoreMediaData || ![pictures appendSampleBuffer:picture];
        if (!owed) {
            latest = at;
        }
    }
    CFRetain(picture);
    if (shown != NULL) {
        CFRelease(shown);
    }
    shown = picture;
    CVPixelBufferRelease(kept);
    kept = NULL;
}

// Copies the latest picture's dots, once.
- (void)keep {
    CVPixelBufferRef from = shown != NULL && kept == NULL ? CMSampleBufferGetImageBuffer(shown) : NULL;
    if (from == NULL) {
        return;
    }
    NSDictionary *lies = @{(__bridge NSString *)kCVPixelBufferIOSurfacePropertiesKey : @{}};
    CVPixelBufferRef to = NULL;
    if (CVPixelBufferCreate(kCFAllocatorDefault, CVPixelBufferGetWidth(from), CVPixelBufferGetHeight(from), CVPixelBufferGetPixelFormatType(from), (__bridge CFDictionaryRef)lies, &to) != kCVReturnSuccess) {
        return;
    }
    CVPixelBufferLockBaseAddress(from, kCVPixelBufferLock_ReadOnly);
    CVPixelBufferLockBaseAddress(to, 0);
    for (size_t plane = 0; plane < CVPixelBufferGetPlaneCount(from); plane++) {
        const uint8_t *here = CVPixelBufferGetBaseAddressOfPlane(from, plane);
        uint8_t *there = CVPixelBufferGetBaseAddressOfPlane(to, plane);
        size_t step = CVPixelBufferGetBytesPerRowOfPlane(from, plane), stride = CVPixelBufferGetBytesPerRowOfPlane(to, plane);
        for (size_t row = 0; row < CVPixelBufferGetHeightOfPlane(from, plane); row++) {
            memcpy(there + row * stride, here + row * step, MIN(step, stride));
        }
    }
    CVPixelBufferUnlockBaseAddress(to, 0);
    CVPixelBufferUnlockBaseAddress(from, kCVPixelBufferLock_ReadOnly);
    CVBufferPropagateAttachments(from, to);
    kept = to;
}

// Writes the latest picture once more, as of `at`: nothing is sent while
// nothing on the screen changes, and the movie goes on all the same.
- (void)hold:(CMTime)at {
    [self keep];
    if (kept == NULL || CMTIME_COMPARE_INLINE(at, <=, latest) || !pictures.readyForMoreMediaData) {
        return;
    }
    CMSampleTimingInfo when = {.duration = kCMTimeInvalid, .presentationTimeStamp = at, .decodeTimeStamp = kCMTimeInvalid};
    CMVideoFormatDescriptionRef looks = NULL;
    CMSampleBufferRef again = NULL;
    if (CMVideoFormatDescriptionCreateForImageBuffer(kCFAllocatorDefault, kept, &looks) == noErr && CMSampleBufferCreateReadyWithImageBuffer(kCFAllocatorDefault, kept, looks, &when, &again) == noErr) {
        if ([pictures appendSampleBuffer:again]) {
            latest = at;
            owed = NO;
        }
        CFRelease(again);
    }
    if (looks != NULL) {
        CFRelease(looks);
    }
}

- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    dispatch_async(queue, ^{
      self->stopped = error ?: [NSError errorWithDomain:SCStreamErrorDomain code:0 userInfo:nil];
    });
}
@end

static double scale_of(CGDirectDisplayID display) {
    CGDisplayModeRef mode = CGDisplayCopyDisplayMode(display);
    if (mode == NULL) {
        return 1;
    }
    double scale = CGDisplayModeGetWidth(mode) > 0 ? (double)CGDisplayModeGetPixelWidth(mode) / (double)CGDisplayModeGetWidth(mode) : 1;
    CGDisplayModeRelease(mode);
    return scale > 0 ? scale : 1;
}

// The display the middle of `part` is on, failing that the first.
API_AVAILABLE(macos(13.0))
static SCDisplay *display_of(NSArray<SCDisplay *> *displays, CGRect part) {
    SCDisplay *first = displays[0];
    CGPoint middle = CGPointMake(CGRectGetMidX(part), CGRectGetMidY(part));
    for (SCDisplay *display in displays) {
        if (display.displayID == CGMainDisplayID()) {
            first = display;
        }
    }
    if (!CGRectIsEmpty(part)) {
        for (SCDisplay *display in displays) {
            if (CGRectContainsPoint(display.frame, middle)) {
                return display;
            }
        }
    }
    return first;
}

// Begins recording to a movie at `path`. NULL, and why in `err`, if it
// cannot. Waits until it has begun, so not to be called on the main thread.
void *neo_movie_open(const neo_subject *what, const char *path, double patience, char *err, int errlen) {
    @autoreleasepool {
        if (@available(macOS 13.0, *)) {
            SCShareableContent *there = shareable(patience, err, errlen);
            if (there == nil) {
                return NULL;
            }
            SCStreamConfiguration *how = [SCStreamConfiguration new];
            SCContentFilter *filter = nil;
            CGSize size = CGSizeZero;
            if (what->window != 0) {
                SCWindow *window = nil;
                for (SCWindow *each in there.windows) {
                    if (each.windowID == what->window) {
                        window = each;
                    }
                }
                if (window == nil) {
                    set_error(err, errlen, @"the window is not there any more");
                    return NULL;
                }
                filter = [[SCContentFilter alloc] initWithDesktopIndependentWindow:window];
                double scale = scale_of(display_of(there.displays, window.frame).displayID);
                size = CGSizeMake(window.frame.size.width * scale, window.frame.size.height * scale);
                if (@available(macOS 14.0, *)) {
                    how.ignoreShadowsSingleWindow = YES;
                }
            } else {
                CGRect part = CGRectMake(what->x, what->y, what->w, what->h);
                SCDisplay *display = display_of(there.displays, part);
                double scale = scale_of(display.displayID);
                NSMutableArray<SCRunningApplication *> *without = [NSMutableArray array];
                for (SCRunningApplication *app in there.applications) {
                    if (app.processID == getpid() && !what->with_us) {
                        [without addObject:app];
                    }
                }
                filter = [[SCContentFilter alloc] initWithDisplay:display excludingApplications:without exceptingWindows:@[]];
                CGRect all = display.frame;
                CGRect wanted = CGRectIsEmpty(part) ? all : CGRectIntersection(part, all);
                if (CGRectIsEmpty(wanted)) {
                    wanted = all;
                }
                if (!CGRectEqualToRect(wanted, all)) {
                    // Counted from the display's own corner.
                    how.sourceRect = CGRectOffset(wanted, -all.origin.x, -all.origin.y);
                }
                size = CGSizeMake(wanted.size.width * scale, wanted.size.height * scale);
            }
            // The encoder needs even numbers.
            size_t width = MAX((size_t)lround(size.width) / 2 * 2, 16), height = MAX((size_t)lround(size.height) / 2 * 2, 16);
            how.width = width;
            how.height = height;
            how.minimumFrameInterval = CMTimeMake(1, PICTURES);
            how.queueDepth = 8;
            how.showsCursor = YES;
            how.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
            how.colorSpaceName = kCGColorSpaceITUR_709;
            how.colorMatrix = kCVImageBufferYCbCrMatrix_ITU_R_709_2;
            if (@available(macOS 15.0, *)) {
                how.showMouseClicks = what->clicks != 0;
            }

            NeoMovie *movie = [NeoMovie new];
            movie->queue = dispatch_queue_create("org.neo.recorder.movie", DISPATCH_QUEUE_SERIAL);
            NSError *error = nil;
            NSURL *to = [NSURL fileURLWithPath:@(path)];
            [NSFileManager.defaultManager removeItemAtURL:to error:nil];
            movie->writer = [[AVAssetWriter alloc] initWithURL:to fileType:AVFileTypeQuickTimeMovie error:&error];
            if (movie->writer == nil) {
                set_error(err, errlen, error.localizedDescription ?: @"the file could not be made");
                return NULL;
            }
            // Written so that what there is can be played should NeoCap end before it does.
            movie->writer.movieFragmentInterval = CMTimeMake(10, 1);
            // The larger displays are more than H.264 takes.
            BOOL large = width > 4096 || height > 2304;
            // Four bits a dot each second, within reason: enough to read small text in.
            double bits = MIN(MAX((double)width * (double)height * 4, 6e6), 60e6);
            movie->pictures = [AVAssetWriterInput assetWriterInputWithMediaType:AVMediaTypeVideo
                                                                 outputSettings:@{
                                                                     AVVideoCodecKey : large ? AVVideoCodecTypeHEVC : AVVideoCodecTypeH264,
                                                                     AVVideoWidthKey : @(width),
                                                                     AVVideoHeightKey : @(height),
                                                                     AVVideoColorPropertiesKey : @{AVVideoColorPrimariesKey : AVVideoColorPrimaries_ITU_R_709_2, AVVideoTransferFunctionKey : AVVideoTransferFunction_ITU_R_709_2, AVVideoYCbCrMatrixKey : AVVideoYCbCrMatrix_ITU_R_709_2},
                                                                     AVVideoCompressionPropertiesKey : @{AVVideoAverageBitRateKey : @(bits), AVVideoExpectedSourceFrameRateKey : @(PICTURES), AVVideoMaxKeyFrameIntervalDurationKey : @2, AVVideoAllowFrameReorderingKey : @NO},
                                                                 }];
            movie->pictures.expectsMediaDataInRealTime = YES;
            if (![movie->writer canAddInput:movie->pictures]) {
                set_error(err, errlen, @"there is no encoder for it");
                return NULL;
            }
            [movie->writer addInput:movie->pictures];
            if (what->with_sound) {
                movie->sound = [AVAssetWriterInput assetWriterInputWithMediaType:AVMediaTypeAudio outputSettings:@{AVFormatIDKey : @(kAudioFormatMPEG4AAC), AVSampleRateKey : @(RATE), AVNumberOfChannelsKey : @2, AVEncoderBitRateKey : @160000}];
                movie->sound.expectsMediaDataInRealTime = YES;
                [movie->writer addInput:movie->sound];
                AudioStreamBasicDescription plain = {.mSampleRate = RATE, .mFormatID = kAudioFormatLinearPCM, .mFormatFlags = kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked, .mBytesPerPacket = 8, .mFramesPerPacket = 1, .mBytesPerFrame = 8, .mChannelsPerFrame = 2, .mBitsPerChannel = 32};
                CMAudioFormatDescriptionCreate(kCFAllocatorDefault, &plain, 0, NULL, 0, NULL, NULL, &movie->format);
            }
            if (![movie->writer startWriting]) {
                set_error(err, errlen, movie->writer.error.localizedDescription ?: @"the file could not be written");
                return NULL;
            }
            movie->stream = [[SCStream alloc] initWithFilter:filter configuration:how delegate:movie];
            if (![movie->stream addStreamOutput:movie type:SCStreamOutputTypeScreen sampleHandlerQueue:movie->queue error:&error]) {
                [movie->writer cancelWriting];
                set_error(err, errlen, said_of(error));
                return NULL;
            }
            if (!begin(movie->stream, patience, err, errlen)) {
                dispatch_sync(movie->queue, ^{
                  movie->closing = YES;
                });
                [movie->writer cancelWriting];
                return NULL;
            }
            movie->beat = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, movie->queue);
            dispatch_source_set_timer(movie->beat, DISPATCH_TIME_NOW, NSEC_PER_SEC / 4, NSEC_PER_SEC / 20);
            __weak NeoMovie *held = movie;
            dispatch_source_set_event_handler(movie->beat, ^{
              NeoMovie *movie = held;
              if (movie == nil || movie->closing || !CMTIME_IS_NUMERIC(movie->latest)) {
                  return;
              }
              [movie keep];
              // A moment back, so as not to be ahead of a picture on its way.
              CMTime now = CMTimeSubtract(CMClockGetTime(CMClockGetHostTimeClock()), CMTimeMake(1, 5));
              if (movie->owed) {
                  // When it was shown, or as soon after the one before as can be.
                  [movie hold:CMTimeMaximum(CMSampleBufferGetPresentationTimeStamp(movie->shown), CMTimeAdd(movie->latest, CMTimeMake(1, PICTURES)))];
              } else if (CMTimeGetSeconds(CMTimeSubtract(now, movie->latest)) > 0.5) {
                  [movie hold:now];
              }
            });
            dispatch_resume(movie->beat);
            return (void *)CFBridgingRetain(movie);
        }
        set_error(err, errlen, @"it needs macOS 13 or newer");
        return NULL;
    }
}

// When its first picture was, or less than 0 while there has been none.
double neo_movie_began(void *handle) {
    if (@available(macOS 13.0, *)) {
        NeoMovie *movie = (__bridge NeoMovie *)handle;
        __block double began = -1;
        dispatch_sync(movie->queue, ^{
          if (CMTIME_IS_NUMERIC(movie->began)) {
              began = CMTimeGetSeconds(movie->began);
          }
        });
        return began;
    }
    return -1;
}

// Whether it has ended by itself: 0 if not, 2 if the user ended it with the
// system's own button, and otherwise 1, as when its window is closed, with
// why in `err`.
int neo_movie_ended(void *handle, char *err, int errlen) {
    if (@available(macOS 13.0, *)) {
        NeoMovie *movie = (__bridge NeoMovie *)handle;
        __block NSError *why = nil;
        __block int ended = 0;
        dispatch_sync(movie->queue, ^{
          why = movie->stopped;
          ended = why == nil ? 0 : [why.domain isEqual:SCStreamErrorDomain] && why.code == SCStreamErrorUserStopped ? 2 : 1;
          if (movie->writer.status == AVAssetWriterStatusFailed) {
              why = movie->writer.error;
              ended = 1;
          }
        });
        if (ended == 1) {
            set_error(err, errlen, said_of(why));
        }
        return ended;
    }
    return 1;
}

// Writes the next of the movie's sound: `frames` samples a side, of which
// the first is the one `from` samples after the first picture. Returns 0
// if it was written.
int neo_movie_sound(void *handle, int64_t from, const float *samples, int frames) {
    @autoreleasepool {
        if (@available(macOS 13.0, *)) {
            NeoMovie *movie = (__bridge NeoMovie *)handle;
            if (movie->sound == nil || frames <= 0) {
                return 1;
            }
            size_t bytes = (size_t)frames * 2 * sizeof(float);
            CMBlockBufferRef block = NULL;
            CMSampleBufferRef piece = NULL;
            CMTime at = CMTimeAdd(movie->began, CMTimeMake(from, (int32_t)RATE));
            BOOL made = CMBlockBufferCreateWithMemoryBlock(kCFAllocatorDefault, NULL, bytes, kCFAllocatorDefault, NULL, 0, bytes, kCMBlockBufferAssureMemoryNowFlag, &block) == noErr && CMBlockBufferReplaceDataBytes(samples, block, 0, bytes) == noErr && CMAudioSampleBufferCreateReadyWithPacketDescriptions(kCFAllocatorDefault, block, movie->format, frames, at, NULL, &piece) == noErr;
            BOOL written = NO;
            // It is behind only for moments.
            for (int i = 0; made && i < 200 && movie->writer.status == AVAssetWriterStatusWriting; i++) {
                if (movie->sound.readyForMoreMediaData) {
                    written = [movie->sound appendSampleBuffer:piece];
                    break;
                }
                usleep(5000);
            }
            if (piece != NULL) {
                CFRelease(piece);
            }
            if (block != NULL) {
                CFRelease(block);
            }
            return written ? 0 : 1;
        }
        return 1;
    }
}

// Takes no more pictures; the movie is to end at `until`. Its sound can
// still be written, and then neo_movie_close is to be called.
void neo_movie_stop(void *handle, double until) {
    @autoreleasepool {
        if (@available(macOS 13.0, *)) {
            NeoMovie *movie = (__bridge NeoMovie *)handle;
            end(movie->stream);
            dispatch_source_cancel(movie->beat);
            dispatch_sync(movie->queue, ^{
              // The last picture lasts until the end.
              for (int i = 0; i < 200 && !movie->pictures.readyForMoreMediaData && movie->writer.status == AVAssetWriterStatusWriting; i++) {
                  usleep(5000);
              }
              [movie hold:CMTimeMakeWithSeconds(until - 1.0 / PICTURES, 1000000)];
              movie->closing = YES;
              if (CMTIME_IS_NUMERIC(movie->began) && movie->writer.status == AVAssetWriterStatusWriting) {
                  [movie->pictures markAsFinished];
              }
            });
        }
    }
}

// Finishes the file, and lets go of the movie. Returns 0 if there is one,
// and otherwise says why not in `err`.
int neo_movie_close(void *handle, double until, char *err, int errlen) {
    @autoreleasepool {
        if (@available(macOS 13.0, *)) {
            NeoMovie *movie = CFBridgingRelease(handle);
            if (!CMTIME_IS_NUMERIC(movie->began)) {
                [movie->writer cancelWriting];
                set_error(err, errlen, movie->stopped ? said_of(movie->stopped) : @"macOS sent no picture");
                return 1;
            }
            if (movie->writer.status == AVAssetWriterStatusWriting) {
                [movie->sound markAsFinished];
                CMTime last = CMTimeMakeWithSeconds(until, 1000000);
                [movie->writer endSessionAtSourceTime:CMTIME_COMPARE_INLINE(last, >, movie->latest) ? last : movie->latest];
                dispatch_semaphore_t done = dispatch_semaphore_create(0);
                [movie->writer finishWritingWithCompletionHandler:^{
                  dispatch_semaphore_signal(done);
                }];
                dispatch_semaphore_wait(done, DISPATCH_TIME_FOREVER);
            }
            if (movie->writer.status != AVAssetWriterStatusCompleted) {
                set_error(err, errlen, movie->writer.error.localizedDescription ?: @"the movie was not finished");
                return 1;
            }
            return 0;
        }
        return 1;
    }
}
