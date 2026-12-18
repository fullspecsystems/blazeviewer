// The Quick Look extension's C ABI into the Rust core (task #172). Implemented in
// crates/blaze-mac-ffi/src/preview.rs; plan .taskmaster/docs/quicklook-plan.md §4.3.
//
// Ownership: on BLAZE_PREVIEW_OK, *out owns a BlazePreview that must be freed exactly once with
// blaze_preview_free. Every other result leaves *out NULL. Pixels are premultiplied sRGB RGBA8
// (kCGImageAlphaPremultipliedLast), width * height * 4 bytes, valid until the preview is freed.
// Formats 1-7 are drawn from the whole file's bytes (blaze_preview_render); 8-10 from a path
// (blaze_preview_render_file), because only part of the file is ever read.
#ifndef BLAZE_PREVIEW_H
#define BLAZE_PREVIEW_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct BlazePreview BlazePreview;

enum {
    BLAZE_PREVIEW_FORMAT_DXF = 1,
    BLAZE_PREVIEW_FORMAT_DWG = 2,
    BLAZE_PREVIEW_FORMAT_3MF = 3,
    BLAZE_PREVIEW_FORMAT_STEP = 4,
    BLAZE_PREVIEW_FORMAT_QOI = 5,
    BLAZE_PREVIEW_FORMAT_PNM = 6,       // PBM, PGM, PPM, PNM, PAM
    BLAZE_PREVIEW_FORMAT_FARBFELD = 7,
    BLAZE_PREVIEW_FORMAT_CBZ = 8,       // by path: the first page
    BLAZE_PREVIEW_FORMAT_CBR = 9,       // by path: the first page
    BLAZE_PREVIEW_FORMAT_VIDEO = 10,    // by path: a poster frame
};

enum {
    BLAZE_PREVIEW_OK = 0,
    BLAZE_PREVIEW_UNSUPPORTED = 1,   // a format id off the list
    BLAZE_PREVIEW_TOO_LARGE = 2,     // over a preview limit
    BLAZE_PREVIEW_UNREADABLE = 3,    // not a readable file of the format
    BLAZE_PREVIEW_EMPTY = 4,         // read, but nothing to draw
    BLAZE_PREVIEW_BAD_ARGUMENT = 5,  // a null pointer, zero length or size, or the wrong entry
};

// Extension process set-up only (a silent panic hook). Never call it from the app.
void blaze_preview_init(void);

int32_t blaze_preview_render(uint32_t format, const uint8_t *bytes, size_t len,
                          uint32_t max_w, uint32_t max_h, BlazePreview **out);
int32_t blaze_preview_render_file(uint32_t format, const char *path,
                               uint32_t max_w, uint32_t max_h, BlazePreview **out);
const uint8_t *blaze_preview_pixels(const BlazePreview *p, size_t *len);
uint32_t blaze_preview_width(const BlazePreview *p);
uint32_t blaze_preview_height(const BlazePreview *p);
void blaze_preview_free(BlazePreview *p);

// A video's facts for its preview: lines of "H\t<heading>" or "P\t<label>\t<value>", UTF-8.
// NULL for a NULL or empty path, "" when nothing could be read. Free with blaze_preview_text_free.
char *blaze_preview_video_facts(const char *path);
void blaze_preview_text_free(char *s);

#ifdef __cplusplus
}
#endif

#endif
