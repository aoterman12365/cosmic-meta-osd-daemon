#include "provider.h"
#include "json_helpers.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

static int hypr_detect(void) {
    const char *desktop = getenv("XDG_CURRENT_DESKTOP");
    if (desktop && strcasestr(desktop, "hyprland")) return 1;
    const char *sig = getenv("HYPRLAND_INSTANCE_SIGNATURE");
    return sig && *sig;
}

static int ws_cmp_id(const void *a, const void *b) {
    const OsdWorkspace *wa = a, *wb = b;
    return (wa->id > wb->id) - (wa->id < wb->id);
}

static int hypr_fetch(OsdSnapshot *out) {
    osd_snapshot_init(out);
    char *ws_json = osd_capture_command("hyprctl -j workspaces 2>/dev/null");
    if (!ws_json) return -1;
    char *active_json = osd_capture_command("hyprctl -j activeworkspace 2>/dev/null");
    char *clients_json = osd_capture_command("hyprctl -j clients 2>/dev/null");
    json_object *root = json_tokener_parse(ws_json);
    free(ws_json);
    if (!root || !json_object_is_type(root, json_type_array)) {
        if (root) json_object_put(root);
        free(active_json);
        free(clients_json);
        return -1;
    }
    int active_id = -1;
    if (active_json) {
        json_object *ao = json_tokener_parse(active_json);
        if (ao) {
            active_id = j_int(ao, "id", -1);
            json_object_put(ao);
        }
        free(active_json);
    }
    size_t n = json_object_array_length(root);
    for (size_t i = 0; i < n; i++) {
        json_object *o = json_object_array_get_idx(root, i);
        if (!o) continue;
        int id = j_int(o, "id", (int)i + 1);
        if (id < 0) continue; /* skip special workspaces */
        const char *name = j_str(o, "name");
        char numbuf[32];
        if (!name || !*name) {
            snprintf(numbuf, sizeof(numbuf), "%d", id);
            name = numbuf;
        }
        OsdWorkspace *w = osd_snapshot_add_workspace(out);
        w->id = id;
        osd_workspace_set_name(w, name);
        w->active = (active_id >= 0) ? (id == active_id) : (i == 0);
        w->urgent = false;
        w->hidden = false;
    }
    if (out->n_workspaces > 1) qsort(out->workspaces, out->n_workspaces, sizeof(*out->workspaces), ws_cmp_id);

    if (clients_json) {
        json_object *clients = json_tokener_parse(clients_json);
        if (clients && json_object_is_type(clients, json_type_array)) {
            size_t cn = json_object_array_length(clients);
            for (size_t i = 0; i < cn; i++) {
                json_object *o = json_object_array_get_idx(clients, i);
                if (!o) continue;
                json_object *wso = j_obj(o, "workspace");
                int wid = wso ? j_int(wso, "id", -1) : j_int(o, "workspace", -1);
                if (wid < 0) continue;
                OsdWorkspace *target = NULL;
                for (size_t j = 0; j < out->n_workspaces; j++) {
                    if (out->workspaces[j].id == wid) { target = &out->workspaces[j]; break; }
                }
                if (!target) continue;
                const char *cls = j_str(o, "class");
                if (!cls) cls = j_str(o, "initialClass");
                const char *title = j_str(o, "title");
                OsdWindow *win = osd_workspace_add_window(target);
                osd_window_set(win, cls ? cls : (title ? title : "unknown"), title ? title : "");
                win->minimized = j_bool(o, "hidden", false);
                win->maximized = false;
                win->activated = false;
                win->urgent = false;
                win->sticky = j_bool(o, "pinned", false);
            }
        }
        if (clients) json_object_put(clients);
        free(clients_json);
    }
    json_object_put(root);
    return 0;
}

static const OsdProvider hypr_provider = {
    .name = "hyprland",
    .detect = hypr_detect,
    .start = NULL,
    .fetch = hypr_fetch,
    .wake_fd = NULL,
    .stop = NULL,
};

OSD_PROVIDER_ENTRY const OsdProvider *osd_provider(void) {
    return &hypr_provider;
}
