// Test only. Writes to ~/blaze-title-log.txt when the window's title goes or comes back, and who did it. No names of files: of the title only its length is written.
// The second one (Fabio, 2027-01-01): also every time somebody says whether the title shows, changed or not, and whether AppKit was animating right then; the subtitle
// and the file the window stands for; and how see-through the title is.
// Build: clang -dynamiclib -fobjc-arc -framework AppKit -framework QuartzCore -o mac-title-log.dylib mac-title-log.m
// Run:   open -n "Blaze Viewer.app" --env DYLD_INSERT_LIBRARIES=/path/to/mac-title-log.dylib   (a build of one's own, not a notarized one)
#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/runtime.h>
static FILE *out; static NSTimeInterval begun; static __weak NSTextField *field; static __weak NSView *button; static NSMutableDictionary *seen; static NSString *last; static BOOL inside;
static double now(void) { return NSDate.timeIntervalSinceReferenceDate - begun; }
static NSWindow *win(void) { for (NSWindow *c in NSApp.windows) if (c.visible && !c.sheetParent && c.canBecomeMainWindow && c.toolbar && c.frame.size.width > 400) return c; return nil; }
static NSView *find(NSView *v, NSString *part) { if ([v.className containsString:part]) return v; for (NSView *c in v.subviews) { NSView *f = find(c, part); if (f) return f; } return nil; }
static NSTextField *titleIn(NSView *v, NSString *title) {
    if ([v isKindOfClass:NSTextField.class] && title.length && [((NSTextField *)v).stringValue isEqualToString:title]) return (id)v;
    for (NSView *c in v.subviews) { NSTextField *f = titleIn(c, title); if (f) return f; } return nil;
}
static void stack(NSString *what) {
    NSString *kind = [what componentsSeparatedByString:@" "].firstObject; int k = [seen[kind] intValue]; if (k >= 8) return; seen[kind] = @(k + 1);
    fprintf(out, "%.3f STACK %s\n", now(), what.UTF8String);
    int n = 0; for (NSString *l in NSThread.callStackSymbols) { if (n++ < 2) continue; if (n > 46) break; fprintf(out, "    %s\n", [l substringFromIndex:MIN(4, l.length)].UTF8String); } fflush(out);
}
static void bars(NSView *v, int deep) {
    if (deep > 9) return;
    if ([v.className containsString:@"Toolbar"]) { NSRect r = [v convertRect:v.bounds toView:nil]; fprintf(out, "        %*s%s x%.0f w%.0f%s a%.1f\n", deep, "", v.className.UTF8String, r.origin.x, r.size.width, v.hidden ? " HIDDEN" : "", v.alphaValue); }
    for (NSView *c in v.subviews) bars(c, deep + 1);
}
static BOOL holdsButton(NSView *v) { NSView *b = button; return b && [v.className containsString:@"Toolbar"] && v.frame.size.width < 200 && [b isDescendantOf:v] && v.window == win(); }
static BOOL holdsTitle(NSView *v) { NSTextField *f = field; return f && (v == f || [f isDescendantOf:v]) && v.window == win() && v != v.window.contentView.superview; }
static void swap(Class c, SEL s, id (^make)(IMP)) { Method m = class_getInstanceMethod(c, s); if (!m) return; IMP old = method_getImplementation(m); class_replaceMethod(c, s, imp_implementationWithBlock(make(old)), method_getTypeEncoding(m)); }
static void look(void) {
    NSWindow *w = win(); if (!w) return;
    NSView *bar = [w standardWindowButton:NSWindowCloseButton].superview; NSTextField *f = titleIn(bar, w.title); if (f) field = f;
    NSView *browse = nil; for (NSToolbarItem *i in w.toolbar.items) if ([i.itemIdentifier.lowercaseString containsString:@"browse"]) { browse = i.view; button = browse; break; }
    double x = browse.window ? [browse convertRect:browse.bounds toView:nil].origin.x : -1; NSRect r = f ? [f convertRect:f.bounds toView:nil] : NSZeroRect;
    NSView *canvas = find(w.contentView, @"MetalCanvasNSView"); double e = canvas ? [canvas convertRect:canvas.visibleRect toView:nil].origin.x : -1;
    // How see-through the title is, with everything it's in, and how it is on screen right now if that's being animated.
    double alpha = 1, onScreen = 1; for (NSView *v = f; v; v = v.superview) { alpha *= v.alphaValue; CALayer *l = v.layer.presentationLayer ?: v.layer; if (l) onScreen *= l.opacity; }
    NSString *s = [NSString stringWithFormat:@"title length %lu, field %@ x%.0f w%.0f%s alpha %.1f shown %.1f, vis %ld, browse x%.0f, items %lu/%lu, live %d, key %d", (unsigned long)w.title.length, f ? @"there" : @"GONE", r.origin.x, r.size.width, f.isHiddenOrHasHiddenAncestor ? " hidden" : "", alpha, onScreen, (long)w.titleVisibility, x, (unsigned long)w.toolbar.visibleItems.count, (unsigned long)w.toolbar.items.count, w.inLiveResize, w.isKeyWindow];
    if ([s isEqualToString:last]) return; last = s.copy;
    static BOOL wasGone; BOOL gone = x > 0 && x < 150; static int shown;
    fprintf(out, "%.3f w%.0f edge%.0f min%.0f | %s\n", now(), w.frame.size.width, e, w.contentMinSize.width, s.UTF8String);
    if (gone != wasGone && shown < 12) { shown++; fprintf(out, "    the bar %s the title:\n", gone ? "WITHOUT" : "with"); bars(bar, 0); } wasGone = gone; fflush(out);
}
__attribute__((constructor)) static void begin(void) {
    out = fopen([NSHomeDirectory() stringByAppendingString:@"/blaze-title-log.txt"].UTF8String, "w"); begun = NSDate.timeIntervalSinceReferenceDate; seen = NSMutableDictionary.new;
    swap(NSView.class, @selector(setFrame:), ^id(IMP old) { return ^(NSView *v, NSRect f) { if (!inside && fabs(f.origin.x - v.frame.origin.x) > 50 && holdsButton(v)) { inside = YES; stack([NSString stringWithFormat:@"browse-frame %@ %.0f -> %.0f", v.className, v.frame.origin.x, f.origin.x]); inside = NO; } ((void (*)(id, SEL, NSRect))old)(v, @selector(setFrame:), f); }; });
    swap(NSView.class, @selector(setFrameOrigin:), ^id(IMP old) { return ^(NSView *v, NSPoint p) { if (!inside && fabs(p.x - v.frame.origin.x) > 50 && holdsButton(v)) { inside = YES; stack([NSString stringWithFormat:@"browse-moves %.0f -> %.0f", v.frame.origin.x, p.x]); inside = NO; } ((void (*)(id, SEL, NSPoint))old)(v, @selector(setFrameOrigin:), p); }; });
    swap(NSView.class, @selector(setHidden:), ^id(IMP old) { return ^(NSView *v, BOOL h) { if (!inside && h != v.isHidden && holdsTitle(v)) { inside = YES; stack([NSString stringWithFormat:@"setHidden:%d %@", h, v.className]); inside = NO; } ((void (*)(id, SEL, BOOL))old)(v, @selector(setHidden:), h); }; });
    swap(NSView.class, @selector(removeFromSuperview), ^id(IMP old) { return ^(NSView *v) { if (!inside && holdsTitle(v)) { inside = YES; stack([NSString stringWithFormat:@"removeFromSuperview %@", v.className]); inside = NO; } ((void (*)(id, SEL))old)(v, @selector(removeFromSuperview)); }; });
    swap(NSView.class, @selector(setFrameSize:), ^id(IMP old) { return ^(NSView *v, NSSize z) { if (!inside && fabs(z.width - v.frame.size.width) > 30 && v.frame.size.width < 400 && holdsTitle(v)) { inside = YES; stack([NSString stringWithFormat:@"setFrameSize %@ %.0f -> %.0f", v.className, v.frame.size.width, z.width]); inside = NO; } ((void (*)(id, SEL, NSSize))old)(v, @selector(setFrameSize:), z); }; });
    swap(NSWindow.class, @selector(setTitle:), ^id(IMP old) { return ^(NSWindow *w, NSString *t) { if (w == win() && !inside && ![t isEqualToString:w.title]) { inside = YES; NSAnimationContext *c = NSAnimationContext.currentContext; fprintf(out, "%.3f setTitle: length %lu -> %lu implicit %d duration %.2f\n", now(), (unsigned long)w.title.length, (unsigned long)t.length, c.allowsImplicitAnimation, c.duration); fflush(out); inside = NO; } ((void (*)(id, SEL, id))old)(w, @selector(setTitle:), t); }; });
    // Every call, also one that changes nothing: how often, with which value, and whether AppKit is animating what's changed right then.
    swap(NSWindow.class, @selector(setTitleVisibility:), ^id(IMP old) { return ^(NSWindow *w, NSInteger k) { if (w == win() && !inside) { inside = YES; NSAnimationContext *c = NSAnimationContext.currentContext; NSString *what = [NSString stringWithFormat:@"%@ %ld (was %ld) implicit %d duration %.2f", k != w.titleVisibility ? @"setTitleVisibility-CHANGES" : @"setTitleVisibility-same", (long)k, (long)w.titleVisibility, c.allowsImplicitAnimation, c.duration]; static int calls; calls++; if (k != w.titleVisibility || calls <= 2) stack(what); else if (c.allowsImplicitAnimation || calls % 20 == 0) { fprintf(out, "%.3f %s (call %d)\n", now(), what.UTF8String, calls); fflush(out); } inside = NO; } ((void (*)(id, SEL, NSInteger))old)(w, @selector(setTitleVisibility:), k); }; });
    swap(NSWindow.class, @selector(setSubtitle:), ^id(IMP old) { return ^(NSWindow *w, NSString *t) { if (w == win() && !inside && ![t isEqualToString:w.subtitle]) { inside = YES; NSAnimationContext *c = NSAnimationContext.currentContext; fprintf(out, "%.3f setSubtitle: length %lu -> %lu implicit %d duration %.2f\n", now(), (unsigned long)w.subtitle.length, (unsigned long)t.length, c.allowsImplicitAnimation, c.duration); fflush(out); inside = NO; } ((void (*)(id, SEL, id))old)(w, @selector(setSubtitle:), t); }; });
    swap(NSWindow.class, @selector(setRepresentedURL:), ^id(IMP old) { return ^(NSWindow *w, NSURL *u) { if (w == win() && !inside) { inside = YES; fprintf(out, "%.3f setRepresentedURL: %s -> %s\n", now(), w.representedURL ? "a file" : "none", u ? "a file" : "none"); fflush(out); inside = NO; } ((void (*)(id, SEL, id))old)(w, @selector(setRepresentedURL:), u); }; });
    dispatch_async(dispatch_get_main_queue(), ^{
        CFRunLoopObserverRef o = CFRunLoopObserverCreateWithHandler(NULL, kCFRunLoopBeforeWaiting | kCFRunLoopAfterWaiting, true, 99999999, ^(CFRunLoopObserverRef o, CFRunLoopActivity a) { look(); }); CFRunLoopAddObserver(CFRunLoopGetMain(), o, kCFRunLoopCommonModes);
    });
}
