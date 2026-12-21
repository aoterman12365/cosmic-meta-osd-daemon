/* cosmic-meta-osd-daemon: state/icon backend for cosmic-meta-osd.
 *
 * Owns:
 *   - WM provider plugins (COSMIC / niri / sway / Hyprland / mango)
 *   - evdev Meta press/release monitoring
 *   - desktop-entry + icon-theme resolution, rendering 44x44 PNG icons
 *   - atomic runtime files:
 *       $XDG_RUNTIME_DIR/cosmic-meta-osd/state.json
 *       $XDG_RUNTIME_DIR/cosmic-meta-osd/icons.json
 */
#define _GNU_SOURCE
#include "provider.h"
#include "icon_resolver.h"
#include "json_helpers.h"

#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <glob.h>
#include <limits.h>
#include <poll.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#ifndef PROVIDER_DIR
#define PROVIDER_DIR "/run/current-system/sw/lib/cosmic-meta-osd"
#endif

#define EV_KEY 1
#define KEY_LEFTMETA 125
#define KEY_RIGHTMETA 126

static bool g_verbose;
static char g_state_path[PATH_MAX];
static char g_icons_path[PATH_MAX];
static char g_runtime_dir[PATH_MAX];
static char g_config_path[PATH_MAX];
static bool g_config_stat_valid;
static struct stat g_config_stat;
static int64_t g_config_check_at = 0;

static OsdSnapshot g_snapshot;
static bool g_snapshot_valid;
static bool g_meta_held;
static bool g_state_written;
static uint64_t g_last_hash;
static int64_t g_last_state_write_ms;
static int64_t g_seq;
static char *g_last_icons_json;

static void log_err(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vfprintf(stderr, fmt, ap);
    fputc('\n', stderr);
    va_end(ap);
}

/* ------------------------------------------------------------------ */
/* Provider loading                                                     */
/* ------------------------------------------------------------------ */

static void *g_provider_dl;
static const OsdProvider *g_provider;

static bool load_provider_named(const char *name, bool force) {
    const char *dir = getenv("COSMIC_META_OSD_PROVIDER_DIR");
    if (!dir || !*dir) dir = PROVIDER_DIR;
    char path[PATH_MAX];
    snprintf(path, sizeof(path), "%s/provider-%s.so", dir, name);
    void *dl = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    if (!dl) {
        if (force || g_verbose) log_err("cannot load provider %s: %s", path, dlerror());
        return false;
    }
    const OsdProvider *(*entry)(void) = NULL;
    *(void **)(&entry) = dlsym(dl, "osd_provider");
    if (!entry) {
        if (g_verbose) log_err("provider %s missing osd_provider", path);
        dlclose(dl);
        return false;
    }
    const OsdProvider *p = entry();
    if (!p) { dlclose(dl); return false; }
    if (!force && p->detect && !p->detect()) {
        dlclose(dl);
        return false;
    }
    g_provider_dl = dl;
    g_provider = p;
    return true;
}

static bool select_provider(const char *forced) {
    if (forced && *forced) return load_provider_named(forced, true);
    const char *env = getenv("COSMIC_META_OSD_PROVIDER");
    if (env && *env) return load_provider_named(env, true);
    static const char *order[] = { "cosmic", "niri", "sway", "hyprland", "mango" };
    for (size_t i = 0; i < sizeof(order) / sizeof(order[0]); i++) {
        if (load_provider_named(order[i], false)) return true;
    }
    return false;
}

static int64_t now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static uint64_t hash_add(uint64_t h, const void *data, size_t n) {
    const unsigned char *p = data;
    for (size_t i = 0; i < n; i++) {
        h ^= p[i];
        h *= 1099511628211ULL;
    }
    return h;
}

static uint64_t hash_str(uint64_t h, const char *s) {
    if (!s) s = "";
    h = hash_add(h, s, strlen(s) + 1);
    return h;
}

static uint64_t snapshot_hash(const OsdSnapshot *s, bool meta_held) {
    uint64_t h = 1469598103934665603ULL;
    unsigned char b = meta_held ? 1 : 0;
    h = hash_add(h, &b, 1);
    h = hash_add(h, &s->n_workspaces, sizeof(s->n_workspaces));
    for (size_t i = 0; i < s->n_workspaces; i++) {
        const OsdWorkspace *w = &s->workspaces[i];
        h = hash_add(h, &w->id, sizeof(w->id));
        h = hash_str(h, w->name);
        unsigned char flags = (w->active ? 1 : 0) | (w->urgent ? 2 : 0) | (w->hidden ? 4 : 0);
        h = hash_add(h, &flags, 1);
        h = hash_add(h, &w->n_windows, sizeof(w->n_windows));
        for (size_t j = 0; j < w->n_windows; j++) {
            const OsdWindow *win = &w->windows[j];
            h = hash_str(h, win->app_id);
            h = hash_str(h, win->title);
            unsigned char wf = (win->minimized ? 1 : 0) | (win->maximized ? 2 : 0) |
                               (win->activated ? 4 : 0) | (win->urgent ? 8 : 0) |
                               (win->sticky ? 16 : 0);
            h = hash_add(h, &wf, 1);
        }
    }
    return h;
}

static bool write_all_fd(int fd, const char *data, size_t len) {
    while (len > 0) {
        ssize_t w = write(fd, data, len);
        if (w < 0) {
            if (errno == EINTR) continue;
            return false;
        }
        data += w;
        len -= (size_t)w;
    }
    return true;
}

static bool write_file_atomic(const char *path, const char *data) {
    char tmp[PATH_MAX];
    snprintf(tmp, sizeof(tmp), "%s.tmp.%d", path, (int)getpid());
    int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
    if (fd < 0) {
        if (g_verbose) log_err("open %s failed: %s", tmp, strerror(errno));
        return false;
    }
    bool ok = write_all_fd(fd, data, strlen(data));
    if (ok) {
        const char nl = '\n';
        ok = write_all_fd(fd, &nl, 1);
    }
    if (ok) fchmod(fd, 0600);
    close(fd);
    if (!ok) {
        unlink(tmp);
        return false;
    }
    if (rename(tmp, path) != 0) {
        if (g_verbose) log_err("rename %s failed: %s", path, strerror(errno));
        unlink(tmp);
        return false;
    }
    return true;
}

static json_object *snapshot_windows_json(const OsdSnapshot *s) {
    json_object *wss = json_object_new_array();
    for (size_t i = 0; i < s->n_workspaces; i++) {
        const OsdWorkspace *w = &s->workspaces[i];
        json_object *wo = json_object_new_object();
        json_object_object_add(wo, "id", json_object_new_int(w->id));
        json_object_object_add(wo, "name", json_object_new_string(w->name ? w->name : ""));
        json_object_object_add(wo, "active", json_object_new_boolean(w->active));
        json_object_object_add(wo, "urgent", json_object_new_boolean(w->urgent));
        json_object_object_add(wo, "hidden", json_object_new_boolean(w->hidden));
        json_object *wins = json_object_new_array();
        for (size_t j = 0; j < w->n_windows; j++) {
            const OsdWindow *win = &w->windows[j];
            json_object *window = json_object_new_object();
            json_object_object_add(window, "app_id", json_object_new_string(win->app_id ? win->app_id : ""));
            json_object_object_add(window, "title", json_object_new_string(win->title ? win->title : ""));
            json_object_object_add(window, "minimized", json_object_new_boolean(win->minimized));
            json_object_object_add(window, "maximized", json_object_new_boolean(win->maximized));
            json_object_object_add(window, "activated", json_object_new_boolean(win->activated));
            json_object_object_add(window, "sticky", json_object_new_boolean(win->sticky));
            json_object_array_add(wins, window);
        }
        json_object_object_add(wo, "windows", wins);
        json_object_array_add(wss, wo);
    }
    return wss;
}

static bool maybe_write_icons(void) {
    char *json = icon_resolver_json();
    if (!json) return false;
    bool changed = !g_last_icons_json || strcmp(json, g_last_icons_json) != 0;
    bool ok = true;
    if (changed) {
        ok = write_file_atomic(g_icons_path, json);
        if (ok) {
            free(g_last_icons_json);
            g_last_icons_json = strdup(json);
        }
    }
    free(json);
    return ok;
}

static bool write_state(bool force) {
    uint64_t h = snapshot_hash(&g_snapshot, g_meta_held);
    if (!force && g_state_written && h == g_last_hash) {
        return false;
    }
    json_object *root = json_object_new_object();
    json_object_object_add(root, "version", json_object_new_int(1));
    json_object_object_add(root, "seq", json_object_new_int64(++g_seq));
    json_object_object_add(root, "updated_ms", json_object_new_int64(now_ms()));
    const char *comp = g_provider ? g_provider->name : "";
    json_object_object_add(root, "compositor", json_object_new_string(comp));
    json_object_object_add(root, "pid", json_object_new_int((int)getpid()));
    json_object_object_add(root, "meta_held", json_object_new_boolean(g_meta_held));
    json_object_object_add(root, "workspaces", snapshot_windows_json(&g_snapshot));
    const char *json = json_object_to_json_string_ext(root, JSON_C_TO_STRING_PLAIN);
    bool ok = write_file_atomic(g_state_path, json ? json : "{}");
    json_object_put(root);
    if (ok) {
        g_last_hash = h;
        g_state_written = true;
        g_last_state_write_ms = now_ms();
    }
    return ok;
}

static void ensure_icons_and_write(void) {
    if (!g_snapshot_valid) return;
    icon_resolver_ensure_for_snapshot(&g_snapshot, now_ms());
    maybe_write_icons();
}

/* ------------------------------------------------------------------ */
/* Backend config (backend.json)                                        */
/* ------------------------------------------------------------------ */

typedef struct {
    int icon_px;
    char *icon_theme;
    char **fallback_themes;
    size_t n_fallback_themes;
} BackendConfig;

static void backend_config_free(BackendConfig *cfg) {
    free(cfg->icon_theme);
    for (size_t i = 0; i < cfg->n_fallback_themes; i++) free(cfg->fallback_themes[i]);
    free(cfg->fallback_themes);
    memset(cfg, 0, sizeof(*cfg));
}

static void backend_config_load(BackendConfig *cfg) {
    memset(cfg, 0, sizeof(*cfg));
    cfg->icon_px = 64;
    cfg->icon_theme = strdup("");
    FILE *fp = fopen(g_config_path, "r");
    if (!fp) return;
    fseek(fp, 0, SEEK_END);
    long len = ftell(fp);
    if (len < 0 || len > 1024 * 1024) { fclose(fp); return; }
    fseek(fp, 0, SEEK_SET);
    char *text = malloc((size_t)len + 1);
    if (!text) { fclose(fp); return; }
    size_t n = fread(text, 1, (size_t)len, fp);
    fclose(fp);
    text[n] = '\0';
    json_object *root = json_tokener_parse(text);
    free(text);
    if (!root || !json_object_is_type(root, json_type_object)) {
        if (root) json_object_put(root);
        return;
    }
    cfg->icon_px = j_int(root, "icon_px", cfg->icon_px);
    const char *theme = j_str(root, "icon_theme");
    if (theme) {
        free(cfg->icon_theme);
        cfg->icon_theme = strdup(theme);
    }
    json_object *fb = j_arr(root, "fallback_themes");
    if (fb) {
        size_t fb_n = json_object_array_length(fb);
        if (fb_n > 0) {
            cfg->fallback_themes = calloc(fb_n, sizeof(char *));
            for (size_t i = 0; i < fb_n; i++) {
                json_object *v = json_object_array_get_idx(fb, i);
                if (!v || !json_object_is_type(v, json_type_string)) continue;
                const char *s = json_object_get_string(v);
                if (s && *s) cfg->fallback_themes[cfg->n_fallback_themes++] = strdup(s);
            }
        }
    }
    json_object_put(root);
}

static bool stat_changed(const struct stat *a, const struct stat *b) {
    return a->st_ino != b->st_ino || a->st_size != b->st_size ||
           a->st_mtim.tv_sec != b->st_mtim.tv_sec ||
           a->st_mtim.tv_nsec != b->st_mtim.tv_nsec;
}

static void reload_backend_config(bool force) {
    if (!g_config_path[0]) return;
    struct stat st;
    bool exists = stat(g_config_path, &st) == 0;
    if (!force && exists == g_config_stat_valid &&
        (!exists || !stat_changed(&st, &g_config_stat))) {
        return;
    }
    if (exists) {
        g_config_stat = st;
        g_config_stat_valid = true;
    } else {
        g_config_stat_valid = false;
    }
    BackendConfig cfg;
    backend_config_load(&cfg);
    bool changed = icon_resolver_configure(
        cfg.icon_px, cfg.icon_theme,
        (const char *const *)cfg.fallback_themes, cfg.n_fallback_themes);
    if (g_verbose) {
        log_err("backend config: icon_px=%d theme=%s changed=%d",
                cfg.icon_px, (cfg.icon_theme && *cfg.icon_theme) ? cfg.icon_theme : "(auto)", changed);
    }
    backend_config_free(&cfg);
    if (changed) {
        if (g_snapshot_valid) {
            icon_resolver_ensure_for_snapshot(&g_snapshot, now_ms());
        }
        maybe_write_icons();
    }
}

static void setup_config_path(void) {
    const char *override = getenv("COSMIC_META_OSD_BACKEND_CONFIG");
    if (override && *override) {
        snprintf(g_config_path, sizeof(g_config_path), "%s", override);
        return;
    }
    const char *xdg = getenv("XDG_CONFIG_HOME");
    const char *home = getenv("HOME");
    if (xdg && *xdg) {
        snprintf(g_config_path, sizeof(g_config_path), "%s/cosmic-meta-osd/backend.json", xdg);
    } else if (home && *home) {
        snprintf(g_config_path, sizeof(g_config_path), "%s/.config/cosmic-meta-osd/backend.json", home);
    }
}

static bool fetch_snapshot_now(void) {
    if (!g_provider || !g_provider->fetch) return false;
    OsdSnapshot tmp;
    osd_snapshot_init(&tmp);
    if (g_provider->fetch(&tmp) != 0) {
        osd_snapshot_free(&tmp);
        return false;
    }
    osd_snapshot_free(&g_snapshot);
    g_snapshot = tmp;
    g_snapshot_valid = true;
    return true;
}

/* ------------------------------------------------------------------ */
/* Input monitoring (evdev)                                             */
/* ------------------------------------------------------------------ */

typedef struct {
    char *path;
    char *sysid;
    int fd;
    uint8_t buf[24 * 8];
    size_t buf_len;
    uint8_t meta_mask;
} InputDev;

static InputDev *g_inputs;
static size_t g_inputs_n, g_inputs_cap;

static int64_t g_refresh_at = -1;
static int64_t g_rescan_at = 0;
static int64_t g_icon_retry_at = 0;

static char *device_sysid(const char *path) {
    const char *base = strrchr(path, '/');
    base = base ? base + 1 : path;
    char link[PATH_MAX], resolved[PATH_MAX];
    snprintf(link, sizeof(link), "/sys/class/input/%s", base);
    if (!realpath(link, resolved)) return strdup("");
    return strdup(resolved);
}

static bool device_capable_meta(const char *path) {
    const char *base = strrchr(path, '/');
    base = base ? base + 1 : path;
    char sys[PATH_MAX];
    snprintf(sys, sizeof(sys), "/sys/class/input/%s/device/capabilities/key", base);
    FILE *fp = fopen(sys, "r");
    if (!fp) return false;
    char text[4096];
    size_t n = fread(text, 1, sizeof(text) - 1, fp);
    fclose(fp);
    text[n] = '\0';
    uint64_t words[64];
    size_t nw = 0;
    char *save = NULL;
    for (char *tok = strtok_r(text, " \t\n", &save); tok && nw < 64; tok = strtok_r(NULL, " \t\n", &save)) {
        words[nw++] = strtoull(tok, NULL, 16);
    }
    int keys[2] = { KEY_LEFTMETA, KEY_RIGHTMETA };
    for (int k = 0; k < 2; k++) {
        int idx = keys[k] / 64;
        if ((size_t)idx >= nw) continue;
        uint64_t w = words[nw - 1 - (size_t)idx];
        if ((w >> (keys[k] % 64)) & 1) return true;
    }
    return false;
}

static bool any_meta_held(void) {
    for (size_t i = 0; i < g_inputs_n; i++) {
        if (g_inputs[i].meta_mask) return true;
    }
    return false;
}

static void set_meta_held(bool held) {
    if (held == g_meta_held) return;
    g_meta_held = held;
    if (held) {
        /* For polling providers, refresh immediately before signalling the
         * frontend that Meta is held. */
        if (fetch_snapshot_now()) ensure_icons_and_write();
        write_state(false);
        if (g_provider && g_provider->wake_fd == NULL) {
            g_refresh_at = now_ms() + 1000;
        }
    } else {
        write_state(false);
        g_refresh_at = -1;
    }
}

static void refresh_meta_from_devices(void) {
    set_meta_held(any_meta_held());
}

static void close_input(size_t idx) {
    InputDev *d = &g_inputs[idx];
    if (d->fd >= 0) close(d->fd);
    free(d->path);
    free(d->sysid);
    g_inputs[idx] = g_inputs[--g_inputs_n];
    refresh_meta_from_devices();
}

static void scan_inputs(void) {
    for (size_t i = 0; i < g_inputs_n;) {
        if (access(g_inputs[i].path, F_OK) != 0) {
            close_input(i);
            continue;
        }
        char *sysid = device_sysid(g_inputs[i].path);
        bool changed = strcmp(sysid, g_inputs[i].sysid) != 0;
        free(sysid);
        if (changed) close_input(i);
        else i++;
    }
    glob_t g;
    if (glob("/dev/input/event*", 0, NULL, &g) == 0) {
        for (size_t i = 0; i < g.gl_pathc; i++) {
            const char *path = g.gl_pathv[i];
            bool have = false;
            for (size_t j = 0; j < g_inputs_n; j++) {
                if (strcmp(g_inputs[j].path, path) == 0) { have = true; break; }
            }
            if (have) continue;
            char *sysid = device_sysid(path);
            if (!device_capable_meta(path)) { free(sysid); continue; }
            int fd = open(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC);
            if (fd < 0) { free(sysid); continue; }
            if (g_inputs_n == g_inputs_cap) {
                g_inputs_cap = g_inputs_cap ? g_inputs_cap * 2 : 8;
                g_inputs = realloc(g_inputs, g_inputs_cap * sizeof(*g_inputs));
            }
            InputDev *d = &g_inputs[g_inputs_n++];
            memset(d, 0, sizeof(*d));
            d->path = strdup(path);
            d->sysid = sysid;
            d->fd = fd;
            if (g_verbose) log_err("input: watching %s", path);
        }
    }
    globfree(&g);
}

static void schedule_refresh(int delay_ms) {
    int64_t target = now_ms() + delay_ms;
    if (g_refresh_at < 0 || target < g_refresh_at) g_refresh_at = target;
}

static void process_input_fd(InputDev *d) {
    uint8_t tmp[4096];
    ssize_t n = read(d->fd, tmp, sizeof(tmp));
    if (n <= 0) return;
    size_t off = 0;
    while (off < (size_t)n) {
        size_t avail = d->buf_len + ((size_t)n - off);
        size_t need = 24 - d->buf_len;
        size_t take = avail < need ? avail : need;
        memcpy(d->buf + d->buf_len, tmp + off, take);
        d->buf_len += take;
        off += take;
        if (d->buf_len < 24) break;
        d->buf_len = 0;
        struct {
            int64_t sec, usec;
            uint16_t type, code;
            int32_t value;
        } __attribute__((packed)) ev;
        memcpy(&ev, d->buf, 24);
        if (ev.type == EV_KEY && (ev.code == KEY_LEFTMETA || ev.code == KEY_RIGHTMETA)) {
            uint8_t bit = ev.code == KEY_LEFTMETA ? 1 : 2;
            if (ev.value == 1) d->meta_mask |= bit;
            else if (ev.value == 0) d->meta_mask &= (uint8_t)~bit;
            refresh_meta_from_devices();
        } else if (ev.type == EV_KEY && (ev.value == 0 || ev.value == 1)) {
            if (g_meta_held) schedule_refresh(60);
        }
    }
}

static void drain_wake_fd(int fd) {
    uint64_t v;
    while (read(fd, &v, sizeof(v)) == sizeof(v)) {}
}

static void refresh_snapshot_and_write(void) {
    if (fetch_snapshot_now()) ensure_icons_and_write();
    write_state(false);
}

static int main_loop(void) {
    scan_inputs();
    g_rescan_at = now_ms() + 2000;
    g_icon_retry_at = now_ms() + 10000;
    g_config_check_at = now_ms() + 1000;
    int provider_wake = g_provider->wake_fd ? g_provider->wake_fd() : -1;
    reload_backend_config(true);
    ensure_icons_and_write();
    maybe_write_icons();

    while (1) {
        int64_t now = now_ms();
        if (now >= g_config_check_at) {
            reload_backend_config(false);
            g_config_check_at = now + 1000;
        }
        if (now >= g_rescan_at) {
            scan_inputs();
            g_rescan_at = now + 2000;
        }
        if (now >= g_icon_retry_at) {
            if (g_snapshot_valid) {
                ensure_icons_and_write();
            }
            g_icon_retry_at = now + 10000;
        }
        if (g_meta_held && g_refresh_at >= 0 && now >= g_refresh_at) {
            g_refresh_at = -1;
            refresh_snapshot_and_write();
            if (g_meta_held) g_refresh_at = now + 1000;
        }
        if (g_meta_held && now - g_last_state_write_ms >= 1000) {
            write_state(true);
        }

        struct pollfd *pfds = calloc((size_t)g_inputs_n + 3, sizeof(*pfds));
        int nfds = 0;
        int wake_idx = -1;
        if (provider_wake >= 0) {
            wake_idx = nfds;
            pfds[nfds++] = (struct pollfd){ .fd = provider_wake, .events = POLLIN };
        }
        size_t input_start = (size_t)nfds;
        size_t polled_inputs = g_inputs_n;
        for (size_t i = 0; i < polled_inputs; i++) {
            pfds[nfds++] = (struct pollfd){ .fd = g_inputs[i].fd, .events = POLLIN };
        }

        int64_t next = g_rescan_at;
        if (g_config_check_at < next) next = g_config_check_at;
        if (g_icon_retry_at < next) next = g_icon_retry_at;
        if (g_meta_held && g_refresh_at >= 0 && g_refresh_at < next) next = g_refresh_at;
        if (g_meta_held) {
            int64_t hb = g_last_state_write_ms + 1000;
            if (hb < next) next = hb;
        }
        int timeout = (int)(next - now);
        if (timeout < 0) timeout = 0;
        if (timeout > 2000) timeout = 2000;

        int ret = poll(pfds, (nfds_t)nfds, timeout);
        if (ret < 0) {
            free(pfds);
            if (errno == EINTR) continue;
            break;
        }
        if (wake_idx >= 0 && (pfds[wake_idx].revents & POLLIN)) {
            drain_wake_fd(provider_wake);
            refresh_snapshot_and_write();
        }
        for (size_t idx = polled_inputs; idx-- > 0;) {
            if (idx >= g_inputs_n) continue;
            struct pollfd *p = &pfds[input_start + idx];
            if (p->revents & (POLLERR | POLLHUP | POLLNVAL)) close_input(idx);
            else if (p->revents & POLLIN) process_input_fd(&g_inputs[idx]);
        }
        free(pfds);
    }
    return 0;
}

static int setup_runtime_dir(void) {
    const char *override = getenv("COSMIC_META_OSD_RUNTIME_DIR");
    if (override && *override) {
        snprintf(g_runtime_dir, sizeof(g_runtime_dir), "%s", override);
    } else {
        const char *xdg = getenv("XDG_RUNTIME_DIR");
        if (xdg && *xdg) snprintf(g_runtime_dir, sizeof(g_runtime_dir), "%s/cosmic-meta-osd", xdg);
        else snprintf(g_runtime_dir, sizeof(g_runtime_dir), "/tmp/cosmic-meta-osd-%d", (int)getuid());
    }
    if (mkdir(g_runtime_dir, 0700) != 0 && errno != EEXIST) {
        log_err("cosmic-meta-osd-daemon: cannot create %s: %s", g_runtime_dir, strerror(errno));
        return -1;
    }
    chmod(g_runtime_dir, 0700);
    snprintf(g_state_path, sizeof(g_state_path), "%s/state.json", g_runtime_dir);
    snprintf(g_icons_path, sizeof(g_icons_path), "%s/icons.json", g_runtime_dir);
    icon_resolver_init(g_runtime_dir);
    return 0;
}

static void print_usage(void) {
    fprintf(stderr, "usage: cosmic-meta-osd-daemon [--provider NAME] [--dump] [-v]\n");
}

int main(int argc, char **argv) {
    const char *forced = NULL;
    bool dump = false;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--provider") == 0 && i + 1 < argc) forced = argv[++i];
        else if (strcmp(argv[i], "--dump") == 0) dump = true;
        else if (strcmp(argv[i], "-v") == 0 || strcmp(argv[i], "--verbose") == 0) g_verbose = true;
        else { print_usage(); return 2; }
    }

    if (!select_provider(forced)) {
        if (g_verbose) log_err("cosmic-meta-osd-daemon: no supported compositor provider found");
        return dump ? 1 : 0;
    }
    if (g_provider->start && g_provider->start() != 0) {
        log_err("cosmic-meta-osd-daemon: provider start failed");
        return 1;
    }
    osd_snapshot_init(&g_snapshot);
    if (dump) {
        OsdSnapshot s;
        osd_snapshot_init(&s);
        if (g_provider->fetch(&s) != 0) {
            log_err("cosmic-meta-osd-daemon: provider fetch failed");
            return 1;
        }
        json_object *root = json_object_new_object();
        json_object *wss = snapshot_windows_json(&s);
        json_object_object_add(root, "workspaces", wss);
        puts(json_object_to_json_string_ext(root, JSON_C_TO_STRING_PLAIN));
        json_object_put(root);
        osd_snapshot_free(&s);
        return 0;
    }
    if (setup_runtime_dir() != 0) return 1;
    setup_config_path();
    if (g_verbose) log_err("cosmic-meta-osd-daemon: provider=%s runtime=%s config=%s",
                           g_provider->name, g_runtime_dir, g_config_path);
    return main_loop();
}
