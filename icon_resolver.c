/* Desktop-entry / icon-theme resolver used by cosmic-meta-osd-daemon.
 * Resolves app_id to a 44x44 PNG in the runtime icon cache directory. */
#define _GNU_SOURCE
#include "icon_resolver.h"

#include <cairo.h>
#include <librsvg/rsvg.h>
#include <json-c/json.h>

#include <ctype.h>
#include <dirent.h>
#include <limits.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/stat.h>
#include <unistd.h>

static int g_icon_px = 64;
static char *g_theme_override;
static char **g_fallback_themes;
static size_t g_fallback_n;

static const char *default_fallback_themes[] = {
    "hicolor", "Adwaita", "Cosmic", "Papirus", "breeze", "breeze-dark"
};

typedef struct {
    char *key;
    char *icon;
} DesktopMapEntry;

static DesktopMapEntry *g_desktop_map;
static size_t g_desktop_map_n, g_desktop_map_cap;
static bool g_desktop_map_loaded;

typedef struct {
    char *app_id;
    char *png_path;
    int64_t last_attempt_ms;
} IconEntry;

static IconEntry *g_icons;
static size_t g_icons_n, g_icons_cap;
static char g_icons_dir[PATH_MAX];

void icon_resolver_init(const char *runtime_dir) {
    snprintf(g_icons_dir, sizeof(g_icons_dir), "%s/icons", runtime_dir);
    mkdir(runtime_dir, 0700);
    mkdir(g_icons_dir, 0700);
    chmod(runtime_dir, 0700);
    chmod(g_icons_dir, 0700);
}

bool icon_resolver_configure(int icon_px, const char *theme_override,
                             const char *const *fallback_themes, size_t n_fallbacks) {
    if (icon_px < 16) icon_px = 16;
    if (icon_px > 512) icon_px = 512;
    const char *theme = (theme_override && *theme_override) ? theme_override : NULL;
    bool same_theme = (!theme && !g_theme_override) ||
                      (theme && g_theme_override && strcmp(theme, g_theme_override) == 0);
    bool same_fallbacks = (n_fallbacks == g_fallback_n);
    if (same_fallbacks) {
        for (size_t i = 0; i < n_fallbacks; i++) {
            if (!fallback_themes[i] || strcmp(fallback_themes[i], g_fallback_themes[i]) != 0) {
                same_fallbacks = false;
                break;
            }
        }
    }
    if (icon_px == g_icon_px && same_theme && same_fallbacks) return false;

    g_icon_px = icon_px;
    free(g_theme_override);
    g_theme_override = theme ? strdup(theme) : NULL;
    for (size_t i = 0; i < g_fallback_n; i++) free(g_fallback_themes[i]);
    free(g_fallback_themes);
    g_fallback_themes = NULL;
    g_fallback_n = 0;
    if (n_fallbacks > 0) {
        g_fallback_themes = calloc(n_fallbacks, sizeof(*g_fallback_themes));
        for (size_t i = 0; i < n_fallbacks; i++) {
            if (fallback_themes[i] && *fallback_themes[i])
                g_fallback_themes[g_fallback_n++] = strdup(fallback_themes[i]);
        }
    }
    for (size_t i = 0; i < g_icons_n; i++) {
        if (g_icons[i].png_path) {
            unlink(g_icons[i].png_path);
            free(g_icons[i].png_path);
            g_icons[i].png_path = NULL;
        }
        g_icons[i].last_attempt_ms = 0;
    }
    return true;
}

static void desktop_add(const char *key, const char *icon) {
    if (!key || !*key || !icon || !*icon) return;
    for (size_t i = 0; i < g_desktop_map_n; i++) {
        if (strcmp(g_desktop_map[i].key, key) == 0) return;
    }
    if (g_desktop_map_n == g_desktop_map_cap) {
        g_desktop_map_cap = g_desktop_map_cap ? g_desktop_map_cap * 2 : 256;
        g_desktop_map = realloc(g_desktop_map, g_desktop_map_cap * sizeof(*g_desktop_map));
    }
    char *k = strdup(key);
    char *v = strdup(icon);
    if (!k || !v) { free(k); free(v); return; }
    for (char *p = k; *p; p++) *p = (char)tolower((unsigned char)*p);
    g_desktop_map[g_desktop_map_n++] = (DesktopMapEntry){ k, v };
}

static void load_desktop_file(const char *path) {
    FILE *fp = fopen(path, "r");
    if (!fp) return;
    char icon[1024] = {0}, wmclass[256] = {0}, exec[1024] = {0}, name[256] = {0};
    bool in_entry = false;
    char *line = NULL;
    size_t cap = 0;
    while (getline(&line, &cap, fp) >= 0) {
        char *s = line;
        while (*s == ' ' || *s == '\t') s++;
        size_t l = strlen(s);
        while (l && (s[l - 1] == '\n' || s[l - 1] == '\r' || s[l - 1] == ' ' || s[l - 1] == '\t')) s[--l] = '\0';
        if (*s == '[') {
            in_entry = strcmp(s, "[Desktop Entry]") == 0;
            continue;
        }
        if (!in_entry || !*s || *s == '#') continue;
        char *eq = strchr(s, '=');
        if (!eq) continue;
        *eq = '\0';
        char *val = eq + 1;
        if (strcmp(s, "Icon") == 0) snprintf(icon, sizeof(icon), "%s", val);
        else if (strcmp(s, "StartupWMClass") == 0) snprintf(wmclass, sizeof(wmclass), "%s", val);
        else if (strcmp(s, "Exec") == 0) snprintf(exec, sizeof(exec), "%s", val);
        else if (strcmp(s, "Name") == 0) snprintf(name, sizeof(name), "%s", val);
    }
    free(line);
    fclose(fp);
    if (!icon[0]) return;
    const char *base = strrchr(path, '/');
    base = base ? base + 1 : path;
    char id[512];
    snprintf(id, sizeof(id), "%.511s", base);
    char *dot = strrchr(id, '.');
    if (dot && strcmp(dot, ".desktop") == 0) *dot = '\0';
    desktop_add(id, icon);
    if (wmclass[0]) desktop_add(wmclass, icon);
    if (name[0]) desktop_add(name, icon);
    if (exec[0]) {
        char *e = exec;
        while (*e == ' ' || *e == '"' || *e == '\'') e++;
        char exe[512];
        size_t i = 0;
        while (*e && *e != ' ' && *e != '"' && *e != '\'' && i + 1 < sizeof(exe)) exe[i++] = *e++;
        exe[i] = '\0';
        char *slash = strrchr(exe, '/');
        desktop_add(slash ? slash + 1 : exe, icon);
        desktop_add(exe, icon);
    }
}

static void load_desktop_map(void) {
    if (g_desktop_map_loaded) return;
    g_desktop_map_loaded = true;
    char *dirs[64];
    bool owned[64];
    size_t ndirs = 0;
    const char *xdg_home = getenv("XDG_DATA_HOME");
    const char *home = getenv("HOME");
    char home_local[PATH_MAX], home_profile[PATH_MAX];
    if (xdg_home && *xdg_home) {
        dirs[ndirs] = strdup(xdg_home);
        owned[ndirs++] = true;
    } else if (home) {
        snprintf(home_local, sizeof(home_local), "%s/.local/share", home);
        dirs[ndirs] = home_local;
        owned[ndirs++] = false;
    }
    if (home) {
        snprintf(home_profile, sizeof(home_profile), "%s/.nix-profile/share", home);
        dirs[ndirs] = home_profile;
        owned[ndirs++] = false;
    }
    const char *xdg_dirs = getenv("XDG_DATA_DIRS");
    if (xdg_dirs && *xdg_dirs) {
        char *copy = strdup(xdg_dirs);
        if (copy) {
            char *save = NULL;
            for (char *d = strtok_r(copy, ":", &save); d && ndirs < 60; d = strtok_r(NULL, ":", &save)) {
                dirs[ndirs] = strdup(d);
                owned[ndirs++] = true;
            }
            free(copy);
        }
    }
    dirs[ndirs] = "/run/current-system/sw/share"; owned[ndirs++] = false;
    dirs[ndirs] = "/usr/local/share"; owned[ndirs++] = false;
    dirs[ndirs] = "/usr/share"; owned[ndirs++] = false;

    for (size_t i = 0; i < ndirs; i++) {
        if (!dirs[i]) continue;
        char appdir[PATH_MAX];
        snprintf(appdir, sizeof(appdir), "%s/applications", dirs[i]);
        DIR *d = opendir(appdir);
        if (!d) continue;
        struct dirent *de;
        while ((de = readdir(d))) {
            size_t l = strlen(de->d_name);
            if (l < 8 || strcmp(de->d_name + l - 8, ".desktop") != 0) continue;
            char full[PATH_MAX];
            snprintf(full, sizeof(full), "%s/%s", appdir, de->d_name);
            load_desktop_file(full);
        }
        closedir(d);
    }
    for (size_t i = 0; i < ndirs; i++) {
        if (owned[i]) free(dirs[i]);
    }
}

static char *resolve_icon_name(const char *app_id) {
    if (!app_id || !*app_id) return strdup("application-x-executable");
    load_desktop_map();
    char key[512];
    snprintf(key, sizeof(key), "%.511s", app_id);
    for (char *p = key; *p; p++) *p = (char)tolower((unsigned char)*p);
    for (size_t i = 0; i < g_desktop_map_n; i++) {
        if (strcmp(g_desktop_map[i].key, key) == 0) return strdup(g_desktop_map[i].icon);
    }
    size_t kl = strlen(key);
    if (kl > 8 && strcmp(key + kl - 8, ".desktop") == 0) {
        key[kl - 8] = '\0';
        for (size_t i = 0; i < g_desktop_map_n; i++) {
            if (strcmp(g_desktop_map[i].key, key) == 0) return strdup(g_desktop_map[i].icon);
        }
        kl = strlen(key);
    }
    static const char *suffixes[] = { "-browser", "-bin", "-client" };
    for (size_t s = 0; s < sizeof(suffixes) / sizeof(suffixes[0]); s++) {
        size_t sl = strlen(suffixes[s]);
        if (kl > sl && strcmp(key + kl - sl, suffixes[s]) == 0) {
            key[kl - sl] = '\0';
            for (size_t i = 0; i < g_desktop_map_n; i++) {
                if (strcmp(g_desktop_map[i].key, key) == 0) return strdup(g_desktop_map[i].icon);
            }
        }
    }
    return strdup(app_id);
}

static char *icon_theme_name(void) {
    if (g_theme_override && *g_theme_override) return strdup(g_theme_override);
    const char *env = getenv("GTK_ICON_THEME");
    if (env && *env) return strdup(env);
    const char *home = getenv("HOME");
    if (home) {
        char cfg[PATH_MAX];
        snprintf(cfg, sizeof(cfg), "%s/.config/gtk-3.0/settings.ini", home);
        FILE *fp = fopen(cfg, "r");
        if (fp) {
            char *line = NULL;
            size_t cap = 0;
            char *found = NULL;
            while (getline(&line, &cap, fp) >= 0) {
                char *s = line;
                while (*s == ' ' || *s == '\t') s++;
                if (strncmp(s, "gtk-icon-theme-name=", 20) == 0) {
                    char *v = s + 20;
                    size_t l = strlen(v);
                    while (l && (v[l - 1] == '\n' || v[l - 1] == '\r' || v[l - 1] == ' ')) v[--l] = '\0';
                    free(found);
                    found = strdup(v);
                }
            }
            free(line);
            fclose(fp);
            if (found) return found;
        }
    }
    return strdup("Papirus-Dark");
}

static bool icon_file_exists(const char *path) {
    struct stat st;
    return stat(path, &st) == 0 && S_ISREG(st.st_mode);
}

static char *find_icon_file_in_theme(const char *root, const char *theme, const char *icon) {
    static const char *sizes[] = {
        "64x64/apps", "64x64@2x/apps", "48x48/apps", "48x48@2x/apps",
        "32x32@2x/apps", "96x96/apps", "128x128/apps", "256x256/apps",
        "scalable/apps", "32x32/apps", "24x24/apps", "16x16/apps",
        "apps/scalable", "apps/48", "apps/64", "apps/128",
    };
    static const char *exts[] = { ".svg", ".png" };
    char path[PATH_MAX];
    for (size_t e = 0; e < 2; e++) {
        for (size_t s = 0; s < sizeof(sizes) / sizeof(sizes[0]); s++) {
            snprintf(path, sizeof(path), "%s/%s/%s/%s%s", root, theme, sizes[s], icon, exts[e]);
            if (icon_file_exists(path)) return strdup(path);
        }
    }
    return NULL;
}

static char *find_icon_file(const char *icon_name) {
    if (!icon_name || !*icon_name) return NULL;
    if (icon_name[0] == '/') {
        if (icon_file_exists(icon_name)) return strdup(icon_name);
        return NULL;
    }
    char *theme = icon_theme_name();
    char *themes[64];
    size_t nthemes = 0;
    themes[nthemes++] = theme;
    size_t nfb = g_fallback_n ? g_fallback_n : sizeof(default_fallback_themes) / sizeof(default_fallback_themes[0]);
    for (size_t i = 0; i < nfb && nthemes < 60; i++) {
        const char *fb = g_fallback_n ? g_fallback_themes[i] : default_fallback_themes[i];
        bool dup = false;
        for (size_t j = 0; j < nthemes; j++) if (strcasecmp(themes[j], fb) == 0) dup = true;
        if (!dup) themes[nthemes++] = strdup(fb);
    }

    char *roots[48];
    size_t nroots = 0;
    const char *xdg_home = getenv("XDG_DATA_HOME");
    const char *home = getenv("HOME");
    char buf[PATH_MAX];
    if (xdg_home && *xdg_home) {
        snprintf(buf, sizeof(buf), "%s/icons", xdg_home);
        roots[nroots++] = strdup(buf);
    } else if (home) {
        snprintf(buf, sizeof(buf), "%s/.local/share/icons", home);
        roots[nroots++] = strdup(buf);
    }
    if (home) {
        snprintf(buf, sizeof(buf), "%s/.icons", home);
        roots[nroots++] = strdup(buf);
        snprintf(buf, sizeof(buf), "%s/.nix-profile/share/icons", home);
        roots[nroots++] = strdup(buf);
    }
    const char *xdg_dirs = getenv("XDG_DATA_DIRS");
    if (xdg_dirs && *xdg_dirs) {
        char *copy = strdup(xdg_dirs);
        if (copy) {
            char *save = NULL;
            for (char *d = strtok_r(copy, ":", &save); d && nroots < 44; d = strtok_r(NULL, ":", &save)) {
                snprintf(buf, sizeof(buf), "%s/icons", d);
                roots[nroots++] = strdup(buf);
            }
            free(copy);
        }
    }
    roots[nroots++] = strdup("/run/current-system/sw/share/icons");
    roots[nroots++] = strdup("/usr/share/icons");
    roots[nroots++] = strdup("/usr/local/share/icons");

    char *found = NULL;
    for (size_t t = 0; t < nthemes && !found; t++) {
        for (size_t r = 0; r < nroots && !found; r++) {
            found = find_icon_file_in_theme(roots[r], themes[t], icon_name);
        }
    }
    for (size_t i = 0; i < nthemes; i++) free(themes[i]);
    for (size_t i = 0; i < nroots; i++) free(roots[i]);
    return found;
}

static cairo_surface_t *load_icon_surface(const char *path) {
    if (!path) return NULL;
    size_t l = strlen(path);
    int px = g_icon_px;
    if (l >= 4 && strcasecmp(path + l - 4, ".svg") == 0) {
        GError *err = NULL;
        RsvgHandle *handle = rsvg_handle_new_from_file(path, &err);
        if (!handle) {
            if (err) g_error_free(err);
            return NULL;
        }
        cairo_surface_t *surf = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, px, px);
        cairo_t *cr = cairo_create(surf);
        RsvgRectangle vp = { 0, 0, px, px };
        if (!rsvg_handle_render_document(handle, cr, &vp, &err)) {
            if (err) g_error_free(err);
            cairo_destroy(cr);
            cairo_surface_destroy(surf);
            g_object_unref(handle);
            return NULL;
        }
        cairo_destroy(cr);
        cairo_surface_flush(surf);
        g_object_unref(handle);
        return surf;
    }
    if (l >= 4 && strcasecmp(path + l - 4, ".png") == 0) {
        return cairo_image_surface_create_from_png(path);
    }
    return NULL;
}

static cairo_surface_t *load_icon_by_name(const char *app_id, char **used_path) {
    if (used_path) *used_path = NULL;
    char *icon_name = resolve_icon_name(app_id);
    cairo_surface_t *surf = NULL;
    const char *candidates[3] = { icon_name, app_id, "application-x-executable" };
    for (int i = 0; i < 3 && !surf; i++) {
        if (!candidates[i] || !*candidates[i]) continue;
        if (i > 0 && icon_name && strcmp(candidates[i], icon_name) == 0) continue;
        char *path = find_icon_file(candidates[i]);
        if (path) {
            surf = load_icon_surface(path);
            if (surf && cairo_surface_status(surf) == CAIRO_STATUS_SUCCESS && used_path) {
                *used_path = strdup(path);
            }
            free(path);
        }
    }
    free(icon_name);
    if (surf && cairo_surface_status(surf) != CAIRO_STATUS_SUCCESS) {
        cairo_surface_destroy(surf);
        surf = NULL;
    }
    return surf;
}

static uint64_t fnv1a(const char *s) {
    uint64_t h = 1469598103934665603ULL;
    for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
        h ^= *p;
        h *= 1099511628211ULL;
    }
    return h;
}

static IconEntry *find_entry(const char *app_id) {
    for (size_t i = 0; i < g_icons_n; i++) {
        if (strcmp(g_icons[i].app_id, app_id) == 0) return &g_icons[i];
    }
    return NULL;
}

static void ensure_entry(const char *app_id, int64_t now_ms) {
    if (!app_id || !*app_id) return;
    IconEntry *e = find_entry(app_id);
    if (e) {
        if (e->png_path) return;
        if (now_ms - e->last_attempt_ms < 10000) return;
    } else {
        if (g_icons_n == g_icons_cap) {
            g_icons_cap = g_icons_cap ? g_icons_cap * 2 : 32;
            g_icons = realloc(g_icons, g_icons_cap * sizeof(*g_icons));
        }
        e = &g_icons[g_icons_n++];
        memset(e, 0, sizeof(*e));
        e->app_id = strdup(app_id);
    }
    e->last_attempt_ms = now_ms;
    char *used_path = NULL;
    cairo_surface_t *surf = load_icon_by_name(app_id, &used_path);
    if (!surf) { free(used_path); return; }
    char key[PATH_MAX * 2];
    snprintf(key, sizeof(key), "%s|%s|%d", app_id, used_path ? used_path : "", g_icon_px);
    free(used_path);
    char path[PATH_MAX];
    snprintf(path, sizeof(path), "%s/icon-%016llx.png", g_icons_dir, (unsigned long long)fnv1a(key));
    if (cairo_surface_write_to_png(surf, path) != CAIRO_STATUS_SUCCESS) {
        cairo_surface_destroy(surf);
        return;
    }
    chmod(path, 0600);
    cairo_surface_destroy(surf);
    free(e->png_path);
    e->png_path = strdup(path);
}

void icon_resolver_ensure_for_snapshot(const OsdSnapshot *snap, int64_t now_ms) {
    if (!snap) return;
    for (size_t i = 0; i < snap->n_workspaces; i++) {
        const OsdWorkspace *w = &snap->workspaces[i];
        for (size_t j = 0; j < w->n_windows; j++) {
            ensure_entry(w->windows[j].app_id, now_ms);
        }
    }
}

char *icon_resolver_json(void) {
    json_object *root = json_object_new_object();
    json_object_object_add(root, "version", json_object_new_int(1));
    json_object_object_add(root, "icon_px", json_object_new_int(g_icon_px));
    char *theme = icon_theme_name();
    json_object_object_add(root, "theme", json_object_new_string(theme ? theme : ""));
    free(theme);
    json_object *icons = json_object_new_object();
    for (size_t i = 0; i < g_icons_n; i++) {
        if (!g_icons[i].png_path) continue;
        json_object_object_add(icons, g_icons[i].app_id, json_object_new_string(g_icons[i].png_path));
    }
    json_object_object_add(root, "icons", icons);
    const char *s = json_object_to_json_string_ext(root, JSON_C_TO_STRING_PLAIN);
    char *out = s ? strdup(s) : NULL;
    json_object_put(root);
    return out;
}
