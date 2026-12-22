/*
 * Lightweight macOS Dock for Niri (C + GTK3 + GtkLayerShell + Cairo)
 * Preserves 120Hz BuildUI spring wave magnification, parting nudge, auto-hide,
 * launch bounce, drag-to-reorder, Trash status, pinned JSON monitor, and context menus.
 */

#define _GNU_SOURCE
#include <ctype.h>
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <gio/gdesktopappinfo.h>
#include <gio/gio.h>
#include <gtk/gtk.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/file.h>
#include <sys/stat.h>
#include <unistd.h>

/* --- GtkLayerShell dynamic symbols --- */
typedef enum { LAYER_TOP = 2 } LayerShellLayer;
typedef enum { EDGE_LEFT = 0, EDGE_RIGHT = 1, EDGE_TOP = 2, EDGE_BOTTOM = 3 } LayerShellEdge;
typedef enum { KB_MODE_ON_DEMAND = 2 } LayerShellKbMode;

static void (*p_layer_init)(GtkWindow *) = NULL;
static void (*p_layer_set_ns)(GtkWindow *, const char *) = NULL;
static void (*p_layer_set_layer)(GtkWindow *, LayerShellLayer) = NULL;
static void (*p_layer_set_kb)(GtkWindow *, LayerShellKbMode) = NULL;
static void (*p_layer_set_excl)(GtkWindow *, int) = NULL;
static void (*p_layer_set_anchor)(GtkWindow *, LayerShellEdge, gboolean) = NULL;
static void (*p_layer_set_margin)(GtkWindow *, LayerShellEdge, int) = NULL;

static int load_layer_shell(void) {
    void *h = dlopen("libgtk-layer-shell.so.0", RTLD_LAZY);
    if (!h) return 0;
    p_layer_init = dlsym(h, "gtk_layer_init_for_window");
    p_layer_set_ns = dlsym(h, "gtk_layer_set_namespace");
    p_layer_set_layer = dlsym(h, "gtk_layer_set_layer");
    p_layer_set_kb = dlsym(h, "gtk_layer_set_keyboard_mode");
    p_layer_set_excl = dlsym(h, "gtk_layer_set_exclusive_zone");
    p_layer_set_anchor = dlsym(h, "gtk_layer_set_anchor");
    p_layer_set_margin = dlsym(h, "gtk_layer_set_margin");
    return p_layer_init && p_layer_set_ns && p_layer_set_layer &&
           p_layer_set_kb && p_layer_set_excl && p_layer_set_anchor && p_layer_set_margin;
}

/* --- Minimal JSON AST & Parser --- */
typedef enum { J_NULL, J_BOOL, J_NUM, J_STR, J_ARR, J_OBJ } JType;
typedef struct JVal JVal;
struct JVal {
    JType type;
    gboolean bval;
    double nval;
    char *sval;
    GPtrArray *arr; /* JVal* */
    GPtrArray *keys; /* char* */
    GPtrArray *vals; /* JVal* */
};

static void jval_free(gpointer p) {
    JVal *v = (JVal *)p;
    if (!v) return;
    g_free(v->sval);
    if (v->arr) g_ptr_array_free(v->arr, TRUE);
    if (v->keys) g_ptr_array_free(v->keys, TRUE);
    if (v->vals) g_ptr_array_free(v->vals, TRUE);
    g_free(v);
}

static JVal *j_new(JType t) {
    JVal *v = g_new0(JVal, 1);
    v->type = t;
    if (t == J_ARR) v->arr = g_ptr_array_new_with_free_func(jval_free);
    if (t == J_OBJ) {
        v->keys = g_ptr_array_new_with_free_func(g_free);
        v->vals = g_ptr_array_new_with_free_func(jval_free);
    }
    return v;
}

static JVal *j_get(const JVal *o, const char *k) {
    if (!o || o->type != J_OBJ) return NULL;
    for (guint i = 0; i < o->keys->len; i++) {
        if (strcmp((const char *)g_ptr_array_index(o->keys, i), k) == 0)
            return (JVal *)g_ptr_array_index(o->vals, i);
    }
    return NULL;
}

static const char *j_str(const JVal *o, const char *k, const char *def) {
    JVal *v = j_get(o, k);
    return (v && v->type == J_STR && v->sval) ? v->sval : def;
}

static double j_num(const JVal *o, const char *k, double def) {
    JVal *v = j_get(o, k);
    return (v && v->type == J_NUM) ? v->nval : def;
}

static gboolean j_bool(const JVal *o, const char *k, gboolean def) {
    JVal *v = j_get(o, k);
    return (v && v->type == J_BOOL) ? v->bval : def;
}

typedef struct { const char *p; } JParser;
static JVal *j_parse_val(JParser *jp);

static void j_ws(JParser *jp) {
    while (*jp->p && isspace((unsigned char)*jp->p)) jp->p++;
}

static char *j_parse_str_raw(JParser *jp) {
    if (*jp->p != '"') return NULL;
    jp->p++;
    GString *gs = g_string_new("");
    while (*jp->p && *jp->p != '"') {
        if (*jp->p == '\\' && jp->p[1]) {
            jp->p++;
            switch (*jp->p) {
                case 'n': g_string_append_c(gs, '\n'); break;
                case 't': g_string_append_c(gs, '\t'); break;
                case 'r': g_string_append_c(gs, '\r'); break;
                case 'u':
                    if (isxdigit((unsigned char)jp->p[1]) && isxdigit((unsigned char)jp->p[2]) &&
                        isxdigit((unsigned char)jp->p[3]) && isxdigit((unsigned char)jp->p[4])) {
                        char hex[5] = {jp->p[1], jp->p[2], jp->p[3], jp->p[4], 0};
                        gunichar uc = (gunichar)strtoul(hex, NULL, 16);
                        g_string_append_unichar(gs, uc);
                        jp->p += 4;
                    }
                    break;
                default: g_string_append_c(gs, *jp->p); break;
            }
        } else {
            g_string_append_c(gs, *jp->p);
        }
        jp->p++;
    }
    if (*jp->p == '"') jp->p++;
    return g_string_free(gs, FALSE);
}

static JVal *j_parse_val(JParser *jp) {
    j_ws(jp);
    char c = *jp->p;
    if (!c) return NULL;
    if (c == '"') {
        JVal *v = j_new(J_STR);
        v->sval = j_parse_str_raw(jp);
        return v;
    }
    if (c == '{') {
        jp->p++;
        JVal *v = j_new(J_OBJ);
        j_ws(jp);
        if (*jp->p == '}') { jp->p++; return v; }
        while (*jp->p) {
            j_ws(jp);
            char *k = j_parse_str_raw(jp);
            if (!k) break;
            j_ws(jp);
            if (*jp->p == ':') jp->p++;
            JVal *val = j_parse_val(jp);
            if (!val) { g_free(k); break; }
            g_ptr_array_add(v->keys, k);
            g_ptr_array_add(v->vals, val);
            j_ws(jp);
            if (*jp->p == ',') { jp->p++; continue; }
            if (*jp->p == '}') { jp->p++; break; }
            break;
        }
        return v;
    }
    if (c == '[') {
        jp->p++;
        JVal *v = j_new(J_ARR);
        j_ws(jp);
        if (*jp->p == ']') { jp->p++; return v; }
        while (*jp->p) {
            JVal *el = j_parse_val(jp);
            if (!el) break;
            g_ptr_array_add(v->arr, el);
            j_ws(jp);
            if (*jp->p == ',') { jp->p++; continue; }
            if (*jp->p == ']') { jp->p++; break; }
            break;
        }
        return v;
    }
    if (strncmp(jp->p, "true", 4) == 0) { jp->p += 4; JVal *v = j_new(J_BOOL); v->bval = TRUE; return v; }
    if (strncmp(jp->p, "false", 5) == 0) { jp->p += 5; JVal *v = j_new(J_BOOL); v->bval = FALSE; return v; }
    if (strncmp(jp->p, "null", 4) == 0) { jp->p += 4; return j_new(J_NULL); }
    if (c == '-' || isdigit((unsigned char)c)) {
        char *end = NULL;
        double d = strtod(jp->p, &end);
        if (end != jp->p) { jp->p = end; JVal *v = j_new(J_NUM); v->nval = d; return v; }
    }
    return NULL;
}

static JVal *j_parse(const char *s) {
    if (!s) return NULL;
    JParser jp = {s};
    return j_parse_val(&jp);
}

/* --- Data Structures --- */
typedef struct {
    char *name;
    GPtrArray *icons;   /* char* */
    char *cmd;
    GPtrArray *app_ids; /* char* */
    gboolean no_bounce;
    long win_id;
} DockItem;

typedef struct {
    long id;
    char *app_id;
    char *title;
    long workspace_id;
    gboolean is_focused;
} NiriWin;

typedef struct {
    GtkWidget *btn;
    GtkWidget *da;
    DockItem *item;
    gboolean is_dynamic;
    long win_id;
    char *app_key;

    GdkPixbuf *pb;
    double jump_y;
    double current_scale;
    double target_scale;
    double scale_vel;
    double current_x_off;
    double target_x;
    double x_vel;
    gboolean is_running;
} DockBtn;

typedef struct {
    char *name;
    DockItem *item;
    DockBtn *db;
    double start_time;
    GArray *prev_ids; /* long */
} BounceEntry;

typedef struct {
    GtkWidget *win;
    GtkWidget *dock_container;
    GtkWidget *card;
    GtkWidget *pinned_box;
    GtkWidget *dynamic_box;
    GtkWidget *separator;
    DockBtn *trash_btn;

    GPtrArray *pinned_items;    /* DockItem* */
    GPtrArray *pinned_btns;     /* DockBtn* */
    GPtrArray *dynamic_btns;    /* DockBtn* */
    GPtrArray *running_windows; /* NiriWin* */
    GPtrArray *bouncing;        /* BounceEntry* */

    gboolean is_mouse_over;
    gboolean is_menu_open;
    gboolean is_overview_open;
    gboolean has_windows_on_ws;
    guint leave_timer_id;

    gboolean is_animating;
    double current_margin;
    gint64 last_anim_us;

    gboolean is_wave_animating;
    gint64 last_wave_us;

    gboolean is_bouncing_animating;

    /* Drag & reorder */
    DockBtn *drag_btn;
    double drag_start_x;
    gboolean is_dragging;
    gboolean just_finished_drag;

    GFileMonitor *pinned_mon;
    char *last_trash_icon;
    char pinned_path[512];
} MacOSDock;

static int G_LOCK_FD = -1;
static MacOSDock *G_DOCK = NULL;

static void dock_item_free(gpointer p) {
    DockItem *it = (DockItem *)p;
    if (!it) return;
    g_free(it->name);
    g_free(it->cmd);
    if (it->icons) g_ptr_array_free(it->icons, TRUE);
    if (it->app_ids) g_ptr_array_free(it->app_ids, TRUE);
    g_free(it);
}

static DockItem *dock_item_new(const char *name, const char *cmd, gboolean no_bounce) {
    DockItem *it = g_new0(DockItem, 1);
    it->name = g_strdup(name ? name : "App");
    it->cmd = g_strdup(cmd ? cmd : "");
    it->icons = g_ptr_array_new_with_free_func(g_free);
    it->app_ids = g_ptr_array_new_with_free_func(g_free);
    it->no_bounce = no_bounce;
    return it;
}

static void niri_win_free(gpointer p) {
    NiriWin *w = (NiriWin *)p;
    if (!w) return;
    g_free(w->app_id);
    g_free(w->title);
    g_free(w);
}

static void bounce_free(gpointer p) {
    BounceEntry *b = (BounceEntry *)p;
    if (!b) return;
    g_free(b->name);
    if (b->prev_ids) g_array_free(b->prev_ids, TRUE);
    g_free(b);
}

static void enforce_single_instance(void) {
    G_LOCK_FD = open("/tmp/macos-dock.lock", O_CREAT | O_RDWR | O_CLOEXEC, 0644);
    if (G_LOCK_FD < 0) return;
    if (flock(G_LOCK_FD, LOCK_EX | LOCK_NB) != 0) exit(0);
}

static void cleanup_lock(void) {
    if (G_LOCK_FD >= 0) {
        flock(G_LOCK_FD, LOCK_UN);
        close(G_LOCK_FD);
        G_LOCK_FD = -1;
    }
}

/* --- Icon Resolution --- */
static GdkPixbuf *resolve_icon(DockItem *item, int size) {
    GtkIconTheme *theme = gtk_icon_theme_get_default();
    GdkPixbuf *pb = NULL;

    for (guint i = 0; i < item->icons->len && !pb; i++) {
        const char *c = g_ptr_array_index(item->icons, i);
        if (!c || !*c) continue;
        if (g_file_test(c, G_FILE_TEST_EXISTS)) {
            pb = gdk_pixbuf_new_from_file_at_scale(c, size, size, TRUE, NULL);
            if (pb) return pb;
        }
        char *px = g_strdup_printf("/usr/share/pixmaps/%s.png", c);
        if (g_file_test(px, G_FILE_TEST_EXISTS))
            pb = gdk_pixbuf_new_from_file_at_scale(px, size, size, TRUE, NULL);
        g_free(px);
        if (pb) return pb;

        if (gtk_icon_theme_has_icon(theme, c)) {
            pb = gtk_icon_theme_load_icon(theme, c, size, GTK_ICON_LOOKUP_FORCE_SIZE, NULL);
            if (pb) return pb;
        }
    }

    for (guint i = 0; i < item->app_ids->len && !pb; i++) {
        const char *aid = g_ptr_array_index(item->app_ids, i);
        if (!aid || !*aid) continue;
        if (gtk_icon_theme_has_icon(theme, aid)) {
            pb = gtk_icon_theme_load_icon(theme, aid, size, GTK_ICON_LOOKUP_FORCE_SIZE, NULL);
            if (pb) return pb;
        }
        char *low = g_ascii_strdown(aid, -1);
        if (gtk_icon_theme_has_icon(theme, low))
            pb = gtk_icon_theme_load_icon(theme, low, size, GTK_ICON_LOOKUP_FORCE_SIZE, NULL);
        g_free(low);
        if (pb) return pb;
    }

    if (item->name && *item->name) {
        char *low = g_ascii_strdown(item->name, -1);
        if (gtk_icon_theme_has_icon(theme, low))
            pb = gtk_icon_theme_load_icon(theme, low, size, GTK_ICON_LOOKUP_FORCE_SIZE, NULL);
        g_free(low);
        if (pb) return pb;
    }

    return gtk_icon_theme_load_icon(theme, "application-x-executable", size, GTK_ICON_LOOKUP_FORCE_SIZE, NULL);
}

static GDesktopAppInfo *find_desktop_for_aid(const char *aid, const char *title) {
    if (aid && *aid) {
        char *df = g_strdup_printf("%s.desktop", aid);
        GDesktopAppInfo *info = g_desktop_app_info_new(df);
        g_free(df);
        if (info) return info;
    }
    GList *all = g_app_info_get_all();
    GDesktopAppInfo *found = NULL;
    for (GList *l = all; l && !found; l = l->next) {
        if (!G_IS_DESKTOP_APP_INFO(l->data)) continue;
        GDesktopAppInfo *d = G_DESKTOP_APP_INFO(l->data);
        const char *id = g_app_info_get_id(G_APP_INFO(d));
        const char *nm = g_app_info_get_name(G_APP_INFO(d));
        const char *wm = g_desktop_app_info_get_startup_wm_class(d);
        if (aid && *aid) {
            if ((wm && g_ascii_strcasecmp(wm, aid) == 0) ||
                (id && g_str_has_prefix(id, aid))) {
                found = g_object_ref(d);
            }
        }
        if (!found && title && *title && nm && g_ascii_strcasecmp(nm, title) == 0) {
            found = g_object_ref(d);
        }
    }
    g_list_free_full(all, g_object_unref);
    return found;
}

/* --- Pinned JSON Persistence --- */
static void load_pinned_apps(MacOSDock *dock) {
    if (dock->pinned_items) g_ptr_array_free(dock->pinned_items, TRUE);
    dock->pinned_items = g_ptr_array_new_with_free_func(dock_item_free);

    char *content = NULL;
    if (!g_file_get_contents(dock->pinned_path, &content, NULL, NULL)) {
        char *dot = g_build_filename(g_get_home_dir(), "dotfile/niri/dock-pinned.json", NULL);
        g_file_get_contents(dot, &content, NULL, NULL);
        g_free(dot);
    }
    if (!content) return;

    JVal *root = j_parse(content);
    g_free(content);
    if (!root || root->type != J_ARR) { jval_free(root); return; }

    for (guint i = 0; i < root->arr->len; i++) {
        JVal *obj = g_ptr_array_index(root->arr, i);
        if (!obj || obj->type != J_OBJ) continue;
        DockItem *it = dock_item_new(
            j_str(obj, "name", "App"),
            j_str(obj, "cmd", ""),
            j_bool(obj, "no_bounce", FALSE)
        );
        JVal *icons = j_get(obj, "icon");
        if (icons && icons->type == J_ARR) {
            for (guint j = 0; j < icons->arr->len; j++) {
                JVal *s = g_ptr_array_index(icons->arr, j);
                if (s && s->type == J_STR && s->sval) g_ptr_array_add(it->icons, g_strdup(s->sval));
            }
        }
        JVal *aids = j_get(obj, "app_ids");
        if (aids && aids->type == J_ARR) {
            for (guint j = 0; j < aids->arr->len; j++) {
                JVal *s = g_ptr_array_index(aids->arr, j);
                if (s && s->type == J_STR && s->sval) g_ptr_array_add(it->app_ids, g_strdup(s->sval));
            }
        }
        g_ptr_array_add(dock->pinned_items, it);
    }
    jval_free(root);
}

static void json_append_escaped(GString *gs, const char *s) {
    g_string_append_c(gs, '"');
    for (const char *p = s ? s : ""; *p; p++) {
        if (*p == '"' || *p == '\\') { g_string_append_c(gs, '\\'); g_string_append_c(gs, *p); }
        else if (*p == '\n') g_string_append(gs, "\\n");
        else g_string_append_c(gs, *p);
    }
    g_string_append_c(gs, '"');
}

static void save_pinned_apps(MacOSDock *dock) {
    GString *gs = g_string_new("[\n");
    for (guint i = 0; i < dock->pinned_items->len; i++) {
        DockItem *it = g_ptr_array_index(dock->pinned_items, i);
        g_string_append(gs, "  {\n    \"name\": ");
        json_append_escaped(gs, it->name);
        g_string_append(gs, ",\n    \"icon\": [");
        for (guint j = 0; j < it->icons->len; j++) {
            if (j > 0) g_string_append(gs, ", ");
            json_append_escaped(gs, g_ptr_array_index(it->icons, j));
        }
        g_string_append(gs, "],\n    \"cmd\": ");
        json_append_escaped(gs, it->cmd);
        if (it->no_bounce) g_string_append(gs, ",\n    \"no_bounce\": true");
        g_string_append(gs, ",\n    \"app_ids\": [");
        for (guint j = 0; j < it->app_ids->len; j++) {
            if (j > 0) g_string_append(gs, ", ");
            json_append_escaped(gs, g_ptr_array_index(it->app_ids, j));
        }
        g_string_append(gs, "]\n  }");
        if (i + 1 < dock->pinned_items->len) g_string_append_c(gs, ',');
        g_string_append_c(gs, '\n');
    }
    g_string_append(gs, "]\n");
    g_file_set_contents(dock->pinned_path, gs->str, (gssize)gs->len, NULL);
    g_string_free(gs, TRUE);
}

/* --- Window Matching --- */
static gboolean str_contains_ci(const char *hay, const char *needle) {
    return hay && needle && *hay && *needle && strcasestr(hay, needle) != NULL;
}

static gboolean is_trash_win(const NiriWin *w) {
    return str_contains_ci(w->title, "trash") &&
           (str_contains_ci(w->app_id, "nautilus") || str_contains_ci(w->app_id, "thunar") ||
            str_contains_ci(w->app_id, "dolphin"));
}

static gboolean matches_item(const DockItem *item, const NiriWin *w) {
    if (!w->app_id || !*w->app_id) return FALSE;
    if (is_trash_win(w)) return FALSE;
    for (guint i = 0; i < item->app_ids->len; i++) {
        const char *m = g_ptr_array_index(item->app_ids, i);
        if (str_contains_ci(w->app_id, m) || str_contains_ci(m, w->app_id)) return TRUE;
    }
    return FALSE;
}

static GPtrArray *get_windows_for_item(MacOSDock *dock, const DockItem *item) {
    GPtrArray *out = g_ptr_array_new();
    for (guint i = 0; i < dock->running_windows->len; i++) {
        NiriWin *w = g_ptr_array_index(dock->running_windows, i);
        if (matches_item(item, w)) g_ptr_array_add(out, w);
    }
    return out;
}

/* --- Forward declarations --- */
static void request_animation(MacOSDock *dock);
static void update_dock_data(MacOSDock *dock, gboolean has_windows);
static void rebuild_pinned_dock(MacOSDock *dock);

/* --- Auto-Hide Animation --- */
static gboolean should_be_visible(MacOSDock *dock) {
    return dock->is_overview_open || dock->is_menu_open ||
           dock->is_mouse_over || !dock->has_windows_on_ws;
}

static gboolean on_anim_tick(GtkWidget *w, GdkFrameClock *fc, gpointer data) {
    (void)w;
    MacOSDock *dock = (MacOSDock *)data;
    gint64 now = gdk_frame_clock_get_frame_time(fc);
    if (dock->last_anim_us == 0) dock->last_anim_us = now;
    double dt = (double)(now - dock->last_anim_us) / 1000000.0;
    if (dt > 0.05) dt = 0.05;
    if (dt < 0.001) dt = 0.016;
    dock->last_anim_us = now;

    double target = should_be_visible(dock) ? 0.0 : -105.0;
    double diff = target - dock->current_margin;
    if (fabs(diff) > 0.5) {
        double step = dt * 16.0;
        if (step > 1.0) step = 1.0;
        dock->current_margin += diff * step;
        p_layer_set_margin(GTK_WINDOW(dock->win), EDGE_BOTTOM, (int)dock->current_margin);
        return G_SOURCE_CONTINUE;
    }
    dock->current_margin = target;
    p_layer_set_margin(GTK_WINDOW(dock->win), EDGE_BOTTOM, (int)dock->current_margin);
    dock->is_animating = FALSE;
    return G_SOURCE_REMOVE;
}

static void request_animation(MacOSDock *dock) {
    if (!dock->is_animating) {
        dock->is_animating = TRUE;
        dock->last_anim_us = 0;
        gtk_widget_add_tick_callback(dock->win, on_anim_tick, dock, NULL);
    }
}

/* --- Helper: collect all DockBtn* in order --- */
static GPtrArray *all_dock_btns(MacOSDock *dock) {
    GPtrArray *all = g_ptr_array_new();
    for (guint i = 0; i < dock->pinned_btns->len; i++)
        g_ptr_array_add(all, g_ptr_array_index(dock->pinned_btns, i));
    for (guint i = 0; i < dock->dynamic_btns->len; i++)
        g_ptr_array_add(all, g_ptr_array_index(dock->dynamic_btns, i));
    if (dock->trash_btn) g_ptr_array_add(all, dock->trash_btn);
    return all;
}

/* --- Launch Bounce Physics --- */
static gboolean on_bounce_tick(GtkWidget *w, GdkFrameClock *fc, gpointer data) {
    (void)w; (void)fc;
    MacOSDock *dock = (MacOSDock *)data;
    if (dock->bouncing->len == 0) {
        dock->is_bouncing_animating = FALSE;
        return G_SOURCE_REMOVE;
    }
    double now = g_get_monotonic_time() / 1000000.0;
    for (int i = (int)dock->bouncing->len - 1; i >= 0; i--) {
        BounceEntry *b = g_ptr_array_index(dock->bouncing, (guint)i);
        double elapsed = now - b->start_time;
        if (elapsed > 14.0) {
            if (b->db) b->db->jump_y = 0.0;
            g_ptr_array_remove_index(dock->bouncing, (guint)i);
            continue;
        }
        double cycle = fmod(elapsed, 0.50);
        double jump = (cycle < 0.38) ? (16.0 * sin((cycle / 0.38) * M_PI)) : 0.0;
        if (b->db) b->db->jump_y = jump;
    }
    gtk_widget_queue_draw(dock->card);
    gtk_widget_queue_draw(dock->win);
    if (dock->bouncing->len == 0) {
        dock->is_bouncing_animating = FALSE;
        return G_SOURCE_REMOVE;
    }
    return G_SOURCE_CONTINUE;
}

static void start_bouncing(MacOSDock *dock, DockItem *item, DockBtn *db) {
    for (guint i = 0; i < dock->bouncing->len; i++) {
        BounceEntry *b = g_ptr_array_index(dock->bouncing, i);
        if (strcmp(b->name, item->name) == 0) return;
    }
    BounceEntry *b = g_new0(BounceEntry, 1);
    b->name = g_strdup(item->name);
    b->item = item;
    b->db = db;
    b->start_time = g_get_monotonic_time() / 1000000.0;
    b->prev_ids = g_array_new(FALSE, FALSE, sizeof(long));
    GPtrArray *cur = get_windows_for_item(dock, item);
    for (guint i = 0; i < cur->len; i++) {
        NiriWin *w = g_ptr_array_index(cur, i);
        g_array_append_val(b->prev_ids, w->id);
    }
    g_ptr_array_free(cur, TRUE);
    g_ptr_array_add(dock->bouncing, b);
    if (!dock->is_bouncing_animating) {
        dock->is_bouncing_animating = TRUE;
        gtk_widget_add_tick_callback(dock->win, on_bounce_tick, dock, NULL);
    }
}

static void stop_bouncing(MacOSDock *dock, const char *name) {
    for (int i = (int)dock->bouncing->len - 1; i >= 0; i--) {
        BounceEntry *b = g_ptr_array_index(dock->bouncing, (guint)i);
        if (strcmp(b->name, name) == 0) {
            if (b->db) b->db->jump_y = 0.0;
            g_ptr_array_remove_index(dock->bouncing, (guint)i);
        }
    }
    gtk_widget_queue_draw(dock->card);
    gtk_widget_queue_draw(dock->win);
}

/* --- 120Hz BuildUI Spring Wave Magnification --- */
static gboolean on_wave_tick(GtkWidget *w, GdkFrameClock *fc, gpointer data) {
    (void)w;
    MacOSDock *dock = (MacOSDock *)data;
    gint64 now = gdk_frame_clock_get_frame_time(fc);
    double dt = (dock->last_wave_us == 0) ? 0.016 : (double)(now - dock->last_wave_us) / 1000000.0;
    if (dt > 0.033) dt = 0.033;
    if (dt < 0.001) dt = 0.001;
    dock->last_wave_us = now;

    const double STIFFNESS = 280.0, DAMPING = 28.0;
    GPtrArray *btns = all_dock_btns(dock);
    gboolean any_moving = FALSE;

    for (guint i = 0; i < btns->len; i++) {
        DockBtn *db = g_ptr_array_index(btns, i);
        double diff_s = db->target_scale - db->current_scale;
        if (fabs(diff_s) > 0.003 || fabs(db->scale_vel) > 0.01) {
            any_moving = TRUE;
            double fs = diff_s * STIFFNESS - db->scale_vel * DAMPING;
            db->scale_vel += fs * dt;
            db->current_scale += db->scale_vel * dt;
            if (db->current_scale < 1.0) { db->current_scale = 1.0; db->scale_vel = 0.0; }
        } else {
            db->current_scale = db->target_scale;
            db->scale_vel = 0.0;
        }

        double diff_x = db->target_x - db->current_x_off;
        if (fabs(diff_x) > 0.05 || fabs(db->x_vel) > 0.5) {
            any_moving = TRUE;
            double fx = diff_x * STIFFNESS - db->x_vel * DAMPING;
            db->x_vel += fx * dt;
            db->current_x_off += db->x_vel * dt;
        } else {
            db->current_x_off = db->target_x;
            db->x_vel = 0.0;
        }
    }
    gtk_widget_queue_draw(dock->card);
    gtk_widget_queue_draw(dock->win);
    g_ptr_array_free(btns, TRUE);

    if (!any_moving) {
        dock->is_wave_animating = FALSE;
        dock->last_wave_us = 0;
        return G_SOURCE_REMOVE;
    }
    return G_SOURCE_CONTINUE;
}

static void start_wave_animation(MacOSDock *dock) {
    if (!dock->is_wave_animating) {
        dock->is_wave_animating = TRUE;
        dock->last_wave_us = 0;
        gtk_widget_add_tick_callback(dock->win, on_wave_tick, dock, NULL);
    }
}

static void update_hover_wave(MacOSDock *dock, double mouse_card_x) {
    if (dock->is_dragging) return;
    const double DISTANCE = 120.0, SCALE = 1.55, NUDGE = 14.0;
    GPtrArray *btns = all_dock_btns(dock);
    gboolean any_active = FALSE;

    for (guint i = 0; i < btns->len; i++) {
        DockBtn *db = g_ptr_array_index(btns, i);
        int cx, cy;
        if (!gtk_widget_translate_coordinates(db->btn, dock->card, 0, 0, &cx, &cy)) continue;
        GtkAllocation alloc;
        gtk_widget_get_allocation(db->btn, &alloc);
        double bw = alloc.width > 0 ? alloc.width : 48.0;
        double center_x = cx + bw / 2.0;
        double d = mouse_card_x - center_x;
        double abs_d = fabs(d);

        if (abs_d < DISTANCE) {
            double u = abs_d / DISTANCE;
            db->target_scale = 1.0 + (SCALE - 1.0) * 0.5 * (1.0 + cos(M_PI * u));
            db->target_x = (abs_d > 0.5) ? copysign(sin(M_PI * u) * NUDGE, -d) : 0.0;
        } else {
            db->target_scale = 1.0;
            db->target_x = 0.0;
        }
        if (fabs(db->target_scale - db->current_scale) > 0.003 ||
            fabs(db->target_x - db->current_x_off) > 0.05 ||
            fabs(db->scale_vel) > 0.01 || fabs(db->x_vel) > 0.5)
            any_active = TRUE;
    }
    g_ptr_array_free(btns, TRUE);
    if (any_active) start_wave_animation(dock);
}

static void clear_hover_wave(MacOSDock *dock) {
    GPtrArray *btns = all_dock_btns(dock);
    gboolean any = FALSE;
    for (guint i = 0; i < btns->len; i++) {
        DockBtn *db = g_ptr_array_index(btns, i);
        db->target_scale = 1.0;
        db->target_x = 0.0;
        if (fabs(db->current_scale - 1.0) > 0.003 || fabs(db->current_x_off) > 0.05 ||
            fabs(db->scale_vel) > 0.01 || fabs(db->x_vel) > 0.5)
            any = TRUE;
    }
    g_ptr_array_free(btns, TRUE);
    if (any) start_wave_animation(dock);
}

static void handle_mouse_motion(MacOSDock *dock, GtkWidget *widget, double ex, double ey) {
    if (dock->is_dragging) return;
    if (!dock->is_mouse_over) {
        dock->is_mouse_over = TRUE;
        request_animation(dock);
    }
    if (dock->leave_timer_id) {
        g_source_remove(dock->leave_timer_id);
        dock->leave_timer_id = 0;
    }
    int cx, cy;
    if (!gtk_widget_translate_coordinates(widget, dock->card, (int)ex, (int)ey, &cx, &cy)) return;
    GtkAllocation alloc;
    gtk_widget_get_allocation(dock->card, &alloc);
    int cw = alloc.width > 0 ? alloc.width : 550;
    int ch = alloc.height > 0 ? alloc.height : 66;
    if (cx >= -15 && cx <= cw + 15 && cy >= -45 && cy <= ch + 15)
        update_hover_wave(dock, (double)cx);
    else
        clear_hover_wave(dock);
}

/* --- Drawing Icons & Active Dots --- */
static gboolean on_icon_draw(GtkWidget *w, cairo_t *cr, gpointer data) {
    DockBtn *db = (DockBtn *)data;
    if (!db->pb) return FALSE;
    GtkAllocation alloc;
    gtk_widget_get_allocation(w, &alloc);
    int aw = alloc.width > 0 ? alloc.width : 48;
    int ah = alloc.height > 0 ? alloc.height : 60;

    double target_size = 42.0 * db->current_scale;
    int pb_w = gdk_pixbuf_get_width(db->pb);
    double x = (aw - target_size) / 2.0 + db->current_x_off;
    double extra_lift = (db->current_scale - 1.0) * 10.0 + db->jump_y;
    double y = (ah - 7.2) - target_size - extra_lift;

    cairo_save(cr);
    cairo_reset_clip(cr);
    cairo_translate(cr, x, y);
    double s = target_size / (double)pb_w;
    cairo_scale(cr, s, s);
    gdk_cairo_set_source_pixbuf(cr, db->pb, 0, 0);
    cairo_pattern_set_filter(cairo_get_source(cr), CAIRO_FILTER_BILINEAR);
    cairo_paint(cr);
    cairo_restore(cr);

    if (db->is_running) {
        cairo_save(cr);
        cairo_reset_clip(cr);
        double dx = (aw / 2.0) + db->current_x_off;
        double dy = (ah - 3.2) - (db->jump_y * 0.2);
        cairo_arc(cr, dx, dy, 2.8, 0, 2 * M_PI);
        GdkRGBA rgba;
        if (gtk_style_context_lookup_color(gtk_widget_get_style_context(w), "accent-purple", &rgba))
            cairo_set_source_rgba(cr, rgba.red, rgba.green, rgba.blue, 0.95);
        else
            cairo_set_source_rgba(cr, 0.25, 0.46, 0.77, 0.95);
        cairo_fill(cr);
        cairo_restore(cr);
    }
    return FALSE;
}

/* --- Context Menu & Actions --- */
static void on_menu_deactivated(GtkWidget *menu, gpointer data) {
    (void)menu;
    MacOSDock *dock = (MacOSDock *)data;
    dock->is_menu_open = FALSE;
    request_animation(dock);
}

static void launch_cmd(const char *cmd) {
    if (!cmd || !*cmd) return;
    char *argv[] = {"sh", "-c", (char *)cmd, NULL};
    g_spawn_async(NULL, argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL,
                  NULL, NULL, NULL, NULL);
}

static void focus_niri_win(long win_id) {
    char *cmd = g_strdup_printf("niri msg action focus-window --id %ld", win_id);
    launch_cmd(cmd);
    g_free(cmd);
}

static void close_niri_win(long win_id) {
    char *cmd = g_strdup_printf("niri msg action close-window --id %ld", win_id);
    launch_cmd(cmd);
    g_free(cmd);
}

typedef struct {
    MacOSDock *dock;
    DockBtn *db;
} MenuActionCtx;

static void on_menu_open_cb(GtkMenuItem *mi, gpointer data) {
    (void)mi;
    MenuActionCtx *ctx = (MenuActionCtx *)data;
    if (ctx->db->item->cmd && *ctx->db->item->cmd) launch_cmd(ctx->db->item->cmd);
}

static void on_menu_focus_cb(GtkMenuItem *mi, gpointer data) {
    (void)mi;
    long wid = GPOINTER_TO_INT(data);
    focus_niri_win(wid);
}

static void on_menu_quit_cb(GtkMenuItem *mi, gpointer data) {
    (void)mi;
    MenuActionCtx *ctx = (MenuActionCtx *)data;
    GPtrArray *wins = get_windows_for_item(ctx->dock, ctx->db->item);
    for (guint i = 0; i < wins->len; i++) {
        NiriWin *w = g_ptr_array_index(wins, i);
        close_niri_win(w->id);
    }
    g_ptr_array_free(wins, TRUE);
}

static void on_menu_unpin_cb(GtkMenuItem *mi, gpointer data) {
    (void)mi;
    MenuActionCtx *ctx = (MenuActionCtx *)data;
    for (guint i = 0; i < ctx->dock->pinned_items->len; i++) {
        if (g_ptr_array_index(ctx->dock->pinned_items, i) == ctx->db->item) {
            g_ptr_array_remove_index(ctx->dock->pinned_items, i);
            save_pinned_apps(ctx->dock);
            rebuild_pinned_dock(ctx->dock);
            break;
        }
    }
}

static void on_menu_pin_cb(GtkMenuItem *mi, gpointer data) {
    (void)mi;
    MenuActionCtx *ctx = (MenuActionCtx *)data;
    DockItem *src = ctx->db->item;
    const char *aid = src->app_ids->len > 0 ? g_ptr_array_index(src->app_ids, 0) : "";
    GDesktopAppInfo *dinfo = find_desktop_for_aid(aid, src->name);
    const char *cmd = dinfo ? g_app_info_get_commandline(G_APP_INFO(dinfo)) : "";
    DockItem *ni = dock_item_new(src->name, cmd ? cmd : "", FALSE);
    for (guint i = 0; i < src->icons->len; i++)
        g_ptr_array_add(ni->icons, g_strdup(g_ptr_array_index(src->icons, i)));
    for (guint i = 0; i < src->app_ids->len; i++)
        g_ptr_array_add(ni->app_ids, g_strdup(g_ptr_array_index(src->app_ids, i)));
    if (dinfo) g_object_unref(dinfo);
    g_ptr_array_add(ctx->dock->pinned_items, ni);
    save_pinned_apps(ctx->dock);
    rebuild_pinned_dock(ctx->dock);
}

static void on_menu_empty_trash_cb(GtkMenuItem *mi, gpointer data) {
    (void)mi; (void)data;
    launch_cmd("gio trash --empty 2>/dev/null || rm -rf ~/.local/share/Trash/files/* ~/.local/share/Trash/info/*");
}

static void on_menu_reload_cb(GtkMenuItem *mi, gpointer data) {
    (void)mi;
    MacOSDock *dock = (MacOSDock *)data;
    load_pinned_apps(dock);
    rebuild_pinned_dock(dock);
}

static GtkWidget *make_menu_item(const char *label, const char *icon_name, gboolean is_header, gboolean is_danger) {
    GtkWidget *mi = gtk_menu_item_new();
    GtkWidget *hbox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    if (is_header) gtk_style_context_add_class(gtk_widget_get_style_context(mi), "menu-header");
    if (is_danger) gtk_style_context_add_class(gtk_widget_get_style_context(mi), "menu-danger");
    if (icon_name && !is_header) {
        GtkWidget *img = gtk_image_new_from_icon_name(icon_name, GTK_ICON_SIZE_MENU);
        gtk_box_pack_start(GTK_BOX(hbox), img, FALSE, FALSE, 0);
    }
    GtkWidget *lbl = gtk_label_new(label);
    gtk_label_set_xalign(GTK_LABEL(lbl), 0.0);
    gtk_box_pack_start(GTK_BOX(hbox), lbl, TRUE, TRUE, 0);
    gtk_container_add(GTK_CONTAINER(mi), hbox);
    if (is_header) gtk_widget_set_sensitive(mi, FALSE);
    return mi;
}

static gboolean item_has_kw(const DockItem *item, const char *kw) {
    if (str_contains_ci(item->name, kw)) return TRUE;
    for (guint i = 0; i < item->app_ids->len; i++) {
        if (str_contains_ci(g_ptr_array_index(item->app_ids, i), kw)) return TRUE;
    }
    return FALSE;
}

static gboolean supports_new_window(const DockItem *item) {
    const char *known[] = {"zen", "browser", "firefox", "chrome", "chromium", "nautilus", "files", "code", "codium", "terminal", "kitty", "foot", "alacritty"};
    for (size_t i = 0; i < sizeof(known) / sizeof(known[0]); i++) {
        if (item_has_kw(item, known[i])) return TRUE;
    }
    const char *aid = item->app_ids->len > 0 ? g_ptr_array_index(item->app_ids, 0) : "";
    GDesktopAppInfo *dinfo = find_desktop_for_aid(aid, item->name);
    if (dinfo) {
        const char *const *acts = g_desktop_app_info_list_actions(dinfo);
        for (int i = 0; acts && acts[i]; i++) {
            if (strcmp(acts[i], "new-window") == 0 || strcmp(acts[i], "new-empty-window") == 0) {
                g_object_unref(dinfo);
                return TRUE;
            }
        }
        g_object_unref(dinfo);
    }
    return FALSE;
}

static void on_menu_new_win_cb(GtkMenuItem *mi, gpointer data) {
    (void)mi;
    MenuActionCtx *ctx = (MenuActionCtx *)data;
    DockItem *item = ctx->db->item;
    if (!item->no_bounce) start_bouncing(ctx->dock, item, ctx->db);
    if (item_has_kw(item, "zen")) { launch_cmd("flatpak run app.zen_browser.zen --new-window"); return; }
    if (item_has_kw(item, "nautilus") || item_has_kw(item, "files")) { launch_cmd("nautilus --new-window"); return; }
    if (item_has_kw(item, "code")) { launch_cmd("code --new-window"); return; }
    if (item_has_kw(item, "kitty") || item_has_kw(item, "terminal")) { launch_cmd("kitty"); return; }
    if (item_has_kw(item, "firefox")) { launch_cmd("firefox --new-window"); return; }
    if (item_has_kw(item, "chrome")) { launch_cmd("google-chrome --new-window"); return; }
    const char *aid = item->app_ids->len > 0 ? g_ptr_array_index(item->app_ids, 0) : "";
    GDesktopAppInfo *dinfo = find_desktop_for_aid(aid, item->name);
    if (dinfo) {
        const char *const *acts = g_desktop_app_info_list_actions(dinfo);
        for (int i = 0; acts && acts[i]; i++) {
            if (strcmp(acts[i], "new-window") == 0 || strcmp(acts[i], "new-empty-window") == 0) {
                g_desktop_app_info_launch_action(dinfo, acts[i], NULL);
                g_object_unref(dinfo);
                return;
            }
        }
        g_object_unref(dinfo);
    }
    if (item->cmd && *item->cmd) launch_cmd(item->cmd);
}

static void on_menu_private_win_cb(GtkMenuItem *mi, gpointer data) {
    (void)mi;
    MenuActionCtx *ctx = (MenuActionCtx *)data;
    DockItem *item = ctx->db->item;
    if (!item->no_bounce) start_bouncing(ctx->dock, item, ctx->db);
    if (item_has_kw(item, "zen")) launch_cmd("flatpak run app.zen_browser.zen --private-window");
    else if (item_has_kw(item, "firefox")) launch_cmd("firefox --private-window");
    else if (item_has_kw(item, "chrome") || item_has_kw(item, "chromium")) launch_cmd("google-chrome --incognito");
}

static void show_context_menu(MacOSDock *dock, DockBtn *db, GdkEventButton *ev) {
    dock->is_menu_open = TRUE;
    request_animation(dock);

    GtkWidget *menu = gtk_menu_new();
    gtk_style_context_add_class(gtk_widget_get_style_context(menu), "dock-menu");
    g_signal_connect(menu, "deactivate", G_CALLBACK(on_menu_deactivated), dock);

    MenuActionCtx *ctx = g_new0(MenuActionCtx, 1);
    ctx->dock = dock;
    ctx->db = db;
    g_object_set_data_full(G_OBJECT(menu), "ctx", ctx, g_free);

    GtkWidget *hdr = make_menu_item(db->item->name, NULL, TRUE, FALSE);
    gtk_menu_shell_append(GTK_MENU_SHELL(menu), hdr);
    gtk_menu_shell_append(GTK_MENU_SHELL(menu), gtk_separator_menu_item_new());

    if (strcmp(db->item->name, "Trash") == 0) {
        GtkWidget *open_t = make_menu_item("Open Trash", "user-trash", FALSE, FALSE);
        g_signal_connect(open_t, "activate", G_CALLBACK(on_menu_open_cb), ctx);
        gtk_menu_shell_append(GTK_MENU_SHELL(menu), open_t);

        GtkWidget *emp = make_menu_item("Empty Trash", "edit-delete-symbolic", FALSE, TRUE);
        g_signal_connect(emp, "activate", G_CALLBACK(on_menu_empty_trash_cb), dock);
        gtk_menu_shell_append(GTK_MENU_SHELL(menu), emp);
    } else {
        GPtrArray *wins = get_windows_for_item(dock, db->item);
        if (wins->len > 0) {
            for (guint i = 0; i < wins->len; i++) {
                NiriWin *w = g_ptr_array_index(wins, i);
                char *lbl = g_strdup_printf("Focus: %.36s", w->title);
                GtkWidget *fi = make_menu_item(lbl, "window-new-symbolic", FALSE, FALSE);
                g_signal_connect(fi, "activate", G_CALLBACK(on_menu_focus_cb), GINT_TO_POINTER((int)w->id));
                gtk_menu_shell_append(GTK_MENU_SHELL(menu), fi);
                g_free(lbl);
            }
            gtk_menu_shell_append(GTK_MENU_SHELL(menu), gtk_separator_menu_item_new());
        } else if (db->item->cmd && *db->item->cmd) {
            GtkWidget *oi = make_menu_item("Open", "system-run-symbolic", FALSE, FALSE);
            g_signal_connect(oi, "activate", G_CALLBACK(on_menu_open_cb), ctx);
            gtk_menu_shell_append(GTK_MENU_SHELL(menu), oi);
        }

        if (supports_new_window(db->item)) {
            GtkWidget *nwi = make_menu_item("New Window", "window-new-symbolic", FALSE, FALSE);
            g_signal_connect(nwi, "activate", G_CALLBACK(on_menu_new_win_cb), ctx);
            gtk_menu_shell_append(GTK_MENU_SHELL(menu), nwi);
        }
        if (item_has_kw(db->item, "zen") || item_has_kw(db->item, "firefox")) {
            GtkWidget *pwi = make_menu_item("New Private Window", "security-high-symbolic", FALSE, FALSE);
            g_signal_connect(pwi, "activate", G_CALLBACK(on_menu_private_win_cb), ctx);
            gtk_menu_shell_append(GTK_MENU_SHELL(menu), pwi);
        } else if (item_has_kw(db->item, "chrome") || item_has_kw(db->item, "chromium")) {
            GtkWidget *iwi = make_menu_item("New Incognito Window", "security-high-symbolic", FALSE, FALSE);
            g_signal_connect(iwi, "activate", G_CALLBACK(on_menu_private_win_cb), ctx);
            gtk_menu_shell_append(GTK_MENU_SHELL(menu), iwi);
        }

        if (!db->is_dynamic) {
            GtkWidget *ui = make_menu_item("Remove from Dock", "list-remove-symbolic", FALSE, FALSE);
            g_signal_connect(ui, "activate", G_CALLBACK(on_menu_unpin_cb), ctx);
            gtk_menu_shell_append(GTK_MENU_SHELL(menu), ui);
        } else {
            GtkWidget *pi = make_menu_item("Keep in Dock", "pin-symbolic", FALSE, FALSE);
            g_signal_connect(pi, "activate", G_CALLBACK(on_menu_pin_cb), ctx);
            gtk_menu_shell_append(GTK_MENU_SHELL(menu), pi);
        }

        if (wins->len > 0) {
            gtk_menu_shell_append(GTK_MENU_SHELL(menu), gtk_separator_menu_item_new());
            GtkWidget *qi = make_menu_item("Quit", "application-exit-symbolic", FALSE, TRUE);
            g_signal_connect(qi, "activate", G_CALLBACK(on_menu_quit_cb), ctx);
            gtk_menu_shell_append(GTK_MENU_SHELL(menu), qi);
        }
        g_ptr_array_free(wins, TRUE);
    }

    gtk_menu_shell_append(GTK_MENU_SHELL(menu), gtk_separator_menu_item_new());
    GtkWidget *ri = make_menu_item("Reload Dock", "view-refresh-symbolic", FALSE, FALSE);
    g_signal_connect(ri, "activate", G_CALLBACK(on_menu_reload_cb), dock);
    gtk_menu_shell_append(GTK_MENU_SHELL(menu), ri);

    gtk_widget_show_all(menu);
    gtk_menu_popup_at_widget(GTK_MENU(menu), db->btn, GDK_GRAVITY_NORTH, GDK_GRAVITY_SOUTH, (GdkEvent *)ev);
}

/* --- Item Events & Drag Reorder --- */
static gboolean on_item_press(GtkWidget *w, GdkEventButton *ev, gpointer data) {
    (void)w;
    DockBtn *db = (DockBtn *)data;
    MacOSDock *dock = G_DOCK;
    if (ev->button == 3) {
        show_context_menu(dock, db, ev);
        return TRUE;
    }
    if (ev->button == 2) {
        if (db->item->cmd && *db->item->cmd) launch_cmd(db->item->cmd);
        return TRUE;
    }
    if (ev->button == 1 && !db->is_dynamic && strcmp(db->item->name, "Trash") != 0) {
        dock->drag_btn = db;
        dock->drag_start_x = ev->x_root;
        dock->is_dragging = FALSE;
    }
    return FALSE;
}

static gboolean on_item_motion(GtkWidget *w, GdkEventMotion *ev, gpointer data) {
    DockBtn *db = (DockBtn *)data;
    MacOSDock *dock = G_DOCK;
    if (dock->drag_btn == db && (ev->state & GDK_BUTTON1_MASK)) {
        if (!dock->is_dragging && fabs(ev->x_root - dock->drag_start_x) > 12.0) {
            dock->is_dragging = TRUE;
            clear_hover_wave(dock);
            gtk_style_context_add_class(gtk_widget_get_style_context(db->btn), "dragging");
        }
        if (dock->is_dragging) {
            int cx, cy;
            if (gtk_widget_translate_coordinates(w, dock->pinned_box, (int)ev->x, (int)ev->y, &cx, &cy)) {
                int target_idx = -1;
                for (guint i = 0; i < dock->pinned_btns->len; i++) {
                    DockBtn *cand = g_ptr_array_index(dock->pinned_btns, i);
                    GtkAllocation al;
                    gtk_widget_get_allocation(cand->btn, &al);
                    if (cx >= al.x && cx <= al.x + al.width) { target_idx = (int)i; break; }
                }
                int cur_idx = -1;
                for (guint i = 0; i < dock->pinned_btns->len; i++)
                    if (g_ptr_array_index(dock->pinned_btns, i) == db) { cur_idx = (int)i; break; }
                if (target_idx >= 0 && cur_idx >= 0 && target_idx != cur_idx) {
                    gtk_box_reorder_child(GTK_BOX(dock->pinned_box), db->btn, target_idx);
                    gpointer btmp = g_ptr_array_steal_index(dock->pinned_btns, (guint)cur_idx);
                    g_ptr_array_insert(dock->pinned_btns, target_idx, btmp);

                    gpointer itmp = g_ptr_array_steal_index(dock->pinned_items, (guint)cur_idx);
                    g_ptr_array_insert(dock->pinned_items, target_idx, itmp);
                }
            }
            return TRUE;
        }
    }
    handle_mouse_motion(dock, w, ev->x, ev->y);
    return TRUE;
}

static gboolean clear_just_drag_cb(gpointer data) {
    ((MacOSDock *)data)->just_finished_drag = FALSE;
    return G_SOURCE_REMOVE;
}

static gboolean on_item_release(GtkWidget *w, GdkEventButton *ev, gpointer data) {
    (void)w; (void)ev; (void)data;
    MacOSDock *dock = G_DOCK;
    if (dock->drag_btn) {
        if (dock->is_dragging) {
            gtk_style_context_remove_class(gtk_widget_get_style_context(dock->drag_btn->btn), "dragging");
            save_pinned_apps(dock);
            dock->just_finished_drag = TRUE;
            g_timeout_add(150, clear_just_drag_cb, dock);
        }
        dock->drag_btn = NULL;
        dock->is_dragging = FALSE;
    }
    return FALSE;
}

static gboolean on_item_enter(GtkWidget *w, GdkEventCrossing *ev, gpointer data) {
    (void)data;
    handle_mouse_motion(G_DOCK, w, ev->x, ev->y);
    return FALSE;
}

static void on_item_clicked(GtkButton *btn, gpointer data) {
    (void)btn;
    DockBtn *db = (DockBtn *)data;
    MacOSDock *dock = G_DOCK;
    if (dock->just_finished_drag || dock->is_dragging) return;

    GPtrArray *wins = get_windows_for_item(dock, db->item);
    if (wins->len > 0) {
        int f_idx = -1;
        for (guint i = 0; i < wins->len; i++) {
            NiriWin *w = g_ptr_array_index(wins, i);
            if (w->is_focused) { f_idx = (int)i; break; }
        }
        NiriWin *target = (f_idx >= 0 && wins->len > 1)
            ? g_ptr_array_index(wins, (guint)((f_idx + 1) % (int)wins->len))
            : g_ptr_array_index(wins, 0);
        focus_niri_win(target->id);
    } else if (db->is_dynamic && db->win_id > 0) {
        focus_niri_win(db->win_id);
    } else if (db->item->cmd && *db->item->cmd) {
        if (!db->item->no_bounce && strcmp(db->item->name, "Trash") != 0)
            start_bouncing(dock, db->item, db);
        launch_cmd(db->item->cmd);
    }
    g_ptr_array_free(wins, TRUE);
}

static void dock_btn_free(gpointer p) {
    DockBtn *db = (DockBtn *)p;
    if (!db) return;
    if (db->pb) g_object_unref(db->pb);
    g_free(db->app_key);
    if (db->is_dynamic && db->item) dock_item_free(db->item);
    g_free(db);
}

static DockBtn *create_dock_btn(DockItem *item, gboolean is_dynamic, long win_id) {
    DockBtn *db = g_new0(DockBtn, 1);
    db->item = item;
    db->is_dynamic = is_dynamic;
    db->win_id = win_id;
    db->current_scale = 1.0;
    db->target_scale = 1.0;
    db->is_running = is_dynamic;
    db->pb = resolve_icon(item, 64);

    db->btn = gtk_button_new();
    gtk_widget_set_name(db->btn, "dock-item");
    gtk_button_set_relief(GTK_BUTTON(db->btn), GTK_RELIEF_NONE);
    gtk_widget_set_can_focus(db->btn, FALSE);
    gtk_widget_set_tooltip_text(db->btn, item->name);

    GtkWidget *vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_valign(vbox, GTK_ALIGN_CENTER);
    gtk_widget_set_halign(vbox, GTK_ALIGN_CENTER);
    gtk_container_add(GTK_CONTAINER(db->btn), vbox);

    db->da = gtk_drawing_area_new();
    gtk_widget_set_has_window(db->da, FALSE);
    gtk_widget_set_size_request(db->da, 48, 60);
    gtk_widget_set_name(db->da, "dock-icon-area");
    g_signal_connect(db->da, "draw", G_CALLBACK(on_icon_draw), db);
    gtk_box_pack_start(GTK_BOX(vbox), db->da, TRUE, TRUE, 0);

    gtk_widget_add_events(db->btn, GDK_BUTTON_PRESS_MASK | GDK_BUTTON_RELEASE_MASK |
                                   GDK_POINTER_MOTION_MASK | GDK_ENTER_NOTIFY_MASK | GDK_LEAVE_NOTIFY_MASK);
    g_signal_connect(db->btn, "button-press-event", G_CALLBACK(on_item_press), db);
    g_signal_connect(db->btn, "button-release-event", G_CALLBACK(on_item_release), db);
    g_signal_connect(db->btn, "motion-notify-event", G_CALLBACK(on_item_motion), db);
    g_signal_connect(db->btn, "enter-notify-event", G_CALLBACK(on_item_enter), db);
    g_signal_connect(db->btn, "clicked", G_CALLBACK(on_item_clicked), db);
    return db;
}

/* --- Rebuild & Update --- */
static void clear_container(GtkWidget *box) {
    GList *ch = gtk_container_get_children(GTK_CONTAINER(box));
    for (GList *l = ch; l; l = l->next)
        gtk_container_remove(GTK_CONTAINER(box), GTK_WIDGET(l->data));
    g_list_free(ch);
}

static void rebuild_pinned_dock(MacOSDock *dock) {
    clear_container(dock->pinned_box);
    g_ptr_array_set_size(dock->pinned_btns, 0);
    for (guint i = 0; i < dock->pinned_items->len; i++) {
        DockItem *it = g_ptr_array_index(dock->pinned_items, i);
        DockBtn *db = create_dock_btn(it, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(dock->pinned_box), db->btn, FALSE, FALSE, 0);
        g_ptr_array_add(dock->pinned_btns, db);
    }
    gtk_widget_show_all(dock->pinned_box);
    update_dock_data(dock, dock->has_windows_on_ws);
}

static gboolean check_trash_full(void) {
    char *p = g_build_filename(g_get_home_dir(), ".local/share/Trash/files", NULL);
    DIR *dp = opendir(p);
    gboolean full = FALSE;
    if (dp) {
        struct dirent *de;
        while ((de = readdir(dp)) != NULL) {
            if (strcmp(de->d_name, ".") != 0 && strcmp(de->d_name, "..") != 0) { full = TRUE; break; }
        }
        closedir(dp);
    }
    g_free(p);
    return full;
}

static void update_dock_data(MacOSDock *dock, gboolean has_windows) {
    dock->has_windows_on_ws = has_windows;
    request_animation(dock);

    /* Stop bouncing for newly opened windows */
    for (int i = (int)dock->bouncing->len - 1; i >= 0; i--) {
        BounceEntry *b = g_ptr_array_index(dock->bouncing, (guint)i);
        GPtrArray *cur = get_windows_for_item(dock, b->item);
        gboolean opened = FALSE;
        for (guint j = 0; j < cur->len && !opened; j++) {
            NiriWin *w = g_ptr_array_index(cur, j);
            gboolean was_there = FALSE;
            for (guint k = 0; k < b->prev_ids->len; k++)
                if (g_array_index(b->prev_ids, long, k) == w->id) { was_there = TRUE; break; }
            if (!was_there) opened = TRUE;
        }
        g_ptr_array_free(cur, TRUE);
        if (opened) stop_bouncing(dock, b->name);
    }

    /* Update running dots on pinned items */
    for (guint i = 0; i < dock->pinned_btns->len; i++) {
        DockBtn *db = g_ptr_array_index(dock->pinned_btns, i);
        GPtrArray *wins = get_windows_for_item(dock, db->item);
        gboolean running = (wins->len > 0);
        g_ptr_array_free(wins, TRUE);
        if (db->is_running != running) {
            db->is_running = running;
            gtk_widget_queue_draw(db->da);
        }
    }

    /* Update Trash icon */
    if (dock->trash_btn) {
        const char *ti = check_trash_full() ? "user-trash-full" : "user-trash";
        if (!dock->last_trash_icon || strcmp(dock->last_trash_icon, ti) != 0) {
            g_free(dock->last_trash_icon);
            dock->last_trash_icon = g_strdup(ti);
            GdkPixbuf *npb = gtk_icon_theme_load_icon(gtk_icon_theme_get_default(), ti, 64, GTK_ICON_LOOKUP_FORCE_SIZE, NULL);
            if (npb) {
                if (dock->trash_btn->pb) g_object_unref(dock->trash_btn->pb);
                dock->trash_btn->pb = npb;
                gtk_widget_queue_draw(dock->trash_btn->da);
            }
        }
    }

    /* Dynamic unpinned running apps */
    GPtrArray *unpinned = g_ptr_array_new();
    GHashTable *seen = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    for (guint i = 0; i < dock->running_windows->len; i++) {
        NiriWin *w = g_ptr_array_index(dock->running_windows, i);
        if (is_trash_win(w)) continue;
        gboolean pinned = FALSE;
        for (guint j = 0; j < dock->pinned_items->len && !pinned; j++) {
            DockItem *pi = g_ptr_array_index(dock->pinned_items, j);
            if (matches_item(pi, w)) pinned = TRUE;
        }
        if (pinned) continue;
        const char *raw_k = (w->app_id && *w->app_id) ? w->app_id : (w->title ? w->title : "win");
        char *key = g_ascii_strdown(raw_k, -1);
        if (!g_hash_table_contains(seen, key)) {
            g_hash_table_add(seen, key);
            g_ptr_array_add(unpinned, w);
        } else {
            g_free(key);
        }
    }
    g_hash_table_destroy(seen);

    gboolean same = (unpinned->len == dock->dynamic_btns->len);
    for (guint i = 0; same && i < unpinned->len; i++) {
        NiriWin *w = g_ptr_array_index(unpinned, i);
        DockBtn *db = g_ptr_array_index(dock->dynamic_btns, i);
        const char *raw_k = (w->app_id && *w->app_id) ? w->app_id : (w->title ? w->title : "win");
        if (g_ascii_strcasecmp(raw_k, db->app_key) != 0) same = FALSE;
    }

    if (!same) {
        clear_container(dock->dynamic_box);
        g_ptr_array_set_size(dock->dynamic_btns, 0);
        for (guint i = 0; i < unpinned->len; i++) {
            NiriWin *w = g_ptr_array_index(unpinned, i);
            const char *aid = w->app_id ? w->app_id : "";
            const char *title = w->title ? w->title : "App";
            GDesktopAppInfo *dinfo = find_desktop_for_aid(aid, title);
            const char *dname = dinfo ? g_app_info_get_name(G_APP_INFO(dinfo)) : (*aid ? aid : title);
            DockItem *it = dock_item_new(dname, "", FALSE);
            if (dinfo) {
                GIcon *gi = g_app_info_get_icon(G_APP_INFO(dinfo));
                if (gi) {
                    char *is = g_icon_to_string(gi);
                    if (is) { g_ptr_array_add(it->icons, is); }
                }
                const char *did = g_app_info_get_id(G_APP_INFO(dinfo));
                if (did) g_ptr_array_add(it->app_ids, g_strdup(did));
                g_object_unref(dinfo);
            }
            if (*aid) {
                g_ptr_array_add(it->icons, g_strdup(aid));
                g_ptr_array_add(it->app_ids, g_strdup(aid));
            }
            DockBtn *db = create_dock_btn(it, TRUE, w->id);
            db->app_key = g_ascii_strdown(*aid ? aid : title, -1);
            gtk_box_pack_start(GTK_BOX(dock->dynamic_box), db->btn, FALSE, FALSE, 0);
            g_ptr_array_add(dock->dynamic_btns, db);
        }
        gtk_widget_show_all(dock->dynamic_box);
    }
    g_ptr_array_free(unpinned, TRUE);
}

/* --- Niri Event Stream Listener --- */
typedef struct {
    GPtrArray *windows;
    gboolean has_windows;
} NiriUpdateMsg;

static gboolean apply_niri_update(gpointer data) {
    NiriUpdateMsg *m = (NiriUpdateMsg *)data;
    MacOSDock *dock = G_DOCK;
    g_ptr_array_free(dock->running_windows, TRUE);
    dock->running_windows = m->windows;
    update_dock_data(dock, m->has_windows);
    g_free(m);
    return G_SOURCE_REMOVE;
}

static NiriWin *parse_niri_win(const JVal *o) {
    NiriWin *w = g_new0(NiriWin, 1);
    w->id = (long)j_num(o, "id", 0);
    w->app_id = g_strdup(j_str(o, "app_id", ""));
    w->title = g_strdup(j_str(o, "title", "Window"));
    w->workspace_id = (long)j_num(o, "workspace_id", 0);
    w->is_focused = j_bool(o, "is_focused", FALSE);
    return w;
}

static GPtrArray *clone_wins(const GPtrArray *src) {
    GPtrArray *dst = g_ptr_array_new_with_free_func(niri_win_free);
    for (guint i = 0; i < src->len; i++) {
        NiriWin *s = g_ptr_array_index(src, i);
        NiriWin *d = g_new0(NiriWin, 1);
        d->id = s->id;
        d->app_id = g_strdup(s->app_id);
        d->title = g_strdup(s->title);
        d->workspace_id = s->workspace_id;
        d->is_focused = s->is_focused;
        g_ptr_array_add(dst, d);
    }
    return dst;
}

static gpointer niri_listener_thread(gpointer data) {
    MacOSDock *dock = (MacOSDock *)data;
    long focused_ws = 1;
    GPtrArray *cur = g_ptr_array_new_with_free_func(niri_win_free);

    /* Initial fetch */
    gchar *ws_out = NULL, *win_out = NULL;
    if (g_spawn_command_line_sync("niri msg -j workspaces", &ws_out, NULL, NULL, NULL) && ws_out) {
        JVal *jw = j_parse(ws_out);
        if (jw && jw->type == J_ARR) {
            for (guint i = 0; i < jw->arr->len; i++) {
                JVal *ws = g_ptr_array_index(jw->arr, i);
                if (j_bool(ws, "is_focused", FALSE)) focused_ws = (long)j_num(ws, "id", 1);
            }
        }
        jval_free(jw);
    }
    g_free(ws_out);

    if (g_spawn_command_line_sync("niri msg -j windows", &win_out, NULL, NULL, NULL) && win_out) {
        JVal *jw = j_parse(win_out);
        if (jw && jw->type == J_ARR) {
            for (guint i = 0; i < jw->arr->len; i++)
                g_ptr_array_add(cur, parse_niri_win(g_ptr_array_index(jw->arr, i)));
        }
        jval_free(jw);
    }
    g_free(win_out);

    int cnt0 = 0;
    for (guint i = 0; i < cur->len; i++)
        if (((NiriWin *)g_ptr_array_index(cur, i))->workspace_id == focused_ws) cnt0++;
    NiriUpdateMsg *m0 = g_new0(NiriUpdateMsg, 1);
    m0->windows = clone_wins(cur);
    m0->has_windows = (cnt0 > 0);
    g_idle_add(apply_niri_update, m0);

    while (1) {
        FILE *fp = popen("niri msg --json event-stream", "r");
        if (!fp) { sleep(2); continue; }
        char *line = NULL;
        size_t cap = 0;
        while (getline(&line, &cap, fp) > 0) {
            JVal *ev = j_parse(line);
            if (!ev || ev->type != J_OBJ) { jval_free(ev); continue; }
            gboolean changed = FALSE;
            JVal *v = NULL;

            if ((v = j_get(ev, "OverviewOpenedOrClosed")) != NULL) {
                dock->is_overview_open = j_bool(v, "is_open", FALSE);
                changed = TRUE;
            } else if ((v = j_get(ev, "WorkspacesChanged")) != NULL) {
                JVal *arr = j_get(v, "workspaces");
                if (arr && arr->type == J_ARR) {
                    for (guint i = 0; i < arr->arr->len; i++) {
                        JVal *ws = g_ptr_array_index(arr->arr, i);
                        if (j_bool(ws, "is_focused", FALSE)) { focused_ws = (long)j_num(ws, "id", 1); changed = TRUE; }
                    }
                }
            } else if ((v = j_get(ev, "WorkspaceActivated")) != NULL) {
                focused_ws = (long)j_num(v, "id", focused_ws);
                changed = TRUE;
            } else if ((v = j_get(ev, "WindowsChanged")) != NULL) {
                JVal *arr = j_get(v, "windows");
                if (arr && arr->type == J_ARR) {
                    g_ptr_array_set_size(cur, 0);
                    for (guint i = 0; i < arr->arr->len; i++)
                        g_ptr_array_add(cur, parse_niri_win(g_ptr_array_index(arr->arr, i)));
                    changed = TRUE;
                }
            } else if ((v = j_get(ev, "WindowOpenedOrChanged")) != NULL) {
                JVal *wo = j_get(v, "window");
                if (wo && wo->type == J_OBJ) {
                    NiriWin *nw = parse_niri_win(wo);
                    gboolean replaced = FALSE;
                    for (guint i = 0; i < cur->len; i++) {
                        NiriWin *ew = g_ptr_array_index(cur, i);
                        if (ew->id == nw->id) { g_ptr_array_remove_index(cur, i); g_ptr_array_insert(cur, (int)i, nw); replaced = TRUE; break; }
                    }
                    if (!replaced) g_ptr_array_add(cur, nw);
                    changed = TRUE;
                }
            } else if ((v = j_get(ev, "WindowClosed")) != NULL) {
                long wid = (long)j_num(v, "id", -1);
                for (guint i = 0; i < cur->len; i++) {
                    if (((NiriWin *)g_ptr_array_index(cur, i))->id == wid) {
                        g_ptr_array_remove_index(cur, i);
                        changed = TRUE;
                        break;
                    }
                }
            } else if (j_get(ev, "WindowFocusChanged") || j_get(ev, "WorkspaceActiveWindowChanged")) {
                changed = TRUE;
            }

            jval_free(ev);
            if (changed) {
                int cnt = 0;
                for (guint i = 0; i < cur->len; i++)
                    if (((NiriWin *)g_ptr_array_index(cur, i))->workspace_id == focused_ws) cnt++;
                NiriUpdateMsg *m = g_new0(NiriUpdateMsg, 1);
                m->windows = clone_wins(cur);
                m->has_windows = (cnt > 0);
                g_idle_add(apply_niri_update, m);
            }
        }
        free(line);
        pclose(fp);
        sleep(2);
    }
    return NULL;
}

/* --- Window Hover / Leave --- */
static gboolean on_delayed_leave(gpointer data) {
    MacOSDock *dock = (MacOSDock *)data;
    dock->leave_timer_id = 0;
    if (dock->is_menu_open) return G_SOURCE_REMOVE;
    clear_hover_wave(dock);
    dock->is_mouse_over = FALSE;
    request_animation(dock);
    return G_SOURCE_REMOVE;
}

static gboolean on_win_enter(GtkWidget *w, GdkEventCrossing *ev, gpointer data) {
    (void)w; (void)ev;
    MacOSDock *dock = (MacOSDock *)data;
    dock->is_mouse_over = TRUE;
    if (dock->leave_timer_id) { g_source_remove(dock->leave_timer_id); dock->leave_timer_id = 0; }
    request_animation(dock);
    return FALSE;
}

static gboolean on_win_motion(GtkWidget *w, GdkEventMotion *ev, gpointer data) {
    handle_mouse_motion((MacOSDock *)data, w, ev->x, ev->y);
    return FALSE;
}

static gboolean on_win_leave(GtkWidget *w, GdkEventCrossing *ev, gpointer data) {
    (void)w;
    if (ev->detail == GDK_NOTIFY_INFERIOR) return FALSE;
    MacOSDock *dock = (MacOSDock *)data;
    clear_hover_wave(dock);
    if (dock->is_menu_open) return FALSE;
    if (dock->leave_timer_id) g_source_remove(dock->leave_timer_id);
    dock->leave_timer_id = g_timeout_add(400, on_delayed_leave, dock);
    return FALSE;
}

static gboolean on_card_motion(GtkWidget *w, GdkEventMotion *ev, gpointer data) {
    handle_mouse_motion((MacOSDock *)data, w, ev->x, ev->y);
    return TRUE;
}

static gboolean on_card_leave(GtkWidget *w, GdkEventCrossing *ev, gpointer data) {
    (void)w;
    if (ev->detail != GDK_NOTIFY_INFERIOR)
        clear_hover_wave((MacOSDock *)data);
    return FALSE;
}

static void on_pinned_changed(GFileMonitor *m, GFile *f, GFile *of, GFileMonitorEvent ev, gpointer data) {
    (void)m; (void)f; (void)of;
    if (ev == G_FILE_MONITOR_EVENT_CHANGED || ev == G_FILE_MONITOR_EVENT_CREATED ||
        ev == G_FILE_MONITOR_EVENT_MOVED_IN) {
        MacOSDock *dock = (MacOSDock *)data;
        load_pinned_apps(dock);
        rebuild_pinned_dock(dock);
    }
}

static void apply_css(MacOSDock *dock) {
    (void)dock;
    GtkCssProvider *prov = gtk_css_provider_new();
    const char *css =
        "@import url('/home/sreyas/.config/waybar/current-theme.css');\n"
        "* { font-family: -apple-system, BlinkMacSystemFont, 'SF Pro Display', 'SF Pro Text', 'Symbols Nerd Font', 'JetBrains Mono', sans-serif; }\n"
        "window { background: transparent; }\n"
        "#dock-container { background: transparent; padding: 38px 40px 10px 40px; }\n"
        "#dock-card { background-color: alpha(@bg-color, 0.85); border: 1px solid rgba(255, 255, 255, 0.20); border-radius: 20px; padding: 3px 8px 1px 8px; }\n"
        "#dock-item, #dock-item:focus, #dock-item:active, #dock-item:focus:hover {\n"
        "  background: transparent; background-image: none; border: none; outline: none; box-shadow: none;\n"
        "  border-radius: 12px; padding: 2px 3px 1px 3px; margin: 0 1px; min-width: 54px;\n"
        "}\n"
        "#dock-item:hover, #dock-item:focus:hover { background-color: rgba(255, 255, 255, 0.12); }\n"
        "#dock-item.dragging { opacity: 0.50; background-color: alpha(@accent-purple, 0.35); border-radius: 12px; }\n"
        "#dock-separator { background-color: rgba(255, 255, 255, 0.22); min-width: 1px; margin: 5px 4px 7px 4px; }\n"
        "menu.dock-menu { background-color: #1e1e24; border: 1.5px solid rgba(255, 255, 255, 0.32); border-radius: 12px; padding: 6px; }\n"
        "menu.dock-menu menuitem { background-color: transparent; border-radius: 7px; padding: 7px 12px; color: #FFFFFF; font-size: 13px; font-weight: 500; }\n"
        "menu.dock-menu menuitem:hover { background-color: alpha(@accent-purple, 0.45); }\n"
        "menu.dock-menu menuitem.menu-header label { color: rgba(255,255,255,0.70); font-size: 11px; font-weight: 700; }\n"
        "menu.dock-menu menuitem.menu-danger:hover { background-color: rgba(235, 77, 75, 0.45); }\n"
        "menu.dock-menu separator { background-color: rgba(255, 255, 255, 0.18); min-height: 1px; margin: 4px 6px; }\n";
    gtk_css_provider_load_from_data(prov, css, -1, NULL);
    gtk_style_context_add_provider_for_screen(gdk_screen_get_default(), GTK_STYLE_PROVIDER(prov),
                                              GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    g_object_unref(prov);
}

int main(int argc, char **argv) {
    enforce_single_instance();
    gtk_init(&argc, &argv);
    if (!load_layer_shell()) {
        fprintf(stderr, "Failed to load libgtk-layer-shell.so.0\n");
        return 1;
    }

    MacOSDock *dock = g_new0(MacOSDock, 1);
    G_DOCK = dock;
    snprintf(dock->pinned_path, sizeof(dock->pinned_path), "%s/.config/niri/dock-pinned.json", g_get_home_dir());
    dock->pinned_btns = g_ptr_array_new_with_free_func(dock_btn_free);
    dock->dynamic_btns = g_ptr_array_new_with_free_func(dock_btn_free);
    dock->running_windows = g_ptr_array_new_with_free_func(niri_win_free);
    dock->bouncing = g_ptr_array_new_with_free_func(bounce_free);
    load_pinned_apps(dock);

    dock->win = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_window_set_title(GTK_WINDOW(dock->win), "macOS Dock");
    gtk_window_set_resizable(GTK_WINDOW(dock->win), FALSE);
    gtk_widget_set_app_paintable(dock->win, TRUE);
    GdkVisual *vis = gdk_screen_get_rgba_visual(gtk_widget_get_screen(dock->win));
    if (vis) gtk_widget_set_visual(dock->win, vis);

    p_layer_init(GTK_WINDOW(dock->win));
    p_layer_set_layer(GTK_WINDOW(dock->win), LAYER_TOP);
    p_layer_set_ns(GTK_WINDOW(dock->win), "dock");
    p_layer_set_kb(GTK_WINDOW(dock->win), KB_MODE_ON_DEMAND);
    p_layer_set_excl(GTK_WINDOW(dock->win), 0);
    p_layer_set_anchor(GTK_WINDOW(dock->win), EDGE_BOTTOM, TRUE);
    p_layer_set_anchor(GTK_WINDOW(dock->win), EDGE_LEFT, FALSE);
    p_layer_set_anchor(GTK_WINDOW(dock->win), EDGE_RIGHT, FALSE);
    p_layer_set_anchor(GTK_WINDOW(dock->win), EDGE_TOP, FALSE);
    p_layer_set_margin(GTK_WINDOW(dock->win), EDGE_BOTTOM, 0);

    gtk_widget_add_events(dock->win, GDK_ENTER_NOTIFY_MASK | GDK_LEAVE_NOTIFY_MASK | GDK_POINTER_MOTION_MASK);
    g_signal_connect(dock->win, "destroy", G_CALLBACK(cleanup_lock), NULL);
    g_signal_connect(dock->win, "enter-notify-event", G_CALLBACK(on_win_enter), dock);
    g_signal_connect(dock->win, "leave-notify-event", G_CALLBACK(on_win_leave), dock);
    g_signal_connect(dock->win, "motion-notify-event", G_CALLBACK(on_win_motion), dock);

    dock->dock_container = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_name(dock->dock_container, "dock-container");
    gtk_container_add(GTK_CONTAINER(dock->win), dock->dock_container);

    dock->card = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 2);
    gtk_widget_set_name(dock->card, "dock-card");
    gtk_widget_add_events(dock->card, GDK_POINTER_MOTION_MASK | GDK_LEAVE_NOTIFY_MASK);
    g_signal_connect(dock->card, "motion-notify-event", G_CALLBACK(on_card_motion), dock);
    g_signal_connect(dock->card, "leave-notify-event", G_CALLBACK(on_card_leave), dock);
    gtk_box_pack_start(GTK_BOX(dock->dock_container), dock->card, FALSE, FALSE, 0);

    dock->pinned_box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 2);
    gtk_box_pack_start(GTK_BOX(dock->card), dock->pinned_box, FALSE, FALSE, 0);

    dock->dynamic_box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 2);
    gtk_box_pack_start(GTK_BOX(dock->card), dock->dynamic_box, FALSE, FALSE, 0);

    dock->separator = gtk_separator_new(GTK_ORIENTATION_VERTICAL);
    gtk_widget_set_name(dock->separator, "dock-separator");
    gtk_box_pack_start(GTK_BOX(dock->card), dock->separator, FALSE, FALSE, 4);

    DockItem *trash_it = dock_item_new("Trash", "nautilus trash:///", TRUE);
    const char *ti = check_trash_full() ? "user-trash-full" : "user-trash";
    dock->last_trash_icon = g_strdup(ti);
    g_ptr_array_add(trash_it->icons, g_strdup(ti));
    dock->trash_btn = create_dock_btn(trash_it, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(dock->card), dock->trash_btn->btn, FALSE, FALSE, 0);

    apply_css(dock);
    rebuild_pinned_dock(dock);
    gtk_widget_show_all(dock->win);

    GFile *gf = g_file_new_for_path(dock->pinned_path);
    dock->pinned_mon = g_file_monitor_file(gf, G_FILE_MONITOR_NONE, NULL, NULL);
    if (dock->pinned_mon)
        g_signal_connect(dock->pinned_mon, "changed", G_CALLBACK(on_pinned_changed), dock);
    g_object_unref(gf);

    g_thread_unref(g_thread_new("niri-ev", niri_listener_thread, dock));
    request_animation(dock);

    gtk_main();
    cleanup_lock();
    return 0;
}
