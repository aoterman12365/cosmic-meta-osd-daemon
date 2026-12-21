#define _GNU_SOURCE
#include "snapshot.h"

#include <glob.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static char *dup_or_empty(const char *s) {
    if (!s) return strdup("");
    return strdup(s);
}

void osd_snapshot_init(OsdSnapshot *s) {
    memset(s, 0, sizeof(*s));
}

void osd_snapshot_free(OsdSnapshot *s) {
    if (!s) return;
    for (size_t i = 0; i < s->n_workspaces; i++) {
        OsdWorkspace *w = &s->workspaces[i];
        free(w->name);
        for (size_t j = 0; j < w->n_windows; j++) {
            free(w->windows[j].app_id);
            free(w->windows[j].title);
        }
        free(w->windows);
    }
    free(s->workspaces);
    osd_snapshot_init(s);
}

void osd_snapshot_clone(OsdSnapshot *dst, const OsdSnapshot *src) {
    osd_snapshot_init(dst);
    if (!src) return;
    for (size_t i = 0; i < src->n_workspaces; i++) {
        const OsdWorkspace *sw = &src->workspaces[i];
        OsdWorkspace *dw = osd_snapshot_add_workspace(dst);
        dw->id = sw->id;
        dw->name = dup_or_empty(sw->name);
        dw->active = sw->active;
        dw->urgent = sw->urgent;
        dw->hidden = sw->hidden;
        for (size_t j = 0; j < sw->n_windows; j++) {
            const OsdWindow *swin = &sw->windows[j];
            OsdWindow *dwin = osd_workspace_add_window(dw);
            *dwin = *swin;
            dwin->app_id = dup_or_empty(swin->app_id);
            dwin->title = dup_or_empty(swin->title);
        }
    }
}

static bool str_eq(const char *a, const char *b) {
    if (a == b) return true;
    if (!a || !b) return false;
    return strcmp(a, b) == 0;
}

bool osd_snapshot_equal(const OsdSnapshot *a, const OsdSnapshot *b) {
    if (!a || !b) return a == b;
    if (a->n_workspaces != b->n_workspaces) return false;
    for (size_t i = 0; i < a->n_workspaces; i++) {
        const OsdWorkspace *wa = &a->workspaces[i];
        const OsdWorkspace *wb = &b->workspaces[i];
        if (wa->id != wb->id || wa->active != wb->active ||
            wa->urgent != wb->urgent || wa->hidden != wb->hidden ||
            !str_eq(wa->name, wb->name) || wa->n_windows != wb->n_windows)
            return false;
        for (size_t j = 0; j < wa->n_windows; j++) {
            const OsdWindow *xa = &wa->windows[j];
            const OsdWindow *xb = &wb->windows[j];
            if (xa->minimized != xb->minimized || xa->maximized != xb->maximized ||
                xa->activated != xb->activated || xa->urgent != xb->urgent ||
                xa->sticky != xb->sticky || !str_eq(xa->app_id, xb->app_id) ||
                !str_eq(xa->title, xb->title))
                return false;
        }
    }
    return true;
}

OsdWorkspace *osd_snapshot_add_workspace(OsdSnapshot *s) {
    if (s->n_workspaces == s->cap_workspaces) {
        s->cap_workspaces = s->cap_workspaces ? s->cap_workspaces * 2 : 8;
        s->workspaces = realloc(s->workspaces, s->cap_workspaces * sizeof(*s->workspaces));
    }
    OsdWorkspace *w = &s->workspaces[s->n_workspaces++];
    memset(w, 0, sizeof(*w));
    w->id = -1;
    return w;
}

OsdWindow *osd_workspace_add_window(OsdWorkspace *w) {
    if (w->n_windows == w->cap_windows) {
        w->cap_windows = w->cap_windows ? w->cap_windows * 2 : 4;
        w->windows = realloc(w->windows, w->cap_windows * sizeof(*w->windows));
    }
    OsdWindow *win = &w->windows[w->n_windows++];
    memset(win, 0, sizeof(*win));
    return win;
}

void osd_workspace_set_name(OsdWorkspace *w, const char *name) {
    free(w->name);
    w->name = dup_or_empty(name);
}

void osd_window_set(OsdWindow *win, const char *app_id, const char *title) {
    free(win->app_id);
    free(win->title);
    win->app_id = dup_or_empty(app_id);
    win->title = dup_or_empty(title);
}

bool osd_command_exists(const char *name) {
    if (!name || !*name) return false;
    if (strchr(name, '/')) return access(name, X_OK) == 0;
    const char *path = getenv("PATH");
    if (!path) path = "/run/current-system/sw/bin:/usr/local/bin:/usr/bin:/bin";
    char *copy = strdup(path);
    if (!copy) return false;
    bool found = false;
    char *save = NULL;
    for (char *dir = strtok_r(copy, ":", &save); dir; dir = strtok_r(NULL, ":", &save)) {
        char buf[4096];
        snprintf(buf, sizeof(buf), "%s/%s", dir, name);
        if (access(buf, X_OK) == 0) {
            found = true;
            break;
        }
    }
    free(copy);
    return found;
}

char *osd_capture_command(const char *cmd) {
    if (!cmd) return NULL;
    FILE *fp = popen(cmd, "r");
    if (!fp) return NULL;
    size_t cap = 8192;
    size_t len = 0;
    char *buf = malloc(cap);
    if (!buf) {
        pclose(fp);
        return NULL;
    }
    for (;;) {
        if (len + 4096 + 1 > cap) {
            size_t ncap = cap * 2;
            char *nbuf = realloc(buf, ncap);
            if (!nbuf) {
                free(buf);
                pclose(fp);
                return NULL;
            }
            buf = nbuf;
            cap = ncap;
        }
        size_t n = fread(buf + len, 1, 4096, fp);
        len += n;
        if (n == 0) break;
    }
    buf[len] = '\0';
    int rc = pclose(fp);
    if (rc != 0 && len == 0) {
        free(buf);
        return NULL;
    }
    return buf;
}

void osd_set_runtime_socket(const char *glob_pattern, const char *env_name) {
    const char *current = getenv(env_name);
    if (current && *current && access(current, F_OK) == 0) return;
    const char *runtime = getenv("XDG_RUNTIME_DIR");
    if (!runtime || !*runtime) return;
    char pattern[4096];
    snprintf(pattern, sizeof(pattern), "%s/%s", runtime, glob_pattern);
    glob_t g;
    if (glob(pattern, 0, NULL, &g) == 0) {
        for (size_t i = 0; i < g.gl_pathc; i++) {
            if (access(g.gl_pathv[i], F_OK) == 0) {
                setenv(env_name, g.gl_pathv[i], 1);
                break;
            }
        }
    }
    globfree(&g);
}
