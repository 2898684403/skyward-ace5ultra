#include <string.h>
#include <dlfcn.h>
typedef int (*get_t)(const char*, char*);
int __system_property_get(const char* name, char* value) {
    static get_t real;
    if (!real) real = (get_t)dlsym(RTLD_NEXT, "__system_property_get");
    int n = real(name, value);
    if (n > 0 && strcmp(name, "ro.bootmode") == 0) {
        strcpy(value, "normal");
        n = 6;
    }
    return n;
}
