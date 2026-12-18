/* jconfig.h for blaze-jpegli uses libjpeg-turbo's jconfig.h.in (8ecba36) filled in the way libjxl's
 * lib/jpegli.cmake does with JPEGLI_LIBJPEG_LIBRARY_SOVERSION 8 (libjpeg 8 API, 8-bit samples,
 * in-memory source/destination managers). Written by hand: there is no CMake step here. */

#define JPEG_LIB_VERSION  80

#define LIBJPEG_TURBO_VERSION  2.1.5.1

#define LIBJPEG_TURBO_VERSION_NUMBER  2001005

/* #undef C_ARITH_CODING_SUPPORTED */

/* #undef D_ARITH_CODING_SUPPORTED */

#define MEM_SRCDST_SUPPORTED  1

/* #undef WITH_SIMD */

#define BITS_IN_JSAMPLE  8      /* use 8 or 12 */

/* #undef RIGHT_SHIFT_IS_UNSIGNED */
