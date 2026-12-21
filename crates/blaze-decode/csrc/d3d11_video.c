// Query the device FFmpeg already created. A virtual display adapter can
// expose Direct3D 11 while advertising no video decoding profiles at all.
#define COBJMACROS
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_d3d11va.h>

int blaze_d3d11_has_video_profiles(const AVBufferRef *ref) {
    const AVHWDeviceContext *ctx = (const AVHWDeviceContext *)ref->data;
    if (!ctx || ctx->type != AV_HWDEVICE_TYPE_D3D11VA) return 0;
    const AVD3D11VADeviceContext *d3d = ctx->hwctx;
    return d3d && d3d->video_device &&
           ID3D11VideoDevice_GetVideoDecoderProfileCount(d3d->video_device) > 0;
}
