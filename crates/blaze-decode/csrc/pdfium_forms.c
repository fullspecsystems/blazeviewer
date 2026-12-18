// Read-only AcroForm appearance pass. Use the pinned headers for the callback
// layout. No JS platform, actions, editing, focus, timer or network callbacks.
#include <fpdf_formfill.h>

typedef struct {
    FPDF_FORMFILLINFO info;
    FPDF_PAGE page;
    int index;
} FormView;

static FPDF_PAGE get_page(FPDF_FORMFILLINFO *info, FPDF_DOCUMENT doc, int index) {
    FormView *view = (FormView *)info;
    return index == view->index ? view->page : NULL;
}

// The required v1 callbacks have no work to do on a static bitmap.
static void invalidate(FPDF_FORMFILLINFO *i, FPDF_PAGE p, double l, double t,
                       double r, double b) {}
static void cursor(FPDF_FORMFILLINFO *i, int type) {}
static int set_timer(FPDF_FORMFILLINFO *i, int ms, TimerCallback cb) { return 0; }
static void kill_timer(FPDF_FORMFILLINFO *i, int id) {}
static FPDF_SYSTEMTIME local_time(FPDF_FORMFILLINFO *i) { return (FPDF_SYSTEMTIME){0}; }
static int rotation(FPDF_FORMFILLINFO *i, FPDF_PAGE p) { return 0; }
static void action(FPDF_FORMFILLINFO *i, FPDF_BYTESTRING name) {}

void blaze_pdf_draw_widgets(FPDF_DOCUMENT doc, FPDF_PAGE page, int index,
                            FPDF_BITMAP bitmap, int x, int y, int width, int height) {
    if (FPDF_GetFormType(doc) != FORMTYPE_ACRO_FORM)
        return;
    FormView view = {
        .info = {
            .version = 1,
            .FFI_Invalidate = invalidate,
            .FFI_SetCursor = cursor,
            .FFI_SetTimer = set_timer,
            .FFI_KillTimer = kill_timer,
            .FFI_GetLocalTime = local_time,
            .FFI_GetPage = get_page,
            .FFI_GetRotation = rotation,
            .FFI_ExecuteNamedAction = action,
        },
        .page = page,
        .index = index,
    };
    FPDF_FORMHANDLE form = FPDFDOC_InitFormFillEnvironment(doc, &view.info);
    if (!form)
        return;
    FORM_OnAfterLoadPage(page, form);
    FPDF_FFLDraw(form, bitmap, page, x, y, width, height, 0, FPDF_REVERSE_BYTE_ORDER);
    FORM_OnBeforeClosePage(page, form);
    FPDFDOC_ExitFormFillEnvironment(form);
}
