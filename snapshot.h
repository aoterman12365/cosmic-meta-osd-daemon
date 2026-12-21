#pragma once

#include <stdbool.h>
#include <stddef.h>

typedef struct {
    char *app_id;
    char *title;
    bool minimized;
    bool maximized;
    bool activated;
    bool urgent;
    bool sticky;
} OsdWindow;

typedef struct {
    int id;
    char *name;
    bool active;
    bool urgent;
    bool hidden;
    OsdWindow *windows;
    size_t n_windows;
    size_t cap_windows;
} OsdWorkspace;

typedef struct {
    OsdWorkspace *workspaces;
    size_t n_workspaces;
    size_t cap_workspaces;
} OsdSnapshot;

void osd_snapshot_init(OsdSnapshot *s);
void osd_snapshot_free(OsdSnapshot *s);
void osd_snapshot_clone(OsdSnapshot *dst, const OsdSnapshot *src);
bool osd_snapshot_equal(const OsdSnapshot *a, const OsdSnapshot *b);
OsdWorkspace *osd_snapshot_add_workspace(OsdSnapshot *s);
OsdWindow *osd_workspace_add_window(OsdWorkspace *w);
void osd_workspace_set_name(OsdWorkspace *w, const char *name);
void osd_window_set(OsdWindow *win, const char *app_id, const char *title);

bool osd_command_exists(const char *name);
char *osd_capture_command(const char *cmd);
void osd_set_runtime_socket(const char *glob_pattern, const char *env_name);
