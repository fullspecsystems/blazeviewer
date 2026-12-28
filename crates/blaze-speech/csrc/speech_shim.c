// The only code that sees whisper.cpp's structs (task #305), compiled against the pinned headers, so
// no struct crosses into Rust by hand: Rust gets an opaque engine, plain numbers and bytes.
//
// It's a DLL of the engine's own (blaze-speech.dll), downloaded with whisper.cpp and ggml, not part of
// the app. The app loads it by its full path and asks bs_interface() for the functions of the one
// interface it knows. So whisper.cpp can change version, and its structures with it, without a new
// Blaze: only a change to the functions below (their arguments or what they mean) takes a new
// BS_INTERFACE, and with it a new Blaze (components-plan.md, 4a).

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "ggml-backend.h"
#include "parakeet.h"
#include "whisper.h"

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#define BS_EXPORT __declspec(dllexport)
#else
#define BS_EXPORT __attribute__((visibility("default")))
#endif

// The interface's number. blaze-speech/src/lib.rs has the same.
#define BS_INTERFACE 1

enum { BS_WHISPER = 0, BS_PARAKEET = 1 };

typedef bool (*bs_abort_fn)(void *);

typedef struct {
    char *text; // raw bytes: a Whisper token can be part of a UTF-8 character
    int len;
    int64_t t0, t1; // centiseconds from the start of the samples
    int word_start;
} bs_token;

typedef struct {
    int kind;
    struct whisper_context *w;
    struct parakeet_context *p;
    bs_token *tokens;
    int n_tokens, cap;
    int only_speech; // bs_set_only_speech
} bs_engine;

static void quiet(enum ggml_log_level level, const char *text, void *user) {
    (void)level, (void)text, (void)user;
}

static int backends_loaded = 0;

// Silero's voice detector, which comes with the engine (blaze-speech/src/lib.rs has the same name as VAD). Whisper
// makes up words where nobody speaks: "We'll see you next time." over 7 s of music, "Thank you." over 10 s of
// silence, and it timed the words after music as if they'd been said during it. With the detector it hears only
// where somebody speaks, and the times are the recording's. But it leaves out singing (Sia's Sunday: 97 words
// without, 4 with), so it's used only when asked (bs_set_only_speech: Settings, "Skip music and silence", never for
// a song). Parakeet doesn't make words up and doesn't need it.
#define BS_VAD_MODEL "ggml-silero-v6.2.0.bin"
static char vad_model[1024];

// Whether the file at `path` (UTF-8, as the app gives every path) can be opened. On Windows fopen takes the ANSI code
// page, so a folder with é or 中 in it (C:\Users\José) wasn't found and the detector was silently left out: Windows
// gets the path as UTF-16, the way whisper.cpp opens its files.
static int readable(const char *path) {
#ifdef _WIN32
    wchar_t wide[1024];
    if (MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, path, -1, wide, 1024) == 0) return 0;
    FILE *f = _wfopen(wide, L"rb");
#else
    FILE *f = fopen(path, "rb");
#endif
    if (!f) return 0;
    fclose(f);
    return 1;
}

// The folder the backends came from, for a graphics-card part that arrives later (gpu_backend_if_new).
static char backend_dir[1024];

// Load ggml's backends (the CPU variants, and a GPU one if built) from `dir`, or from beside the
// program when NULL. Once per process; later calls do nothing. The voice detector is looked for in `dir`, too.
static void bs_load_backends(const char *dir) {
    if (backends_loaded) return;
    backends_loaded = 1;
    whisper_log_set(quiet, NULL);
    parakeet_log_set(quiet, NULL);
    if (dir && dir[0]) {
        ggml_backend_load_all_from_path(dir);
        size_t len = strlen(dir);
        if (len < sizeof backend_dir) memcpy(backend_dir, dir, len + 1);
        if (len + 1 + sizeof BS_VAD_MODEL < sizeof vad_model) {
            memcpy(vad_model, dir, len);
            vad_model[len] = '/';
            memcpy(vad_model + len + 1, BS_VAD_MODEL, sizeof BS_VAD_MODEL);
            if (!readable(vad_model)) vad_model[0] = 0;
        }
    } else {
        ggml_backend_load_all();
    }
}

static void load_backends(void) { bs_load_backends(NULL); }

static void clear_tokens(bs_engine *e) {
    for (int i = 0; i < e->n_tokens; i++) free(e->tokens[i].text);
    e->n_tokens = 0;
}

static void push_token(bs_engine *e, const char *text, int64_t t0, int64_t t1, int word_start) {
    if (e->n_tokens == e->cap) {
        int cap = e->cap ? e->cap * 2 : 256;
        bs_token *grown = realloc(e->tokens, sizeof(bs_token) * cap);
        if (!grown) return;
        e->tokens = grown;
        e->cap = cap;
    }
    int len = (int)strlen(text);
    char *copy = malloc(len + 1);
    if (!copy) return;
    memcpy(copy, text, len + 1);
    e->tokens[e->n_tokens++] = (bs_token){copy, len, t0, t1, word_start};
}

// The graphics device to use, as whisper.cpp and Parakeet count them (graphics cards and integrated
// graphics together, in ggml's order): the first card, else the first integrated one. ggml can list
// integrated graphics first, and whisper.cpp's default, 0, then took it over the card: on a PC with
// an RTX 5090 that made Whisper turbo 50 times slower than on the card (27 s for 30 s of speech, not 0.56 s).
static int best_gpu(void) {
    int n = 0, integrated = -1;
    for (size_t i = 0; i < ggml_backend_dev_count(); i++) {
        enum ggml_backend_dev_type type = ggml_backend_dev_type(ggml_backend_dev_get(i));
        if (type == GGML_BACKEND_DEVICE_TYPE_GPU) return n;
        if (type == GGML_BACKEND_DEVICE_TYPE_IGPU) {
            if (integrated < 0) integrated = n;
            n++;
        }
    }
    return integrated < 0 ? 0 : integrated;
}

// The graphics-card part downloaded after the backends were loaded: Parakeet transcribed first, then Whisper Turbo came
// with ggml-vulkan.dll. Loaded once, when a model asks for the card and no Vulkan backend is there yet, so it's used
// without a restart (it took 11 s for 30 s of speech on the processor, half a second on the card). Only this one file:
// loading the whole folder again would register the processor's backends twice.
static void gpu_backend_if_new(void) {
#if defined(_WIN32)
    const char *name = "ggml-vulkan.dll";
#elif defined(__APPLE__)
    const char *name = NULL; // Metal is built in there
#else
    const char *name = "libggml-vulkan.so";
#endif
    static int tried = 0;
    if (!name || tried || !backend_dir[0] || ggml_backend_reg_by_name("Vulkan")) return;
    char file[1100];
    snprintf(file, sizeof file, "%s/%s", backend_dir, name);
    if (!readable(file)) return; // not here yet: asked again next time
    tried = 1;
#if defined(_WIN32)
    // Not ggml_backend_load(): it makes its path with fs::path(const char *), which takes the bytes in the ANSI code page,
    // so the UTF-8 path of a folder like C:\Users\José missed and the card went unused until the next start (ggml's
    // folder load at the start uses u8path). Loaded by its wide name instead, and registered as ggml does it.
    wchar_t wide[1100];
    if (MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, file, -1, wide, 1100) == 0) return;
    for (wchar_t *c = wide; *c; c++)
        if (*c == L'/') *c = L'\\'; // LoadLibrary wants backslashes
    UINT mode = SetErrorMode(SEM_FAILCRITICALERRORS);
    SetErrorMode(mode | SEM_FAILCRITICALERRORS);
    // Its full path. Its own DLLs (ggml-base, the C++ runtime, vulkan-1) come from its folder, the program's and System32,
    // never the current folder or PATH. DLL_LOAD_DIR refuses a path that isn't full.
    HMODULE lib = LoadLibraryExW(wide, NULL, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    SetErrorMode(mode);
    if (!lib) return;
    typedef int (*score_fn)(void);
    typedef ggml_backend_reg_t (*init_fn)(void);
    score_fn score = (score_fn)(void *)GetProcAddress(lib, "ggml_backend_score");
    init_fn init = (init_fn)(void *)GetProcAddress(lib, "ggml_backend_init");
    ggml_backend_reg_t reg = (!init || (score && score() == 0)) ? NULL : init();
    if (!reg) {
        FreeLibrary(lib);
        return;
    }
    ggml_backend_register(reg); // stays loaded for the life of the process, like the backends loaded at the start
#else
    ggml_backend_load(file);
#endif
}

static void *bs_open(const char *path, int kind, int use_gpu) {
    load_backends();
    if (use_gpu) gpu_backend_if_new();
    bs_engine *e = calloc(1, sizeof(bs_engine));
    if (!e) return NULL;
    e->kind = kind;
    if (kind == BS_WHISPER) {
        struct whisper_context_params cp = whisper_context_default_params();
        cp.use_gpu = use_gpu != 0;
        cp.gpu_device = best_gpu();
        e->w = whisper_init_from_file_with_params(path, cp);
    } else {
        struct parakeet_context_params cp = parakeet_context_default_params();
        cp.use_gpu = use_gpu != 0;
        cp.gpu_device = best_gpu();
        e->p = parakeet_init_from_file_with_params(path, cp);
    }
    if (!e->w && !e->p) {
        free(e);
        return NULL;
    }
    return e;
}

static void bs_close(void *engine) {
    bs_engine *e = engine;
    if (!e) return;
    clear_tokens(e);
    free(e->tokens);
    if (e->w) whisper_free(e->w);
    if (e->p) parakeet_free(e->p);
    free(e);
}

// Whether the model knows more than one language (Parakeet v3 tells by itself, without being asked).
static int bs_multilingual(void *engine) {
    bs_engine *e = engine;
    return e->w ? whisper_is_multilingual(e->w) : 0;
}

// The language spoken, for a multilingual Whisper: its code into `code`, how sure into `p`. -1 if not.
static int bs_detect(void *engine, const float *samples, int n, int threads, char *code, int code_len, float *p) {
    bs_engine *e = engine;
    if (!e->w || !whisper_is_multilingual(e->w) || code_len < 1) return -1;
    if (whisper_pcm_to_mel(e->w, samples, n, threads) != 0) return -1;
    int max = whisper_lang_max_id();
    float *probs = calloc(max + 1, sizeof(float));
    if (!probs) return -1;
    int id = whisper_lang_auto_detect(e->w, 0, threads, probs);
    if (id >= 0) {
        const char *s = whisper_lang_str(id);
        strncpy(code, s ? s : "", code_len - 1);
        code[code_len - 1] = 0;
        *p = probs[id];
    }
    free(probs);
    return id;
}

// Transcribe `samples` (16 kHz mono) in `language` ("" lets the model decide). 0 when done, 1 when
// stopped by `stop`, negative on failure. The tokens are then read with bs_n_tokens and bs_token.
static int bs_run(void *engine, const float *samples, int n, const char *language, const char *prompt, int threads,
           bs_abort_fn stop, void *stop_data) {
    bs_engine *e = engine;
    clear_tokens(e);
    if (e->w) {
        // Beam search, as whisper-cli does by default and as the plan measured: greedy decoding falls back
        // to retries at higher temperatures on repetitive speech, which took 44 s instead of 10 s for
        // one 30 s piece with Turbo on 8 threads.
        struct whisper_full_params fp = whisper_full_default_params(WHISPER_SAMPLING_BEAM_SEARCH);
        fp.beam_search.beam_size = 5;
        fp.n_threads = threads;
        fp.print_progress = false;
        fp.print_realtime = false;
        fp.print_timestamps = false;
        fp.print_special = false;
        fp.no_context = true; // each piece stands alone: a wrong guess mustn't carry into the next
        fp.token_timestamps = true;
        fp.language = (language && language[0]) ? language : "auto";
        // Names the recording's tags give (title, artist), so they're spelled as written. Whisper only.
        if (prompt && prompt[0]) fp.initial_prompt = prompt;
        fp.abort_callback = stop;
        fp.abort_callback_user_data = stop_data;
        // Only where somebody speaks, when asked (above). whisper_full_get_token_t0/t1 give the recording's times then.
        if (e->only_speech && vad_model[0]) {
            fp.vad = true;
            fp.vad_model_path = vad_model;
            // The default 30 ms around speech cut off a "Hey," that came out of music; 200 ms kept it, 400 ms
            // timed it as Parakeet does (17.5 s against 17.3 s) and still heard nothing in music or silence.
            fp.vad_params.speech_pad_ms = 400;
            // The default threshold (0.5) stays: over five minutes of a workout with music under the voices, it kept
            // as many words as no detector did (703 to 712, within what changes from run to run), a quiet "I'm burning
            // already" from the back included. 0.35 and 0.25 made no difference there, and none heard music or silence.
        }
        int r = whisper_full(e->w, fp, samples, n);
        if (stop && stop(stop_data)) return 1;
        if (r != 0) return -1;
        whisper_token eot = whisper_token_eot(e->w);
        int segments = whisper_full_n_segments(e->w);
        for (int s = 0; s < segments; s++) {
            int tokens = whisper_full_n_tokens(e->w, s);
            for (int t = 0; t < tokens; t++) {
                if (whisper_full_get_token_id(e->w, s, t) >= eot) continue; // special and time tokens
                const char *text = whisper_full_get_token_text(e->w, s, t);
                if (!text || !text[0]) continue;
                push_token(e, text, whisper_full_get_token_t0(e->w, s, t), whisper_full_get_token_t1(e->w, s, t),
                           text[0] == ' ');
            }
        }
        return 0;
    }
    struct parakeet_full_params fp = parakeet_full_default_params(PARAKEET_SAMPLING_GREEDY);
    fp.n_threads = threads;
    fp.no_context = true;
    fp.abort_callback = stop;
    fp.abort_callback_user_data = stop_data;
    int r = parakeet_full(e->p, fp, samples, n);
    if (stop && stop(stop_data)) return 1;
    if (r != 0) return -1;
    char text[256];
    int segments = parakeet_full_n_segments(e->p);
    for (int s = 0; s < segments; s++) {
        int tokens = parakeet_full_n_tokens(e->p, s);
        for (int t = 0; t < tokens; t++) {
            parakeet_token_data d = parakeet_full_get_token_data(e->p, s, t);
            const char *piece = parakeet_token_to_str(e->p, d.id);
            if (!piece) continue;
            // Not the first piece: a word's mark becomes the space before it, as Whisper gives.
            parakeet_token_to_text(piece, false, text, sizeof text);
            if (!text[0]) continue;
            push_token(e, text, d.t0, d.t1, d.is_word_start || text[0] == ' ');
        }
    }
    return 0;
}

static int bs_n_tokens(void *engine) { return ((bs_engine *)engine)->n_tokens; }

// Token `i`: its bytes (not NUL-ended) and length, its times, and whether a word starts with it.
static const char *bs_token_at(void *engine, int i, int *len, int64_t *t0, int64_t *t1, int *word_start) {
    bs_engine *e = engine;
    if (i < 0 || i >= e->n_tokens) return NULL;
    bs_token *t = &e->tokens[i];
    *len = t->len;
    *t0 = t->t0;
    *t1 = t->t1;
    *word_start = t->word_start;
    return t->text;
}

// What whisper.cpp this is, for the Details of a transcript and for diagnostics.
static const char *bs_engine_version(void) {
    const char *v = whisper_version();
    return v ? v : "";
}

// Whisper hears only where somebody speaks (nonzero), from the next bs_run on, when the voice detector came with the
// engine. Off when an engine opens. Parakeet ignores it.
static void bs_set_only_speech(void *engine, int on) { ((bs_engine *)engine)->only_speech = on != 0; }

// The functions, in an order that never changes for one BS_INTERFACE. `size` lets a caller tell a
// table that grew at the end from one that didn't.
typedef struct {
    uint32_t interface;
    uint32_t size;
    const char *(*engine_version)(void);
    void (*load_backends)(const char *dir);
    void *(*open)(const char *path, int kind, int use_gpu);
    void (*close)(void *engine);
    int (*multilingual)(void *engine);
    int (*detect)(void *engine, const float *samples, int n, int threads, char *code, int code_len, float *p);
    int (*run)(void *engine, const float *samples, int n, const char *language, const char *prompt, int threads,
               bs_abort_fn stop, void *stop_data);
    int (*n_tokens)(void *engine);
    const char *(*token_at)(void *engine, int i, int *len, int64_t *t0, int64_t *t1, int *word_start);
    // Added after the first engines (speech-1.9.6-x64-1 and -2 end before it): the app calls it only when `size`
    // reaches it, so neither the interface nor an older engine changes.
    void (*set_only_speech)(void *engine, int on);
} bs_api;

static const bs_api API = {
    BS_INTERFACE,    sizeof(bs_api), bs_engine_version, bs_load_backends, bs_open,
    bs_close,        bs_multilingual, bs_detect,       bs_run,           bs_n_tokens,
    bs_token_at,     bs_set_only_speech,
};

// The table for interface `wanted`, or NULL when this engine doesn't have it: the app then says the
// engine needs updating, and loads nothing else from it.
BS_EXPORT const bs_api *bs_interface(uint32_t wanted) { return wanted == BS_INTERFACE ? &API : NULL; }
