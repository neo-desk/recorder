// What a pane over everything needs of macOS. Called from Rust, on the main
// thread; see displays.rs.

#import <AppKit/AppKit.h>

// The display the pointer is on: left, top, width and height in points, down
// from the top left corner of the first display, as windows are placed.
// Returns 0 if there is none.
int neo_display_under_pointer(double *out) {
    NSArray<NSScreen *> *screens = NSScreen.screens;
    if (screens.count == 0) {
        return 0;
    }
    NSPoint pointer = NSEvent.mouseLocation;
    NSScreen *on = screens[0];
    for (NSScreen *screen in screens) {
        if (NSMouseInRect(pointer, screen.frame, NO)) {
            on = screen;
        }
    }
    NSRect r = on.frame;
    out[0] = r.origin.x;
    // AppKit counts up from the bottom of the first display.
    out[1] = NSMaxY(screens[0].frame) - NSMaxY(r);
    out[2] = r.size.width;
    out[3] = r.size.height;
    return 1;
}

// Puts NeoCap's window over the menu bar and the Dock, on whichever Space
// the user is on, full-screen apps' included. A window kept on top is over
// other apps' windows only.
void neo_over_everything(void) {
    for (NSWindow *window in NSApp.windows) {
        // Only the one that has been told to keep on top: not a menu, nor the menu bar icon's.
        if (window.level == NSFloatingWindowLevel) {
            window.level = NSStatusWindowLevel;
            NSWindowCollectionBehavior with = window.collectionBehavior & ~(NSWindowCollectionBehaviorFullScreenPrimary | NSWindowCollectionBehaviorMoveToActiveSpace);
            window.collectionBehavior = with | NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary;
        }
    }
}

// Has the pane cover its display once more. Shown before it was raised, as
// when NeoCap has just been started, it is moved and cut down to fit between
// the menu bar and the Dock. Done after what is being done now: to change a
// window's size from within the news of its size tells of it all over again.
void neo_cover_display(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        for (NSWindow *window in NSApp.windows) {
            NSRect all = window.screen.frame;
            // Not the menu bar icon's, which is as high up but not so wide.
            if (window.level == NSStatusWindowLevel && window.visible && NSWidth(window.frame) == NSWidth(all) && !NSEqualRects(window.frame, all)) {
                [window setFrame:all display:NO];
            }
        }
    });
}

static NSRunningApplication *before = nil;

// Notes the app being used, as NeoCap comes up over it.
void neo_note_front_app(void) {
    NSRunningApplication *front = NSWorkspace.sharedWorkspace.frontmostApplication;
    if (front != nil && ![front isEqual:NSRunningApplication.currentApplication]) {
        before = front;
    }
}

// Gives the keyboard back to it. macOS leaves an app whose window has gone
// in front, with whatever is typed going nowhere. Not if the user has gone
// to another app meanwhile.
void neo_give_back_front(void) {
    NSRunningApplication *to = before;
    before = nil;
    if (to == nil || to.terminated || !NSApp.active) {
        return;
    }
    if (@available(macOS 14.0, *)) {
        [NSApp yieldActivationToApplication:to];
        if ([to activateFromApplication:NSRunningApplication.currentApplication options:0]) {
            return;
        }
    }
    [to activateWithOptions:NSApplicationActivateIgnoringOtherApps];
}
