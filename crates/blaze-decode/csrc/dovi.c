// libavutil's AVDOVI* structures are deliberately not stable across releases.
// Read them through the matching headers, never cast them to Rust structs.
// The destination is the zeroed vec4 table in blaze_color::dovi::Mapping.
#include <libavutil/dovi_meta.h>
#include <libavutil/frame.h>
#include <math.h>

static int matrix(float dst[][4], const AVRational src[9]) {
    for (int i = 0; i < 9; i++) {
        if (!src[i].den) return 0;
        dst[i / 3][i % 3] = (float) av_q2d(src[i]);
    }
    return 1;
}

int blaze_dovi(const AVFrame *frame, float rows[][4], size_t count) {
    AVFrameSideData *sd = av_frame_get_side_data(frame, AV_FRAME_DATA_DOVI_METADATA);
    if (!sd || !sd->data || sd->size < sizeof(AVDOVIMetadata) || count != 181) return 0;
    const AVDOVIMetadata *md = (const AVDOVIMetadata *)sd->data;
#define FITS(field, T) (md->field <= sd->size && sizeof(T) <= sd->size - md->field)
    if (!FITS(header_offset, AVDOVIRpuDataHeader) ||
        !FITS(mapping_offset, AVDOVIDataMapping) ||
        !FITS(color_offset, AVDOVIColorMetadata)) return 0;
    const AVDOVIRpuDataHeader *h = av_dovi_get_header(md);
    const AVDOVIDataMapping *m = av_dovi_get_mapping(md);
    const AVDOVIColorMetadata *c = av_dovi_get_color(md);
    if (h->bl_bit_depth != 10 || h->coef_log2_denom > 32 ||
        m->mapping_color_space || m->mapping_chroma_format_idc ||
        !matrix(rows, c->ycc_to_rgb_matrix) || !matrix(rows + 3, c->rgb_to_lms_matrix))
        return 0;
    const double norm = 1.0 / (1ULL << h->coef_log2_denom);
    rows[6][3] = c->source_max_pq / 4095.f;
    for (int ch = 0; ch < 3; ch++) {
        if (!c->ycc_to_rgb_offset[ch].den) return 0;
        rows[6][ch] = (float) av_q2d(c->ycc_to_rgb_offset[ch]);
        if (!h->disable_residual_flag) {
            if (h->el_bit_depth != 10 || m->nlq_method_idc != AV_DOVI_NLQ_LINEAR_DZ)
                return 0;
            const AVDOVINLQParams *q = &m->nlq[ch];
            if (q->nlq_offset || q->linear_deadzone_slope || q->linear_deadzone_threshold ||
                q->vdr_in_max != (1ULL << h->coef_log2_denom)) {
                float *v = rows[7 + ch];
                v[0] = q->nlq_offset;
                v[1] = (float)(q->linear_deadzone_slope * norm);
                v[2] = (float)(q->linear_deadzone_threshold * norm);
                v[3] = (float)(q->vdr_in_max * norm);
                if (!(v[3] > 0 && v[3] <= 1)) return 0;
            }
        }
        const AVDOVIReshapingCurve *curve = &m->curves[ch];
        int n = curve->num_pivots - 1;
        if (n < 1 || n > 8 || curve->pivots[n] >= 1024) return 0;
        float (*p)[4] = rows + 10 + ch * 57;
        p[0][0] = (float)n;
        p[0][1] = curve->pivots[0] / 1024.f;
        p[0][2] = curve->pivots[n] / 1024.f;
        for (int i = 0; i < n; i++) {
            if (curve->pivots[i] >= curve->pivots[i + 1]) return 0;
            float (*piece)[4] = p + 1 + 7*i;
            piece[0][0] = curve->pivots[i+1] / 1024.f;
            if (curve->mapping_idc[i] == AV_DOVI_MAPPING_POLYNOMIAL) {
                int order = curve->poly_order[i];
                if (order < 1 || order > 2) return 0;
                piece[0][2] = (float)(curve->poly_coef[i][0] * norm);
                for (int j = 1; j <= order; j++)
                    piece[1][j-1] = (float)(curve->poly_coef[i][j] * norm);
            } else if (curve->mapping_idc[i] == AV_DOVI_MAPPING_MMR) {
                int order = curve->mmr_order[i];
                if (order < 1 || order > 3) return 0;
                piece[0][1] = (float)order;
                piece[0][2] = (float)(curve->mmr_constant[i] * norm);
                for (int j = 0; j < order; j++)
                    for (int k = 0; k < 7; k++)
                        piece[1 + j*2 + k/4][k%4] = (float)(curve->mmr_coef[i][j][k] * norm);
            } else return 0;
        }
    }
    return 1;
}
