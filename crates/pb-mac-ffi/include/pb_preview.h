// The Quick Look extension's C ABI into the Rust core (task #172). Implemented in
// crates/pb-mac-ffi/src/preview.rs; plan .taskmaster/docs/quicklook-plan.md §4.3.
//
// Ownership: on PB_PREVIEW_OK, *out owns a PbPreview that must be freed exactly once with
// pb_preview_free. Every other result leaves *out NULL. Pixels are premultiplied sRGB RGBA8
// (kCGImageAlphaPremultipliedLast), width * height * 4 bytes, valid until the preview is freed.
#ifndef PB_PREVIEW_H
#define PB_PREVIEW_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct PbPreview PbPreview;

enum {
    PB_PREVIEW_FORMAT_DXF = 1,
    PB_PREVIEW_FORMAT_DWG = 2,
    PB_PREVIEW_FORMAT_3MF = 3,
    PB_PREVIEW_FORMAT_STEP = 4,
};

enum {
    PB_PREVIEW_OK = 0,
    PB_PREVIEW_UNSUPPORTED = 1,   // a format id off the list
    PB_PREVIEW_TOO_LARGE = 2,     // over a preview limit
    PB_PREVIEW_UNREADABLE = 3,    // not a readable file of the format
    PB_PREVIEW_EMPTY = 4,         // read, but nothing to draw
    PB_PREVIEW_BAD_ARGUMENT = 5,  // a null pointer, zero length or zero size
};

// Extension process set-up only (a silent panic hook). Never call it from the app.
void pb_preview_init(void);

int32_t pb_preview_render(uint32_t format, const uint8_t *bytes, size_t len,
                          uint32_t max_w, uint32_t max_h, PbPreview **out);
const uint8_t *pb_preview_pixels(const PbPreview *p, size_t *len);
uint32_t pb_preview_width(const PbPreview *p);
uint32_t pb_preview_height(const PbPreview *p);
void pb_preview_free(PbPreview *p);

#ifdef __cplusplus
}
#endif

#endif
