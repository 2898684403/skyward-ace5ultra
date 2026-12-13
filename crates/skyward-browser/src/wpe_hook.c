#define RTLD_NEXT ((void *)-1L)

extern void *dlsym(void *handle, const char *symbol);

static int str_eq(const char *a, const char *b) {
    if (!a || !b) return 0;
    while (*a && *a == *b) {
        a++;
        b++;
    }
    return *a == *b;
}

static int starts_with(const char *s, const char *prefix) {
    if (!s || !prefix) return 0;
    while (*prefix) {
        if (*s++ != *prefix++) return 0;
    }
    return 1;
}

static int allowed_uri(const char *uri) {
    return starts_with(uri, "http://") || starts_with(uri, "https://") || starts_with(uri, "aera://");
}

typedef int (*decide_fn)(void *view, void *decision, int type, void *user_data);

static decide_fn orig_decide = 0;
static void *(*p_nav_get_action)(void *) = 0;
static void *(*p_act_get_req)(void *) = 0;
static const char *(*p_req_get_uri)(void *) = 0;
static void (*p_load_uri)(void *, const char *) = 0;
static void (*p_policy_ignore)(void *) = 0;
static void (*p_policy_download)(void *) = 0;
static int (*p_resp_mime_ok)(void *) = 0;
static unsigned long (*p_g_signal_connect_data)(void *, const char *, void *, void *, void *, int) = 0;

static void init_syms(void) {
    if (p_policy_ignore) return;
    p_nav_get_action = dlsym(RTLD_NEXT, "webkit_navigation_policy_decision_get_navigation_action");
    p_act_get_req = dlsym(RTLD_NEXT, "webkit_navigation_action_get_request");
    p_req_get_uri = dlsym(RTLD_NEXT, "webkit_uri_request_get_uri");
    p_load_uri = dlsym(RTLD_NEXT, "webkit_web_view_load_uri");
    p_policy_ignore = dlsym(RTLD_NEXT, "webkit_policy_decision_ignore");
    p_policy_download = dlsym(RTLD_NEXT, "webkit_policy_decision_download");
    p_resp_mime_ok = dlsym(RTLD_NEXT, "webkit_response_policy_decision_is_mime_type_supported");
}

static int hook_decide_policy(void *view, void *decision, int type, void *user_data) {
    init_syms();
    /* Redirect target="_blank" / window.open navigations into the single viewport. */
    if (type == 1 && p_nav_get_action && p_act_get_req && p_req_get_uri && p_load_uri && p_policy_ignore) {
        void *act = p_nav_get_action(decision);
        void *req = act ? p_act_get_req(act) : 0;
        const char *uri = req ? p_req_get_uri(req) : 0;
        if (uri && allowed_uri(uri)) {
            p_load_uri(view, uri);
        }
        p_policy_ignore(decision);
        return 1;
    }
    /* Download non-renderable binary responses (e.g. .zip, .img, .apk) even without Content-Disposition. */
    if (type == 2 && p_resp_mime_ok && p_policy_download) {
        if (!p_resp_mime_ok(decision)) {
            p_policy_download(decision);
            return 1;
        }
    }
    return orig_decide ? orig_decide(view, decision, type, user_data) : 0;
}

unsigned long g_signal_connect_data(
    void *instance,
    const char *detailed_signal,
    void *c_handler,
    void *data,
    void *destroy_data,
    int connect_flags
) {
    if (!p_g_signal_connect_data) {
        p_g_signal_connect_data = dlsym(RTLD_NEXT, "g_signal_connect_data");
    }
    if (!p_g_signal_connect_data) return 0;
    if (str_eq(detailed_signal, "decide-policy") && c_handler && c_handler != (void *)hook_decide_policy) {
        orig_decide = (decide_fn)c_handler;
        c_handler = (void *)hook_decide_policy;
    }
    return p_g_signal_connect_data(instance, detailed_signal, c_handler, data, destroy_data, connect_flags);
}

#define PORTRAIT_WIDTH 1080
#define PORTRAIT_HEIGHT 2100
#define DESKTOP_SCALE 1.5

typedef struct {
    const char *filename;
    void *base;
    const char *symbol;
    void *address;
} DlInfo;
extern int dladdr(const void *, DlInfo *);

static int from_worker(const void *caller) {
    DlInfo info;
    if (!dladdr(caller, &info) || !info.filename) return 0;
    const char *basename = info.filename;
    for (const char *cursor = basename; *cursor; ++cursor) {
        if (*cursor == '/') basename = cursor + 1;
    }
    return str_eq(basename, "aera-browser-worker");
}

#define WORKER_CALL from_worker(__builtin_return_address(0))

void webkit_settings_set_user_agent(void *settings, const char *agent) {
    void (*set)(void *, const char *) = dlsym(RTLD_NEXT, "webkit_settings_set_user_agent");
    if (WORKER_CALL) {
        agent = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
    }
    set(settings, agent);
}

void wpe_toplevel_scale_changed(void *toplevel, double scale) {
    void (*changed)(void *, double) = dlsym(RTLD_NEXT, "wpe_toplevel_scale_changed");
    changed(toplevel, WORKER_CALL ? DESKTOP_SCALE : scale);
}

int wpe_toplevel_resize(void *toplevel, int width, int height) {
    int (*resize)(void *, int, int) = dlsym(RTLD_NEXT, "wpe_toplevel_resize");
    if (WORKER_CALL) {
        width = PORTRAIT_HEIGHT / DESKTOP_SCALE;
        height = PORTRAIT_WIDTH / DESKTOP_SCALE;
    }
    return resize(toplevel, width, height);
}

static void desktop_touch(double *x, double *y) {
    double original_x = *x;
    *x = *y * 2;
    *y = 719 - original_x * 2;
}

void *wpe_event_touch_new(int type, void *view, int source, unsigned time, unsigned modifiers,
                         unsigned sequence, double x, double y) {
    void *(*create)(int, void *, int, unsigned, unsigned, unsigned, double, double) =
        dlsym(RTLD_NEXT, "wpe_event_touch_new");
    if (WORKER_CALL) desktop_touch(&x, &y);
    return create(type, view, source, time, modifiers, sequence, x, y);
}

static void rotate_pixels(unsigned *dest, const unsigned *source, unsigned pitch) {
    for (unsigned row = 0; row < PORTRAIT_HEIGHT; row += 16) {
        for (unsigned col = 0; col < PORTRAIT_WIDTH; col += 16) {
            for (unsigned yy = row; yy < row + 16 && yy < PORTRAIT_HEIGHT; ++yy) {
                for (unsigned xx = col; xx < col + 16 && xx < PORTRAIT_WIDTH; ++xx) {
                    dest[yy * PORTRAIT_WIDTH + xx] = source[(PORTRAIT_WIDTH - 1 - xx) * pitch + yy];
                }
            }
        }
    }
}

static void *portrait_bytes(void *bytes, unsigned width, unsigned height, unsigned stride) {
    static unsigned pixels[PORTRAIT_WIDTH * PORTRAIT_HEIGHT];
    static void *portrait;
    const void *(*get)(void *, unsigned long *) = dlsym(RTLD_NEXT, "g_bytes_get_data");
    void *(*wrap)(const void *, unsigned long) = dlsym(RTLD_NEXT, "g_bytes_new_static");
    unsigned long length = 0;
    if (!bytes || width != PORTRAIT_HEIGHT || height != PORTRAIT_WIDTH || stride % 4 || stride < width * 4) return bytes;
    const unsigned *source = get(bytes, &length);
    if (!source || length < (unsigned long)stride * height) return bytes;
    rotate_pixels(pixels, source, stride / 4);
    if (!portrait) portrait = wrap(pixels, sizeof(pixels));
    return portrait;
}

#define DIMENSION_HOOK(name, physical, packed) \
    unsigned name(void *object) { \
        unsigned (*get)(void *) = dlsym(RTLD_NEXT, #name); \
        unsigned value = get(object); \
        return WORKER_CALL && value == (physical) ? (packed) : value; \
    }

DIMENSION_HOOK(wpe_buffer_get_width, PORTRAIT_HEIGHT, PORTRAIT_WIDTH)
DIMENSION_HOOK(wpe_buffer_get_height, PORTRAIT_WIDTH, PORTRAIT_HEIGHT)
DIMENSION_HOOK(webkit_image_get_width, PORTRAIT_HEIGHT, PORTRAIT_WIDTH)
DIMENSION_HOOK(webkit_image_get_height, PORTRAIT_WIDTH, PORTRAIT_HEIGHT)

#define FRAME_HOOK(name, width_fn, height_fn, stride_fn) \
    void *name(void *object) { \
        void *(*get)(void *) = dlsym(RTLD_NEXT, #name); \
        void *bytes = get(object); \
        if (!WORKER_CALL) return bytes; \
        unsigned (*width)(void *) = dlsym(RTLD_NEXT, #width_fn); \
        unsigned (*height)(void *) = dlsym(RTLD_NEXT, #height_fn); \
        unsigned (*stride)(void *) = dlsym(RTLD_NEXT, #stride_fn); \
        return portrait_bytes(bytes, width(object), height(object), stride(object)); \
    } \
    unsigned stride_fn(void *object) { \
        unsigned (*get)(void *) = dlsym(RTLD_NEXT, #stride_fn); \
        unsigned stride = get(object); \
        return WORKER_CALL && stride >= PORTRAIT_HEIGHT * 4 ? PORTRAIT_WIDTH * 4 : stride; \
    }

FRAME_HOOK(wpe_buffer_shm_get_data, wpe_buffer_get_width, wpe_buffer_get_height, wpe_buffer_shm_get_stride)
FRAME_HOOK(webkit_image_as_bytes, webkit_image_get_width, webkit_image_get_height, webkit_image_get_stride)
