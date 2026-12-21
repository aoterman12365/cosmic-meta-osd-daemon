#include "provider.h"
#include "json_helpers.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

static int niri_detect(void) {
    const char *desktop = getenv("XDG_CURRENT_DESKTOP");
    if (desktop && strcasestr(desktop, "niri")) return 1;
    osd_set_runtime_socket("niri.*.sock", "NIRI_SOCKET");
    const char *sock = getenv("NIRI_SOCKET");
    return sock && *sock;
}

static int niri_fetch(OsdSnapshot *out) {
    osd_snapshot_init(out);
    osd_set_runtime_socket("niri.*.sock", "NIRI_SOCKET");
    char *ws_json = osd_capture_command("niri msg --json workspaces 2>/dev/null");
    if (!ws_json) return -1;
    char *win_json = osd_capture_command("niri msg --json windows 2>/dev/null");
    json_object *ws_root = json_tokener_parse(ws_json);
    json_object *win_root = win_json ? json_tokener_parse(win_json) : NULL;
    free(ws_json);
    free(win_json);
    if (!ws_root || !json_object_is_type(ws_root, json_type_array)) {
        if (ws_root) json_object_put(ws_root);
        if (win_root) json_object_put(win_root);
        return -1;
    }

    size_t nws = json_object_array_length(ws_root);
    for (size_t i = 0; i < nws; i++) {
        json_object *o = json_object_array_get_idx(ws_root, i);
        if (!o) continue;
        OsdWorkspace *w = osd_snapshot_add_workspace(out);
        w->id = j_int(o, "id", (int)i + 1);
        int idx = j_int(o, "idx", (int)i + 1);
        const char *name = j_str(o, "name");
        char numbuf[32];
        if (!name) {
            snprintf(numbuf, sizeof(numbuf), "%d", idx);
            name = numbuf;
        }
        osd_workspace_set_name(w, name);
        w->active = j_bool(o, "is_active", false) || j_bool(o, "is_focused", false);
        w->urgent = j_bool(o, "is_urgent", false);
        w->hidden = false;
    }

    if (win_root && json_object_is_type(win_root, json_type_array)) {
        size_t nwin = json_object_array_length(win_root);
        for (size_t i = 0; i < nwin; i++) {
            json_object *o = json_object_array_get_idx(win_root, i);
            if (!o) continue;
            int wid = j_int(o, "workspace_id", -1);
            if (wid < 0) continue;
            OsdWorkspace *target = NULL;
            for (size_t j = 0; j < out->n_workspaces; j++) {
                if (out->workspaces[j].id == wid) {
                    target = &out->workspaces[j];
                    break;
                }
            }
            if (!target) continue;
            const char *app_id = j_str(o, "app_id");
            const char *title = j_str(o, "title");
            OsdWindow *win = osd_workspace_add_window(target);
            osd_window_set(win, app_id ? app_id : (title ? title : "unknown"), title ? title : "");
            win->minimized = j_bool(o, "is_minimized", false);
            win->maximized = false;
            win->activated = j_bool(o, "is_focused", false);
            win->urgent = j_bool(o, "is_urgent", false);
            win->sticky = false;
        }
    }
    if (ws_root) json_object_put(ws_root);
    if (win_root) json_object_put(win_root);
    return 0;
}

static const OsdProvider niri_provider = {
    .name = "niri",
    .detect = niri_detect,
    .start = NULL,
    .fetch = niri_fetch,
    .wake_fd = NULL,
    .stop = NULL,
};

OSD_PROVIDER_ENTRY const OsdProvider *osd_provider(void) {
    return &niri_provider;
}
