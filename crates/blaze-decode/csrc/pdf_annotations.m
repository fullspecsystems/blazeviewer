// Read-only renderer for annotated pages. No PDFView or actions.
// Retain the shared source while PDFKit (including deferred reads) uses it.
#import <PDFKit/PDFKit.h>

const void *blaze_pdf_annotations_open(const void *bytes, size_t length,
                                      void *owner, void (*release)(void *),
                                      const char *password) {
    @autoreleasepool {
        NSData *data = [[NSData alloc] initWithBytesNoCopy:(void *)bytes length:length
            deallocator:^(__unused void *ptr, __unused NSUInteger size) { release(owner); }];
        @try {
            PDFDocument *doc = [[PDFDocument alloc] initWithData:data];
            if (doc.isLocked && ![doc unlockWithPassword:password ? @(password) : @""])
                return NULL;
            return CFBridgingRetain(doc);
        } @catch (NSException *exception) {
            return NULL;
        }
    }
}

bool blaze_pdf_annotations_draw(const void *document, size_t index, CGContextRef ctx) {
    @autoreleasepool {
        CGContextSaveGState(ctx);
        @try {
            PDFPage *page = [(__bridge PDFDocument *)document pageAtIndex:index];
            if (!page) return false;
            page.displaysAnnotations = YES;
            // Quartz already positioned this crop and rotation. Cancel the
            // transform PDFKit will add so both renderers use the same tiles.
            CGAffineTransform box = [page transformForBox:kPDFDisplayBoxCropBox];
            CGContextConcatCTM(ctx, CGAffineTransformInvert(box));
            [page drawWithBox:kPDFDisplayBoxCropBox toContext:ctx];
            return true;
        } @catch (NSException *exception) {
            return false;
        } @finally {
            CGContextRestoreGState(ctx);
        }
    }
}
