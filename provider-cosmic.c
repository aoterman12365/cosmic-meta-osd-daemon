/* COSMIC workspace/toplevel provider for cosmic-meta-osd.
 * Streams ext-workspace-v1 + ext-foreign-toplevel-list-v1 +
 * cosmic-toplevel-info-unstable-v1 state on a background connection. */
#define _GNU_SOURCE
#include "provider.h"

#include <errno.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/eventfd.h>
#include <sys/mman.h>
#include <fcntl.h>
#include <time.h>
#include <unistd.h>

#include <wayland-client.h>
#include "ext-workspace-v1-client-protocol.h"
#include "ext-foreign-toplevel-list-v1-client-protocol.h"
#include "cosmic-toplevel-info-unstable-v1-client-protocol.h"

struct cosmic_state;

struct ws {
    struct cosmic_state *st;
    struct ext_workspace_handle_v1 *handle;
    char *name;
    char *id;
    uint32_t state_bits;
    bool removed;
    uint32_t coords[8];
    size_t ncoords;
};

struct tl {
    struct cosmic_state *st;
    struct ext_foreign_toplevel_handle_v1 *foreign;
    struct zcosmic_toplevel_handle_v1 *cosmic;
    char *title;
    char *app_id;
    char *identifier;
    bool closed;
    int done_count;
    bool got_cosmic_state;
    bool maximized, minimized, activated, fullscreen, sticky;
    struct ext_workspace_handle_v1 *workspaces[8];
    size_t nworkspaces;
};

struct cosmic_state {
    struct wl_display *display;
    struct wl_registry *registry;
    struct wl_compositor *compositor;
    struct wl_shm *shm;
    struct ext_workspace_manager_v1 *ws_manager;
    struct ext_foreign_toplevel_list_v1 *toplevel_list;
    struct zcosmic_toplevel_info_v1 *toplevel_info;
    struct ws **wss;
    size_t nws, capws;
    struct tl **tls;
    size_t ntl, captl;
    bool ws_done;
    bool dirty;

    pthread_mutex_t mu;
    pthread_cond_t cv;
    bool ready;
    OsdSnapshot cached;
    int wake_fd;
};

static struct cosmic_state *g_cosmic;

static char *xstrdup(const char *s) { return s ? strdup(s) : strdup(""); }
static void set_str(char **dst, const char *src) {
    free(*dst);
    *dst = xstrdup(src);
}

static void ws_state_apply(struct ws *w, uint32_t state) {
    w->state_bits = state;
    w->st->dirty = true;
}
static void ws_id(void *data, struct ext_workspace_handle_v1 *h, const char *id) {
    struct ws *w = data; (void)h; set_str(&w->id, id);
}
static void ws_name(void *data, struct ext_workspace_handle_v1 *h, const char *name) {
    struct ws *w = data; (void)h; set_str(&w->name, name); w->st->dirty = true;
}
static void ws_coordinates(void *data, struct ext_workspace_handle_v1 *h, struct wl_array *arr) {
    struct ws *w = data; (void)h;
    w->ncoords = 0;
    uint32_t *p;
    wl_array_for_each(p, arr) {
        if (w->ncoords < 8) w->coords[w->ncoords++] = *p;
    }
    w->st->dirty = true;
}
static void ws_state_event(void *data, struct ext_workspace_handle_v1 *h, uint32_t state) {
    struct ws *w = data; (void)h; ws_state_apply(w, state);
}
static void ws_caps(void *data, struct ext_workspace_handle_v1 *h, uint32_t caps) {
    (void)data; (void)h; (void)caps;
}
static void ws_removed(void *data, struct ext_workspace_handle_v1 *h) {
    struct ws *w = data; (void)h; w->removed = true; w->st->dirty = true;
}
static const struct ext_workspace_handle_v1_listener ws_listener = {
    .id = ws_id, .name = ws_name, .coordinates = ws_coordinates,
    .state = ws_state_event, .capabilities = ws_caps, .removed = ws_removed,
};

static void wsm_group(void *data, struct ext_workspace_manager_v1 *m, struct ext_workspace_group_handle_v1 *g) {
    (void)data; (void)m; (void)g;
}
static void wsm_workspace(void *data, struct ext_workspace_manager_v1 *m, struct ext_workspace_handle_v1 *h) {
    struct cosmic_state *st = data; (void)m;
    struct ws *w = calloc(1, sizeof(*w));
    w->st = st; w->handle = h;
    w->id = xstrdup(""); w->name = xstrdup("");
    if (st->nws == st->capws) {
        st->capws = st->capws ? st->capws * 2 : 8;
        st->wss = realloc(st->wss, st->capws * sizeof(*st->wss));
    }
    st->wss[st->nws++] = w;
    ext_workspace_handle_v1_add_listener(h, &ws_listener, w);
    st->dirty = true;
}
static void wsm_done(void *data, struct ext_workspace_manager_v1 *m) {
    struct cosmic_state *st = data; (void)m;
    st->ws_done = true;
    st->dirty = true;
    ext_workspace_manager_v1_commit(m);
}
static void wsm_finished(void *data, struct ext_workspace_manager_v1 *m) {
    (void)data; (void)m;
}
static const struct ext_workspace_manager_v1_listener wsm_listener = {
    .workspace_group = wsm_group, .workspace = wsm_workspace,
    .done = wsm_done, .finished = wsm_finished,
};

static void tl_state(void *data, struct zcosmic_toplevel_handle_v1 *h, struct wl_array *arr) {
    struct tl *t = data; (void)h;
    t->got_cosmic_state = true;
    t->maximized = t->minimized = t->activated = t->fullscreen = t->sticky = false;
    uint32_t *p;
    wl_array_for_each(p, arr) {
        switch (*p) {
            case 0: t->maximized = true; break;
            case 1: t->minimized = true; break;
            case 2: t->activated = true; break;
            case 3: t->fullscreen = true; break;
            case 4: t->sticky = true; break;
        }
    }
    t->st->dirty = true;
}
static void tl_ext_ws_enter(void *data, struct zcosmic_toplevel_handle_v1 *h, struct ext_workspace_handle_v1 *workspace) {
    struct tl *t = data; (void)h;
    for (size_t i = 0; i < t->nworkspaces; i++) if (t->workspaces[i] == workspace) return;
    if (t->nworkspaces < 8) t->workspaces[t->nworkspaces++] = workspace;
    t->st->dirty = true;
}
static void tl_ext_ws_leave(void *data, struct zcosmic_toplevel_handle_v1 *h, struct ext_workspace_handle_v1 *workspace) {
    struct tl *t = data; (void)h;
    for (size_t i = 0; i < t->nworkspaces; i++) {
        if (t->workspaces[i] == workspace) {
            t->workspaces[i] = t->workspaces[--t->nworkspaces];
            t->st->dirty = true;
            return;
        }
    }
}
static void tl_closed_handle(void *data, struct zcosmic_toplevel_handle_v1 *h) {
    (void)data; (void)h;
}
static void tl_done_handle(void *data, struct zcosmic_toplevel_handle_v1 *h) {
    (void)data; (void)h;
}
static void tl_title_handle(void *data, struct zcosmic_toplevel_handle_v1 *h, const char *title) {
    (void)data; (void)h; (void)title;
}
static void tl_appid_handle(void *data, struct zcosmic_toplevel_handle_v1 *h, const char *app_id) {
    (void)data; (void)h; (void)app_id;
}
static void tl_output_enter(void *data, struct zcosmic_toplevel_handle_v1 *h, struct wl_output *o) {
    (void)data; (void)h; (void)o;
}
static void tl_output_leave(void *data, struct zcosmic_toplevel_handle_v1 *h, struct wl_output *o) {
    (void)data; (void)h; (void)o;
}
static void tl_ws_enter_legacy(void *data, struct zcosmic_toplevel_handle_v1 *h, struct zcosmic_workspace_handle_v1 *w) {
    (void)data; (void)h; (void)w;
}
static void tl_ws_leave_legacy(void *data, struct zcosmic_toplevel_handle_v1 *h, struct zcosmic_workspace_handle_v1 *w) {
    (void)data; (void)h; (void)w;
}
static void tl_geometry(void *data, struct zcosmic_toplevel_handle_v1 *h, struct wl_output *o, int32_t x, int32_t y, int32_t width, int32_t height) {
    (void)data; (void)h; (void)o; (void)x; (void)y; (void)width; (void)height;
}
static const struct zcosmic_toplevel_handle_v1_listener cosmic_tl_listener = {
    .closed = tl_closed_handle,
    .done = tl_done_handle,
    .title = tl_title_handle,
    .app_id = tl_appid_handle,
    .output_enter = tl_output_enter,
    .output_leave = tl_output_leave,
    .workspace_enter = tl_ws_enter_legacy,
    .workspace_leave = tl_ws_leave_legacy,
    .state = tl_state,
    .geometry = tl_geometry,
    .ext_workspace_enter = tl_ext_ws_enter,
    .ext_workspace_leave = tl_ext_ws_leave,
};

static void ftl_handle_closed(void *data, struct ext_foreign_toplevel_handle_v1 *h) {
    struct tl *t = data; (void)h; t->closed = true; t->st->dirty = true;
}
static void ftl_handle_done(void *data, struct ext_foreign_toplevel_handle_v1 *h) {
    struct tl *t = data; (void)h;
    t->done_count++;
    t->st->dirty = true;
}
static void ftl_handle_title(void *data, struct ext_foreign_toplevel_handle_v1 *h, const char *title) {
    struct tl *t = data; (void)h; set_str(&t->title, title); t->st->dirty = true;
}
static void ftl_handle_appid(void *data, struct ext_foreign_toplevel_handle_v1 *h, const char *app_id) {
    struct tl *t = data; (void)h; set_str(&t->app_id, app_id); t->st->dirty = true;
}
static void ftl_handle_identifier(void *data, struct ext_foreign_toplevel_handle_v1 *h, const char *identifier) {
    struct tl *t = data; (void)h; set_str(&t->identifier, identifier);
}
static const struct ext_foreign_toplevel_handle_v1_listener ftl_handle_listener = {
    .closed = ftl_handle_closed,
    .done = ftl_handle_done,
    .title = ftl_handle_title,
    .app_id = ftl_handle_appid,
    .identifier = ftl_handle_identifier,
};

static void ftl_toplevel(void *data, struct ext_foreign_toplevel_list_v1 *l, struct ext_foreign_toplevel_handle_v1 *h) {
    struct cosmic_state *st = data; (void)l;
    struct tl *t = calloc(1, sizeof(*t));
    t->st = st; t->foreign = h;
    t->title = xstrdup(""); t->app_id = xstrdup(""); t->identifier = xstrdup("");
    if (st->ntl == st->captl) {
        st->captl = st->captl ? st->captl * 2 : 8;
        st->tls = realloc(st->tls, st->captl * sizeof(*st->tls));
    }
    st->tls[st->ntl++] = t;
    ext_foreign_toplevel_handle_v1_add_listener(h, &ftl_handle_listener, t);
    if (st->toplevel_info) {
        t->cosmic = zcosmic_toplevel_info_v1_get_cosmic_toplevel(st->toplevel_info, h);
        zcosmic_toplevel_handle_v1_add_listener(t->cosmic, &cosmic_tl_listener, t);
    }
    st->dirty = true;
}
static void ftl_finished(void *data, struct ext_foreign_toplevel_list_v1 *l) {
    (void)data; (void)l;
}
static const struct ext_foreign_toplevel_list_v1_listener ftl_listener = {
    .toplevel = ftl_toplevel, .finished = ftl_finished,
};

static void reg_global(void *data, struct wl_registry *reg, uint32_t name, const char *iface, uint32_t version) {
    struct cosmic_state *st = data;
    if (strcmp(iface, ext_workspace_manager_v1_interface.name) == 0) {
        st->ws_manager = wl_registry_bind(reg, name, &ext_workspace_manager_v1_interface, 1);
        ext_workspace_manager_v1_add_listener(st->ws_manager, &wsm_listener, st);
    } else if (strcmp(iface, wl_compositor_interface.name) == 0) {
        st->compositor = wl_registry_bind(reg, name, &wl_compositor_interface, version < 4 ? version : 4);
    } else if (strcmp(iface, wl_shm_interface.name) == 0) {
        st->shm = wl_registry_bind(reg, name, &wl_shm_interface, 1);
    } else if (strcmp(iface, ext_foreign_toplevel_list_v1_interface.name) == 0) {
        st->toplevel_list = wl_registry_bind(reg, name, &ext_foreign_toplevel_list_v1_interface, 1);
        ext_foreign_toplevel_list_v1_add_listener(st->toplevel_list, &ftl_listener, st);
    } else if (strcmp(iface, zcosmic_toplevel_info_v1_interface.name) == 0) {
        uint32_t v = version < 3 ? version : 3;
        st->toplevel_info = wl_registry_bind(reg, name, &zcosmic_toplevel_info_v1_interface, v);
    }
}
static void reg_remove(void *data, struct wl_registry *reg, uint32_t name) {
    (void)data; (void)reg; (void)name;
}
static const struct wl_registry_listener registry_listener = {
    .global = reg_global, .global_remove = reg_remove,
};

static void force_commit(struct cosmic_state *st) {
    if (!st->compositor || !st->shm) return;
    int fd = memfd_create("cosmic-osd-snap", MFD_CLOEXEC);
    if (fd < 0) return;
    if (ftruncate(fd, 4) < 0) { close(fd); return; }
    void *data = mmap(NULL, 4, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (data == MAP_FAILED) { close(fd); return; }
    memset(data, 0, 4);
    struct wl_shm_pool *pool = wl_shm_create_pool(st->shm, fd, 4);
    struct wl_buffer *buf = wl_shm_pool_create_buffer(pool, 0, 1, 1, 4, WL_SHM_FORMAT_ARGB8888);
    struct wl_surface *surf = wl_compositor_create_surface(st->compositor);
    wl_surface_attach(surf, buf, 0, 0);
    wl_surface_damage_buffer(surf, 0, 0, 1, 1);
    wl_surface_commit(surf);
    wl_display_roundtrip(st->display);
    wl_surface_destroy(surf);
    wl_buffer_destroy(buf);
    wl_shm_pool_destroy(pool);
    munmap(data, 4);
    close(fd);
}

static int ws_cmp(const void *a, const void *b) {
    const struct ws *wa = *(const struct ws *const *)a;
    const struct ws *wb = *(const struct ws *const *)b;
    size_t n = wa->ncoords < wb->ncoords ? wa->ncoords : wb->ncoords;
    for (size_t i = 0; i < n; i++) {
        if (wa->coords[i] < wb->coords[i]) return -1;
        if (wa->coords[i] > wb->coords[i]) return 1;
    }
    if (wa->ncoords < wb->ncoords) return -1;
    if (wa->ncoords > wb->ncoords) return 1;
    int c = strcmp(wa->name, wb->name);
    if (c) return c;
    return 0;
}

static void build_snapshot(struct cosmic_state *st, OsdSnapshot *out) {
    osd_snapshot_init(out);
    if (st->nws > 1) qsort(st->wss, st->nws, sizeof(*st->wss), ws_cmp);
    for (size_t i = 0; i < st->nws; i++) {
        struct ws *w = st->wss[i];
        if (w->removed) continue;
        OsdWorkspace *dw = osd_snapshot_add_workspace(out);
        int idx = (int)out->n_workspaces;
        char numbuf[32];
        snprintf(numbuf, sizeof(numbuf), "%d", idx);
        osd_workspace_set_name(dw, (w->name && *w->name) ? w->name : numbuf);
        dw->id = idx;
        dw->active = (w->state_bits & 1) != 0;
        dw->urgent = (w->state_bits & 2) != 0;
        dw->hidden = (w->state_bits & 4) != 0;
        for (size_t j = 0; j < st->ntl; j++) {
            struct tl *t = st->tls[j];
            if (t->closed) continue;
            bool on_ws = false;
            for (size_t k = 0; k < t->nworkspaces; k++) {
                if (t->workspaces[k] == w->handle) { on_ws = true; break; }
            }
            if (!on_ws) continue;
            OsdWindow *win = osd_workspace_add_window(dw);
            osd_window_set(win, t->app_id, t->title);
            win->minimized = t->minimized;
            win->maximized = t->maximized;
            win->activated = t->activated;
            win->sticky = t->sticky;
            win->urgent = false;
        }
    }
}

static void publish_snapshot(struct cosmic_state *st) {
    OsdSnapshot snap;
    build_snapshot(st, &snap);
    pthread_mutex_lock(&st->mu);
    osd_snapshot_free(&st->cached);
    st->cached = snap;
    st->ready = true;
    pthread_cond_broadcast(&st->cv);
    pthread_mutex_unlock(&st->mu);
    if (st->wake_fd >= 0) {
        uint64_t one = 1;
        ssize_t ignored = write(st->wake_fd, &one, sizeof(one));
        (void)ignored;
    }
}

static void *cosmic_thread(void *arg) {
    struct cosmic_state *st = arg;
    st->display = wl_display_connect(NULL);
    if (!st->display) goto done;
    st->registry = wl_display_get_registry(st->display);
    wl_registry_add_listener(st->registry, &registry_listener, st);
    wl_display_roundtrip(st->display);
    if (!st->ws_manager || !st->toplevel_list || !st->toplevel_info) goto done;
    for (int i = 0; i < 3; i++) wl_display_roundtrip(st->display);
    for (int iter = 0; iter < 150; iter++) {
        bool all_ready = true;
        for (size_t i = 0; i < st->ntl; i++) {
            struct tl *t = st->tls[i];
            if (t->closed) continue;
            if (t->done_count < 2 || !t->got_cosmic_state) { all_ready = false; break; }
        }
        if (all_ready && st->ws_done) break;
        force_commit(st);
        wl_display_roundtrip(st->display);
        usleep(5000);
        wl_display_roundtrip(st->display);
    }
    st->dirty = false;
    publish_snapshot(st);
    while (wl_display_dispatch(st->display) >= 0) {
        if (st->dirty) {
            st->dirty = false;
            publish_snapshot(st);
        }
    }
done:
    pthread_mutex_lock(&st->mu);
    st->ready = true;
    pthread_cond_broadcast(&st->cv);
    pthread_mutex_unlock(&st->mu);
    return NULL;
}

static int cosmic_detect(void) {
    const char *desktop = getenv("XDG_CURRENT_DESKTOP");
    if (desktop && strcasestr(desktop, "cosmic")) return 1;
    return 0;
}

static int cosmic_start(void) {
    if (g_cosmic) return 0;
    struct cosmic_state *st = calloc(1, sizeof(*st));
    if (!st) return -1;
    pthread_mutex_init(&st->mu, NULL);
    pthread_cond_init(&st->cv, NULL);
    st->wake_fd = eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC);
    g_cosmic = st;
    pthread_t th;
    if (pthread_create(&th, NULL, cosmic_thread, st) != 0) return -1;
    pthread_detach(th);
    return 0;
}

static int cosmic_fetch(OsdSnapshot *out) {
    osd_snapshot_init(out);
    struct cosmic_state *st = g_cosmic;
    if (!st) return -1;
    pthread_mutex_lock(&st->mu);
    if (!st->ready) {
        struct timespec ts;
        clock_gettime(CLOCK_REALTIME, &ts);
        ts.tv_sec += 2;
        while (!st->ready) {
            if (pthread_cond_timedwait(&st->cv, &st->mu, &ts) != 0) break;
        }
    }
    osd_snapshot_clone(out, &st->cached);
    pthread_mutex_unlock(&st->mu);
    return 0;
}

static int cosmic_wake_fd(void) {
    return g_cosmic ? g_cosmic->wake_fd : -1;
}

static void cosmic_stop(void) {
    /* The Wayland thread is detached and ends with the process. */
}

static const OsdProvider cosmic_provider = {
    .name = "cosmic",
    .detect = cosmic_detect,
    .start = cosmic_start,
    .fetch = cosmic_fetch,
    .wake_fd = cosmic_wake_fd,
    .stop = cosmic_stop,
};

OSD_PROVIDER_ENTRY const OsdProvider *osd_provider(void) {
    return &cosmic_provider;
}
