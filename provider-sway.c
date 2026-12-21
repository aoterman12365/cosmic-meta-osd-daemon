#include "provider.h"
#include "json_helpers.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

static const char *sway_command(void) {
    const char *desktop = getenv("XDG_CURRENT_DESKTOP");
    bool scroll = (desktop && strcasestr(desktop, "scroll")) || getenv("SCROLLSOCK");
    if (scroll) {
        osd_set_runtime_socket("scroll-ipc.*.sock", "SCROLLSOCK");
        const char *s = getenv("SCROLLSOCK");
        if (s && *s) setenv("SWAYSOCK", s, 1);
        if (osd_command_exists("scrollmsg")) return "scrollmsg";
    }
    osd_set_runtime_socket("sway-ipc.*.sock", "SWAYSOCK");
    if (osd_command_exists("swaymsg")) return "swaymsg";
    if (osd_command_exists("scrollmsg")) return "scrollmsg";
    return NULL;
}

static int sway_detect(void) {
    const char *desktop = getenv("XDG_CURRENT_DESKTOP");
    if (desktop && (strcasestr(desktop, "sway") || strcasestr(desktop, "scroll"))) return 1;
    if (getenv("SWAYSOCK") || getenv("SCROLLSOCK")) return 1;
    osd_set_runtime_socket("sway-ipc.*.sock", "SWAYSOCK");
    osd_set_runtime_socket("scroll-ipc.*.sock", "SCROLLSOCK");
    return getenv("SWAYSOCK") || getenv("SCROLLSOCK");
}

static OsdWorkspace *find_workspace(OsdSnapshot *s, const char *name, int num) {
    for (size_t i = 0; i < s->n_workspaces; i++) {
        if (num >= 0 && s->workspaces[i].id == num) return &s->workspaces[i];
        if (name && s->workspaces[i].name && strcmp(s->workspaces[i].name, name) == 0) return &s->workspaces[i];
    }
    return NULL;
}

static void collect_sway_windows(json_object *node, OsdWorkspace *ws) {
    if (!node || !json_object_is_type(node, json_type_object)) return;
    json_object *app_id_o = j_obj(node, "app_id");
    json_object *props = j_obj(node, "window_properties");
    bool is_window = false;
    if (app_id_o && json_object_is_type(app_id_o, json_type_string)) is_window = true;
    if (props && json_object_is_type(props, json_type_object)) is_window = true;
    int window_id = j_int(node, "window", 0);
    if (window_id > 0) is_window = true;
    if (is_window) {
        const char *app_id = j_str(node, "app_id");
        const char *title = j_str(node, "name");
        const char *cls = NULL, *inst = NULL;
        if (props) {
            cls = j_str(props, "class");
            inst = j_str(props, "instance");
        }
        OsdWindow *win = osd_workspace_add_window(ws);
        const char *use_app = app_id ? app_id : (cls ? cls : (inst ? inst : "unknown"));
        osd_window_set(win, use_app, title ? title : "");
        win->minimized = false;
        win->maximized = j_bool(node, "fullscreen_mode", false) > 0;
        win->activated = j_bool(node, "focused", false);
        win->urgent = j_bool(node, "urgent", false);
        win->sticky = j_bool(node, "sticky", false);
    }
    json_object *nodes = j_arr(node, "nodes");
    if (nodes) {
        size_t n = json_object_array_length(nodes);
        for (size_t i = 0; i < n; i++) collect_sway_windows(json_object_array_get_idx(nodes, i), ws);
    }
    json_object *floating = j_arr(node, "floating_nodes");
    if (floating) {
        size_t n = json_object_array_length(floating);
        for (size_t i = 0; i < n; i++) collect_sway_windows(json_object_array_get_idx(floating, i), ws);
    }
}

static void traverse_sway_tree(json_object *node, OsdSnapshot *snap) {
    if (!node || !json_object_is_type(node, json_type_object)) return;
    const char *type = j_str(node, "type");
    if (type && strcmp(type, "workspace") == 0) {
        const char *name = j_str(node, "name");
        int num = j_int(node, "num", -1);
        OsdWorkspace *ws = find_workspace(snap, name, num);
        if (ws) {
            json_object *nodes = j_arr(node, "nodes");
            if (nodes) {
                size_t n = json_object_array_length(nodes);
                for (size_t i = 0; i < n; i++) collect_sway_windows(json_object_array_get_idx(nodes, i), ws);
            }
            json_object *floating = j_arr(node, "floating_nodes");
            if (floating) {
                size_t n = json_object_array_length(floating);
                for (size_t i = 0; i < n; i++) collect_sway_windows(json_object_array_get_idx(floating, i), ws);
            }
        }
        return;
    }
    json_object *nodes = j_arr(node, "nodes");
    if (nodes) {
        size_t n = json_object_array_length(nodes);
        for (size_t i = 0; i < n; i++) traverse_sway_tree(json_object_array_get_idx(nodes, i), snap);
    }
    json_object *floating = j_arr(node, "floating_nodes");
    if (floating) {
        size_t n = json_object_array_length(floating);
        for (size_t i = 0; i < n; i++) traverse_sway_tree(json_object_array_get_idx(floating, i), snap);
    }
}

static int sway_fetch(OsdSnapshot *out) {
    osd_snapshot_init(out);
    const char *cmd = sway_command();
    if (!cmd) return -1;
    char command[256];
    snprintf(command, sizeof(command), "%s -t get_workspaces 2>/dev/null", cmd);
    char *ws_json = osd_capture_command(command);
    if (!ws_json) return -1;
    snprintf(command, sizeof(command), "%s -t get_tree 2>/dev/null", cmd);
    char *tree_json = osd_capture_command(command);

    json_object *ws_root = json_tokener_parse(ws_json);
    free(ws_json);
    if (!ws_root || !json_object_is_type(ws_root, json_type_array)) {
        if (ws_root) json_object_put(ws_root);
        free(tree_json);
        return -1;
    }
    size_t n = json_object_array_length(ws_root);
    for (size_t i = 0; i < n; i++) {
        json_object *o = json_object_array_get_idx(ws_root, i);
        if (!o) continue;
        int num = j_int(o, "num", (int)i + 1);
        const char *name = j_str(o, "name");
        char numbuf[32];
        if (!name) {
            snprintf(numbuf, sizeof(numbuf), "%d", num);
            name = numbuf;
        }
        OsdWorkspace *w = osd_snapshot_add_workspace(out);
        w->id = num;
        osd_workspace_set_name(w, name);
        w->active = j_bool(o, "focused", false);
        w->urgent = j_bool(o, "urgent", false);
        w->hidden = false;
    }
    if (tree_json) {
        json_object *root = json_tokener_parse(tree_json);
        if (root) {
            traverse_sway_tree(root, out);
            json_object_put(root);
        }
        free(tree_json);
    }
    json_object_put(ws_root);
    return 0;
}

static const OsdProvider sway_provider = {
    .name = "sway",
    .detect = sway_detect,
    .start = NULL,
    .fetch = sway_fetch,
    .wake_fd = NULL,
    .stop = NULL,
};

OSD_PROVIDER_ENTRY const OsdProvider *osd_provider(void) {
    return &sway_provider;
}
