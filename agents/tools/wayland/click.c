// A persistent virtual pointer for the isolated headless UI harness.
#include <linux/input-event-codes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <sys/wait.h>
#include <unistd.h>
#include <wayland-client.h>
#include "virtual-pointer.h"

static struct zwlr_virtual_pointer_manager_v1 *manager;
static void global(void *data, struct wl_registry *registry, uint32_t id,
                   const char *interface, uint32_t version) {
    (void)data;
    if (!strcmp(interface, zwlr_virtual_pointer_manager_v1_interface.name)) {
        manager = wl_registry_bind(registry, id,
            &zwlr_virtual_pointer_manager_v1_interface, version < 2 ? version : 2);
    }
}
static void removed(void *data, struct wl_registry *registry, uint32_t id) {
    (void)data; (void)registry; (void)id;
}
static uint32_t milliseconds(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (uint32_t)(now.tv_sec * 1000 + now.tv_nsec / 1000000);
}
int main(int argc, char **argv) {
    if (argc < 3) { fprintf(stderr, "usage: click X Y [X Y ...] [--scroll X Y DELTA ...]\n"); return 2; }
    long width = 1440, height = 1000;
    int first = 1;
    if (!strcmp(argv[1], "--size")) {
        if (argc < 6) return 2;
        char *end_width, *end_height;
        width = strtol(argv[2], &end_width, 10);
        height = strtol(argv[3], &end_height, 10);
        if (*end_width || *end_height || width < 320 || width > 8192 || height < 320 || height > 8192) return 2;
        first = 4;
    }
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) { fprintf(stderr, "Cannot connect to headless display\n"); return 1; }
    struct wl_registry *registry = wl_display_get_registry(display);
    struct wl_registry_listener listener = {global, removed};
    wl_registry_add_listener(registry, &listener, NULL);
    if (wl_display_roundtrip(display) < 0 || !manager) {
        fprintf(stderr, "Compositor has no virtual-pointer protocol\n"); return 1;
    }
    struct zwlr_virtual_pointer_v1 *pointer = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(manager, NULL);
    wl_display_roundtrip(display);
    usleep(100000);
    for (int i = first; i < argc;) {
        int move = !strcmp(argv[i], "--move");
        int scroll = !strcmp(argv[i], "--scroll");
        int drag = !strcmp(argv[i], "--drag");
        int double_click = !strcmp(argv[i], "--double-click");
        int right_click = !strcmp(argv[i], "--right-click");
        if (move || scroll || drag || right_click || double_click) ++i;
        if (i + (scroll ? 2 : 1) >= argc) return 2;
        char *end_x, *end_y;
        long x = strtol(argv[i], &end_x, 10), y = strtol(argv[i+1], &end_y, 10);
        if (*end_x || *end_y || x < 0 || x >= width || y < 0 || y >= height) return 2;
        zwlr_virtual_pointer_v1_motion_absolute(pointer, milliseconds(), x, y, width, height);
        zwlr_virtual_pointer_v1_frame(pointer);
        wl_display_roundtrip(display);
        usleep(100000);
        if (move) {
            i += 2;
            continue;
        }
        if (scroll) {
            char *end_delta;
            long delta = strtol(argv[i+2], &end_delta, 10);
            if (*end_delta || delta < -1000 || delta > 1000) return 2;
            zwlr_virtual_pointer_v1_axis_source(pointer, WL_POINTER_AXIS_SOURCE_WHEEL);
            zwlr_virtual_pointer_v1_axis_discrete(pointer, milliseconds(), WL_POINTER_AXIS_VERTICAL_SCROLL, wl_fixed_from_int(delta), delta / 10);
            zwlr_virtual_pointer_v1_frame(pointer);
            wl_display_roundtrip(display);
            usleep(250000);
            i += 3;
            continue;
        }
        long to_x = x, to_y = y;
        if (drag) {
            if (i + 3 >= argc) return 2;
            char *end_to_x, *end_to_y;
            to_x = strtol(argv[i+2], &end_to_x, 10);
            to_y = strtol(argv[i+3], &end_to_y, 10);
            if (*end_to_x || *end_to_y || to_x < 0 || to_x >= width || to_y < 0 || to_y >= height) return 2;
        }
        i += drag ? 4 : 2;
        zwlr_virtual_pointer_v1_button(pointer, milliseconds(), right_click ? BTN_RIGHT : BTN_LEFT, WL_POINTER_BUTTON_STATE_PRESSED);
        zwlr_virtual_pointer_v1_frame(pointer);
        wl_display_roundtrip(display);
        usleep(50000);
        if (drag) {
            for (int step = 1; step <= 20; ++step) {
                zwlr_virtual_pointer_v1_motion_absolute(pointer, milliseconds(),
                    x + (to_x - x) * step / 20, y + (to_y - y) * step / 20, width, height);
                zwlr_virtual_pointer_v1_frame(pointer);
                wl_display_roundtrip(display);
                usleep(30000);
            }
            // Exercise selection across virtualized rows that were never painted.
            const char *scroll_held = getenv("KIRIN_DRAG_SCROLL_DELTA");
            if (scroll_held) {
                char *end_delta;
                long delta = strtol(scroll_held, &end_delta, 10);
                if (*end_delta || delta < -1000 || delta > 1000) return 2;
                zwlr_virtual_pointer_v1_axis_source(pointer, WL_POINTER_AXIS_SOURCE_WHEEL);
                zwlr_virtual_pointer_v1_axis_discrete(pointer, milliseconds(), WL_POINTER_AXIS_VERTICAL_SCROLL,
                    wl_fixed_from_int(delta), delta / 10);
                zwlr_virtual_pointer_v1_frame(pointer);
                wl_display_roundtrip(display);
                usleep(300000);
                zwlr_virtual_pointer_v1_motion_absolute(pointer, milliseconds(), to_x, to_y > 0 ? to_y - 1 : to_y + 1, width, height);
                zwlr_virtual_pointer_v1_frame(pointer);
                wl_display_roundtrip(display);
            }
            long hold_ms = 250;
            const char *hold = getenv("KIRIN_DRAG_HOLD_MS");
            if (hold) {
                char *end_hold;
                hold_ms = strtol(hold, &end_hold, 10);
                if (*end_hold || hold_ms < 0 || hold_ms > 5000) return 2;
            }
            usleep((useconds_t)hold_ms * 1000);
            // Optional evidence capture while the button is still held.
            const char *capture = getenv("KIRIN_DRAG_CAPTURE");
            if (capture) {
                pid_t child = fork();
                if (child == 0) {
                    execlp("grim", "grim", capture, (char *)NULL);
                    _exit(127);
                }
                int status;
                if (child < 0 || waitpid(child, &status, 0) < 0 || !WIFEXITED(status) || WEXITSTATUS(status)) {
                    fprintf(stderr, "Could not capture held drag\n");
                    return 1;
                }
            }
        }
        zwlr_virtual_pointer_v1_button(pointer, milliseconds(), right_click ? BTN_RIGHT : BTN_LEFT, WL_POINTER_BUTTON_STATE_RELEASED);
        zwlr_virtual_pointer_v1_frame(pointer);
        wl_display_roundtrip(display);
        if (double_click) {
            usleep(50000);
            zwlr_virtual_pointer_v1_button(pointer, milliseconds(), BTN_LEFT, WL_POINTER_BUTTON_STATE_PRESSED);
            zwlr_virtual_pointer_v1_frame(pointer);
            wl_display_roundtrip(display);
            usleep(50000);
            zwlr_virtual_pointer_v1_button(pointer, milliseconds(), BTN_LEFT, WL_POINTER_BUTTON_STATE_RELEASED);
            zwlr_virtual_pointer_v1_frame(pointer);
            wl_display_roundtrip(display);
        }
        usleep(250000);
    }
    const char *hold_pointer = getenv("KIRIN_POINTER_HOLD_MS");
    if (hold_pointer) {
        char *end_hold;
        long hold_ms = strtol(hold_pointer, &end_hold, 10);
        if (*end_hold || hold_ms < 0 || hold_ms > 5000) return 2;
        usleep((useconds_t)hold_ms * 1000);
    }
    zwlr_virtual_pointer_v1_destroy(pointer);
    zwlr_virtual_pointer_manager_v1_destroy(manager);
    wl_registry_destroy(registry);
    wl_display_roundtrip(display);
    wl_display_disconnect(display);
    return 0;
}
