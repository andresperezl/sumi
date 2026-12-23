// glibc 2.38 gave fmod a new symbol version; defining fmod here binds every call to the 2.2.5 one, so the
// release binary runs on glibc 2.36.
#include <features.h>
#if defined(__x86_64__) && defined(__GLIBC__)
double sumi_fmod_2_2_5(double, double);
__asm__(".symver sumi_fmod_2_2_5, fmod@GLIBC_2.2.5");
__attribute__((visibility("hidden"))) double fmod(double x, double y) { return sumi_fmod_2_2_5(x, y); }
#endif
