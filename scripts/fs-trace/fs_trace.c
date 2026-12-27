// What a program asks the disk about one folder, and on which thread (Mac only, for tests).
//
// Counts attempts, so a look that's refused is in the log as well. It can also play a share that has stopped
// answering. See README.md.
//
//   FS_TRACE=<folder>        what to watch: the folder, everything in it, and the folders above it
//   FS_TRACE_LOG=<file>      where to write it down
//   FS_TRACE_STOP=<file>     while this file exists, whatever asks about the folder waits
//   FS_TRACE_SHARE=1         the system's list says that the folder is a share
//   FS_TRACE_HANDOVER=1      what macOS asks by itself to hand a file over from Finder doesn't wait
#include <dirent.h>
#include <dlfcn.h>
#include <execinfo.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/attr.h>
#include <sys/mount.h>
#include <sys/param.h>
#include <sys/stat.h>
#include <sys/xattr.h>
#include <time.h>
#include <unistd.h>

static const char *folder, *stop;
static size_t length;
static int out = -1;

__attribute__((constructor)) static void begin(void) {
    folder = getenv("FS_TRACE");
    stop = getenv("FS_TRACE_STOP");
    length = folder ? strlen(folder) : 0;
    const char *log = getenv("FS_TRACE_LOG");
    if (log) out = open(log, O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC, 0600);
}

// In the folder, the folder itself, or one it's in.
static int is_watched(const char *path) {
    if (!length || !path || path[0] != '/') return 0;
    size_t n = strlen(path);
    if (n >= length) return !strncmp(path, folder, length) && (path[length] == 0 || path[length] == '/');
    return n > 1 && !strncmp(path, folder, n) && folder[n] == '/';
}

static double now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1e6; }

// AppKit looks at the files of an "open" event before the app hears of it.
static int is_handover(void) {
    if (!getenv("FS_TRACE_HANDOVER") || !pthread_main_np()) return 0;
    void *callers[128];
    Dl_info who;
    int n = backtrace(callers, 128);
    for (int i = 0; i < n; i++) {
        if (!dladdr(callers[i], &who)) continue;
        if (who.dli_fname && strstr(who.dli_fname, ".app/Contents/")) return 0; // the app asks
        if (who.dli_sname && strstr(who.dli_sname, "_handleCoreEvent")) return 1;
    }
    return 0;
}

static void wait_if_stopped(const char *path) {
    if (stop && !strncmp(path, folder, length) && !is_handover())
        while (access(stop, F_OK) == 0) usleep(10000);
}

static void note(const char *what, const char *path, double since) {
    if (out < 0) return;
    char line[PATH_MAX + 96];
    int n = snprintf(line, sizeof line, "%.1f\t%s\t%s\t%.3f\t%s\n", since,
                     pthread_main_np() ? "main" : "other", what, now() - since, path);
    if (n > 0) write(out, line, (size_t)n < sizeof line ? (size_t)n : sizeof line - 1);
}

#define SWAP(old) __attribute__((used, section("__DATA,__interpose"))) \
    static struct { const void *n, *o; } swap_##old = {(const void *)my_##old, (const void *)old}
// Whatever the call says is what the program gets, `errno` as well.
#define TRACED(kind, path, call) \
    if (!is_watched(path)) return call; \
    double since = now(); wait_if_stopped(path); \
    __typeof__(call) answer = call; int error = errno; \
    note(kind, path, since); errno = error; return answer
#include <errno.h>

static int my_open(const char *p, int f, ...) {
    va_list a; va_start(a, f); int m = f & O_CREAT ? va_arg(a, int) : 0; va_end(a);
    TRACED(f & O_DIRECTORY ? "list" : "open", p, open(p, f, m));
}
static int my_stat(const char *p, struct stat *s) { TRACED("stat", p, stat(p, s)); }
static int my_lstat(const char *p, struct stat *s) { TRACED("stat", p, lstat(p, s)); }
static int my_access(const char *p, int m) { TRACED("stat", p, access(p, m)); }
static int my_statfs(const char *p, struct statfs *s) { TRACED("statfs", p, statfs(p, s)); }
static DIR *my_opendir(const char *p) { TRACED("list", p, opendir(p)); }
static char *my_realpath(const char *p, char *r) { TRACED("stat", p, realpath(p, r)); }
static int my_getattrlist(const char *p, void *l, void *b, size_t n, unsigned int o) {
    TRACED("stat", p, getattrlist(p, l, b, n, o));
}
static int my_getattrlistat(int d, const char *p, void *l, void *b, size_t n, unsigned long o) {
    TRACED("stat", p, getattrlistat(d, p, l, b, n, o));
}
static int my_fstatat(int d, const char *p, struct stat *s, int f) { TRACED("stat", p, fstatat(d, p, s, f)); }
static int my_faccessat(int d, const char *p, int m, int f) { TRACED("stat", p, faccessat(d, p, m, f)); }
static ssize_t my_getxattr(const char *p, const char *k, void *b, size_t n, uint32_t at, int o) {
    TRACED("stat", p, getxattr(p, k, b, n, at, o));
}
static ssize_t my_listxattr(const char *p, char *b, size_t n, int o) { TRACED("stat", p, listxattr(p, b, n, o)); }
static ssize_t my_readlink(const char *p, char *b, size_t n) { TRACED("stat", p, readlink(p, b, n)); }
static int my_openat(int d, const char *p, int f, ...) {
    va_list a; va_start(a, f); int m = f & O_CREAT ? va_arg(a, int) : 0; va_end(a);
    TRACED(f & O_DIRECTORY ? "list" : "open", p, openat(d, p, f, m));
}
static int my_getfsstat(struct statfs *b, int size, int mode) {
    int n = getfsstat(b, size, mode);
    if (!length || !getenv("FS_TRACE_SHARE")) return n;
    if (!b) return n + 1;
    if (n >= 0 && (n + 1) * (int)sizeof *b <= size) {
        memset(&b[n], 0, sizeof *b);
        strlcpy(b[n].f_mntonname, folder, sizeof b[n].f_mntonname);
        strlcpy(b[n].f_fstypename, "smbfs", sizeof b[n].f_fstypename);
        n++;
    }
    return n;
}
SWAP(open); SWAP(stat); SWAP(lstat); SWAP(access); SWAP(statfs); SWAP(opendir); SWAP(realpath);
SWAP(getattrlist); SWAP(getattrlistat); SWAP(fstatat); SWAP(faccessat); SWAP(getxattr); SWAP(listxattr);
SWAP(readlink); SWAP(openat); SWAP(getfsstat);
