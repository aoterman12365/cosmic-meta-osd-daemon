#include "provider.h"
#include "json_helpers.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

static int mango_detect(void) {
    const char *desktop = getenv("XDG_CURRENT_DESKTOP");
    if (desktop && strcasestr(desktop, "mango")) return 1;
    const char *sig = getenv("MANGO_INSTANCE_SIGNATURE");
    return sig && *sig;
}

static bool array_has_int(json_object *arr, int value) {
    if (!arr || !json_object_is_type(arr, json_type_array)) return false;
    size_t n = json_object_array_length(arr);
    for (size_t i = 0; i < n; i++) {
        json_object *v = json_object_array_get_idx(arr, i);
        if (v && json_object_is_type(v, json_type_int) && json_object_get_int(v) == value) return true;
    }
    return false;
}

static int mango_fetch(OsdSnapshot *out) {
    osd_snapshot_init(out);
    osd_set_runtime_socket("mango-*.sock", "MANGO_INSTANCE_SIGNATURE");
    char *tags_json = osd_capture_command("mmsg get all-tags 2>/dev/null");
    if (!tags_json) return -1;
    char *monitors_json = osd_capture_command("mmsg get all-monitors 2>/dev/null");
    char *clients_json = osd_capture_command("mmsg get all-clients 2>/dev/null");

    json_object *tags_root = json_tokener_parse(tags_json);
    free(tags_json);
    if (!tags_root) {
        free(monitors_json);
        free(clients_json);
        return -1;
    }

    char *selected_monitor = NULL;
    if (monitors_json) {
        json_object *mroot = json_tokener_parse(monitors_json);
        if (mroot) {
            json_object *arr = j_arr(mroot, "monitors");
            if (arr) {
                size_t n = json_object_array_length(arr);
                const char *first_name = NULL;
                for (size_t i = 0; i < n; i++) {
                    json_object *m = json_object_array_get_idx(arr, i);
                    const char *name = j_str(m, "name");
                    if (name && !first_name) first_name = name;
                    if (name && j_bool(m, "active", false)) {
                        selected_monitor = strdup(name);
                        break;
                    }
                }
                if (!selected_monitor && first_name) selected_monitor = strdup(first_name);
            }
            json_object_put(mroot);
        }
        free(monitors_json);
    }

    json_object *all_tags = j_arr(tags_root, "all_tags");
    bool have_monitor = false;
    if (all_tags) {
        size_t n = json_object_array_length(all_tags);
        for (size_t i = 0; i < n; i++) {
            json_object *entry = json_object_array_get_idx(all_tags, i);
            const char *mon = j_str(entry, "monitor");
            if (selected_monitor && mon && strcmp(mon, selected_monitor) != 0) continue;
            if (!selected_monitor && have_monitor) break;
            have_monitor = true;
            json_object *tags = j_arr(entry, "tags");
            if (!tags) continue;
            size_t tn = json_object_array_length(tags);
            for (size_t j = 0; j < tn; j++) {
                json_object *t = json_object_array_get_idx(tags, j);
                int idx = j_int(t, "index", (int)j + 1);
                char numbuf[32];
                snprintf(numbuf, sizeof(numbuf), "%d", idx);
                OsdWorkspace *w = osd_snapshot_add_workspace(out);
                w->id = idx;
                osd_workspace_set_name(w, numbuf);
                w->active = j_bool(t, "is_active", false);
                w->urgent = j_bool(t, "is_urgent", false);
                w->hidden = false;
            }
        }
    }

    if (clients_json) {
        json_object *crow = json_tokener_parse(clients_json);
        if (crow) {
            json_object *clients = j_arr(crow, "clients");
            if (clients) {
                size_t n = json_object_array_length(clients);
                for (size_t i = 0; i < n; i++) {
                    json_object *c = json_object_array_get_idx(clients, i);
                    if (!c) continue;
                    const char *mon = j_str(c, "monitor");
                    if (selected_monitor && mon && strcmp(mon, selected_monitor) != 0) continue;
                    json_object *tags = j_arr(c, "tags");
                    const char *appid = j_str(c, "appid");
                    const char *title = j_str(c, "title");
                    for (size_t j = 0; j < out->n_workspaces; j++) {
                        OsdWorkspace *w = &out->workspaces[j];
                        if (!array_has_int(tags, w->id)) continue;
                        OsdWindow *win = osd_workspace_add_window(w);
                        osd_window_set(win, appid ? appid : (title ? title : "unknown"), title ? title : "");
                        win->minimized = j_bool(c, "is_minimized", false);
                        win->maximized = j_bool(c, "is_maximized", false);
                        win->activated = j_bool(c, "is_focused", false);
                        win->urgent = j_bool(c, "is_urgent", false);
                        win->sticky = j_bool(c, "is_global", false);
                    }
                }
            }
            json_object_put(crow);
        }
        free(clients_json);
    }

    free(selected_monitor);
    json_object_put(tags_root);
    return 0;
}

static const OsdProvider mango_provider = {
    .name = "mango",
    .detect = mango_detect,
    .start = NULL,
    .fetch = mango_fetch,
    .wake_fd = NULL,
    .stop = NULL,
};

OSD_PROVIDER_ENTRY const OsdProvider *osd_provider(void) {
    return &mango_provider;
}
